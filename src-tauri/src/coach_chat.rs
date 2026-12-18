//! Dialogue orchestration. Model prose is an explicitly unverified interpretation;
//! separately rendered evidence remains native-owned.
use crate::{
    coach_provider::{self, ProviderConfig},
    coach_secret, import, SharedCoach,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use tauri::{ipc::Channel, AppHandle, State};

mod answer;
pub(crate) mod comparison;
mod profile;
mod store;
mod visual;
pub(crate) use profile::{profile_projection, ProfileCoachProjection};
use store::{ChatStore, Thread, Turn};

const MAX_QUESTION: usize = 2_000;
const MIN_EVIDENCE: usize = 4_000;
const HISTORY_BYTES: usize = 5_000;
// Quotes, backslashes and ordinary Markdown whitespace expand at most 2x.
const MAX_MARKDOWN_JSON_BYTES: usize = 2 * coach_provider::MAX_CONTENT_BYTES;
const CHAT_INSTRUCTIONS: &str = include_str!("coach_chat/guidance.txt");

pub(crate) struct PendingChat {
    id: u64,
    thread: Option<i64>,
    draft: Option<Draft>,
    abort: Option<Box<dyn FnOnce() + Send>>,
}
impl Drop for PendingChat {
    fn drop(&mut self) {
        if let Some(abort) = self.abort.take() {
            abort();
        }
    }
}

#[derive(Clone)]
struct Draft {
    replay: Option<String>,
    fingerprint: String,
    limit: usize,
    repeat_advice: bool,
    player: String,
    thread: Option<i64>,
    replace: Option<(i64, String)>,
    question: String,
    config: ProviderConfig,
    previous_question: Option<String>,
    payload: Value,
}

#[derive(Serialize)]
pub(crate) struct Preview {
    id: u64,
    payload: Value,
    destination: String,
    local: bool,
}

#[derive(Serialize)]
pub(crate) struct Outcome {
    thread: Option<i64>,
    turn: Turn,
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", content = "text", rename_all = "snake_case")]
pub(crate) enum StreamStage {
    Waiting,
    Receiving,
    Text(String),
}

#[derive(Serialize)]
pub(crate) struct CredentialStatus {
    available: bool,
    stored: bool,
}

fn directories(app: &AppHandle) -> Result<(PathBuf, PathBuf), String> {
    let dir = crate::app_data_dir(app).map_err(|_| store::ERROR)?;
    Ok((
        dir.join("coach-chat.sqlite3"),
        dir.join("replay-library.sqlite3"),
    ))
}
fn open(path: &Path) -> Result<ChatStore, String> {
    let parent = path.parent().ok_or(store::ERROR)?;
    std::fs::create_dir_all(parent).map_err(|_| store::ERROR)?;
    ChatStore::open(path)
}
fn active(state: &SharedCoach) -> Result<String, String> {
    state
        .lock()
        .map_err(|_| store::ERROR)?
        .replay_id
        .clone()
        .ok_or_else(|| "Для сохранения диалогов нужен реплей из локальной библиотеки.".into())
}
async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|_| store::ERROR)?
}
fn still_active(state: &SharedCoach, replay: &str) -> Result<(), String> {
    if active(state)? == replay {
        Ok(())
    } else {
        Err("Открыт другой реплей.".into())
    }
}

#[tauri::command]
pub(crate) async fn coach_chat_list(
    app: AppHandle,
    state: State<'_, SharedCoach>,
) -> Result<Vec<Thread>, String> {
    let replay = active(&state)?;
    let (path, _) = directories(&app)?;
    let replay_copy = replay.clone();
    let result = blocking(move || open(&path)?.list(&replay_copy)).await?;
    still_active(&state, &replay)?;
    Ok(result)
}

#[tauri::command]
pub(crate) async fn coach_chat_turns(
    id: i64,
    app: AppHandle,
    state: State<'_, SharedCoach>,
) -> Result<Vec<Turn>, String> {
    let (generation, replay, source) = {
        let current = state.lock().map_err(|_| store::ERROR)?;
        (
            current.generation,
            current
                .replay_id
                .clone()
                .ok_or("Нужен сохранённый реплей.")?,
            current.source.clone().ok_or("Сначала откройте реплей.")?,
        )
    };
    let (path, _) = directories(&app)?;
    let result = blocking(move || {
        let mut turns = open(&path)?.turns(&replay, id)?;
        for turn in &mut turns {
            visual::restore(&mut turn.payload, &replay, &source);
        }
        Ok(turns)
    })
    .await?;
    if state.lock().map_err(|_| store::ERROR)?.generation != generation {
        return Err("Результат отменён или устарел.".into());
    }
    Ok(result)
}

#[tauri::command]
pub(crate) async fn coach_chat_delete(
    id: i64,
    app: AppHandle,
    state: State<'_, SharedCoach>,
) -> Result<(), String> {
    let replay = active(&state)?;
    let (path, _) = directories(&app)?;
    {
        let mut current = state.lock().map_err(|_| store::ERROR)?;
        cancel_thread(&mut current, id);
    }
    blocking(move || open(&path)?.delete(&replay, id)).await?;
    // A new preflight may have read the thread while DELETE was pending.
    let mut current = state.lock().map_err(|_| store::ERROR)?;
    cancel_thread(&mut current, id);
    Ok(())
}

fn cancel_thread(current: &mut crate::CoachState, id: i64) {
    if current
        .chat
        .as_ref()
        .is_some_and(|job| job.thread == Some(id))
    {
        current.chat = None;
    }
}

