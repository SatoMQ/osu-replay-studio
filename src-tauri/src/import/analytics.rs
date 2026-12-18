//! Versioned, offline report built from the same validated inputs as playback.
//! The accepted subset is a partial association estimate, never a game judgement.
use super::cache::{bounded, labels};
use super::{Frame as PlaybackFrame, Object as PlaybackObject, StaticLabel, MAX_OBJECTS};
use replay_telemetry::{
    lazer::{self, Association, Candidate, Kind, NoMod, Rejection, Search},
    observed_crossings,
    patterns::{classify_patterns, PatternObject, PatternThresholds, PatternType, TempoPoint},
    timing_stats, CrossingDirection, Edge, Frame, InputAnalysis, Key, Point,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[path = "analytics/evidence.rs"]
pub(super) mod evidence;

const CANDIDATES_PER_CIRCLE: usize = 16;
const CANDIDATES_PER_REPORT: usize = 20_000;
const CROSSING_FRAMES_PER_SIDE: usize = 128;
const LOCAL_WINDOW_MAP_MS: f64 = 10_000.0;
const LOCAL_STEP_MAP_MS: f64 = 5_000.0;
const HISTOGRAM_BIN_MS: f64 = 10.0;
const MAX_HISTOGRAM_BINS: usize = 61; // ±300 real ms including rate changes

#[derive(Serialize, Deserialize)]
pub(crate) struct Report {
    pub(crate) gameplay: Option<crate::gameplay::Gameplay>,
    pub(crate) gameplay_error: Option<String>,
    contract_version: u8,
    #[serde(deserialize_with = "labels::report_status::one")]
    status: StaticLabel,
    provenance: Provenance,
    #[serde(deserialize_with = "labels::limitation::many")]
    limitations: Vec<StaticLabel>,
    coverage: Coverage,
    timing: Distribution,
    accuracy: Option<f64>,
    fingers: [Finger; 2],
    #[serde(deserialize_with = "bounded::<_, _, { MAX_OBJECTS * 2 }>")]
    local: Vec<Local>,
    #[serde(deserialize_with = "bounded::<_, _, { MAX_OBJECTS }>")]
    circles: Vec<Circle>,
    #[serde(deserialize_with = "bounded::<_, _, { MAX_OBJECTS }>")]
    patterns: Vec<Pattern>,
}

#[derive(Serialize, Deserialize)]
struct Provenance {
    #[serde(deserialize_with = "labels::client::one")]
    client: StaticLabel,
    client_version: u32,
    map_format: i32,
    clock_rate: f64,
    #[serde(deserialize_with = "labels::reconstruction::optional")]
    reconstruction: Option<StaticLabel>,
    interpolated: bool,
    #[serde(deserialize_with = "labels::pattern_model::optional")]
    pattern_model: Option<StaticLabel>,
    pattern_thresholds: Option<Thresholds>,
}

#[derive(Default, Serialize, Deserialize)]
struct Coverage {
    frame_count: usize,
    first_frame_ms: Option<f64>,
    last_frame_ms: Option<f64>,
    circle_count: usize,
    reconstructed: usize,
    ambiguous: usize,
    unmatched: usize,
    unassessed: usize,
}

#[derive(Serialize, Deserialize)]
struct Timing {
    count: usize,
    mean_ms: Option<f64>,
    ur_ms: Option<f64>,
}

impl Timing {
    fn new(offsets: &[f64]) -> Self {
        let stats = timing_stats(offsets);
        Self {
            count: offsets.len(),
            mean_ms: stats.map(|s| s.mean_ms),
            ur_ms: stats.and_then(|s| s.ur_ms),
        }
    }
}

#[derive(Deserialize)]
struct Distribution {
    timing: Timing,
    #[serde(deserialize_with = "bounded::<_, _, { MAX_HISTOGRAM_BINS }>")]
    histogram: Vec<Bin>,
}

#[derive(Serialize, Deserialize)]
struct Bin {
    start_ms: f64,
    end_ms: f64,
    count: usize,
}

#[derive(Serialize, Deserialize)]
struct Finger {
    #[serde(deserialize_with = "labels::finger::one")]
    key: StaticLabel,
    press_count: usize,
    hold_count: usize,
    mean_hold_ms: Option<f64>,
    timing: Timing,
}

#[derive(Deserialize)]
struct Local {
    start_ms: f64,
    end_ms: f64,
    circle_count: usize,
    timing: Timing,
    accuracy: Option<f64>,
}

// Keep the existing flattened JSON IPC contract. The private binary format
// uses ordinary positional fields, with no self-describing/flattened maps.
impl Serialize for Distribution {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            #[serde(flatten)]
            timing: &'a Timing,
            histogram: &'a [Bin],
        }
        if serializer.is_human_readable() {
            Wire {
                timing: &self.timing,
                histogram: &self.histogram,
            }
            .serialize(serializer)
        } else {
            (&self.timing, &self.histogram).serialize(serializer)
        }
    }
}

