//! Read-only local worklist. This is not a second Coach or a way to restore
//! a chat for a non-active replay. Nothing here enters a provider prompt.
use super::{reference, store, visual, EvidenceReference};
use crate::import::{cache::Inputs, CoachEvidenceSource, PlaybackData};
use replay_library::{Copies, Library};
use rusqlite::{params, params_from_iter, Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use serde_json::Value;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Duration,
};

const ID_CHUNK: usize = 200;
const MAX_SAVED_TURNS: usize = 48;
const MAX_REPLAY_READS: usize = 8;
const MAX_EPISODES: usize = 8;
const MAX_RETEST_READS: usize = 6;
const MIN_RETEST_ATTEMPTS: usize = 3;
// This optional worklist should not decode many large playback buffers on
// profile open. A normal explicit replay open retains the full cache limit.
const PROFILE_CACHE_BYTES: i64 = 12 * 1024 * 1024;
const UNAVAILABLE: &str = "Сохранённые разборы Coach недоступны.";

#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Availability {
    #[default]
    NoSavedReports,
    Insufficient,
    Available,
}

#[derive(Default, Debug, Serialize)]
pub(crate) struct ProfileCoachProjection {
    status: Availability,
    // The calling profile query supplies only linked, eligible replay IDs.
    // This is the size of that scoped set, not the whole library.
    linked_replays: usize,
    saved_replays: usize,
    saved_turns: usize,
    scanned_turns: usize,
    verified_turns: usize,
    limited: bool,
    episodes: Vec<Episode>,
    retest: Option<Retest>,
}

impl ProfileCoachProjection {
    pub(crate) fn empty() -> Self {
        Self::default()
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum EvidenceSource {
    Gameplay,
    Partial,
}

#[derive(Debug, Serialize)]
struct Episode {
    replay_id: String,
    map_title: String,
    thread_id: i64,
    turn_id: i64,
    evidence_id: String,
    start_ms: f64,
    end_ms: f64,
    object_index: Option<usize>,
    pattern: Option<&'static str>,
    source: EvidenceSource,
    projection_fingerprint: String,
}

#[derive(Debug, Serialize)]
struct Retest {
    origin_replay_id: String,
    origin_turn_id: i64,
    // One-based positions within the original stream, inclusive.
    notes: [usize; 2],
    compared_attempts: usize,
    excluded_attempts: usize,
    limited: bool,
    // A denominator smaller than three is not a recurrence estimate.
    repeated_attempts: Option<usize>,
    attempts: Vec<RetestAttempt>,
}

#[derive(Debug, Serialize)]
struct RetestAttempt {
    replay_id: String,
    start_ms: f64,
    end_ms: f64,
    repeated_late_100: bool,
}

struct RetestPlan {
    build: Option<String>,
    indices: [usize; 2],
    notes: [usize; 2],
}

struct ReplayRow {
    map_digest: String,
    played_at_ms: i64,
    mods: u32,
    client: String,
    client_version: u32,
    replay_bytes: i64,
    map_bytes: i64,
    cache_bytes: Option<i64>,
}

struct TurnLocator {
    replay_id: String,
    thread_id: i64,
    turn_id: i64,
}

fn reader(path: &Path) -> Result<Connection, String> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| UNAVAILABLE)?;
    db.busy_timeout(Duration::from_millis(500))
        .map_err(|_| UNAVAILABLE)?;
    Ok(db)
}

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}

