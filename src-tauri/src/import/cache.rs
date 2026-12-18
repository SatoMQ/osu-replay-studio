//! Private on-disk format: only owned values and checked, finite vocabulary labels.
use super::{clock_rate, PlaybackData, MAX_MAP_BYTES, MAX_OBJECTS, MAX_REPLAY_BYTES};
use bincode::Options;
use replay_library::{CacheKey, CacheLookup, Library, MAX_CACHE_BYTES};

// Change for any change to binary field order/types, codec or validation rules.
const FORMAT_VERSION: u32 = 7;
// There are no caller-configurable analysis parameters today. Replay mods/rate,
// client/score metadata and difficulty/tempo are from the hashed inputs; fixed
// thresholds and rules are covered by ANALYSIS_VERSION. If options are added,
// pass a canonical fingerprint of the actual options to both key and engine.
const PARAMETERS: &str = "osu-standard/ppy-osu/2026.1204.0/95df2fd0/protocol3/single-thread/step16-tail36/classic-auto/hitevents-v2";
pub(super) const MAX_FRAMES: usize = 16 * 1024 * 1024 / 8 + 1; // shortest decoded frame record
pub(super) const MAX_PATH_POINTS: usize = 1_000_000;
const MAX_TIME_MS: f64 = 9_007_199_254_740_991.0; // JS safe integers

macro_rules! label {
    ($name:ident, $mode:ident, $($value:literal),+ $(,)?) => {
        pub(crate) mod $name {
            use serde::{de::Error, Deserializer};
            fn checked<E: Error>(value: &str) -> Result<&'static str, E> {
                match value {
                    $($value => Ok($value),)+
                    _ => Err(E::custom("unknown cache label")),
                }
            }
            label!(@mode $mode);
        }
    };
    (@mode one) => {
        pub(crate) fn one<'de, D: Deserializer<'de>>(d: D) -> Result<&'static str, D::Error> {
            checked(<&str as serde::Deserialize>::deserialize(d)?)
        }
    };
    (@mode optional) => {
        pub(crate) fn optional<'de, D: Deserializer<'de>>(d: D) -> Result<Option<&'static str>, D::Error> {
            <Option<&str> as serde::Deserialize>::deserialize(d)?.map(checked).transpose()
        }
    };
    (@mode many) => {
        pub(crate) fn many<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<&'static str>, D::Error> {
            let values = super::super::bounded::<_, &str, 10>(d)?;
            values.into_iter().map(checked).collect()
        }
    };
}

label!(object_kind, one, "circle", "slider", "spinner");
label!(input_key, one, "M1", "M2", "K1", "K2");
label!(input_edge, one, "press", "release");

pub(super) mod labels {
    label!(report_status, one, "partial", "observations_only");
    label!(client, one, "stable", "lazer");
    label!(reconstruction, optional, "lazer_no_mod_sequential_v1");
    label!(pattern_model, optional, "unstacked_circle_run_heuristic_v1");
    label!(finger, one, "K1", "K2");
    label!(pattern, one, "unknown", "double", "triple", "burst", "stream", "jump");
    label!(action, one, "left", "right", "both");
    label!(
        circle_status,
        one,
        "reconstructed",
        "ambiguous",
        "unmatched",
        "unassessed"
    );
    label!(
        reason,
        optional,
        "stable_rules_unvalidated",
        "modded_lazer_observations_only",
        "old_map_format",
        "invalid_settings",
        "invalid_objects",
        "invalid_frames",
        "work_limit",
        "unsupported_object",
        "incomplete_input",
        "no_action_in_window",
        "outside_radius",
        "multiple_actions",
        "same_timestamp",
        "window_boundary",
        "competing_receptor",
        "prior_early_attempt",
        "previous_head_not_started",
        "possible_earlier_force_miss",
    );
    label!(
        limitation,
        many,
        "recorded_input_bits_not_physical_keys",
        "game_judgements_unavailable",
        "slider_and_spinner_judgements_unavailable",
        "stable_rules_unvalidated",
        "modded_lazer_observations_only",
        "old_map_format",
        "invalid_settings",
        "invalid_objects",
        "invalid_frames",
        "work_limit",
        "partial_circle_association",
        "integer_replay_time_and_drawable_dispatch",
        "no_candidate_is_not_a_miss",
        "timing_uses_accepted_subset_only",
        "crossings_bracketed_by_nearby_recorded_frames",
        "candidate_details_truncated",
        "patterns_heuristic_unstacked_circle_runs",
        "pattern_context_unavailable",
    );
}

