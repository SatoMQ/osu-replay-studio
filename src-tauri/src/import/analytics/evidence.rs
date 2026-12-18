//! Compact, trusted projections of completed Rust Analytics reports.
//! No player identity, map title, raw frame payloads, or provider data.
use super::super::{Frame, Object};
use super::{Pattern, Provenance, Report};
use replay_telemetry::timing_stats;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[path = "evidence/coaching.rs"]
mod coaching;
#[path = "evidence/diagnostics.rs"]
mod diagnostics;
#[path = "evidence/findings.rs"]
mod findings;
#[path = "evidence/visual.rs"]
mod visual;

pub const MAX_COACH_CONTEXT_BYTES: usize = 16_000;
const MAX_WINDOWS: usize = 8;
const WINDOW_TARGET_MS: f64 = 20_000.0;
const MAX_PATTERN_EXAMPLES: usize = 10;
const MAX_CIRCLE_EXAMPLES: usize = 10;
const MOMENT_RADIUS_MS: f64 = 5_000.0;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CoachScope {
    Map {},
    Segment {
        start_ms: f64,
        end_ms: f64,
    },
    Moment {
        time_ms: f64,
    },
    Object {
        object_index: usize,
    },
    Pattern {
        first_index: usize,
        last_index: usize,
    },
    PatternMap { first_index: usize, last_index: usize },
}