fn linked_rows(path: &Path, supplied: &[String]) -> Result<BTreeMap<String, ReplayRow>, String> {
    let ids: Vec<_> = supplied
        .iter()
        .map(String::as_str)
        .filter(|id| id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut rows = BTreeMap::new();
    if ids.is_empty() {
        return Ok(rows);
    }
    let db = reader(path)?;
    for batch in ids.chunks(ID_CHUNK) {
        // Intersect with the current explicit links, not a username or the
        // first paginated page. Ignore links changed since the caller's query.
        let mut query = db
            .prepare(&format!(
                "SELECT r.id, r.map_digest, r.played_at_ms, r.mods, r.client, r.client_version,
                        length(r.bytes), length(m.bytes), length(c.payload)
                 FROM replays r JOIN maps m ON m.digest=r.map_digest
                 JOIN analyses a ON a.replay_id=r.id AND a.version=?
                 LEFT JOIN analysis_cache c ON c.replay_id=r.id
                 WHERE r.profile_id=1 AND r.id IN ({})",
                placeholders(batch.len())
            ))
            .map_err(|_| UNAVAILABLE)?;
        let found = query
            .query_map(
                params_from_iter(
                    std::iter::once(crate::replay_library::ANALYSIS_VERSION)
                        .chain(batch.iter().copied()),
                ),
                |row| {
                    Ok((
                        row.get(0)?,
                        ReplayRow {
                            map_digest: row.get(1)?,
                            played_at_ms: row.get(2)?,
                            mods: row.get(3)?,
                            client: row.get(4)?,
                            client_version: row.get(5)?,
                            replay_bytes: row.get(6)?,
                            map_bytes: row.get(7)?,
                            cache_bytes: row.get(8)?,
                        },
                    ))
                },
            )
            .map_err(|_| UNAVAILABLE)?;
        for row in found {
            let (id, row) = row.map_err(|_| UNAVAILABLE)?;
            rows.insert(id, row);
        }
    }
    Ok(rows)
}

fn saved_turns(
    db: &Connection,
    rows: &BTreeMap<String, ReplayRow>,
) -> Result<(usize, usize, Vec<TurnLocator>), String> {
    let mut replay_count = 0usize;
    let mut turn_count = 0usize;
    let mut recent = Vec::new();
    let ids: Vec<_> = rows.keys().collect();
    for batch in ids.chunks(ID_CHUNK) {
        let base = format!(
            "FROM threads t JOIN turns y ON y.thread=t.id WHERE t.replay IN ({})",
            placeholders(batch.len())
        );
        let (replays, turns): (i64, i64) = db
            .query_row(
                &format!("SELECT COUNT(DISTINCT t.replay), COUNT(*) {base}"),
                params_from_iter(batch.iter().map(|id| id.as_str())),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|_| UNAVAILABLE)?;
        replay_count =
            replay_count.saturating_add(usize::try_from(replays).map_err(|_| UNAVAILABLE)?);
        turn_count = turn_count.saturating_add(usize::try_from(turns).map_err(|_| UNAVAILABLE)?);
        let mut query = db
            .prepare(&format!(
                "SELECT t.replay,t.id,y.id {base} ORDER BY y.id DESC LIMIT {MAX_SAVED_TURNS}"
            ))
            .map_err(|_| UNAVAILABLE)?;
        let found = query
            .query_map(
                params_from_iter(batch.iter().map(|id| id.as_str())),
                |row| {
                    Ok(TurnLocator {
                        replay_id: row.get(0)?,
                        thread_id: row.get(1)?,
                        turn_id: row.get(2)?,
                    })
                },
            )
            .map_err(|_| UNAVAILABLE)?;
        for locator in found {
            recent.push(locator.map_err(|_| UNAVAILABLE)?);
        }
        recent.sort_unstable_by_key(|row| Reverse(row.turn_id));
        recent.truncate(MAX_SAVED_TURNS);
    }
    Ok((replay_count, turn_count, recent))
}

fn read_payload(db: &Connection, locator: &TurnLocator) -> Result<Option<Value>, String> {
    let raw: Option<Option<String>> = db
        .query_row(
            "SELECT CASE WHEN length(CAST(y.payload AS BLOB)) BETWEEN 1 AND ?4 THEN y.payload END
             FROM turns y JOIN threads t ON t.id=y.thread
             WHERE y.id=?1 AND t.id=?2 AND t.replay=?3",
            params![
                locator.turn_id,
                locator.thread_id,
                locator.replay_id,
                store::MAX_TURN_BYTES as i64
            ],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| UNAVAILABLE)?;
    Ok(raw
        .flatten()
        .and_then(|raw| crate::coach_provider::unique_json(raw.as_bytes()).ok()))
}

fn cached_replay(library: &Library, id: &str, row: &ReplayRow) -> Option<(Copies, PlaybackData)> {
    if !(1..=PROFILE_CACHE_BYTES).contains(&row.cache_bytes?)
        || !(1..=8 * 1024 * 1024).contains(&row.replay_bytes)
        || !(1..=4 * 1024 * 1024).contains(&row.map_bytes)
    {
        return None;
    }
    let copies = library.copies(id).ok()?;
    let inputs = Inputs::new(&copies.replay, &copies.map).ok()?;
    if inputs.key.replay_id() != id
        || inputs.key.map_digest() != row.map_digest
        || copies.map_digest != row.map_digest
    {
        return None;
    }
    let data = inputs.cached_playback(library)?;
    (data.played_at_ms == row.played_at_ms
        && data.mods == row.mods
        && data.client_version == row.client_version)
        .then_some((copies, data))
}

fn pattern(entry: &Value) -> Option<&'static str> {
    match entry["pattern"].as_str()? {
        "double" => Some("double"),
        "triple" => Some("triple"),
        "burst" => Some("burst"),
        "stream" => Some("stream"),
        "jump" => Some("jump"),
        _ => None,
    }
}