// Reject hostile sequence lengths before allocating, not just after decoding.
pub(super) fn bounded<'de, D, T, const MAX: usize>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    use serde::de::{Error, SeqAccess, Visitor};
    struct Bounded<T, const MAX: usize>(std::marker::PhantomData<T>);
    impl<'de, T: serde::Deserialize<'de>, const MAX: usize> Visitor<'de> for Bounded<T, MAX> {
        type Value = Vec<T>;

        fn expecting(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(out, "a sequence of at most {MAX} items")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let len = seq.size_hint().unwrap_or_default();
            if len > MAX {
                return Err(A::Error::custom("oversized cache sequence"));
            }
            let mut items = Vec::with_capacity(len.min(4096));
            while let Some(item) = seq.next_element()? {
                if items.len() == MAX {
                    return Err(A::Error::custom("oversized cache sequence"));
                }
                items.push(item);
            }
            Ok(items)
        }
    }
    d.deserialize_seq(Bounded::<T, MAX>(std::marker::PhantomData))
}

fn codec() -> impl Options {
    bincode::DefaultOptions::new()
        .with_little_endian()
        .with_varint_encoding()
        .with_limit(MAX_CACHE_BYTES as u64)
        .reject_trailing_bytes()
}

impl PlaybackData {
    fn accepts(&self, game: &crate::gameplay::Gameplay) -> bool {
        let run = &game.reconstructed;
        let lazer = self.client_version >= rosu_replay::Replay::FIRST_LAZER_VERSION;
        game.engine == "ppy-osu"
            && game.engine_version == crate::gameplay::VERSION
            && game.runtime.execution_mode == "SingleThread"
            && game.runtime.reference_step_ms == 16
            && game.engine_revision == crate::gameplay::REVISION
            && game.protocol_version == crate::gameplay::PROTOCOL
            && game.status == "ok"
            && game.source.client == if lazer { "lazer" } else { "stable" }
            && game.source.replay_format_version == self.client_version
            && run.completed
            && run.playback.iter().all(|e| {
                e.object_index < self.objects.len()
                    && e.time.is_finite()
                    && e.loops.iter().all(|span| {
                        span.start.is_finite() && span.end.is_finite() && span.start < span.end
                    })
                    && (0.0..=1.0).contains(&e.accuracy)
            })
            && (0.0..=1.0).contains(&run.accuracy)
            && (0.0..=1.0).contains(&game.recorded.accuracy)
            && run.objects.len() == self.objects.len()
            && run.timing.count
                == run
                    .objects
                    .iter()
                    .filter(|o| o.time_offset.is_some())
                    .count()
            && run
                .objects
                .iter()
                .zip(&self.objects)
                .enumerate()
                .all(|(i, (event, obj))| {
                    event.object_index == i
                        && (event.start_time - obj.time_ms).abs() < 1.0
                        && matches!(
                            (event.object_type.as_str(), obj.kind),
                            ("HitCircle", "circle") | ("Slider", "slider") | ("Spinner", "spinner")
                        )
                        && matches!(event.result.as_str(), "Great" | "Ok" | "Meh" | "Miss")
                        && event
                            .time_offset
                            .is_none_or(|v| (v / self.clock_rate).abs() <= 300.0)
                        && event
                            .judgements
                            .iter()
                            .all(|part| part.time_offset.is_finite())
                })
    }