#[derive(Clone, Debug, Serialize)]
pub struct CoachContext {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog: Option<visual::Catalog>,
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    pub findings: serde_json::Value,
    pub contract_version: u8,
    pub analytics_version: u8,
    pub status: &'static str,
    pub scope: CoachScope,
    pub start_ms: f64,
    pub end_ms: f64,
    pub provenance: CoachProvenance,
    pub difficulty: CoachDifficulty,
    pub selected_object_kind: Option<&'static str>,
    pub limitations: Vec<&'static str>,
    pub entries: Vec<CoachEvidence>,
    pub omitted_entries: usize,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub omitted_by_metric: BTreeMap<&'static str, usize>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct CoachDifficulty {
    pub circle_size: f32,
    pub approach_rate: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct CoachProvenance {
    pub mode: &'static str,
    pub client: &'static str,
    pub client_version: u32,
    pub map_format: i32,
    pub clock_rate: f64,
    pub mods: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gameplay_engine: Option<&'static str>,
    pub reconstruction: Option<&'static str>,
    pub pattern_model: Option<&'static str>,
    pub interpolated: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct CoachEvidence {
    pub id: String,
    pub kind: &'static str,
    pub metric: &'static str,
    pub start_ms: f64,
    pub end_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub association: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_frame_index: Option<usize>,
    pub metrics: BTreeMap<&'static str, Option<f64>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hypotheses: Vec<&'static str>,
}

#[derive(Clone, Serialize)]
struct CircleEvidence {
    index: usize,
    time_ms: f64,
    status: &'static str,
    reason: Option<&'static str>,
    candidates: Option<usize>,
    tap: Option<AcceptedTap>,
}

#[derive(Clone, Copy, Serialize)]
struct AcceptedTap {
    frame_index: usize,
    offset_ms: f64,
    distance_radii: f64,
    key_rises: [bool; 2],
}

#[derive(Clone, Serialize)]
struct PatternEvidence {
    kind: &'static str,
    first: usize,
    last: usize,
    start_ms: f64,
    end_ms: f64,
    object_count: usize,
}

/// Native import retains only this projection for later range queries, not a
/// duplicate of the playback DTO or raw cursor/key frame array.
#[derive(Clone, Serialize)]
struct GameEvidence {
    score: i64,
    combo: u32,
    accuracy: f64,
    mismatch: bool,
    discrepancies: Vec<&'static str>,
    events: Vec<Outcome>,
}

#[derive(Clone, Default, Serialize)]
struct Outcome {
    parts: Vec<(&'static str, f64, &'static str)>,
    center: Option<(f64, f64)>,
    slider: Option<Box<findings::Slider>>,
    judged_ms: Option<f64>,
    observation: Option<Box<diagnostics::Observation>>,
    grade: String,
    offset_ms: Option<f64>,
    distance_radii: Option<f64>,
    slider_parts: usize,
    slider_part_misses: usize,
}

impl Outcome {
    fn from_game(event: &crate::gameplay::Event, clock_rate: f64, radius: f64) -> Self {
        let distance_radii = match (event.hit_x, event.hit_y, event.center_x, event.center_y) {
            (Some(x), Some(y), Some(cx), Some(cy)) if event.result != "Miss" => {
                let d = (x - cx).hypot(y - cy) / radius;
                d.is_finite().then_some(d)
            }
            _ => None,
        };
        let mut outcome = Self {
            center: event.target.as_ref().filter(|g| g.rate==Some(clock_rate) && g.x.is_finite() && g.y.is_finite()).map(|g|(g.x,g.y)),
            judged_ms: event.hit_time,
            grade: event.result.clone(),
            offset_ms: event.time_offset.filter(|_| event.result != "Miss").map(|v| v / clock_rate),
            distance_radii,
            ..Self::default()
        };
        if event.object_type == "Slider" {
            let slider = findings::Slider::from_event(event);
            outcome.slider_parts = slider.parts();
            outcome.slider_part_misses = slider.losses();
            outcome.slider = Some(Box::new(slider));
        }
        outcome
    }
}

#[derive(Clone, Serialize)]
pub struct CoachEvidenceSource {
    #[serde(skip)]
    pub(crate) fingerprint: String,
    tempos: Vec<(f64, f64)>,
    game: Option<GameEvidence>,
    version: u8,
    status: &'static str,
    duration_ms: f64,
    provenance: CoachProvenance,
    difficulty: CoachDifficulty,
    limitations: Vec<&'static str>,
    object_times: Vec<f64>,
    object_kinds: Vec<&'static str>,
    press_times: [Vec<f64>; 2],
    circles: Vec<CircleEvidence>,
    patterns: Vec<PatternEvidence>,
}

impl CoachEvidenceSource {
    pub(crate) fn can_compare_stream(&self, first:usize, last:usize) -> bool {
        self.provenance.client == "lazer" && self.provenance.mods == 0 && self.provenance.clock_rate == 1.0
            && self.game.as_ref().is_some_and(|g| !g.mismatch)
            && self.patterns.iter().any(|p| p.first==first && p.last==last && p.kind=="stream" && p.object_count<=16)
    }

    pub(in super::super) fn from_analytics(
        report: &Report,
        objects: &[Object],
        input: &[Frame],
        duration_ms: f64,
        mods: u32,
        difficulty: CoachDifficulty,
    ) -> Self {
        let Provenance {
            client,
            client_version,
            map_format,
            clock_rate,
            reconstruction,
            pattern_model,
            interpolated,
            ..
        } = report.provenance;
        let mut press_times = [Vec::new(), Vec::new()];
        let mut press_frames = [Vec::new(), Vec::new()];
        for (i, pair) in input.windows(2).enumerate() {
            let masks = if client == "lazer" { [5, 10] } else { [4, 8] };
            for (key, mask) in masks.into_iter().enumerate() {
                if pair[0].keys & mask == 0 && pair[1].keys & mask != 0 {
                    press_times[key].push(pair[1].time_ms as f64);
                    press_frames[key].push(i + 1);
                }
            }
        }
        let circles = report
            .circles
            .iter()
            .map(|circle| CircleEvidence {
                index: circle.object_index,
                time_ms: circle.time_ms,
                status: circle.status,
                reason: circle.reason,
                candidates: circle.candidate_count,
                tap: circle.tap.map(|tap| AcceptedTap {
                    frame_index: tap.frame_index,
                    offset_ms: tap.offset_ms,
                    distance_radii: tap.distance_radii,
                    key_rises: press_frames
                        .each_ref()
                        .map(|frames| frames.binary_search(&tap.frame_index).is_ok()),
                }),
            })
            .collect();
        Self {
            fingerprint: String::new(),
            tempos: Vec::new(),
            game: report.gameplay.as_ref().map(|g| {
                let run = &g.reconstructed;
                let radius = (54.4 - 4.48 * f64::from(difficulty.circle_size)) * 1.00041;
                let mut budget = 2_000_000;
                GameEvidence {
                    score: run.score,
                    combo: run.max_combo,
                    accuracy: run.accuracy,
                    mismatch: run.mismatch.detected,
                    discrepancies: [("accuracy", "accuracy_mismatch"), ("score", "score_mismatch"), ("judgementCounts", "grades_mismatch"), ("maxCombo", "combo_mismatch")].into_iter().filter_map(|(key,label)| (run.mismatch.metrics.get(key)==Some(&Some(true))).then_some(label)).collect(),
                    events: findings::project(run,input,clock_rate,radius,difficulty.circle_size,
                        client == "lazer" && mods == 0 && !interpolated, &mut budget),
                }
            }),
            version: report.contract_version,
            status: report.status,
            duration_ms,
            provenance: CoachProvenance {
                mode: "osu!standard",
                client,
                client_version,
                map_format,
                clock_rate,
                mods,
                gameplay_engine: report.gameplay.as_ref().map(|_| crate::gameplay::VERSION),
                reconstruction,
                pattern_model,
                interpolated,
            },
            difficulty,
            limitations: report.limitations.clone(),
            object_times: objects.iter().map(|object| object.time_ms).collect(),
            object_kinds: objects.iter().map(|object| object.kind).collect(),
            press_times,
            circles,
            patterns: report.patterns.iter().map(PatternEvidence::from).collect(),
        }
    }

    /// Build a byte-bounded context. Scope coordinates and seek targets are
    /// absolute map milliseconds; timing offsets are real milliseconds.
    /// Both endpoints are included when selecting objects/raw press events.
    pub fn context(&self, scope: CoachScope) -> Result<CoachContext, String> {
        self.build_context(scope, None)
    }

    pub fn context_for_question(
        &self,
        scope: CoachScope,
        question: &str,
        limit: usize,
    ) -> Result<CoachContext, String> {
        self.build_context(scope, Some((question, limit.clamp(4_000, MAX_COACH_CONTEXT_BYTES))))
    }

    fn build_context(
        &self,
        scope: CoachScope,
        question: Option<(&str, usize)>,
    ) -> Result<CoachContext, String> {
        let mut selected_indices = None;
        let mut selected_object_kind = None;
        let mut selected_pattern = None;
        let (start_ms, end_ms) = match scope {
            CoachScope::Map {} => (0.0, self.duration_ms),
            CoachScope::PatternMap { first_index, last_index } => {
                if !self.patterns.iter().any(|p| p.kind != "unknown" && p.first == first_index && p.last == last_index) {
                    return Err("Паттерн не найден.".into());
                }
                (0.0, self.duration_ms)
            }
            CoachScope::Segment { start_ms, end_ms } => (start_ms, end_ms),
            CoachScope::Moment { time_ms } => {
                if !time_ms.is_finite() || !(0.0..=self.duration_ms).contains(&time_ms) {
                    return Err("Момент находится вне карты.".into());
                }
                (
                    (time_ms - MOMENT_RADIUS_MS).max(0.0),
                    (time_ms + MOMENT_RADIUS_MS).min(self.duration_ms),
                )
            }
            CoachScope::Object { object_index } => {
                let time = *self
                    .object_times
                    .get(object_index)
                    .ok_or("Объект не найден.")?;
                selected_indices = Some((object_index, object_index));
                selected_object_kind = self.object_kinds.get(object_index).copied();
                (time, time)
            }
            CoachScope::Pattern {
                first_index,
                last_index,
            } => {
                let pattern = self
                    .patterns
                    .iter()
                    .find(|pattern| {
                        pattern.kind != "unknown"
                            && pattern.first == first_index
                            && pattern.last == last_index
                    })
                    .ok_or("Паттерн не найден.")?;
                selected_indices = Some((first_index, last_index));
                selected_pattern = Some(pattern);
                (pattern.start_ms, pattern.end_ms)
            }
        };
        if !start_ms.is_finite()
            || !end_ms.is_finite()
            || start_ms < 0.0
            || end_ms < start_ms
            || end_ms > self.duration_ms
            || (matches!(scope, CoachScope::Segment { .. }) && start_ms == end_ms)
        {
            return Err("Некорректный диапазон времени карты.".into());
        }
        let span = (start_ms, end_ms);
        let (circles, object_count) = match selected_indices {
            Some(indices) => (
                within(&self.circles, indices, |c| c.index),
                indices.1 - indices.0 + 1,
            ),
            None => (
                within(&self.circles, span, |c| c.time_ms),
                within(&self.object_times, span, |time| *time).len(),
            ),
        };
        let coverage = Coverage::new(circles);
        let mut entries = vec![CoachEvidence::new(
            "coverage",
            "observed",
            "coverage",
            span,
            [
                ("object_count", count(object_count)),
                ("circle_count", count(circles.len())),
                ("reconstructed_count", count(coverage.reconstructed)),
                ("ambiguous_count", count(coverage.ambiguous)),
                ("unmatched_count", count(coverage.unmatched)),
                ("unassessed_count", count(coverage.unassessed)),
                (
                    "reconstruction_fraction",
                    fraction(coverage.reconstructed, circles.len()),
                ),
            ],
        )];
        // An empty accepted subset is not a measured zero offset/distance.
        let (timing, position) = summarize_taps(circles);
        let tap_kind = if coverage.reconstructed == 0 {
            "unresolved"
        } else {
            "reconstructed"
        };
        if let Some(game) = &self.game {
            let begin = selected_indices.map_or_else(
                || self.object_times.partition_point(|&t| t < start_ms),
                |(i, _)| i,
            );
            let events = &game.events[begin..begin + object_count];
            let mut metrics = BTreeMap::new();
            for (grade, key) in [
                ("Great", "great"),
                ("Ok", "ok"),
                ("Meh", "meh"),
                ("Miss", "miss"),
            ] {
                metrics.insert(
                    key,
                    count(events.iter().filter(|e| e.grade == grade).count()),
                );
            }
            metrics.insert("recorded_mismatch", Some(u8::from(game.mismatch) as f64));
            if matches!(scope, CoachScope::Map {}) {
                metrics.extend([
                    ("score", Some(game.score as f64)),
                    ("max_combo", Some(game.combo as f64)),
                    ("accuracy_fraction", Some(game.accuracy)),
                ]);
            }
            let source = if self.provenance.client == "stable" {
                "lazer_classic"
            } else {
                "lazer"
            };
            entries.push(CoachEvidence::new(
                "gameplay",
                "reconstructed",
                source,
                span,
                metrics,
            ));
            entries.push(game_timing("timing", span, events));
        } else {
            entries.push(CoachEvidence::new(
                "timing", tap_kind, "timing", span, timing,
            ));
        }
        entries.push(CoachEvidence::new(
            "position", tap_kind, "position", span, position,
        ));
        if !matches!(scope, CoachScope::Object { .. }) {
            let logical = self.provenance.client == "lazer";
            let ids = if logical {
                ["input-left", "input-right"]
            } else {
                ["input-k1", "input-k2"]
            };
            for (index, id) in ids.into_iter().enumerate() {
                let press_count = within(&self.press_times[index], span, |time| *time).len();
                entries.push(CoachEvidence::new(
                    id,
                    "observed",
                    "input",
                    span,
                    [("press_count", count(press_count))],
                ));
                if self.game.is_some() {
                    continue;
                }
                let offsets: Vec<_> = circles
                    .iter()
                    .filter_map(|c| {
                        c.tap
                            .filter(|tap| tap.key_rises[index])
                            .map(|tap| tap.offset_ms)
                    })
                    .collect();
                let stats = timing_stats(&offsets);
                entries.push(CoachEvidence::new(
                    if logical {
                        ["timing-left", "timing-right"][index]
                    } else {
                        ["timing-k1", "timing-k2"][index]
                    },
                    if offsets.is_empty() {
                        "unresolved"
                    } else {
                        "reconstructed"
                    },
                    "finger_timing",
                    span,
                    [
                        ("count", count(offsets.len())),
                        ("mean_ms", stats.map(|stats| stats.mean_ms)),
                        ("ur_ms", stats.and_then(|stats| stats.ur_ms)),
                    ],
                ));
            }
        }

        if let Some((question, limit)) = question {
            let first = selected_indices.map_or_else(
                || self.object_times.partition_point(|&t| t < start_ms),
                |(i, _)| i,
            );
            let context = CoachContext {
                catalog: None,
                findings: Default::default(),
                contract_version: 2,
                analytics_version: self.version,
                status: self.status,
                scope,
                start_ms,
                end_ms,
                provenance: self.provenance.clone(),
                difficulty: self.difficulty,
                selected_object_kind,
                limitations: self.limitations.clone(),
                entries,
                omitted_entries: 0,
                omitted_by_metric: BTreeMap::new(),
            };
            return self.coaching_summary(context, first..first + object_count, question, limit);
        }

        // Non-overlapping windows support comparisons without double-counting
        // samples. Empty object spans convey no timing and are not displayed.
        let windows =
            (((end_ms - start_ms) / WINDOW_TARGET_MS).ceil() as usize).clamp(1, MAX_WINDOWS);
        if windows > 1 {
            let split_at =
                |index: usize| start_ms + (end_ms - start_ms) * (index as f64 / windows as f64);
            for index in 0..windows {
                let from = split_at(index);
                let to = if index + 1 == windows {
                    end_ms
                } else {
                    split_at(index + 1)
                };
                if let Some(game) = &self.game {
                    let begin = self.object_times.partition_point(|&t| t < from);
                    let end = self
                        .object_times
                        .partition_point(|&t| t < to || (index + 1 == windows && t == to));
                    if begin < end {
                        entries.push(game_timing(
                            format!("window-{index}"),
                            (from, to),
                            &game.events[begin..end],
                        ));
                    }
                    continue;
                }
                let begin = circles.partition_point(|c| c.time_ms < from);
                let end = if index + 1 == windows {
                    circles.len()
                } else {
                    circles.partition_point(|c| c.time_ms < to)
                };
                let sample = &circles[begin..end];
                if !sample.is_empty() {
                    let (timing, _) = summarize_taps(sample);
                    let kind = if sample.iter().any(|c| c.tap.is_some()) {
                        "reconstructed"
                    } else {
                        "unresolved"
                    };
                    entries.push(CoachEvidence::new(
                        format!("window-{index}"),
                        kind,
                        "timing",
                        (from, to),
                        timing,
                    ));
                }
            }
        }
        let eligible_patterns: Vec<_> = match scope {
            CoachScope::Object { .. } => Vec::new(),
            CoachScope::Pattern { .. } => selected_pattern.into_iter().collect(),
            _ => self
                .patterns
                .iter()
                .filter(|p| p.kind != "unknown" && p.start_ms >= start_ms && p.end_ms <= end_ms)
                .collect(),
        };
        if !eligible_patterns.is_empty() {
            let mut pattern_counts = BTreeMap::new();
            for pattern in &eligible_patterns {
                *pattern_counts.entry(pattern.kind).or_insert(0) += 1;
            }
            entries.push(CoachEvidence::new(
                "pattern-counts",
                "heuristic",
                "pattern_counts",
                span,
                pattern_counts
                    .into_iter()
                    .map(|(name, total)| (name, count(total))),
            ));
        }
        let required_count = entries.len();
        let mut omitted_entries = eligible_patterns.len().saturating_sub(MAX_PATTERN_EXAMPLES)
            + circles.len().saturating_sub(MAX_CIRCLE_EXAMPLES);
        // Keep temporal coverage and use named patterns first; never select
        // examples for having an extreme offset and then imply prevalence.
        for pattern in sample_evenly(&eligible_patterns, MAX_PATTERN_EXAMPLES) {
            let sample = within(circles, (pattern.first, pattern.last), |c| c.index);
            let accepted = sample.iter().filter(|c| c.tap.is_some()).count();
            let mut evidence = CoachEvidence::new(
                format!("pattern-{}-{}", pattern.first, pattern.last),
                "heuristic",
                "pattern",
                (pattern.start_ms, pattern.end_ms),
                [
                    ("object_count", count(pattern.object_count)),
                    ("circle_count", count(sample.len())),
                    ("reconstructed_count", count(accepted)),
                ],
            );
            evidence.object_index = Some(pattern.first);
            evidence.pattern = Some(pattern.kind);
            entries.push(evidence);
        }
        // Keep accepted and unresolved examples separately so a low coverage
        // replay does not deceptively appear as a fully reconstructed sample.
        let (accepted, unresolved): (Vec<_>, Vec<_>) =
            circles.iter().partition(|c| c.tap.is_some());
        let accepted_cap =
            (MAX_CIRCLE_EXAMPLES / 2).max(MAX_CIRCLE_EXAMPLES.saturating_sub(unresolved.len()));
        let unresolved_cap = MAX_CIRCLE_EXAMPLES - accepted.len().min(accepted_cap);
        for circle in
            sample_evenly(&accepted, accepted_cap).chain(sample_evenly(&unresolved, unresolved_cap))
        {
            let mut evidence = CoachEvidence::new(
                format!("circle-{}", circle.index),
                if circle.tap.is_some() {
                    "reconstructed"
                } else {
                    "unresolved"
                },
                "circle",
                (circle.time_ms, circle.time_ms),
                [
                    ("offset_ms", circle.tap.map(|tap| tap.offset_ms)),
                    ("distance_radii", circle.tap.map(|tap| tap.distance_radii)),
                    ("candidate_count", circle.candidates.and_then(count)),
                ],
            );
            evidence.object_index = Some(circle.index);
            evidence.association = Some(circle.status);
            evidence.reason = circle.reason;
            evidence.source_frame_index = circle.tap.map(|tap| tap.frame_index);
            entries.push(evidence);
        }

        let mut limitations = self.limitations.clone();
        limitations.extend([
            "scope_selects_circle_start_not_tap_time",
            "example_entries_are_a_bounded_sample_not_population",
            "reconstruction_coverage_is_not_accuracy",
            "timing_windows_half_open_except_scope_end",
            "key_bits_are_not_physical_fingers_and_can_coincide",
            "pattern_counts_only_cover_wholly_contained_classified_sequences",
        ]);
        let mut context = CoachContext {
            catalog: None,
            findings: Default::default(),
            contract_version: 2,
            analytics_version: self.version,
            status: self.status,
            scope,
            start_ms,
            end_ms,
            provenance: self.provenance.clone(),
            difficulty: self.difficulty,
            selected_object_kind,
            limitations,
            entries,
            omitted_entries,
            omitted_by_metric: BTreeMap::new(),
        };
        // Byte cap is a contract, not an estimate of size or token count. The
        // core entries are never removed; fail closed if they don't fit.
        while serde_json::to_vec(&context)
            .map_err(|_| "Не удалось сериализовать контекст помощника.".to_owned())?
            .len()
            > MAX_COACH_CONTEXT_BYTES
        {
            if context.entries.len() <= required_count {
                return Err("Контекст помощника превышает предел размера.".into());
            }
            context.entries.pop();
            omitted_entries += 1;
            context.omitted_entries = omitted_entries;
        }
        Ok(context)
    }
}

impl From<&Pattern> for PatternEvidence {
    fn from(p: &Pattern) -> Self {
        Self {
            kind: p.pattern_type,
            first: p.start_index,
            last: p.end_index,
            start_ms: p.start_time_ms,
            end_ms: p.end_time_ms,
            object_count: p.object_count,
        }
    }
}

impl CoachEvidence {
    fn new(
        id: impl Into<String>,
        kind: &'static str,
        metric: &'static str,
        (start_ms, end_ms): (f64, f64),
        metrics: impl IntoIterator<Item = (&'static str, Option<f64>)>,
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            metric,
            start_ms,
            end_ms,
            object_index: None,
            pattern: None,
            association: None,
            reason: None,
            source_frame_index: None,
            metrics: metrics.into_iter().collect(),
            hypotheses: Vec::new(),
        }
    }
}

#[derive(Default)]
struct Coverage {
    reconstructed: usize,
    ambiguous: usize,
    unmatched: usize,
    unassessed: usize,
}

impl Coverage {
    fn new(circles: &[CircleEvidence]) -> Self {
        let mut counts = Self::default();
        for circle in circles {
            match circle.status {
                "reconstructed" => counts.reconstructed += 1,
                "ambiguous" => counts.ambiguous += 1,
                "unmatched" => counts.unmatched += 1,
                _ => counts.unassessed += 1,
            }
        }
        counts
    }
}

fn game_timing(
    id: impl Into<String>,
    span: (f64, f64),
    events: &[Outcome],
) -> CoachEvidence {
    let offsets: Vec<_> = events.iter().filter_map(|e| e.offset_ms).collect();
    let stats = timing_stats(&offsets);
    CoachEvidence::new(
        id,
        if offsets.is_empty() {
            "unresolved"
        } else {
            "reconstructed"
        },
        "timing",
        span,
        [
            ("count", count(offsets.len())),
            ("mean_ms", stats.map(|s| s.mean_ms)),
            ("ur_ms", stats.and_then(|s| s.ur_ms)),
        ],
    )
}

type Metrics = [(&'static str, Option<f64>); 8];

fn summarize_taps(circles: &[CircleEvidence]) -> (Metrics, [(&'static str, Option<f64>); 4]) {
    let offsets: Vec<_> = circles
        .iter()
        .filter_map(|c| c.tap.map(|tap| tap.offset_ms))
        .collect();
    let stats = timing_stats(&offsets);
    let distance_sum: f64 = circles
        .iter()
        .filter_map(|c| c.tap.map(|tap| tap.distance_radii))
        .sum();
    let early = offsets.iter().filter(|&&ms| ms < 0.0).count();
    let late = offsets.iter().filter(|&&ms| ms > 0.0).count();
    let coverage = fraction(offsets.len(), circles.len());
    let size = count(offsets.len());
    (
        [
            ("count", size),
            ("circle_count", count(circles.len())),
            ("reconstruction_fraction", coverage),
            ("mean_ms", stats.map(|stats| stats.mean_ms)),
            ("ur_ms", stats.and_then(|stats| stats.ur_ms)),
            ("early_count", (!offsets.is_empty()).then_some(early as f64)),
            ("late_count", (!offsets.is_empty()).then_some(late as f64)),
            (
                "same_time_count",
                (!offsets.is_empty()).then_some((offsets.len() - early - late) as f64),
            ),
        ],
        [
            ("count", size),
            ("circle_count", count(circles.len())),
            ("reconstruction_fraction", coverage),
            (
                "mean_distance_radii",
                (!offsets.is_empty()).then(|| distance_sum / offsets.len() as f64),
            ),
        ],
    )
}

fn count(value: usize) -> Option<f64> {
    Some(value as f64)
}

fn fraction(num: usize, den: usize) -> Option<f64> {
    (den != 0).then(|| num as f64 / den as f64)
}

/// Returns every item exactly on either boundary, even same-time items.
fn within<T, P: PartialOrd + Copy>(
    items: &[T],
    (start, end): (P, P),
    key: impl Fn(&T) -> P,
) -> &[T] {
    let from = items.partition_point(|item| key(item) < start);
    let to = items.partition_point(|item| key(item) <= end);
    &items[from..to]
}

fn sample_evenly<T>(items: &[T], cap: usize) -> impl Iterator<Item = &T> {
    let keep = items.len().min(cap);
    (0..keep).map(move |index| &items[index * (items.len() - 1) / (keep - 1).max(1)])
}

#[cfg(test)]
#[path = "evidence/uat.rs"]
mod uat;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn source() -> CoachEvidenceSource {
        CoachEvidenceSource {
            fingerprint: String::new(),
            tempos: Vec::new(),
            game: None,
            version: 1,
            status: "partial",
            duration_ms: 60_000.0,
            provenance: CoachProvenance {
                mode: "osu!standard",
                client: "lazer",
                client_version: 30_000_000,
                map_format: 14,
                clock_rate: 1.0,
                mods: 0,
                gameplay_engine: None,
                reconstruction: Some("lazer_no_mod_sequential_v1"),
                pattern_model: Some("unstacked_circle_run_heuristic_v1"),
                interpolated: false,
            },
            difficulty: CoachDifficulty {
                circle_size: 4.0,
                approach_rate: 9.0,
            },
            limitations: vec!["game_judgements_unavailable"],
            object_times: vec![1_000.0, 2_000.0, 2_000.0, 3_000.0, 20_000.0, 40_000.0],
            object_kinds: vec!["circle"; 6],
            press_times: [vec![1_000.0, 2_000.0, 8_000.0], vec![3_000.0]],
            circles: vec![
                circle(0, 1_000.0, "ambiguous", None),
                circle(1, 2_000.0, "reconstructed", Some(-10.0)),
                circle(2, 2_000.0, "reconstructed", Some(10.0)),
                circle(3, 3_000.0, "unmatched", None),
                circle(4, 20_000.0, "unassessed", None),
                circle(5, 40_000.0, "reconstructed", Some(0.0)),
            ],
            patterns: vec![PatternEvidence {
                kind: "triple",
                first: 1,
                last: 3,
                start_ms: 2_000.0,
                end_ms: 3_000.0,
                object_count: 3,
            }],
        }
    }

    fn circle(
        index: usize,
        time_ms: f64,
        status: &'static str,
        offset: Option<f64>,
    ) -> CircleEvidence {
        CircleEvidence {
            index,
            time_ms,
            status,
            reason: match status {
                "ambiguous" => Some("competing_receptor"),
                "unmatched" => Some("outside_radius"),
                "unassessed" => Some("incomplete_input"),
                _ => None,
            },
            candidates: if status == "unassessed" {
                None
            } else {
                Some(usize::from(status != "unmatched"))
            },
            tap: offset.map(|offset_ms| AcceptedTap {
                frame_index: index * 2,
                offset_ms,
                distance_radii: 0.4,
                key_rises: [index & 1 != 0, index & 1 == 0],
            }),
        }
    }

    fn entry<'a>(context: &'a CoachContext, id: &str) -> &'a CoachEvidence {
        context.entries.iter().find(|e| e.id == id).unwrap()
    }

    #[test]
    fn segment_includes_equal_time_boundaries_not_unrelated_taps_patterns_or_input() {
        let report = source()
            .context(CoachScope::Segment {
                start_ms: 2_000.0,
                end_ms: 2_999.0,
            })
            .unwrap();
        assert_eq!(
            entry(&report, "coverage").metrics["circle_count"],
            Some(2.0)
        );
        assert_eq!(entry(&report, "timing").metrics["mean_ms"], Some(0.0));
        assert_eq!(entry(&report, "timing").metrics["ur_ms"], Some(100.0));
        assert_eq!(entry(&report, "timing").metrics["early_count"], Some(1.0));
        assert_eq!(entry(&report, "timing").metrics["late_count"], Some(1.0));
        assert_eq!(
            entry(&report, "position").metrics["mean_distance_radii"],
            Some(0.4)
        );
        assert_eq!(
            entry(&report, "input-left").metrics["press_count"],
            Some(1.0)
        );
        assert_eq!(
            entry(&report, "input-right").metrics["press_count"],
            Some(0.0)
        );
        assert_eq!(entry(&report, "circle-1").source_frame_index, Some(2));
        assert_eq!(entry(&report, "circle-2").start_ms, 2_000.0);
        assert!(report
            .entries
            .iter()
            .all(|e| e.start_ms >= report.start_ms && e.end_ms <= report.end_ms));
        assert!(!report
            .entries
            .iter()
            .any(|e| e.metric == "pattern" || e.id == "circle-0"));
    }

    #[test]
    fn accepted_missing_and_ambiguous_stay_distinct() {
        let report = source().context(CoachScope::Map {}).unwrap();
        let coverage = &entry(&report, "coverage").metrics;
        assert_eq!(coverage["reconstructed_count"], Some(3.0));
        assert_eq!(coverage["ambiguous_count"], Some(1.0));
        assert_eq!(coverage["unmatched_count"], Some(1.0));
        assert_eq!(coverage["unassessed_count"], Some(1.0));
        assert_eq!(coverage["reconstruction_fraction"], Some(0.5));
        assert_eq!(entry(&report, "circle-0").association, Some("ambiguous"));
        assert_eq!(entry(&report, "circle-0").kind, "unresolved");
        assert_eq!(
            entry(&report, "circle-0").reason,
            Some("competing_receptor")
        );
        assert_eq!(entry(&report, "circle-0").metrics["offset_ms"], None);
        assert_eq!(entry(&report, "circle-3").association, Some("unmatched"));
        assert_eq!(
            entry(&report, "circle-3").metrics["candidate_count"],
            Some(0.0)
        );
        assert_eq!(entry(&report, "circle-4").metrics["candidate_count"], None);
        assert_eq!(
            entry(&report, "pattern-1-3").metrics["reconstructed_count"],
            Some(2.0)
        );
        assert_eq!(entry(&report, "pattern-1-3").kind, "heuristic");
        assert_eq!(
            report
                .entries
                .iter()
                .filter(|e| e.id.starts_with("window-"))
                .map(|e| e.metrics["circle_count"].unwrap())
                .sum::<f64>(),
            6.0
        );
        assert_eq!(entry(&report, "window-1").metrics["ur_ms"], None);
        assert_eq!(entry(&report, "timing-left").metrics["count"], Some(2.0));
        assert_eq!(
            entry(&report, "timing-right").metrics["mean_ms"],
            Some(10.0)
        );
        assert_eq!(
            entry(&report, "pattern-counts").metrics["triple"],
            Some(1.0)
        );
        assert_eq!(report.difficulty.approach_rate, 9.0);
    }

    #[test]
    fn pattern_trend_requires_unbroken_action_and_tempo_evidence() {
        let mut s = source();
        s.object_times = vec![1000., 1100., 1200., 1300., 1400., 1500.];
        s.patterns = vec![PatternEvidence {
            kind: "burst",
            first: 1,
            last: 4,
            start_ms: 1100.,
            end_ms: 1400.,
            object_count: 4,
        }];
        s.tempos = vec![(0., 400.)];
        s.press_times = [vec![1105., 1210., 1315., 1420.], vec![]];
        s.game = Some(GameEvidence {
            score: 1,
            combo: 6,
            accuracy: 1.,
            mismatch: false,
            discrepancies: vec![],
            events: s
                .object_times
                .iter()
                .enumerate()
                .map(|(i, t)| Outcome {
                    grade: "Great".into(),
                    offset_ms: Some(i as f64 * 5.),
                    judged_ms: Some(t + i as f64 * 5.),
                    ..Default::default()
                })
                .collect(),
        });
        let focused = |s: &CoachEvidenceSource| {
            s.context_for_question(
                CoachScope::Pattern {
                    first_index: 1,
                    last_index: 4,
                },
                "burst",
                4000,
            )
            .unwrap()
            .findings["focus"]
                .clone()
        };
        assert_eq!(focused(&s)["progression"], "increasing_lateness");
        assert_eq!(focused(&s)["drift_ms"], serde_json::json!([5., 5., 5.]));
        s.provenance.clock_rate = 2.;
        for o in &mut s.game.as_mut().unwrap().events {
            o.offset_ms = o.offset_ms.map(|x| x / 2.);
        }
        assert_eq!(focused(&s)["drift_ms"], serde_json::json!([2.5, 2.5, 2.5]));
        s.game.as_mut().unwrap().events[2].offset_ms = Some(99.);
        assert!(focused(&s)["progression"].is_null());
        s.game.as_mut().unwrap().events[2].offset_ms = Some(5.);
        s.press_times[1].push(1150.);
        assert_eq!(focused(&s)["input_gaps_ms"][0], serde_json::Value::Null);
        assert!(focused(&s)["progression"].is_null());
        s.press_times[1].clear();
        s.tempos.push((1300., 500.));
        assert!(focused(&s)["bpm"].is_null());
        assert!(focused(&s)["progression"].is_null());
        s.tempos.pop();
        s.game.as_mut().unwrap().events[2].offset_ms = None;
        assert!(focused(&s)["progression"].is_null());
    }

    #[test]
    fn question_aware_context_returns_ranked_section_summaries() {
        let report = source()
            .context_for_question(CoachScope::Map {}, "разбери timing", 4_000)
            .unwrap();

        assert!(report.entries.iter().any(|e| e.id.starts_with("section-")));
        assert!(report.entries.iter().any(|e| e.id == "section-0"));
        assert!(report.entries.iter().any(|e| e.id == "section-5"));
        assert!(!report.entries.iter().any(|e| e.id.starts_with("window-")));
        assert_eq!(report.contract_version, 3);
        assert_eq!(entry(&report, "circle-association").metrics["circle_count"], Some(6.));
        assert!(!report.entries.iter().any(|e| e.id == "coverage"));
        assert_eq!(entry(&report, "timing").kind,"associated_taps");
        assert!(serde_json::to_vec(&report).unwrap().len() <= 4_000);
        let repeated = source()
            .context_for_question(CoachScope::Map {}, "разбери timing", 4_000)
            .unwrap();
        assert_eq!(
            report.entries.iter().map(|e| &e.id).collect::<Vec<_>>(),
            repeated.entries.iter().map(|e| &e.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn budget_keeps_boundaries_rare_errors_and_question_priority() {
        let mut src = source();
        src.duration_ms = 200_000.;
        src.object_times = (0..200).map(|i| i as f64 * 1000.).collect();
        src.object_kinds = vec!["circle"; 200];
        src.circles.clear();
        src.limitations.clear();
        src.game = Some(GameEvidence { score: 12, combo: 11, accuracy: 0.98, mismatch: true, discrepancies:vec!["score_mismatch"],
            events: (0..200).map(|i| Outcome {
                observation: None,
                grade: if matches!(i, 20 | 161..=165) {"Miss"} else if i==111 {"Meh"} else {"Great"}.into(),
                offset_ms: (!matches!(i,20 | 161..=165)).then_some(if i==70 {105.} else {0.}),
                distance_radii: Some(if i==90 {0.9} else {0.1}),
                slider_parts: usize::from(i==150), slider_part_misses: usize::from(i==150),
                ..Outcome::default()
            }).collect() });
        for budget in [4000,8000,12000,16000] {
            for (question, best) in [("timing",70),("аим",90),("слайдер",150),("где миссы",160)] {
                let ctx=src.context_for_question(CoachScope::Map {},question,budget).unwrap();
                assert!(serde_json::to_vec(&ctx).unwrap().len()<=budget);
                let sections: Vec<_>=ctx.entries.iter().filter(|e|e.metric=="section").map(|e|e.id.clone()).collect();
                assert_eq!(sections[0],format!("section-{best}"),"{budget} {question} {sections:?}");
                for i in [0,20,110,150,160,190] {
                    assert!(sections.contains(&format!("section-{i}")),"{budget} {question} {sections:?}");
                }
                assert_eq!(entry(&ctx,"gameplay").metrics["miss"],Some(6.));
                assert_eq!(entry(&ctx,"gameplay").metrics["recorded_mismatch"],Some(1.));
                assert_eq!(entry(&ctx,"timing").metrics["count"],Some(194.));
                assert_eq!(entry(&ctx,"gameplay").metrics["judged_roots"],Some(200.));
                assert_eq!(entry(&ctx,"position").metrics["successful_roots"],Some(194.));
                assert_eq!(entry(&ctx,"circle-association").metrics["circle_count"],Some(0.));
                assert!(!serde_json::to_string(&ctx).unwrap().contains("reconstruction_fraction"));
                assert_eq!(ctx.omitted_entries,ctx.omitted_by_metric.values().sum::<usize>());
            }
        }
    }

    #[test]
    fn focused_scopes_use_native_indices_and_bounded_time() {
        let source = source();
        let object = source
            .context(CoachScope::Object { object_index: 2 })
            .unwrap();
        assert_eq!(object.selected_object_kind, Some("circle"));
        assert_eq!(
            entry(&object, "coverage").metrics["object_count"],
            Some(1.0)
        );
        assert_eq!(entry(&object, "timing").metrics["mean_ms"], Some(10.0));
        assert!(object
            .entries
            .iter()
            .all(|e| e.id != "circle-1" && e.metric != "input"));
        assert!(source
            .context(CoachScope::Object { object_index: 6 })
            .is_err());
        let pattern = source
            .context(CoachScope::Pattern {
                first_index: 1,
                last_index: 3,
            })
            .unwrap();
        assert_eq!(
            entry(&pattern, "coverage").metrics["object_count"],
            Some(3.0)
        );
        assert_eq!(
            entry(&pattern, "pattern-1-3").metrics["reconstructed_count"],
            Some(2.0)
        );
        assert!(source
            .context(CoachScope::Pattern {
                first_index: 1,
                last_index: 2
            })
            .is_err());
        let moment = source
            .context(CoachScope::Moment { time_ms: 59_000.0 })
            .unwrap();
        assert_eq!((moment.start_ms, moment.end_ms), (54_000.0, 60_000.0));
        assert!(source
            .context(CoachScope::Moment { time_ms: f64::NAN })
            .is_err());
    }

    #[test]
    fn no_reconstructed_data_leaves_timing_and_position_unknown() {
        let report = source()
            .context(CoachScope::Segment {
                start_ms: 19_000.0,
                end_ms: 21_000.0,
            })
            .unwrap();
        assert_eq!(entry(&report, "timing").metrics["count"], Some(0.0));
        assert_eq!(entry(&report, "timing").metrics["mean_ms"], None);
        assert_eq!(entry(&report, "timing").metrics["ur_ms"], None);
        assert_eq!(
            entry(&report, "position").metrics["mean_distance_radii"],
            None
        );
        let empty = source()
            .context(CoachScope::Segment {
                start_ms: 50_000.0,
                end_ms: 51_000.0,
            })
            .unwrap();
        assert_eq!(
            entry(&empty, "coverage").metrics["reconstruction_fraction"],
            None
        );
    }

    #[test]
    fn stable_import_produces_raw_input_without_reconstruction() {
        let replay = include_bytes!("../../../tests/fixtures/synthetic.osr");
        let map = include_bytes!("../../../tests/fixtures/synthetic.osu");
        let report = super::super::super::import(replay, map)
            .unwrap()
            .coach_evidence()
            .context(CoachScope::Map {})
            .unwrap();
        assert_eq!(report.status, "observations_only");
        assert_eq!(report.provenance.client, "stable");
        assert_eq!(report.provenance.reconstruction, None);
        assert_eq!(
            entry(&report, "coverage").metrics["unassessed_count"],
            Some(1.0)
        );
        assert_eq!(entry(&report, "input-k1").metrics["press_count"], Some(1.0));
        assert_eq!(entry(&report, "timing").kind, "unresolved");
        assert_eq!(entry(&report, "timing").metrics["early_count"], None);
    }

    #[test]
    fn rejects_inverted_empty_nonfinite_and_out_of_range_scopes() {
        for (start_ms, end_ms) in [
            (0.0, 0.0),
            (1.0, 0.0),
            (-1.0, 5.0),
            (0.0, 60_000.1),
            (0.0, f64::INFINITY),
            (f64::NAN, 5.0),
        ] {
            assert!(source()
                .context(CoachScope::Segment { start_ms, end_ms })
                .is_err());
        }
        assert!(serde_json::from_str::<CoachScope>(r#"{"kind":"map","frames":[]}"#).is_err());
    }

    #[test]
    fn size_and_sampling_are_bounded_and_exclude_raw_or_private_payload() {
        let mut source = source();
        let length = 100_000;
        source.duration_ms = length as f64;
        source.object_times = (0..length).map(|i| i as f64).collect();
        source.object_kinds = vec!["circle"; length];
        source.circles = (0..length)
            .map(|i| circle(i, i as f64, "reconstructed", Some(1.0)))
            .collect();
        source.patterns = (0..length - 2)
            .map(|i| PatternEvidence {
                first: i,
                last: i + 2,
                kind: "triple",
                start_ms: i as f64,
                end_ms: (i + 2) as f64,
                object_count: 3,
            })
            .collect();

        let report = source.context(CoachScope::Map {}).unwrap();
        let encoded = serde_json::to_string(&report).unwrap();
        assert!(encoded.len() <= MAX_COACH_CONTEXT_BYTES);
        assert!(
            report.entries.len() <= 8 + MAX_WINDOWS + MAX_PATTERN_EXAMPLES + MAX_CIRCLE_EXAMPLES
        );
        assert_eq!(
            report
                .entries
                .iter()
                .map(|e| &e.id)
                .collect::<BTreeSet<_>>()
                .len(),
            report.entries.len()
        );
        assert_eq!(
            entry(&report, "coverage").metrics["circle_count"],
            Some(length as f64)
        );
        assert!(
            report.omitted_entries
                >= source.circles.len() + source.patterns.len()
                    - MAX_PATTERN_EXAMPLES
                    - MAX_CIRCLE_EXAMPLES
        );
        let budgeted = source
            .context_for_question(CoachScope::Map {}, "разбери timing", 4_000)
            .unwrap();
        assert!(serde_json::to_vec(&budgeted).unwrap().len() <= 4_000);
        assert!(budgeted.entries.iter().any(|entry| entry.id == "section-0"));
        assert!(budgeted.entries.iter().any(|entry| entry.id == "section-90000"));
        assert!(budgeted.omitted_by_metric.get("section").copied().unwrap_or(0) > 0);
        for key in [
            "frames",
            "player",
            "map_title",
            "audio_filename",
            "beatmap_hash",
            "api_key",
            "judgement",
            "miss",
        ] {
            assert!(!encoded.contains(&format!("\"{key}\"")));
        }
        assert_eq!(
            encoded,
            serde_json::to_string(&source.context(CoachScope::Map {}).unwrap()).unwrap()
        );
        source.limitations.push(Box::leak(
            "é".repeat(MAX_COACH_CONTEXT_BYTES).into_boxed_str(),
        ));
        assert!(source.context(CoachScope::Map {}).is_err());
    }
}