fn episode_anchor(
    payload: &Value,
) -> Option<(EvidenceReference, Option<&'static str>, EvidenceSource)> {
    let report = &payload["report"];
    let context = &report["context"];
    let source = match context["status"].as_str()? {
        "gameplay" => EvidenceSource::Gameplay,
        "partial" => EvidenceSource::Partial,
        _ => return None,
    };
    let engine = matches!(source, EvidenceSource::Gameplay);
    let protected = payload["visual_answer_v1"]["findings"]
        .as_array()?
        .iter()
        .any(|value| matches!(value.as_str(), Some("focus" | "accuracy")));
    let ids = protected
        .then_some("focus")
        .into_iter()
        .chain(
            report["evidence_refs"]
                .as_array()?
                .iter()
                .filter_map(|row| row["id"].as_str()),
        )
        .chain(
            report["cards"]
                .as_array()?
                .iter()
                .filter_map(|row| row["evidence_ids"].get(0)?.as_str()),
        );
    for id in ids {
        let Some(link) = reference(id, context) else {
            continue;
        };
        let Some(entry) = context["entries"]
            .as_array()?
            .iter()
            .find(|row| row["id"] == id)
        else {
            continue;
        };
        let family = pattern(entry);
        let measured = match entry["metric"].as_str() {
            Some("pattern") => {
                family.is_some()
                    && link.end_ms > link.start_ms
                    && (engine
                        || entry["metrics"]["reconstructed_count"]
                            .as_f64()
                            .is_some_and(|count| count > 0.))
            }
            Some("event" | "section" | "miss_observation") => engine && link.object_index.is_some(),
            Some("circle") => {
                link.object_index.is_some() && entry["metrics"]["offset_ms"].is_number()
            }
            _ => false,
        };
        if measured && link.start_ms.is_finite() && link.end_ms.is_finite() {
            return Some((link, family, source));
        }
    }
    None
}

fn pair(value: &Value) -> Option<[usize; 2]> {
    let [a, b] = value.as_array()?.as_slice() else {
        return None;
    };
    Some([
        usize::try_from(a.as_u64()?).ok()?,
        usize::try_from(b.as_u64()?).ok()?,
    ])
}

fn retest_shape(
    payload: &Value,
    evidence_id: &str,
    source: &CoachEvidenceSource,
) -> Option<([usize; 2], [usize; 2])> {
    if evidence_id != "focus"
        || !payload["visual_answer_v1"]["retests"]
            .as_array()?
            .iter()
            .any(|retest| retest == "entry")
    {
        return None;
    }
    let focus = &payload["report"]["context"]["findings"]["focus"];
    let indices @ [first, last] = pair(&focus["indices"])?;
    let notes @ [left, right] = pair(&focus["late_100_run"])?;
    let count = last.checked_sub(first)?.checked_add(1)?;
    if focus["pattern"] != "stream"
        || !(2..=16).contains(&count)
        || left < 2
        || right <= left
        || right > count
        || !source.can_compare_stream(first, last)
    {
        return None;
    }
    let grades = focus["grades"].as_array()?;
    let offsets = focus["offset_ms"].as_array()?;
    if grades.len() != count
        || offsets.len() != count
        || (left - 1..right)
            .any(|i| grades[i] != "100" || !offsets[i].as_f64().is_some_and(|v| v > 0.))
    {
        return None;
    }
    Some((indices, notes))
}