fn validated_question(question: &str) -> Result<&str, String> {
    let question = question.trim();
    if question.is_empty()
        || question.len() > MAX_QUESTION
        || question
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t' && c != '\r')
    {
        return Err("Напишите вопрос длиной до 2 000 байт.".into());
    }
    Ok(question)
}

fn context_limit(evidence: &Value, limit: usize) -> Result<(), String> {
    if serde_json::to_string(evidence)
        .map_err(|_| "Не удалось собрать свидетельства.")?
        .len()
        > limit
    {
        return Err("Контекст свидетельств превышает выбранный лимит.".into());
    }
    Ok(())
}

fn wire_context(
    source: &import::CoachEvidenceSource,
    scope: import::CoachScope,
    question: &str,
    limit: usize,
) -> Result<Value, String> {
    let context = source.context_for_question(scope, question, limit)?;
    // Keep the f32 precision used by the projection's byte budget. Converting
    // directly to Value widens f32s to f64s and can add dozens of wire bytes.
    let evidence = serde_json::to_vec(&context)
        .and_then(|bytes| serde_json::from_slice(&bytes))
        .map_err(|_| "Не удалось собрать свидетельства.")?;
    context_limit(&evidence, limit)?;
    Ok(evidence)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct EvidenceReference {
    id: String,
    start_ms: f64,
    end_ms: f64,
    object_index: Option<usize>,
}

const MARKER: &str = "[evidence:";

fn reference(id: &str, context: &Value) -> Option<EvidenceReference> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    let mut found = context["entries"]
        .as_array()?
        .iter()
        .filter(|entry| entry["id"] == id);
    let entry = found.next()?;
    let start_ms = entry["start_ms"].as_f64()?;
    let end_ms = entry["end_ms"].as_f64()?;
    if found.next().is_some()
        || start_ms < 0.
        || start_ms < context["start_ms"].as_f64()?
        || end_ms > context["end_ms"].as_f64()?
        || end_ms < start_ms
    {
        return None;
    }
    let object_index = match entry.get("object_index") {
        None | Some(Value::Null) => None,
        Some(index) => Some(usize::try_from(index.as_u64()?).ok()?),
    };
    Some(EvidenceReference {
        id: id.to_owned(),
        start_ms,
        end_ms,
        object_index,
    })
}

struct Parsed {
    text: String,
    references: Vec<EvidenceReference>,
    choice: Option<Value>,
    valid: bool,
}

fn parse_answer(raw: &str, context: &Value) -> Parsed {
    let (mut rest, tail) = raw
        .split_once("<refs>")
        .map_or((raw, None), |(a, b)| (a, Some(b)));
    let mut text = String::new();
    let mut ids = Vec::new();
    let mut valid = !rest.contains("</refs>") && !rest.contains("<refs");
    while let Some((body, after)) = rest.split_once(MARKER) {
        text.push_str(body);
        let Some((id, next)) = after.split_once(']') else {
            valid = false;
            rest = "";
            break;
        };
        if id.contains('[') || id.is_empty() {
            valid = false;
        }
        ids.push(id.to_owned());
        if text.ends_with(' ') && next.starts_with([' ', '.', ',', '!', '?']) {
            text.pop();
        }
        rest = next;
    }
    text.push_str(rest);
    let mut choice = None;
    if let Some(tail) = tail {
        let data = tail.trim_end().strip_suffix("</refs>").unwrap_or("");
        // Never combine two channels. A bad structured selection cannot be
        // repaired by injecting a valid inline marker before its opening tag.
        valid &= ids.is_empty() && data.len() <= 2048;
        if valid {
            if let Ok(array) = serde_json::from_str::<Vec<String>>(data) {
                ids = array;
            } else if let Some(selected) = visual::select(data, &context["catalog"]) {
                if selected["evidence"] == json!(["focus"]) {
                    ids.push("focus".into());
                }
                choice = Some(selected);
            } else {
                valid = false;
            }
        }
    }
    let mut references = Vec::new();
    valid &= ids.len() <= 16;
    let focused = context["catalog"].is_object() || context["findings"]["focus"]["grade"] == "miss";
    if valid {
        for id in ids {
            if focused
                && id != "focus"
                && !(id == "gameplay" && context["findings"]["accuracy"].is_object())
            {
                valid = false;
                break;
            }
            if let Some(link) = reference(&id, context) {
                if !references.contains(&link) {
                    references.push(link);
                }
            } else if focused {
                valid = false;
                break;
            }
        }
    }
    if choice.is_some() && reference("focus", context).is_none() {
        valid = false;
    }
    if !valid {
        references.clear();
        choice = None;
    }
    Parsed {
        text: text.trim().to_owned(),
        references,
        choice,
        valid,
    }
}

#[cfg(test)]
fn validate_evidence_references(raw: &str, context: &Value) -> (String, Vec<EvidenceReference>) {
    let parsed = parse_answer(raw, context);
    (parsed.text, parsed.references)
}

// Hold a possible opening tag across arbitrary provider chunk boundaries.
#[derive(Default)]
struct ProseStream {
    pending: String,
    in_refs: bool,
    marker: bool,
}
impl ProseStream {
    fn push(&mut self, chunk: &str) -> String {
        if self.in_refs {
            return String::new();
        }
        let mut text = String::new();
        for ch in chunk.chars() {
            if self.marker {
                self.marker = ch != ']';
                continue;
            }
            self.pending.push(ch);
            while !"<refs>".starts_with(&self.pending) && !MARKER.starts_with(&self.pending) {
                text.push(self.pending.remove(0));
            }
            if self.pending == "<refs>" {
                self.in_refs = true;
                break;
            }
            if self.pending == MARKER {
                self.pending.clear();
                self.marker = true;
            }
        }
        text
    }
}