    fn valid_cache(&self) -> bool {
        if self.analytics.gameplay_error.is_some()
            || self
                .analytics
                .gameplay
                .as_ref()
                .is_some_and(|game| !self.accepts(game))
        {
            return false;
        }
        if self.contract_version != 2
            || self.frames.is_empty()
            || self.frames.len() > MAX_FRAMES
            || self.objects.is_empty()
            || self.objects.len() > MAX_OBJECTS
            || self.input_events.len() > self.frames.len() * 4
            || self.player.len() > MAX_REPLAY_BYTES
            || self.map_title.trim().is_empty()
            || self.map_title.len() > MAX_MAP_BYTES
            || self.audio_filename.trim().is_empty()
            || self.audio_filename.len() > MAX_MAP_BYTES
            || self.beatmap_hash.len() != 32
            || !self.beatmap_hash.bytes().all(|b| b.is_ascii_hexdigit())
            || clock_rate(self.mods).ok() != Some(self.clock_rate)
            || !(0.0..=10.0).contains(&self.circle_size)
            || !(0.0..=10.0).contains(&self.approach_rate)
            || !(-MAX_TIME_MS..=MAX_TIME_MS).contains(&(self.played_at_ms as f64))
        {
            return false;
        }
        let time_ok = |time| (-MAX_TIME_MS..=MAX_TIME_MS).contains(&time);
        let mut edges = self.input_events.iter();
        for (i, frame) in self.frames.iter().enumerate() {
            if !time_ok(frame.time_ms as f64) || !frame.x.is_finite() || !frame.y.is_finite() {
                return false;
            }
            if i == 0 {
                continue;
            }
            let before = &self.frames[i - 1];
            if before.time_ms > frame.time_ms {
                return false;
            }
            let changed = before.keys ^ frame.keys;
            if changed & 15 == 0 {
                continue;
            }
            for (bit, key) in ["M1", "M2", "K1", "K2"].into_iter().enumerate() {
                let mask = 1 << bit;
                if changed & mask == 0 {
                    continue;
                }
                let press = frame.keys & mask != 0;
                if !edges.next().is_some_and(|e| {
                    e.frame_index == i
                        && e.time_ms == frame.time_ms as f64
                        && e.key == key
                        && (e.edge == "press") == press
                }) {
                    return false;
                }
            }
        }
        if edges.next().is_some() {
            return false;
        }
        let mut duration = self.frames.last().unwrap().time_ms as f64;
        let mut total_path = 0;
        let mut last_time = f64::NEG_INFINITY;
        for object in &self.objects {
            let end = object.end_time_ms.unwrap_or(object.time_ms);
            let slider = object.kind == "slider";
            total_path += object.path.len();
            if !time_ok(object.time_ms)
                || !time_ok(end)
                || end < object.time_ms
                || object.time_ms < last_time
                || !object.x.is_finite()
                || !object.y.is_finite()
                || (object.kind == "circle") != object.end_time_ms.is_none()
                || slider == object.path.is_empty()
                || !(1..=100).contains(&object.spans)
                || (!slider && object.spans != 1)
                || !(1..=self.objects.len() as u32).contains(&object.combo_number)
                || total_path > MAX_PATH_POINTS
                || object
                    .path
                    .iter()
                    .any(|p| !p.x.is_finite() || !p.y.is_finite())
            {
                return false;
            }
            last_time = object.time_ms;
            duration = duration.max(end);
        }
        duration == self.duration_ms && self.analytics.valid_cache(self)
    }
}

#[cfg(test)]
pub(crate) fn attach_profile_fixture_gameplay(
    data: &mut PlaybackData,
    game: crate::gameplay::Gameplay,
) {
    data.analytics.attach(game);
}

pub(crate) struct Inputs<'a> {
    replay: &'a [u8],
    map: &'a [u8],
    pub(crate) key: CacheKey<'static>,
}

pub(crate) enum Resolution {
    Restored(PlaybackData),
    Computed(PlaybackData),
}

impl Resolution {
    pub(crate) fn into_playback(self) -> PlaybackData {
        match self {
            Self::Restored(data) | Self::Computed(data) => data,
        }
    }
}

impl<'a> Inputs<'a> {
    pub(crate) fn comparison_build(&self) -> Result<String, String> {
        let bytes = super::without_life_bar(self.replay)?;
        let replay = rosu_replay::Replay::from_bytes(&bytes).map_err(|_| "Повреждена копия попытки.")?;
        let info = replay.lazer_score_info.filter(|s| s.mods.checked_bits()==Some(0) && !s.client_version.is_empty())
            .ok_or("Нужны две записи lazer без модов с известной версией клиента.")?;
        Ok(info.client_version)
    }

    pub(crate) fn new(replay: &'a [u8], map: &'a [u8]) -> Result<Self, String> {
        if replay.is_empty()
            || replay.len() > MAX_REPLAY_BYTES
            || map.is_empty()
            || map.len() > MAX_MAP_BYTES
        {
            return Err("Input is empty or exceeds the size limit".into());
        }
        Ok(Self {
            replay,
            map,
            key: CacheKey::new(
                replay,
                map,
                crate::replay_library::ANALYSIS_VERSION,
                FORMAT_VERSION,
                PARAMETERS,
            ),
        })
    }