fn late_100(objects: &[crate::gameplay::Event], first: usize, last: usize) -> Option<bool> {
    if first > last {
        return None;
    }
    let mut all_late = true;
    for (i, event) in (first..=last).zip(objects.get(first..=last)?) {
        if event.object_index != i || event.object_type != "HitCircle" {
            return None;
        }
        match event.result.as_str() {
            "Ok" => {
                let offset = event.time_offset.filter(|offset| offset.is_finite())?;
                all_late &= offset > 0.;
            }
            "Great" | "Meh" | "Miss" => all_late = false,
            _ => return None,
        }
    }
    Some(all_late)
}

fn retest(
    library: &Library,
    rows: &BTreeMap<String, ReplayRow>,
    origin: &Episode,
    plan: RetestPlan,
) -> Retest {
    let original = &rows[&origin.replay_id];
    let mut count = 0usize;
    let mut result = Retest {
        origin_replay_id: origin.replay_id.clone(),
        origin_turn_id: origin.turn_id,
        notes: plan.notes,
        compared_attempts: 0,
        excluded_attempts: 0,
        limited: false,
        repeated_attempts: None,
        attempts: Vec::new(),
    };
    let mut same_map: Vec<_> = rows
        .iter()
        .filter(|(_, row)| {
            row.map_digest == original.map_digest && row.played_at_ms > original.played_at_ms
        })
        .collect();
    same_map.sort_unstable_by_key(|(id, row)| (row.played_at_ms, *id));
    for (id, row) in same_map {
        if plan.build.is_none()
            || row.mods != 0
            || row.client != "lazer"
            || row.client_version != original.client_version
        {
            result.excluded_attempts += 1;
            continue;
        }
        if count == MAX_RETEST_READS {
            result.limited = true;
            break;
        }
        count += 1;
        let attempt = (|| {
            let (copies, data) = cached_replay(library, id, row)?;
            let inputs = Inputs::new(&copies.replay, &copies.map).ok()?;
            if inputs.comparison_build().ok() != plan.build || data.mods != 0 {
                return None;
            }
            let game = data.analytics.gameplay?;
            let roots = &game.reconstructed.objects;
            let [first, last] = plan.indices;
            if game.source.client != "lazer"
                || !game.reconstructed.completed
                || game.reconstructed.mismatch.detected
                || (roots.get(first)?.start_time - origin.start_ms).abs() >= 1.0
                || (roots.get(last)?.start_time - origin.end_ms).abs() >= 1.0
            {
                return None;
            }
            let lo = first + plan.notes[0] - 1;
            let hi = first + plan.notes[1] - 1;
            Some(RetestAttempt {
                replay_id: id.clone(),
                start_ms: origin.start_ms,
                end_ms: origin.end_ms,
                repeated_late_100: late_100(roots, lo, hi)?,
            })
        })();
        if let Some(attempt) = attempt {
            result.attempts.push(attempt);
        } else {
            result.excluded_attempts += 1;
        }
    }
    result.compared_attempts = result.attempts.len();
    result.repeated_attempts = recurrence(&result.attempts);
    result
}

fn recurrence(attempts: &[RetestAttempt]) -> Option<usize> {
    (attempts.len() >= MIN_RETEST_ATTEMPTS).then(|| {
        attempts
            .iter()
            .filter(|attempt| attempt.repeated_late_100)
            .count()
    })
}