fn history(turns: &[Turn], replace: Option<i64>) -> Result<Vec<Value>, String> {
    if replace.is_some_and(|id| turns.last().is_none_or(|last| last.id != id)) {
        return Err("Можно обновить только последний ответ текущего диалога.".into());
    }
    let mut budget = HISTORY_BYTES - 2;
    let mut result = Vec::new();
    for turn in turns
        .iter()
        .rev()
        .filter(|turn| Some(turn.id) != replace)
        .take(4)
    {
        // Bound each previous response; model text remains untrusted context.
        let value = json!({
            "question": turn.payload["question"],
            "answer": turn.payload["markdown"].as_str().unwrap_or("").chars().take(600).collect::<String>(),
            "topics": turn.payload["report"]["cards"].as_array().into_iter().flatten()
                .filter_map(|card| card["title"].as_str()).take(6).collect::<Vec<_>>(),
        });
        let Some(remaining) =
            budget.checked_sub(value.to_string().len() + usize::from(!result.is_empty()))
        else {
            break;
        };
        budget = remaining;
        result.push(value);
    }
    result.reverse();
    Ok(result)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PrepareRequest {
    scope: import::CoachScope,
    question: String,
    thread: Option<i64>,
    replace: Option<i64>,
    config: ProviderConfig,
    context_limit: usize,
    include_comparable: bool,
}

#[tauri::command]
pub(crate) async fn coach_chat_prepare(
    request: PrepareRequest,
    app: AppHandle,
    state: State<'_, SharedCoach>,
) -> Result<Preview, String> {
    let PrepareRequest {
        scope,
        question,
        thread,
        replace,
        config,
        context_limit: requested_limit,
        include_comparable,
    } = request;
    let question = validated_question(&question)?.to_owned();
    let destination = match &config {
        ProviderConfig::Local {} => "Локальный разбор · без сети".into(),
        ProviderConfig::Mock {} => "Mock · без сети".into(),
        _ => config.settings()?.0.to_string(),
    };
    let local = matches!(&config, ProviderConfig::Local {} | ProviderConfig::Mock {});
    let limit = requested_limit.clamp(MIN_EVIDENCE, import::MAX_COACH_CONTEXT_BYTES);
    let (id, replay, source) = {
        let mut current = state.lock().map_err(|_| store::ERROR)?;
        let source = current.source.clone().ok_or("Сначала откройте реплей.")?;
        if source.fingerprint.is_empty() {
            return Err("Не удалось подтвердить источник анализа.".into());
        }
        let id = begin_prepare(&mut current, thread);
        (id, current.replay_id.clone(), source)
    };
    let (chat_db, replay_db) = directories(&app)?;
    let replay_copy = replay.clone();
    let fingerprint = source.fingerprint.clone();
    let q = question.clone();
    let (player, history, previous, evidence, repeat_advice, replace) = blocking(move || {
        let evidence = wire_context(&source, scope, &q, limit)?;
        let Some(replay) = replay_copy else {
            if thread.is_some() || replace.is_some() {
                return Err("Для истории нужен сохранённый реплей.".into());
            }
            return Ok((String::new(), vec![], Value::Null, evidence, false, None));
        };
        let player = store::player(&replay_db, &replay)?;
        let mut turns = open(&chat_db)?.preflight(&replay, thread, replace)?;
        let revision = if let Some(id) = replace {
            visual::check_replace(turns.last(), id, &q, &evidence["scope"], &replay, &source)?;
            Some((
                id,
                replay_library::replay_id(
                    turns
                        .last()
                        .ok_or(store::ERROR)?
                        .payload
                        .to_string()
                        .as_bytes(),
                ),
            ))
        } else {
            None
        };
        // Stale evidence must not be sent as prior advice for a new analysis.
        turns.retain(|t| visual::matches_snapshot(&t.payload, &replay, &source));
        let history = history(&turns, replace)?;
        let repeat_advice = turns
            .iter()
            .rev()
            .find(|t| Some(t.id) != replace)
            .is_some_and(|last| answer::repeat_advice(&q, &evidence, &last.payload));
        let previous = if matches!(scope, import::CoachScope::Map {}) && include_comparable {
            store::comparable(&replay_db, &replay)?
        } else {
            Value::Null
        };
        Ok((player, history, previous, evidence, repeat_advice, revision))
    })
    .await?;
    let previous_question = history
        .last()
        .and_then(|row| row["question"].as_str())
        .map(str::to_owned);
    let payload = json!({"question": question, "history": history, "evidence": evidence, "comparable_replays": previous});
    if !local {
        coach_provider::check_chat_size(&config, CHAT_INSTRUCTIONS, &payload.to_string())?;
    }
    let draft = Draft {
        replay,
        fingerprint,
        limit,
        repeat_advice,
        player,
        thread,
        replace,
        question,
        config,
        previous_question,
        payload: payload.clone(),
    };
    if draft.replay.is_some() {
        // Measure the serialized mandatory fields with native cards before sending.
        let mut estimate = draft.finish("", draft.cards()?)?;
        estimate["markdown"] = Value::String("x".repeat(MAX_MARKDOWN_JSON_BYTES));
        store::fit(&mut estimate)?;
    }
    let mut current = state.lock().map_err(|_| store::ERROR)?;
    publish_draft(&mut current, id, draft)?;
    Ok(Preview {
        id,
        payload,
        destination,
        local,
    })
}

fn begin_prepare(current: &mut crate::CoachState, thread: Option<i64>) -> u64 {
    current.generation = current.generation.wrapping_add(1);
    current.prepared = None;
    // Register before yielding to SQLite so deletion can cancel this preparation.
    current.chat = Some(PendingChat {
        id: current.generation,
        thread,
        draft: None,
        abort: None,
    });
    current.generation
}

fn publish_draft(current: &mut crate::CoachState, id: u64, draft: Draft) -> Result<(), String> {
    if current.generation != id || !draft.is_current(current) {
        return Err("Результат отменён или устарел.".into());
    }
    let job = current
        .chat
        .as_mut()
        .filter(|job| job.id == id && job.thread == draft.thread && job.draft.is_none())
        .ok_or("Результат отменён или устарел.")?;
    job.draft = Some(draft);
    Ok(())
}

fn active_job(current: &crate::CoachState, id: u64) -> Result<&Draft, String> {
    current
        .chat
        .as_ref()
        .filter(|job| current.generation == id && job.id == id)
        .and_then(|job| job.draft.as_ref())
        .filter(|draft| draft.is_current(current))
        .ok_or_else(|| "Результат отменён или устарел.".into())
}

#[tauri::command]
pub(crate) async fn coach_chat_run(
    id: u64,
    api_key: String,
    use_stored: bool,
    consent: bool,
    progress: Channel<StreamStage>,
    app: AppHandle,
    state: State<'_, SharedCoach>,
) -> Result<Outcome, String> {
    let (path, _) = directories(&app)?;
    let (draft, task) = {
        let mut current = state.lock().map_err(|_| store::ERROR)?;
        let draft = active_job(&current, id)?.clone();
        let job = current
            .chat
            .as_mut()
            .filter(|job| job.id == id && job.abort.is_none())
            .ok_or("Контекст устарел или запрос уже выполняется.")?;
        let working = draft.clone();
        let task = tauri::async_runtime::spawn(async move {
            let _ = progress.send(StreamStage::Waiting);
            let cards = working.cards()?;
            let markdown = match &working.config {
                ProviderConfig::Local {} => working.summary(&cards),
                ProviderConfig::Mock {} => {
                    let text = working.summary(&cards);
                    for part in text
                        .split("<refs>")
                        .next()
                        .unwrap_or_default()
                        .trim_end()
                        .split_inclusive(' ')
                    {
                        let _ = progress.send(StreamStage::Text(part.to_owned()));
                    }
                    text
                }
                config => {
                    if !consent {
                        return Err("Для отправки вопроса и контекста требуется согласие.".into());
                    }
                    let key = if use_stored && api_key.trim().is_empty() {
                        coach_secret::read(&coach_provider::credential_scope(config)?)?
                            .ok_or("Сохранённый ключ не найден.")?
                    } else {
                        api_key
                    };
                    let _ = progress.send(StreamStage::Receiving);
                    let mut prose = ProseStream::default();
                    coach_provider::request_stream(
                        config.clone(),
                        key,
                        CHAT_INSTRUCTIONS,
                        &working.payload.to_string(),
                        |chunk| {
                            let text = prose.push(chunk);
                            if !text.is_empty() {
                                let _ = progress.send(StreamStage::Text(text));
                            }
                        },
                    )
                    .await?
                }
            };
            let mut payload = working.finish(&markdown, cards)?;
            if payload["markdown"] == "" {
                return Err("Ответ не содержит текста разбора.".into());
            }
            if working.replay.is_some() {
                store::fit(&mut payload)?;
            }
            if working.replace.is_some() && payload.get("visual_answer_v1").is_none() {
                return Err("Ответ не прошёл проверку. Сохранена прежняя редакция.".into());
            }
            Ok::<_, String>(payload)
        });
        let abort = task.inner().abort_handle();
        job.abort = Some(Box::new(move || abort.abort()));
        (draft, task)
    };
    let result = task.await;
    // Open SQLite before re-acquiring the state lock; publish and append at the
    // same serialization point as import/cancel, so canceled work cannot appear.
    let mut db = if result.as_ref().is_ok_and(Result::is_ok) && draft.replay.is_some() {
        Some(blocking(move || open(&path)).await)
    } else {
        None
    };
    let mut current = state.lock().map_err(|_| store::ERROR)?;
    active_job(&current, id)?;
    current.chat = None;
    let mut payload = result.map_err(|_| "Запрос отменён или не завершён.")??;
    let (thread, turn_id) = match (db.as_mut(), draft.replay.as_deref()) {
        (Some(db), Some(replay)) => {
            let (thread, turn_id) = db.as_mut().map_err(|error| error.as_str())?.append(
                replay,
                &draft.player,
                draft.thread,
                draft
                    .replace
                    .as_ref()
                    .map(|(id, hash)| (*id, hash.as_str())),
                &payload,
            )?;
            (Some(thread), turn_id)
        }
        _ => (None, id as i64),
    };
    payload["navigation_valid"] = json!(payload.get("visual_answer_v1").is_some());
    Ok(Outcome {
        thread,
        turn: Turn {
            id: turn_id,
            payload,
        },
    })
}

#[tauri::command]
pub(crate) fn coach_chat_cancel(id: u64, state: State<'_, SharedCoach>) -> Result<(), String> {
    let mut current = state.lock().map_err(|_| store::ERROR)?;
    if current.chat.as_ref().is_some_and(|draft| draft.id == id) {
        current.chat = None;
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn coach_chat_key_status(config: ProviderConfig) -> Result<CredentialStatus, String> {
    let available = coach_secret::available();
    let stored =
        available && coach_secret::read(&coach_provider::credential_scope(&config)?)?.is_some();
    Ok(CredentialStatus { available, stored })
}
#[tauri::command]
pub(crate) fn coach_chat_key_save(config: ProviderConfig, api_key: String) -> Result<(), String> {
    coach_provider::validate_key_for(&config, &api_key)?;
    coach_secret::write(
        &coach_provider::credential_scope(&config)?,
        api_key.trim_matches(' '),
    )
}
#[tauri::command]
pub(crate) fn coach_chat_key_delete(config: ProviderConfig) -> Result<(), String> {
    coach_secret::clear(&coach_provider::credential_scope(&config)?)
}

#[cfg(test)]
mod tests {
    fn draft(
        source: &import::CoachEvidenceSource,
        q: &str,
        context: &Value,
        limit: usize,
        config: ProviderConfig,
    ) -> Draft {
        Draft {
            replay: Some("R".into()),
            fingerprint: source.fingerprint.clone(),
            limit,
            repeat_advice: false,
            player: "P".into(),
            thread: None,
            replace: None,
            question: q.to_owned(),
            config,
            previous_question: None,
            payload: json!({"question":q,"evidence":context,"history":[],"comparable_replays":null}),
        }
    }

    #[test]
    fn p3_delete_during_preflight_prevents_publication_only_for_that_thread() {
        let map = include_bytes!("../tests/fixtures/synthetic.osu");
        let data = import::import(include_bytes!("../tests/fixtures/synthetic.osr"), map).unwrap();
        let source = data.coach_evidence().with_timing_points(map);
        let mut d = draft(&source, "Q", &json!({}), 4000, ProviderConfig::Mock {});
        d.thread = Some(7);
        let mut state = crate::CoachState {
            replay_id: d.replay.clone(),
            source: Some(source),
            ..Default::default()
        };
        let id = begin_prepare(&mut state, Some(7));
        assert!(active_job(&state, id).is_err());
        cancel_thread(&mut state, 8);
        publish_draft(&mut state, id, d.clone()).unwrap();
        assert!(active_job(&state, id).is_ok());
        cancel_thread(&mut state, 7);
        assert!(active_job(&state, id).is_err());

        let id = begin_prepare(&mut state, Some(7));
        cancel_thread(&mut state, 7);
        assert!(publish_draft(&mut state, id, d).is_err());
        assert!(active_job(&state, id).is_err());
    }

    #[test]
    fn p3_saved_markdown_bounds_json_expansion_without_cutting_normal_text() {
        let map = include_bytes!("../tests/fixtures/synthetic.osu");
        let data = import::import(include_bytes!("../tests/fixtures/synthetic.osr"), map).unwrap();
        let source = data.coach_evidence().with_timing_points(map);
        let d = draft(
            &source,
            "Q",
            &json!({}),
            4000,
            ProviderConfig::OpenAi {
                model: "test".into(),
            },
        );
        let normal = "\"".repeat(16 * 1024);
        assert_eq!(d.finish(&normal, vec![]).unwrap()["markdown"], normal);
        assert!(d.finish(&"\u{1}".repeat(16_000), vec![]).is_err());
    }

    #[test]
    fn p3_history_rechecks_source_cards_links_and_scope_even_without_catalog() {
        let map = include_bytes!("../tests/fixtures/synthetic.osu");
        let data = import::import(include_bytes!("../tests/fixtures/synthetic.osr"), map).unwrap();
        let mut source = data.coach_evidence().with_timing_points(map);
        let q = "Что видно?";
        let ctx = wire_context(&source, import::CoachScope::Map {}, q, 4000).unwrap();
        assert!(ctx.get("catalog").is_none());
        let mut d = draft(&source, q, &ctx, 4000, ProviderConfig::Mock {});
        let mut state = crate::CoachState {
            generation: 3,
            source: Some(source.clone()),
            replay_id: d.replay.clone(),
            ..Default::default()
        };
        state.chat = Some(PendingChat {
            id: 3,
            thread: d.thread,
            draft: Some(d.clone()),
            abort: None,
        });
        assert!(active_job(&state, 3).is_ok());
        state.replay_id = Some("other".into());
        assert!(active_job(&state, 3).is_err());
        state.replay_id = d.replay.clone();
        state.generation = 4;
        assert!(active_job(&state, 3).is_err());
        state.generation = 3;
        state.source.as_mut().unwrap().fingerprint.push('x');
        assert!(active_job(&state, 3).is_err());
        state.source = Some(source.clone());
        state.chat = None;
        assert!(active_job(&state, 3).is_err());
        let raw = format!("Текст<refs>[{}]</refs>", ctx["entries"][0]["id"]);
        let payload = d.finish(&raw, d.cards().unwrap()).unwrap();
        assert_eq!(payload["visual_answer_v1"]["visuals"], json!([]));
        assert_eq!(
            payload["report"]["evidence_refs"].as_array().unwrap().len(),
            1
        );
        assert!(!payload["report"]["cards"].as_array().unwrap().is_empty());
        let mut db = ChatStore::open(Path::new(":memory:")).unwrap();
        let (thread, id) = db.append("R", "P", None, None, &payload).unwrap();
        let row = db.turns("R", thread).unwrap().pop().unwrap();
        visual::check_replace(Some(&row), id, q, &ctx["scope"], "R", &source).unwrap();
        assert!(visual::check_replace(
            Some(&row),
            id,
            q,
            &json!({"kind":"object","object_index":1}),
            "R",
            &source
        )
        .is_err());
        let mut valid = row.payload.clone();
        visual::restore(&mut valid, "R", &source);
        assert_eq!(valid["navigation_valid"], true);
        // A different, internally valid context from the very same analysis
        // must not be spliced into a plain answer without cards or links.
        let mut swapped = d.finish("Текст", vec![]).unwrap();
        swapped["report"]["context"] = wire_context(
            &source,
            import::CoachScope::Object { object_index: 0 },
            q,
            4000,
        )
        .unwrap();
        let mut swapped: Value = serde_json::from_str(&swapped.to_string()).unwrap();
        visual::restore(&mut swapped, "R", &source);
        assert_eq!(swapped["navigation_valid"], false);
        for mutation in 0..6 {
            let mut p = row.payload.clone();
            p["navigation_valid"] = json!(true);
            match mutation {
                0 => {
                    p.as_object_mut().unwrap().remove("visual_answer_v1");
                }
                1 => p["report"]["cards"][0]["evidence_ids"] = json!(["foreign"]),
                2 => p["report"]["context"]["entries"][0]["object_index"] = json!(18),
                3 => p["report"]["evidence_refs"][0]["start_ms"] = json!(1),
                4 => p["visual_answer_v1"]["visuals"] = json!(["timing"]),
                _ => (),
            }
            visual::restore(&mut p, if mutation == 5 { "Other" } else { "R" }, &source);
            assert_eq!(p["navigation_valid"], false, "mutation {mutation}");
            assert_eq!(p["report"]["cards"], json!([]));
            assert_eq!(p["report"]["evidence_refs"], json!([]));
            assert_eq!(p["markdown"], "Текст");
            assert!(p.get("visual_answer_v1").is_none());
        }
        source.fingerprint.push('x');
        assert!(visual::check_replace(Some(&row), id, q, &ctx["scope"], "R", &source).is_err());
        visual::restore(&mut valid, "R", &source);
        assert_eq!(valid["navigation_valid"], false);
        d.replay = None;
        assert_eq!(
            d.finish(&raw, vec![]).unwrap()["visual_answer_v1"]["replay"],
            Value::Null
        );
    }

    #[test]
    fn p3_repeat_advice_requires_matching_scope_and_criterion() {
        let q = "Что проверить дальше?";
        let generic = json!({"scope":{"kind":"map"}});
        assert!(!answer::repeat_advice(
            q, &generic, &json!({"question":q,"report":{"context":generic}})
        ));
        let ctx = json!({"scope":{"kind":"moment","time_ms":5},"catalog":{"retests":["entry"]}});
        let last = json!({"question":q,"report":{"context":ctx}});
        assert!(answer::repeat_advice(q, &ctx, &last));
        assert!(!answer::repeat_advice(
            "Повтори, что проверить дальше?",
            &ctx,
            &last
        ));
        let mut next = ctx.clone();
        next["scope"]["time_ms"] = json!(7);
        assert!(!answer::repeat_advice(q, &next, &last));
        next = ctx.clone();
        next["catalog"]["retests"] = json!([]);
        assert!(!answer::repeat_advice(q, &next, &last));
    }

    #[test]
    fn p3_miss_without_catalog_still_rejects_position_of_successful_hits() {
        let ctx = json!({"start_ms":0,"end_ms":20,"findings":{"focus":{"grade":"miss"}},"entries":[
            {"id":"position","kind":"successful_hit_positions","start_ms":0,"end_ms":20},
            {"id":"focus","start_ms":10,"end_ms":10,"object_index":1}]});
        for raw in ["Hi [evidence:position]", "Hi <refs>[\"position\"]</refs>"] {
            assert!(!parse_answer(raw, &ctx).valid);
        }
        assert!(parse_answer("Hi [evidence:focus]", &ctx).valid);
    }

    #[test]
    fn p3_loopback_json_and_sse_match_preview_and_publish_identical_blocks() {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
            thread,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let config = ProviderConfig::Compatible {
            base_url: format!("http://{}/v1", listener.local_addr().unwrap()),
            model: "test".into(),
        };
        let catalog: Value =
            serde_json::from_str(include_str!("../../tests/reference/visual-v1.json")).unwrap();
        let preview = json!({"question":"Что произошло?","history":[{"question":"Earlier?","answer":"Hello"}],
            "evidence":{"contract_version":4,"catalog":catalog["catalog"],"start_ms":0,"end_ms":20,"entries":[{"id":"focus","object_index":2,"start_ms":5,"end_ms":5}]},"comparable_replays":null});
        let draft = Draft {
            config: config.clone(),
            question: "Что произошло?".into(),
            payload: preview.clone(),
            player: "private-player".into(),
            fingerprint: "private-fingerprint".into(),
            replay: Some("private-replay".into()),
            thread: None,
            replace: None,
            previous_question: None,
            limit: 4000,
            repeat_advice: false,
        };
        let server = thread::spawn(move || {
            let text="Тап снаружи.\n<refs>{\"version\":1,\"evidence\":[\"focus\",\"focus\"],\"visuals\":[\"miss\",\"miss\"],\"findings\":[\"focus\"]}</refs>";
            let plain = json!({"choices":[{"message":{"content":text},"finish_reason":"stop"}]})
                .to_string();
            let mut stream = String::new();
            for c in text.chars() {
                stream.push_str(&format!(
                    "data: {}\n\n",
                    json!({"choices":[{"delta":{"content":c.to_string()}}]})
                ));
            }
            let complete=format!("{stream}data: {{\"choices\":[{{\"finish_reason\":\"stop\"}}]}}\n\ndata: [DONE]\n\n");
            for reply in [
                plain,
                complete,
                format!("{stream}data: [DONE]\n\n"),
                json!({"choices":[{"message":{"content":text}}]}).to_string(),
            ] {
                let (mut client, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&mut client);
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = value.trim().parse().unwrap();
                    }
                }
                let mut bytes = vec![0; len];
                reader.read_exact(&mut bytes).unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(body["messages"][1]["content"], preview.to_string());
                assert_eq!(body["messages"][0]["content"], CHAT_INSTRUCTIONS);
                assert!(
                    body.get("response_format").is_none() && !body.to_string().contains("private-")
                );
                write!(
                    client,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
            }
        });
        let send = || {
            let mut shown = String::new();
            let mut filter = ProseStream::default();
            let raw = tauri::async_runtime::block_on(coach_provider::request_stream(
                config.clone(),
                String::new(),
                CHAT_INSTRUCTIONS,
                &draft.payload.to_string(),
                |chunk| shown.push_str(&filter.push(chunk)),
            ))?;
            assert_eq!(shown.trim(), "Тап снаружи.");
            draft.finish(&raw, draft.cards().unwrap())
        };
        let plain = send().unwrap();
        assert_eq!(plain["visual_answer_v1"]["visuals"], json!(["miss"]));
        assert_eq!(
            plain["report"]["evidence_refs"].as_array().unwrap().len(),
            1
        );
        assert_eq!(plain, send().unwrap());
        assert!(send().is_err());
        assert!(send().is_err());
        server.join().unwrap();
    }

    #[test]
    #[ignore = "requires private UAT turn exports"]
    fn uat_answers() {
        let dir = std::path::PathBuf::from(std::env::var_os("COACH_UAT_DIR").unwrap());
        let read = |name: String| std::fs::read(dir.join(name)).unwrap();
        for (turn, index, words) in [
            (
                3,
                17,
                vec!["начал", "8.550", "17 мс", "снаружи", "зажат", "хвост"],
            ),
            (
                4,
                223,
                vec!["87.95%", "44", "100", "35", "8800", "11800", "13"],
            ),
            (
                5,
                42,
                vec![
                    "5 из 8", "+42", "+20", "+31", "+36", "+28", "+18", "300", "14.947",
                ],
            ),
        ] {
            let old: Value = serde_json::from_slice(&read(format!("user-{turn}.json"))).unwrap();
            let q = old["question"].as_str().unwrap();
            let id = if turn == 5 { 5 } else { 3 };
            let map = read(format!("input-{id}.osu"));
            let mut data = crate::import::import(&read(format!("input-{id}.osr")), &map).unwrap();
            data.analytics.gameplay =
                Some(serde_json::from_slice(&read(format!("input-{id}.json"))).unwrap());
            let source = data.coach_evidence().with_timing_points(&map);
            for limit in [4000, 8000, 12000, 16000] {
                let scope = serde_json::from_value(old["evidence"]["scope"].clone()).unwrap();
                let ctx = wire_context(&source, scope, q, limit).unwrap();
                let cards = answer::select(q, None, &ctx).unwrap();
                let raw = answer::summary(q, None, &ctx, &Value::Null, &cards);
                for config in [ProviderConfig::Local {}, ProviderConfig::Mock {}] {
                    let draft = draft(&source, q, &ctx, limit, config);
                    let mut payload = draft.finish(&raw, draft.cards().unwrap()).unwrap();
                    assert_eq!(
                        payload["visual_answer_v1"]["visuals"],
                        ctx["catalog"]["visuals"]
                    );
                    assert_eq!(
                        payload["visual_answer_v1"]["retests"],
                        ctx["catalog"]["retests"]
                    );
                    assert!(!payload["visual_answer_v1"]["visuals"]
                        .as_array()
                        .unwrap()
                        .is_empty());
                    if turn == 5 {
                        assert!(payload["markdown"].as_str().unwrap().contains("3–6"));
                    }
                    assert!(!draft.payload.to_string().contains(&source.fingerprint));
                    let mut db = ChatStore::open(Path::new(":memory:")).unwrap();
                    let (thread, _) = db.append("R", "P", None, None, &payload).unwrap();
                    payload = db.turns("R", thread).unwrap().pop().unwrap().payload;
                    visual::restore(&mut payload, "R", &source);
                    assert_eq!(payload["navigation_valid"], true, "{turn} at {limit}");
                }
                let mut before = ctx.clone();
                before.as_object_mut().unwrap().remove("catalog");
                println!(
                    "P3 case {turn} budget {limit}: {} bytes without catalog, {} with catalog",
                    before.to_string().len(),
                    ctx.to_string().len()
                );
                let (text, refs) = validate_evidence_references(&raw, &ctx);
                println!(
                    "answer {turn} {limit} {}",
                    replay_library::replay_id(text.as_bytes())
                );
                if limit == 4000 {
                    println!("{turn} {text}");
                }
                for w in &words {
                    assert!(text.to_lowercase().contains(w), "{w}: {text}");
                }
                assert!(
                    refs.iter().any(|r| r.object_index == Some(index)),
                    "{refs:?}"
                );
                for w in [
                    "устал",
                    "удерживай",
                    "к центру",
                    "82 объект",
                    "108 мс",
                    "<refs>",
                ] {
                    assert!(!text.contains(w));
                }
            }
        }
    }
    use super::*;
    #[test]
    fn p3_marker_cannot_rescue_a_corrupt_or_unrelated_selection() {
        let ctx = json!({"start_ms":0,"end_ms":50,"entries":[
            {"id":"focus","object_index":3,"start_ms":10,"end_ms":10},
            {"id":"position","start_ms":0,"end_ms":50}],
            "catalog":{"version":1,"findings":["focus"],"visuals":["miss"],"retests":[]}});
        for reply in [
            "Hi [evidence:focus]<refs>{\"version\":1,\"version\":1}</refs>",
            "Hi [evidence:focus]<refs>[{}]</refs>",
            "Hi [evidence:position]<refs>{\"version\":1,\"visuals\":[\"miss\"]}</refs>",
            "Hi [evidence:focus]<refs>[\"focus\"]</refs><refs>[]</refs>",
            "Hi [evidence:focus]<refs>",
            "Hi [evidence:position]",
            "Hi <refs>[\"position\"]</refs>",
            "Hi <refs>[1,[\"focus\"],[],[\"miss\"],[]]</refs>",
        ] {
            assert_eq!(
                validate_evidence_references(reply, &ctx),
                ("Hi".into(), vec![]),
                "{reply}"
            );
        }
    }

    #[test]
    fn p3_stream_hides_markers_before_validation() {
        let mut stream = ProseStream::default();
        let visible: String = "Нота [evidence:focus] здесь <refs>{}</refs>"
            .chars()
            .map(|c| stream.push(&c.to_string()))
            .collect();
        assert_eq!(visible, "Нота  здесь ");
    }

    #[test]
    fn question_and_history_privacy_bounds() {
        assert!(validated_question(&"☁".repeat(700)).is_err());
        assert!(validated_question("   ").is_err());
        assert_eq!(validated_question(" вопрос? ").unwrap(), "вопрос?");
        let turn = Turn {
            id: 1,
            payload: json!({"question":"тайминг", "report":{"context":{"raw":"private"}, "cards":[{"title":"Разброс", "text":"private"}]}}),
        };
        let result = history(&[turn], None).unwrap();
        assert_eq!(
            result,
            [json!({"question":"тайминг", "answer":"", "topics":["Разброс"]})]
        );
        assert!(history(&[], Some(1)).is_err());
    }
    #[test]
    fn context_budget_never_silently_discards_selected_evidence() {
        let context = json!({"entries":[{"id":"coverage"}, {"id":"timing"}, {"id":"detail","metric":"circle","spare":"q".repeat(4100)}], "omitted_entries":0});
        let before = context.clone();
        assert!(context_limit(&context, 4000).is_err());
        assert_eq!(context, before);
    }

    #[test]
    fn model_references_resolve_only_to_submitted_local_evidence() {
        let context = json!({"start_ms":100.0,"end_ms":900.0,"entries":[
            {"id":"section-42","start_ms":200.0,"end_ms":700.0,"object_index":42}
        ]});
        let (text, refs) = validate_evidence_references(
            "Наблюдение [evidence:section-42], затем [evidence:event-999].",
            &context,
        );
        assert_eq!(
            refs,
            vec![EvidenceReference {
                id: "section-42".into(),
                start_ms: 200.0,
                end_ms: 700.0,
                object_index: Some(42)
            }]
        );
        assert_eq!(text, "Наблюдение, затем.");
    }

    #[test]
    fn navigation_is_separate_from_the_answer() {
        let mut stream = ProseStream::default();
        let text: String = ["Тап <", " 20 мс\n<re", "fs>[", "\"miss-2\"]</refs>"]
            .into_iter()
            .map(|s| stream.push(s))
            .collect();
        assert_eq!(text, "Тап < 20 мс\n");
        let ctx = json!({"start_ms":1,"end_ms":20,"entries":[{"id":"miss-2","start_ms":5,"end_ms":5,"object_index":2},{"id":"outside","start_ms":0,"end_ms":9}]});
        let (text, refs) = validate_evidence_references(
            "A possible explanation.\n<refs>[\"miss-2\",\"outside\",\"miss-2\",\"fake\"]</refs>",
            &ctx,
        );
        assert_eq!(text, "A possible explanation.");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].object_index, Some(2));
        for raw in [
            "Hi\n<refs>[\"miss-2\"]",
            "Hi\n<refs>[{\"id\":\"miss-2\",\"start_ms\":50}]</refs>",
        ] {
            assert_eq!(
                validate_evidence_references(raw, &ctx),
                ("Hi".into(), vec![])
            );
        }
    }

    #[test]
    #[ignore = "requires local saved Coach responses"]
    fn frozen_coach_pairs_replay_saved_navigation_offline() {
        let pairs: Value = serde_json::from_slice(
            &std::fs::read("../docs/reports/acceptance-2026-12-14/pairs.json").unwrap(),
        )
        .unwrap();
        let mut total = 0;
        let mut rejected = 0;
        assert_eq!(pairs.as_object().unwrap().len(), 6);
        for pair in pairs.as_object().unwrap().values() {
            assert_eq!(
                pair["baseline"]["input"]["question"],
                pair["current"]["input"]["question"]
            );
            for arm in ["baseline", "current"] {
                let answer = &pair[arm];
                let body = answer["markdown"].as_str().unwrap();
                assert!(!body.is_empty());
                if arm == "current" {
                    rejected += body.matches("ссылка не подтверждена").count();
                }
                let expected = answer["refs"].as_array().unwrap();
                let ids: Vec<_> = expected.iter().map(|r| &r["id"]).collect();
                let raw = format!("{body}\n<refs>{}</refs>", json!(ids));
                let (text, links) =
                    validate_evidence_references(&raw, &answer["input"]["evidence"]);
                assert_eq!(text, body.trim());
                assert_eq!(links.len(), expected.len());
                for (r, original) in links.iter().zip(expected) {
                    assert_eq!(Some(r.start_ms), original["start_ms"].as_f64());
                    assert_eq!(Some(r.end_ms), original["end_ms"].as_f64());
                    assert_eq!(
                        r.object_index.map(|i| i as u64),
                        original["object_index"].as_u64()
                    );
                }
                total += links.len();
            }
        }
        assert_eq!((total, rejected), (69, 10));
    }

    #[test]
    fn model_reference_range_must_fit_the_submitted_scope() {
        let context = json!({"start_ms":100.0,"end_ms":900.0,"entries":[
            {"id":"bad-range","start_ms":50.0,"end_ms":700.0,"object_index":42}
        ]});
        let (_, refs) = validate_evidence_references("[evidence:bad-range]", &context);
        assert!(refs.is_empty());
    }
}