    pub(crate) fn bytes(&self) -> (&[u8], &[u8]) {
        (self.replay, self.map)
    }

    // Read-only cache fast path for the profile. A missing, old, corrupt or
    // invalid cache is not permission to import again or run the sidecar.
    pub(crate) fn cached_playback(&self, library: &Library) -> Option<PlaybackData> {
        let CacheLookup::Hit(bytes) = library.cached_analysis(&self.key).ok()? else {
            return None;
        };
        let data: PlaybackData = codec().deserialize(&bytes).ok()?;
        data.valid_cache().then_some(data)
    }

    pub(crate) fn gameplay(
        &self,
        library: Option<&Library>,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Resolution, String> {
        use std::sync::atomic::Ordering;
        if cancel.load(Ordering::Acquire) {
            return Err("Импорт отменён".into());
        }
        let result = self.load(library, true, |replay, map| {
            let mut data = super::import(replay, map)?;
            match crate::gameplay::analyze(replay, map, cancel) {
                Ok(game) if data.accepts(&game) => data.analytics.attach(game),
                Ok(_) => {
                    data.analytics.gameplay_error =
                        Some("Неполный или несовместимый отчёт osu!lazer".into())
                }
                Err(error) => data.analytics.gameplay_error = Some(error),
            }
            Ok(data)
        })?;
        if cancel.load(Ordering::Acquire) {
            return Err("Импорт отменён".into());
        }
        Ok(result)
    }

    #[cfg(test)]
    pub(crate) fn resolve(&self, library: Option<&Library>) -> Result<Resolution, String> {
        self.resolve_with(library, super::import)
    }

    #[cfg(test)]
    fn resolve_with(
        &self,
        library: Option<&Library>,
        run: impl FnOnce(&[u8], &[u8]) -> Result<PlaybackData, String>,
    ) -> Result<Resolution, String> {
        self.load(library, false, run)
    }

    fn load(
        &self,
        library: Option<&Library>,
        require_gameplay: bool,
        run: impl FnOnce(&[u8], &[u8]) -> Result<PlaybackData, String>,
    ) -> Result<Resolution, String> {
        let fallback = match library.map(|library| library.cached_analysis(&self.key)) {
            Some(Ok(CacheLookup::Hit(bytes))) => {
                if let Ok(data) = codec().deserialize::<PlaybackData>(&bytes) {
                    if data.valid_cache()
                        && (!require_gameplay || data.analytics.gameplay.is_some())
                    {
                        diagnostic("hit");
                        return Ok(Resolution::Restored(data));
                    }
                }
                "invalid_payload"
            }
            Some(Ok(CacheLookup::Miss)) => "miss",
            Some(Ok(CacheLookup::Invalidated)) => "invalidation",
            Some(Ok(CacheLookup::Corrupt)) => "checksum_or_size",
            Some(Err(_)) | None => "storage_unavailable",
        };
        diagnostic(fallback);
        if fallback != "miss" {
            diagnostic("fallback");
        }
        run(self.replay, self.map).map(Resolution::Computed)
    }

    pub(crate) fn save(&self, library: &Library, data: &PlaybackData) {
        // If a valid import falls outside the narrower cache contract it can
        // still be opened; don't persist something we would reject on read.
        if !data.valid_cache() {
            diagnostic("write_skipped_validation");
            return;
        }
        match codec().serialize(data) {
            Ok(bytes) if library.store_cached_analysis(&self.key, &bytes).is_ok() => {
                diagnostic("stored")
            }
            _ => diagnostic("write_skipped_storage_or_size"),
        }
    }
}

fn diagnostic(event: &str) {
    // No filenames, identity hashes, replay metadata or raw storage errors.
    use std::io::Write;
    let _ = writeln!(std::io::stderr().lock(), "analysis_cache event={event}");
}

#[cfg(test)]
pub(super) fn restored_for_uat(data: &PlaybackData) -> PlaybackData {
    let restored: PlaybackData = codec().deserialize(&codec().serialize(data).unwrap()).unwrap();
    assert!(restored.valid_cache());
    restored
}

#[cfg(test)]
#[path = "cache/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "cache/gameplay.rs"]
mod gameplay_tests;