/// The caller supplies the current profile query's eligible replay IDs.
/// The chat and library databases share the app data directory.
pub(crate) fn profile_projection(
    chat_path: &Path,
    library: &Library,
    linked_replay_ids: &[String],
) -> Result<ProfileCoachProjection, String> {
    let rows = linked_rows(
        &chat_path.with_file_name("replay-library.sqlite3"),
        linked_replay_ids,
    )?;
    let mut result = ProfileCoachProjection {
        linked_replays: rows.len(),
        ..Default::default()
    };
    if rows.is_empty() || !chat_path.try_exists().map_err(|_| UNAVAILABLE)? {
        return Ok(result);
    }
    let db = reader(chat_path)?;
    let schema = db
        .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
        .map_err(|_| UNAVAILABLE)?;
    if schema != 1 {
        return Err(UNAVAILABLE.into());
    }
    let (replay_count, turn_count, locators) = saved_turns(&db, &rows)?;
    result.saved_replays = replay_count;
    result.saved_turns = turn_count;
    result.limited = locators.len() < turn_count;
    if locators.is_empty() {
        return Ok(result);
    }
    result.status = Availability::Insufficient;

    // Validate a cache at most once per replay even when several saved
    // messages refer to it; release that source before opening the next one.
    let mut groups: Vec<(String, Vec<TurnLocator>)> = Vec::new();
    for locator in locators {
        if let Some((_, group)) = groups.iter_mut().find(|(id, _)| id == &locator.replay_id) {
            group.push(locator);
        } else {
            groups.push((locator.replay_id.clone(), vec![locator]));
        }
    }
    result.limited |= groups.len() > MAX_REPLAY_READS;
    let mut episodes = Vec::new();
    for (id, group) in groups.into_iter().take(MAX_REPLAY_READS) {
        result.scanned_turns += group.len();
        if rows[&id]
            .cache_bytes
            .is_some_and(|size| size > PROFILE_CACHE_BYTES)
        {
            result.limited = true;
        }
        let Some((copies, data)) = cached_replay(library, &id, &rows[&id]) else {
            continue;
        };
        let source = data.coach_evidence().with_timing_points(&copies.map);
        let mut build = None;
        for locator in group {
            let Some(payload) = read_payload(&db, &locator)? else {
                continue;
            };
            if visual::confirmed(&payload, &id, &source).is_none() {
                continue;
            }
            result.verified_turns += 1;
            let Some((link, family, evidence_source)) = episode_anchor(&payload) else {
                continue;
            };
            let plan = retest_shape(&payload, &link.id, &source).map(|(indices, notes)| {
                let build = build.get_or_insert_with(|| {
                    Inputs::new(&copies.replay, &copies.map)
                        .ok()?
                        .comparison_build()
                        .ok()
                });
                RetestPlan {
                    build: build.clone(),
                    indices,
                    notes,
                }
            });
            episodes.push((
                Episode {
                    replay_id: id.clone(),
                    map_title: data.map_title.clone(),
                    thread_id: locator.thread_id,
                    turn_id: locator.turn_id,
                    evidence_id: link.id,
                    start_ms: link.start_ms,
                    end_ms: link.end_ms,
                    object_index: link.object_index,
                    pattern: family,
                    source: evidence_source,
                    projection_fingerprint: source.fingerprint.clone(),
                },
                plan,
            ));
        }
    }
    episodes.sort_unstable_by_key(|(episode, _)| Reverse(episode.turn_id));
    let mut seen = BTreeSet::new();
    for (episode, plan) in episodes {
        if !seen.insert((
            episode.replay_id.clone(),
            episode.start_ms.to_bits(),
            episode.end_ms.to_bits(),
            episode.object_index,
        )) {
            continue;
        }
        if result.episodes.len() == MAX_EPISODES {
            result.limited = true;
            break;
        }
        if result.retest.is_none() {
            if let Some(plan) = plan {
                result.retest = Some(retest(library, &rows, &episode, plan));
            }
        }
        result.episodes.push(episode);
    }
    if !result.episodes.is_empty() {
        result.status = Availability::Available;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{coach_provider::ProviderConfig, import::CoachScope};
    use serde_json::json;
    use std::path::PathBuf;

    const REPLAY: &[u8] = include_bytes!("../../tests/fixtures/synthetic.osr");
    const MAP: &[u8] = include_bytes!("../../tests/fixtures/synthetic.osu");
    const NOTE: &str = "Личная заметка не для проекции.";
    const QUESTION: &str = "Что видно на промахе?";

    struct Fixture {
        _dir: tempfile::TempDir,
        path: PathBuf,
        chat: PathBuf,
        writer: Library,
        id: String,
        data: PlaybackData,
        source: CoachEvidenceSource,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("replay-library.sqlite3");
            let chat = dir.path().join("coach-chat.sqlite3");
            let mut writer = Library::open(&path).unwrap();
            let mut data = crate::import::import(REPLAY, MAP).unwrap();
            let mut game: crate::gameplay::Gameplay =
                serde_json::from_slice(include_bytes!("../../tests/fixtures/gameplay-v3.json"))
                    .unwrap();
            // A synthetic coherent result for exercising the storage and
            // evidence route, not a claim about the real replay's parity.
            game.recorded.accuracy = game.reconstructed.accuracy;
            game.recorded.max_combo = game.reconstructed.max_combo;
            game.recorded.judgement_counts = game.reconstructed.judgement_counts.clone();
            game.reconstructed.mismatch.detected = false;
            for value in game.reconstructed.mismatch.metrics.values_mut() {
                if value.is_some() {
                    *value = Some(false);
                }
            }
            crate::import::cache::attach_profile_fixture_gameplay(&mut data, game);
            let id = store_replay(&mut writer, REPLAY, &data);
            writer.set_profile(&data.player).unwrap();
            writer.link(&id, true).unwrap();
            let inputs = Inputs::new(REPLAY, MAP).unwrap();
            inputs.save(&writer, &data);
            assert!(inputs.cached_playback(&writer).is_some());
            let source = data.coach_evidence().with_timing_points(MAP);
            Self {
                _dir: dir,
                path,
                chat,
                writer,
                id,
                data,
                source,
            }
        }

        fn read(&self, ids: &[String]) -> ProfileCoachProjection {
            let read = Library::reader(&self.path).unwrap();
            profile_projection(&self.chat, &read, ids).unwrap()
        }
    }

    fn store_replay(library: &mut Library, bytes: &[u8], data: &PlaybackData) -> String {
        library
            .store(
                bytes,
                MAP,
                replay_library::ReplayMetadata {
                    map_title: &data.map_title,
                    beatmap_hash: &data.beatmap_hash,
                    player: &data.player,
                    played_at_ms: data.played_at_ms,
                    mods: data.mods,
                    client: "stable",
                    client_version: data.client_version,
                },
                crate::replay_library::ANALYSIS_VERSION,
                &serde_json::to_string(&data.analytics).unwrap(),
            )
            .unwrap()
    }

    fn saved(replay: &str, source: &CoachEvidenceSource) -> Value {
        let context = super::super::wire_context(
            source,
            CoachScope::Object { object_index: 0 },
            QUESTION,
            4_000,
        )
        .unwrap();
        assert_eq!(context["status"], "gameplay");
        assert!(reference("focus", &context).is_some());
        let draft = super::super::Draft {
            replay: Some(replay.to_owned()),
            fingerprint: source.fingerprint.clone(),
            limit: 4_000,
            repeat_advice: false,
            player: "Unused in the projection".into(),
            thread: None,
            replace: None,
            question: QUESTION.into(),
            config: ProviderConfig::Mock {},
            previous_question: None,
            payload: json!({"evidence": context}),
        };
        draft
            .finish(&format!(r#"{NOTE}<refs>["focus"]</refs>"#), vec![])
            .unwrap()
    }

    #[test]
    fn saved_episodes_are_deduped_current_and_restricted_to_explicit_profile_scope() {
        let mut f = Fixture::new();
        let extra = store_replay(&mut f.writer, b"outside this period", &f.data);
        f.writer.link(&extra, true).unwrap();
        let unlinked = store_replay(&mut f.writer, b"not explicitly linked", &f.data);
        let mut chat = store::ChatStore::open(&f.chat).unwrap();
        let current = saved(&f.id, &f.source);
        let (thread, _) = chat.append(&f.id, "x", None, None, &current).unwrap();
        let (_, newest) = chat
            .append(&f.id, "x", Some(thread), None, &current)
            .unwrap();
        let mut stale = f.source.clone();
        stale.fingerprint.push('0');
        chat.append(&f.id, "x", Some(thread), None, &saved(&f.id, &stale))
            .unwrap();
        chat.append(&f.id, "x", Some(thread), None, &json!({"markdown": NOTE}))
            .unwrap();
        chat.append(&extra, "x", None, None, &saved(&extra, &f.source))
            .unwrap();
        chat.append(&unlinked, "x", None, None, &saved(&unlinked, &f.source))
            .unwrap();

        let dto = f.read(&[f.id.clone(), f.id.clone(), unlinked]);
        assert!(matches!(dto.status, Availability::Available), "{dto:#?}");
        assert_eq!(
            (dto.linked_replays, dto.saved_replays, dto.saved_turns),
            (1, 1, 4)
        );
        assert_eq!((dto.scanned_turns, dto.verified_turns), (4, 2));
        assert_eq!(dto.episodes.len(), 1);
        let episode = &dto.episodes[0];
        assert_eq!(episode.replay_id, f.id);
        assert_eq!((episode.thread_id, episode.turn_id), (thread, newest));
        assert_eq!((episode.object_index, episode.start_ms), (Some(0), 1000.));
        assert_eq!(episode.projection_fingerprint, f.source.fingerprint);
        assert!(dto.retest.is_none());
        let wire = serde_json::to_string(&dto).unwrap();
        assert!(!wire.contains(NOTE) && !wire.contains(QUESTION) && !wire.contains(&extra));

        f.writer.link(&f.id, false).unwrap();
        let after = f.read(&[f.id.clone()]);
        assert_eq!(after.saved_turns, 0);
        assert!(after.episodes.is_empty());
    }

    #[test]
    fn absent_or_corrupt_cache_does_not_create_history_or_recompute() {
        let f = Fixture::new();
        let scope = [f.id.clone()];
        let empty = f.read(&scope);
        assert!(matches!(empty.status, Availability::NoSavedReports));
        assert_eq!(empty.linked_replays, 1);
        assert!(!f.chat.exists());
        let mut chat = store::ChatStore::open(&f.chat).unwrap();
        chat.append(&f.id, "x", None, None, &saved(&f.id, &f.source))
            .unwrap();

        let inputs = Inputs::new(REPLAY, MAP).unwrap();
        f.writer
            .store_cached_analysis(&inputs.key, b"not a playback")
            .unwrap();
        assert!(inputs.cached_playback(&f.writer).is_none());
        let after = f.read(&scope);
        assert!(matches!(after.status, Availability::Insufficient));
        assert_eq!((after.saved_turns, after.verified_turns), (1, 0));
        assert!(after.episodes.is_empty());
        assert!(matches!(
            f.writer.cached_analysis(&inputs.key).unwrap(),
            replay_library::CacheLookup::Hit(bytes) if bytes == b"not a playback"
        ));
    }

    #[test]
    fn retest_does_not_turn_missing_measurements_or_a_single_ab_into_recurrence() {
        let event = |object_index, result: &str, time_offset| crate::gameplay::Event {
            target: None,
            hit_x: None,
            hit_y: None,
            center_x: None,
            center_y: None,
            hit_time: None,
            object_index,
            start_time: object_index as f64 * 100.,
            object_type: "HitCircle".into(),
            result: result.into(),
            time_offset,
            judgements: vec![],
        };
        let delayed = [event(0, "Great", Some(6.)), event(1, "Ok", Some(30.))];
        assert_eq!(late_100(&delayed, 1, 1), Some(true));
        assert_eq!(late_100(&delayed, 0, 1), Some(false));
        assert_eq!(late_100(&delayed, 1, 0), None);
        assert_eq!(late_100(&[event(0, "Ok", None)], 0, 0), None);
        assert_eq!(late_100(&[event(0, "Miss", None)], 0, 0), Some(false));
        let attempts = [true, false, true].map(|is_late| RetestAttempt {
            replay_id: String::new(),
            start_ms: 100.,
            end_ms: 200.,
            repeated_late_100: is_late,
        });
        assert_eq!(recurrence(&attempts[..2]), None);
        assert_eq!(recurrence(&attempts), Some(2));
    }
}