impl Serialize for Local {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            start_ms: f64,
            end_ms: f64,
            circle_count: usize,
            #[serde(flatten)]
            timing: &'a Timing,
            accuracy: Option<f64>,
        }
        if serializer.is_human_readable() {
            Wire {
                start_ms: self.start_ms,
                end_ms: self.end_ms,
                circle_count: self.circle_count,
                timing: &self.timing,
                accuracy: self.accuracy,
            }
            .serialize(serializer)
        } else {
            (
                self.start_ms,
                self.end_ms,
                self.circle_count,
                &self.timing,
                self.accuracy,
            )
                .serialize(serializer)
        }
    }
}

#[path = "analytics/cache_validation.rs"]
mod cache_validation;

#[derive(Serialize, Deserialize)]
struct Pattern {
    #[serde(deserialize_with = "labels::pattern::one")]
    pattern_type: StaticLabel,
    start_index: usize,
    end_index: usize,
    start_time_ms: f64,
    end_time_ms: f64,
    object_count: usize,
}

#[derive(Serialize, Deserialize)]
struct Thresholds {
    max_series_interval_beats: f64,
    series_interval_tolerance_beats: f64,
    stream_min_objects: usize,
    max_jump_interval_beats: f64,
    min_jump_spacing: f64,
}

impl From<PatternThresholds> for Thresholds {
    fn from(p: PatternThresholds) -> Self {
        Self {
            max_series_interval_beats: p.max_series_interval_beats,
            series_interval_tolerance_beats: p.series_interval_tolerance_beats,
            stream_min_objects: p.stream_min_objects,
            max_jump_interval_beats: p.max_jump_interval_beats,
            min_jump_spacing: p.min_jump_spacing,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Position {
    x: f64,
    y: f64,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Tap {
    frame_index: usize,
    time_ms: f64,
    x: f64,
    y: f64,
    offset_map_ms: f64,
    offset_ms: f64,
    dx_radii: f64,
    dy_radii: f64,
    distance_radii: f64,
    #[serde(deserialize_with = "labels::action::one")]
    action: StaticLabel,
}

#[derive(Serialize, Deserialize)]
struct CrossingBracket {
    from_frame: usize,
    to_frame: usize,
    from_ms: f64,
    to_ms: f64,
}

#[derive(Serialize, Deserialize)]
struct Circle {
    object_index: usize,
    time_ms: f64,
    #[serde(deserialize_with = "labels::circle_status::one")]
    status: StaticLabel,
    #[serde(deserialize_with = "labels::reason::optional")]
    reason: Option<StaticLabel>,
    center: Option<Position>,
    radius: Option<f64>,
    window_map_ms: Option<f64>,
    in_window_count: Option<usize>,
    outside_radius_count: Option<usize>,
    candidate_count: Option<usize>,
    candidates_truncated: bool,
    #[serde(deserialize_with = "bounded::<_, _, { CANDIDATES_PER_CIRCLE }>")]
    candidates: Vec<Tap>,
    tap: Option<Tap>,
    entry: Option<CrossingBracket>,
    exit: Option<CrossingBracket>,
    judgement: Option<()>,
}

#[derive(Clone, Copy)]
pub(super) struct Context {
    pub client_version: u32,
    pub is_lazer: bool,
    pub no_mod: bool,
    pub clock_rate: f64,
    pub effective_cs: f32,
    pub rules: NoMod,
}

#[cfg(feature = "e2e-tests")]
pub(crate) static ANALYSIS_RUNS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Build exactly once per import. A failed or unsupported reconstruction must
/// not suppress raw observations or prevent playback.
pub(super) fn analyze(
    frames: &[Frame],
    objects: &[lazer::Object],
    tempo_points: &[TempoPoint],
    input: &InputAnalysis,
    context: Context,
) -> Report {
    #[cfg(feature = "e2e-tests")]
    ANALYSIS_RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let reconstruction = if !context.is_lazer {
        Err("stable_rules_unvalidated")
    } else if !context.no_mod {
        Err("modded_lazer_observations_only")
    } else if context.rules.map_format < 6 {
        Err("old_map_format")
    } else {
        lazer::reconstruct(frames, objects, context.rules).map_err(|error| match error {
            lazer::Error::InvalidSettings => "invalid_settings",
            lazer::Error::InvalidObjects => "invalid_objects",
            lazer::Error::InvalidFrames => "invalid_frames",
            lazer::Error::WorkLimit => "work_limit",
        })
    };
    let mut limitations = vec![
        "recorded_input_bits_not_physical_keys",
        "game_judgements_unavailable",
        "slider_and_spinner_judgements_unavailable",
    ];
    if let Err(reason) = reconstruction {
        limitations.push(reason);
    } else {
        limitations.extend([
            "partial_circle_association",
            "integer_replay_time_and_drawable_dispatch",
            "no_candidate_is_not_a_miss",
            "timing_uses_accepted_subset_only",
            "crossings_bracketed_by_nearby_recorded_frames",
        ]);
    }

    let mut coverage = Coverage {
        frame_count: frames.len(),
        first_frame_ms: frames.first().map(|f| f.time_ms),
        last_frame_ms: frames.last().map(|f| f.time_ms),
        ..Coverage::default()
    };
    let mut candidate_budget = CANDIDATES_PER_REPORT;
    let mut circles = Vec::new();
    for (object_index, object) in objects.iter().enumerate() {
        if object.kind != Kind::Circle {
            continue;
        }
        let mut circle = Circle {
            object_index,
            time_ms: object.time_ms,
            status: "unassessed",
            reason: None,
            center: None,
            radius: None,
            window_map_ms: None,
            in_window_count: None,
            outside_radius_count: None,
            candidate_count: None,
            candidates_truncated: false,
            candidates: Vec::new(),
            tap: None,
            entry: None,
            exit: None,
            judgement: None,
        };
        match &reconstruction {
            Err(reason) => {
                coverage.unassessed += 1;
                circle.reason = Some(reason);
            }
            Ok((search, associations)) => {
                let center = search.geometry[object_index].center;
                let counts = &search.counts[object_index];
                circle.center = Some(Position {
                    x: center.x,
                    y: center.y,
                });
                circle.radius = Some(search.radius);
                circle.window_map_ms = Some(search.meh_window_ms);
                circle.in_window_count = Some(counts.in_window_pairs);
                circle.outside_radius_count = Some(counts.outside_radius_pairs);
                circle.candidate_count = Some(counts.inside_radius_pairs);
                let tap = |candidate| to_tap(candidate, frames, search, center, context.clock_rate);
                let take = CANDIDATES_PER_CIRCLE.min(candidate_budget);
                circle.candidates = search.candidates[object_index]
                    .iter()
                    .take(take)
                    .copied()
                    .map(tap)
                    .collect();
                candidate_budget -= circle.candidates.len();
                circle.candidates_truncated = circle.candidates.len() < counts.inside_radius_pairs;
                match associations[object_index] {
                    Association::Reconstructed(accepted) => {
                        coverage.reconstructed += 1;
                        circle.status = "reconstructed";
                        circle.tap = Some(tap(accepted));
                        (circle.entry, circle.exit) = crossing_brackets(
                            frames,
                            accepted.frame_index,
                            object.time_ms,
                            search.meh_window_ms,
                            center,
                            search.radius,
                        );
                    }
                    Association::Unresolved(reason) => {
                        // The core can still prove an association before the
                        // last exported frame. In its absence, an unfinished
                        // observation window cannot prove absence of a candidate.
                        let reason = if frames
                            .last()
                            .is_none_or(|f| f.time_ms < object.time_ms + search.meh_window_ms)
                        {
                            Rejection::IncompleteInput
                        } else {
                            reason
                        };
                        circle.reason = Some(rejection_code(reason));
                        circle.status = match reason {
                            Rejection::NoActionInWindow | Rejection::OutsideRadius => {
                                coverage.unmatched += 1;
                                "unmatched"
                            }
                            Rejection::IncompleteInput | Rejection::UnsupportedObject => {
                                coverage.unassessed += 1;
                                "unassessed"
                            }
                            _ => {
                                coverage.ambiguous += 1;
                                "ambiguous"
                            }
                        };
                    }
                }
            }
        }
        circles.push(circle);
    }
    coverage.circle_count = circles.len();
    if circles.iter().any(|c| c.candidates_truncated) {
        limitations.push("candidate_details_truncated");
    }

    let thresholds = PatternThresholds {
        max_series_interval_beats: 0.34,
        series_interval_tolerance_beats: 0.04,
        stream_min_objects: 8,
        max_jump_interval_beats: 2.0,
        min_jump_spacing: 6.0 * (54.4 - 4.48 * f64::from(context.effective_cs)),
    };
    let classified = map_patterns(objects, tempo_points, context.clock_rate, thresholds);
    if classified.is_some() {
        limitations.push("patterns_heuristic_unstacked_circle_runs");
    } else {
        limitations.push("pattern_context_unavailable");
    }
    let timing = circles
        .iter()
        .filter_map(|c| c.tap.map(|t| t.offset_ms))
        .collect::<Vec<_>>();
    Report {
        gameplay: None,
        gameplay_error: None,
        contract_version: 1,
        status: if reconstruction.is_ok() {
            "partial"
        } else {
            "observations_only"
        },
        provenance: Provenance {
            client: if context.is_lazer { "lazer" } else { "stable" },
            client_version: context.client_version,
            map_format: context.rules.map_format,
            clock_rate: context.clock_rate,
            reconstruction: reconstruction
                .is_ok()
                .then_some("lazer_no_mod_sequential_v1"),
            interpolated: false,
            pattern_model: classified
                .is_some()
                .then_some("unstacked_circle_run_heuristic_v1"),
            pattern_thresholds: classified.is_some().then(|| thresholds.into()),
        },
        limitations,
        coverage,
        timing: Distribution {
            timing: Timing::new(&timing),
            histogram: histogram(&timing),
        },
        accuracy: None,
        fingers: [(Key::K1, "K1", 4), (Key::K2, "K2", 8)].map(|(key, name, mask)| {
            finger(input, &circles, frames, key, name, mask, context.clock_rate)
        }),
        local: local_timing(&circles, |circle| circle.tap.map(|tap| tap.offset_ms)),
        circles,
        patterns: classified.unwrap_or_default(),
    }
}

impl Report {
    pub(super) fn attach(&mut self, game: crate::gameplay::Gameplay) {
        let run = &game.reconstructed;
        let offsets: Vec<_> = run
            .objects
            .iter()
            .filter_map(|o| o.time_offset)
            .map(|ms| ms / self.provenance.clock_rate)
            .collect();
        self.timing = Distribution {
            timing: Timing::new(&offsets),
            histogram: histogram(&offsets),
        };
        self.local = local_timing(&self.circles, |circle| {
            run.objects[circle.object_index]
                .time_offset
                .map(|v| v / self.provenance.clock_rate)
        });
        self.accuracy = Some(run.accuracy * 100.0);
        self.limitations.retain(|l| {
            !matches!(
                *l,
                "game_judgements_unavailable"
                    | "slider_and_spinner_judgements_unavailable"
                    | "timing_uses_accepted_subset_only"
            )
        });
        self.gameplay = Some(game);
    }
}

fn rejection_code(reason: Rejection) -> &'static str {
    match reason {
        Rejection::UnsupportedObject => "unsupported_object",
        Rejection::IncompleteInput => "incomplete_input",
        Rejection::NoActionInWindow => "no_action_in_window",
        Rejection::OutsideRadius => "outside_radius",
        Rejection::MultipleActions => "multiple_actions",
        Rejection::SameTimestamp => "same_timestamp",
        Rejection::WindowBoundary => "window_boundary",
        Rejection::CompetingReceptor => "competing_receptor",
        Rejection::PriorEarlyAttempt => "prior_early_attempt",
        Rejection::PreviousHeadNotStarted => "previous_head_not_started",
        Rejection::PossibleEarlierForceMiss => "possible_earlier_force_miss",
    }
}

fn to_tap(
    candidate: Candidate,
    frames: &[Frame],
    search: &Search,
    center: Point,
    rate: f64,
) -> Tap {
    let frame_index = candidate.frame_index;
    let frame = frames[frame_index];
    // Candidates are generated exclusively from the sorted action list.
    let action_index = search
        .actions
        .binary_search_by_key(&frame_index, |a| a.frame_index)
        .expect("candidate must reference a recorded logical edge");
    Tap {
        frame_index,
        time_ms: frame.time_ms,
        x: frame.x,
        y: frame.y,
        offset_map_ms: candidate.offset_ms,
        offset_ms: candidate.offset_ms / rate,
        dx_radii: (frame.x - center.x) / search.radius,
        dy_radii: (frame.y - center.y) / search.radius,
        distance_radii: candidate.distance / search.radius,
        action: match search.actions[action_index].rising {
            1 => "left",
            2 => "right",
            _ => "both",
        },
    }
}

fn crossing_brackets(
    frames: &[Frame],
    tap_index: usize,
    time_ms: f64,
    window_map_ms: f64,
    center: Point,
    radius: f64,
) -> (Option<CrossingBracket>, Option<CrossingBracket>) {
    let start = frames
        .partition_point(|f| f.time_ms < time_ms - window_map_ms)
        .max(tap_index.saturating_sub(CROSSING_FRAMES_PER_SIDE));
    let end = frames
        .partition_point(|f| f.time_ms <= time_ms + window_map_ms)
        .min(tap_index + CROSSING_FRAMES_PER_SIDE + 1);
    let Some(crossings) = frames
        .get(start..end)
        .and_then(|nearby| observed_crossings(nearby, center, radius))
    else {
        return (None, None);
    };
    let bracket = |from_frame, to_frame| CrossingBracket {
        from_frame,
        to_frame,
        from_ms: frames[from_frame].time_ms,
        to_ms: frames[to_frame].time_ms,
    };
    let mut entry = None;
    let mut exit = None;
    for crossing in crossings {
        let (from, to) = (crossing.from_frame + start, crossing.to_frame + start);
        match crossing.direction {
            CrossingDirection::Enter if to <= tap_index => entry = Some(bracket(from, to)),
            CrossingDirection::Exit if from >= tap_index => {
                exit = Some(bracket(from, to));
                break;
            }
            _ => {}
        }
    }
    (entry, exit)
}

fn finger(
    input: &InputAnalysis,
    circles: &[Circle],
    frames: &[Frame],
    key: Key,
    name: &'static str,
    mask: u32,
    rate: f64,
) -> Finger {
    let press_count = input
        .events
        .iter()
        .filter(|e| e.key == key && e.edge == Edge::Press)
        .count();
    let (hold_count, duration_sum) = input
        .holds
        .iter()
        .filter(|h| h.key == key)
        .fold((0, 0.0), |(n, sum), h| (n + 1, sum + h.duration_ms));
    let timing: Vec<_> = circles
        .iter()
        .filter_map(|c| c.tap)
        .filter(|t| {
            t.frame_index > 0
                && frames[t.frame_index].keys & !frames[t.frame_index - 1].keys & mask != 0
        })
        .map(|t| t.offset_ms)
        .collect();
    Finger {
        key: name,
        press_count,
        hold_count,
        mean_hold_ms: (hold_count > 0).then(|| duration_sum / hold_count as f64 / rate),
        timing: Timing::new(&timing),
    }
}

fn histogram(offsets: &[f64]) -> Vec<Bin> {
    let index = |ms: f64| (ms / HISTOGRAM_BIN_MS + 0.5).floor() as i32;
    let Some(extent) = offsets.iter().map(|&ms| index(ms).abs()).max() else {
        return Vec::new();
    };
    let mut bins: Vec<_> = (-extent..=extent)
        .map(|i| {
            let center = f64::from(i) * HISTOGRAM_BIN_MS;
            Bin {
                start_ms: center - HISTOGRAM_BIN_MS / 2.0,
                end_ms: center + HISTOGRAM_BIN_MS / 2.0,
                count: 0,
            }
        })
        .collect();
    for &offset in offsets {
        bins[(index(offset) + extent) as usize].count += 1;
    }
    bins
}

fn local_timing(circles: &[Circle], hit_error: impl Fn(&Circle) -> Option<f64>) -> Vec<Local> {
    // Every object enters exactly two windows. Do not iterate over empty spans
    // of the map (the interval between consecutive objects is unbounded).
    let mut windows = BTreeMap::<i64, (usize, Vec<f64>)>::new();
    for circle in circles {
        let step = (circle.time_ms / LOCAL_STEP_MAP_MS).floor() as i64;
        for index in [step.saturating_sub(1), step] {
            let (count, offsets) = windows.entry(index).or_default();
            *count += 1;
            offsets.extend(hit_error(circle));
        }
    }
    windows
        .into_iter()
        .map(|(index, (circle_count, offsets))| {
            let start_ms = index as f64 * LOCAL_STEP_MAP_MS;
            Local {
                start_ms,
                end_ms: start_ms + LOCAL_WINDOW_MAP_MS,
                circle_count,
                timing: Timing::new(&offsets),
                accuracy: None,
            }
        })
        .collect()
}

fn map_patterns(
    objects: &[lazer::Object],
    tempo_points: &[TempoPoint],
    clock_rate: f64,
    thresholds: PatternThresholds,
) -> Option<Vec<Pattern>> {
    if tempo_points.is_empty()
        || tempo_points.iter().any(|t| {
            !t.time_ms.is_finite() || !t.beat_length_ms.is_finite() || t.beat_length_ms <= 0.0
        })
        || tempo_points.windows(2).any(|p| p[0].time_ms > p[1].time_ms)
    {
        return None;
    }
    let mut patterns = Vec::new();
    let mut start = 0;
    while start < objects.len() {
        let end = start
            + objects[start..]
                .iter()
                .take_while(|o| o.kind == Kind::Circle)
                .count();
        if start == end {
            start += 1; // Never classify a sequence across a slider or spinner.
            continue;
        }
        let run: Vec<_> = objects[start..end]
            .iter()
            .map(|o| PatternObject {
                time_ms: o.time_ms,
                position: Some(replay_telemetry::patterns::Position {
                    x: o.head.x,
                    y: o.head.y,
                }),
            })
            .collect();
        // Include the active tempo at the start of this run and only relevant
        // subsequent changes, rather than rescanning the entire map per run.
        let first = tempo_points
            .partition_point(|t| t.time_ms <= run[0].time_ms)
            .saturating_sub(1);
        let last = tempo_points.partition_point(|t| t.time_ms <= run[run.len() - 1].time_ms);
        let classification =
            classify_patterns(&run, tempo_points.get(first..last)?, clock_rate, thresholds).ok()?;
        patterns.extend(classification.segments.into_iter().map(|s| Pattern {
            pattern_type: match s.pattern_type {
                PatternType::Unknown => "unknown",
                PatternType::Double => "double",
                PatternType::Triple => "triple",
                PatternType::Burst => "burst",
                PatternType::Stream => "stream",
                PatternType::Jump => "jump",
            },
            start_index: start + s.start_index,
            end_index: start + s.end_index,
            start_time_ms: s.start_time_ms,
            end_time_ms: s.end_time_ms,
            object_count: s.object_count,
        }));
        start = end;
    }
    Some(patterns)
}

#[cfg(test)]
mod tests {
    use super::*;
    use replay_telemetry::{analyze_input, lazer::Object};

    fn frame(time_ms: f64, x: f64, keys: u32) -> Frame {
        Frame {
            time_ms,
            x,
            y: 0.0,
            keys,
        }
    }

    fn circle(time_ms: f64, x: f64) -> Object {
        let head = Point { x, y: 0.0 };
        Object {
            kind: Kind::Circle,
            time_ms,
            end_ms: time_ms,
            head,
            tail: head,
        }
    }

    fn context() -> Context {
        Context {
            client_version: 30_000_001,
            is_lazer: true,
            no_mod: true,
            clock_rate: 1.0,
            effective_cs: 5.0,
            rules: NoMod {
                map_format: 14,
                cs: 5.0,
                ar: 5.0,
                od: 5.0,
                stack_leniency: 0.7,
            },
        }
    }

    fn report(frames: &[Frame], objects: &[Object], context: Context) -> Report {
        analyze(
            frames,
            objects,
            &[TempoPoint {
                time_ms: 0.0,
                beat_length_ms: 500.0,
            }],
            &analyze_input(frames).unwrap(),
            context,
        )
    }

    #[test]
    fn accepted_offsets_raw_evidence_and_clock_anchored_windows() {
        let frames = [
            frame(0.0, 60.0, 0),
            frame(1975.0, 40.0, 0),
            frame(1980.0, 5.0, 5),
            frame(2010.0, 60.0, 0),
            frame(6020.0, 100.0, 2),
            frame(6030.0, 100.0, 0),
        ];
        let report = report(
            &frames,
            &[circle(2000.0, 0.0), circle(6000.0, 100.0)],
            context(),
        );
        assert_eq!(report.status, "partial");
        assert_eq!(report.coverage.reconstructed, 2);
        assert!(report.accuracy.is_none());
        assert_eq!(report.timing.timing.count, 2);
        assert_eq!(report.timing.timing.mean_ms, Some(0.0));
        assert_eq!(report.timing.timing.ur_ms, Some(200.0));
        assert_eq!(
            report
                .timing
                .histogram
                .iter()
                .map(|b| b.count)
                .sum::<usize>(),
            2
        );
        assert_eq!(report.timing.histogram[0].start_ms, -25.0);
        assert_eq!(report.timing.histogram[4].end_ms, 25.0);
        assert_eq!(
            report
                .local
                .iter()
                .map(|w| (w.start_ms, w.circle_count, w.timing.count, w.timing.ur_ms))
                .collect::<Vec<_>>(),
            vec![
                (-5000.0, 1, 1, None),
                (0.0, 2, 2, Some(200.0)),
                (5000.0, 1, 1, None)
            ]
        );
        assert!(report.local.iter().all(|l| l.accuracy.is_none()));

        let first = &report.circles[0];
        let tap = first.tap.unwrap();
        assert_eq!(
            (
                tap.action,
                tap.frame_index,
                tap.offset_map_ms,
                tap.offset_ms
            ),
            ("left", 2, -20.0, -20.0)
        );
        assert_eq!((tap.x, tap.y), (5.0, 0.0));
        assert_eq!(tap.dx_radii, 5.0 / first.radius.unwrap());
        assert_eq!(tap.distance_radii, tap.dx_radii);
        assert_eq!(
            first.entry.as_ref().map(|c| (c.from_frame, c.to_frame)),
            Some((1, 2))
        );
        assert_eq!(
            first.exit.as_ref().map(|c| (c.from_frame, c.to_frame)),
            Some((2, 3))
        );
        assert!(report.circles.iter().all(|c| c.judgement.is_none()));
        assert_eq!(report.fingers[0].press_count, 1);
        assert_eq!(report.fingers[0].hold_count, 1);
        assert_eq!(report.fingers[0].mean_hold_ms, Some(30.0));
        assert_eq!(report.fingers[0].timing.mean_ms, Some(-20.0));
        assert_eq!(report.fingers[1].press_count, 0);
        assert!(report.fingers[1].timing.mean_ms.is_none()); // M2 is not a recorded K2 bit.
    }

    #[test]
    fn no_pair_ambiguous_pair_and_missing_coverage_are_distinct() {
        let frames = [
            frame(0.0, 0.0, 0),
            frame(2000.0, 0.0, 5 | 10),
            frame(3300.0, 0.0, 0),
        ];
        let report = report(
            &frames,
            &[
                circle(2000.0, 0.0),
                circle(2800.0, 100.0),
                circle(4400.0, 100.0),
            ],
            context(),
        );
        assert_eq!(
            (
                report.coverage.ambiguous,
                report.coverage.unmatched,
                report.coverage.unassessed
            ),
            (1, 1, 1)
        );
        assert_eq!(report.circles[0].candidates[0].action, "both");
        assert_eq!(report.circles[0].reason, Some("same_timestamp"));
        assert_eq!(report.circles[1].reason, Some("no_action_in_window"));
        assert_eq!(report.circles[2].reason, Some("incomplete_input"));
        assert!(report
            .circles
            .iter()
            .all(|c| c.tap.is_none() && c.judgement.is_none()));
        assert_eq!(report.timing.timing.count, 0);
        assert!(report.timing.histogram.is_empty());
    }

    #[test]
    fn candidate_cap_preserves_total_and_accepted_source() {
        let mut frames = vec![frame(0.0, 0.0, 0)];
        for i in 0..20 {
            let time = 1940.0 + 5.0 * f64::from(i);
            frames.extend([frame(time, 0.0, 1), frame(time + 1.0, 0.0, 0)]);
        }
        let report = report(&frames, &[circle(2000.0, 0.0)], context());
        let circle = &report.circles[0];
        assert_eq!(circle.candidate_count, Some(20));
        assert_eq!(circle.candidates.len(), CANDIDATES_PER_CIRCLE);
        assert!(circle.candidates_truncated);
        assert!(report.limitations.contains(&"candidate_details_truncated"));
        assert_eq!(circle.tap.unwrap().frame_index, 1);
    }

    #[test]
    fn stable_playback_keeps_raw_holds_without_applying_lazer_rules() {
        let frames = [
            frame(0., 0., 4),
            frame(100., 0., 0),
            frame(120., 0., 4),
            frame(150., 0., 0),
            frame(160., 0., 4),
        ];
        let data = report(
            &frames,
            &[circle(2000.0, 0.0)],
            Context {
                is_lazer: false,
                clock_rate: 1.5,
                ..context()
            },
        );
        assert_eq!(data.status, "observations_only");
        assert_eq!(data.coverage.unassessed, 1);
        assert!(data.provenance.reconstruction.is_none());
        assert_eq!(data.circles[0].reason, Some("stable_rules_unvalidated"));
        assert!(data.circles[0].candidate_count.is_none());
        assert!(data.circles[0].radius.is_none());
        assert_eq!(data.fingers[0].press_count, 2);
        assert_eq!(data.fingers[0].hold_count, 1);
        assert_eq!(data.fingers[0].mean_hold_ms, Some(20.0));
        assert!(data.fingers[0].timing.mean_ms.is_none());
        assert!(data.fingers[1].mean_hold_ms.is_none());
    }

    #[test]
    fn map_pattern_indices_reference_playback_and_do_not_skip_sliders() {
        let mut slider = circle(2125.0, 200.0);
        slider.kind = Kind::Slider;
        slider.end_ms = 2200.0;
        let objects = [
            circle(2000.0, 0.0),
            slider,
            circle(2250.0, 25.0),
            circle(2375.0, 35.0),
        ];
        let data = report(&[frame(0.0, 0.0, 0)], &objects, context());
        assert_eq!(
            data.circles
                .iter()
                .map(|c| c.object_index)
                .collect::<Vec<_>>(),
            vec![0, 2, 3]
        );
        assert_eq!(
            data.patterns
                .iter()
                .map(|p| (p.pattern_type, p.start_index, p.end_index))
                .collect::<Vec<_>>(),
            vec![("unknown", 0, 0), ("double", 2, 3)]
        );
        assert!(data
            .limitations
            .contains(&"patterns_heuristic_unstacked_circle_runs"));
    }

    #[test]
    fn real_import_adapter_preserves_stable_playback_and_includes_report() {
        let replay = include_bytes!("../../tests/fixtures/synthetic.osr");
        let map = include_bytes!("../../tests/fixtures/synthetic.osu");
        let data = super::super::import(replay, map).unwrap();
        assert_eq!(data.contract_version, 2);
        assert_eq!(data.analytics.contract_version, 1);
        assert_eq!(data.analytics.provenance.client, "stable");
        assert_eq!(data.analytics.coverage.frame_count, data.frames.len());
        assert_eq!(data.analytics.circles.len(), 1);
        assert_eq!(data.analytics.circles[0].time_ms, data.objects[0].time_ms);
        assert_eq!(data.analytics.fingers[0].press_count, 1);
    }

    #[test]
    fn no_mod_lazer_import_uses_original_frames_and_requires_score_context() {
        use rosu_replay::{
            LazerScoreInfo, LazerScoreInfoStatistics, Replay, ReplayEvent, ReplayEventOsu,
        };
        let bytes = include_bytes!("../../tests/fixtures/synthetic.osr");
        let map = include_bytes!("../../tests/fixtures/synthetic.osu");
        let mut replay = Replay::from_bytes(bytes).unwrap();
        replay.game_version = Replay::FIRST_LAZER_VERSION + 1;
        let sample = |delta, keys| {
            ReplayEvent::Osu(ReplayEventOsu {
                time_delta: delta,
                x: 256.0,
                y: 192.0,
                keys: rosu_replay::Key(keys),
            })
        };
        replay.replay_data = vec![sample(-1000, 0), sample(1990, 4), sample(35, 0)];
        assert!(super::super::import(&replay.pack().unwrap(), map).is_err());
        let no_stats = LazerScoreInfoStatistics {
            miss: None,
            meh: None,
            ok: None,
            great: None,
            large_tick_hit: None,
            ignore_miss: None,
            ignore_hit: None,
            slider_tail_hit: None,
        };
        replay.lazer_score_info = Some(LazerScoreInfo {
            client_version: "synthetic".into(),
            online_id: -1,
            user_id: None,
            rank: "D".into(),
            mods: Default::default(),
            statistics: no_stats.clone(),
            maximum_statistics: no_stats,
            total_score_without_mods: None,
            pauses: None,
        });
        let data = super::super::import(&replay.pack().unwrap(), map).unwrap();
        let tap = data.analytics.circles[0].tap.unwrap();
        assert_eq!(data.analytics.provenance.client, "lazer");
        assert_eq!(data.analytics.coverage.reconstructed, 1);
        assert_eq!(tap.time_ms, 990.0);
        assert_eq!(tap.offset_map_ms, -10.0);
        assert_eq!(tap.frame_index, 1);
        assert_eq!(data.analytics.timing.timing.ur_ms, None);
        assert!(data.analytics.circles[0].judgement.is_none());

        // A two-circle stack uses the same center in the analysis and playback DTO.
        let stacked_map = String::from_utf8(map.to_vec()).unwrap().replace(
            "128,128,2000,2,0,L|268:128,1,140",
            "256,192,1100,1,0,0:0:0:0:",
        );
        replay.beatmap_hash = format!("{:x}", md5::compute(stacked_map.as_bytes()));
        let stacked = super::super::import(&replay.pack().unwrap(), stacked_map.as_bytes()).unwrap();
        let center = stacked.analytics.circles[0].center.unwrap();
        assert_eq!(f64::from(stacked.objects[0].x), center.x);
        assert_eq!(f64::from(stacked.objects[0].y), center.y);
        assert!(center.x < 256.0 && center.y < 192.0);
        assert_eq!(stacked.objects[1].x, 256.0);
    }
}
