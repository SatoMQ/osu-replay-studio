//! Local diagnostic: no UI, no network, no player name in output.
use replay_telemetry::{
    analyze_input,
    lazer::{self, Association, Kind, NoMod, Object, Rejection},
    patterns::{classify_patterns, PatternObject, PatternThresholds, Position, TempoPoint},
    Edge, Frame, Point,
};
use std::{collections::BTreeMap, env, fs, process};
// Shared desktop modules also contain entry points unused by this offline CLI.
#[allow(dead_code)]
#[path = "../../../src-tauri/src/gameplay.rs"]
mod gameplay;
#[allow(dead_code)]
#[path = "../../../src-tauri/src/persistence.rs"]
mod replay_library;
use import as importer;
#[allow(dead_code)]
mod import {
    include!("../../../src-tauri/src/import.rs");
    pub fn context(
        replay: &[u8],
        map: &[u8],
        scope: CoachScope,
    ) -> Result<CoachContext, String> {
        import(replay, map)?.coach_evidence().context(scope)
    }

    pub fn to_json(replay: &[u8], map: &[u8]) -> Result<serde_json::Value, String> {
        serde_json::to_value(import(replay, map)?).map_err(|e| e.to_string())
    }
}
fn run() -> Result<(), String> {
    let args: Vec<_> = env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "--coach-context") {
        let (replay, map, scope) = match &args[2..] {
            [replay, map] => (replay, map, importer::CoachScope::Map {}),
            [replay, map, start, end] => (
                replay,
                map,
                importer::CoachScope::Segment {
                    start_ms: start.parse().map_err(|_| "invalid segment start (map ms)")?,
                    end_ms: end.parse().map_err(|_| "invalid segment end (map ms)")?,
                },
            ),
            _ => return Err(
                "usage: replay-diagnostic --coach-context replay.osr beatmap.osu [start_ms end_ms]"
                    .into(),
            ),
        };
        let replay = fs::read(replay).map_err(|e| e.to_string())?;
        let map = fs::read(map).map_err(|e| e.to_string())?;
        let encoded = serde_json::to_string(&importer::context(&replay, &map, scope)?)
            .map_err(|e| e.to_string())?;
        assert!(encoded.len() <= importer::MAX_COACH_CONTEXT_BYTES);
        println!("{encoded}");
        return Ok(());
    }
    if args.len() != 3 && args.len() != 8 {
        return Err("usage: replay-diagnostic replay.osr beatmap.osu [max_series_beats tolerance_beats stream_min_objects max_jump_beats min_jump_spacing]".into());
    }
    let replay = fs::read(&args[1]).map_err(|e| e.to_string())?;
    let map = fs::read(&args[2]).map_err(|e| e.to_string())?;
    let data = importer::to_json(&replay, &map)?;
    let parsed = rosu_map::Beatmap::from_bytes(&map).map_err(|e| e.to_string())?;
    let frame_json = data["frames"].as_array().ok_or("missing frames")?;
    let frames: Vec<_> = frame_json
        .iter()
        .map(|f| Frame {
            time_ms: f["time_ms"].as_f64().unwrap_or(f64::NAN),
            x: f["x"].as_f64().unwrap_or(f64::NAN),
            y: f["y"].as_f64().unwrap_or(f64::NAN),
            keys: f["keys"].as_u64().unwrap_or_default() as u32,
        })
        .collect();
    let input = analyze_input(&frames).ok_or("invalid frames")?;
    let presses = input
        .events
        .iter()
        .filter(|e| e.edge == Edge::Press)
        .count();
    let rate = data["clock_rate"].as_f64().ok_or("missing clock rate")?;
    let radius = 54.4 - 4.48 * data["circle_size"].as_f64().ok_or("missing circle size")?;
    let parse = |i: usize| {
        args[i]
            .parse::<f64>()
            .map_err(|_| "invalid threshold".to_string())
    };
    // These are illustrative research thresholds, not universal osu! definitions.
    let thresholds = if args.len() == 8 {
        PatternThresholds {
            max_series_interval_beats: parse(3)?,
            series_interval_tolerance_beats: parse(4)?,
            stream_min_objects: args[5].parse().map_err(|_| "invalid stream count")?,
            max_jump_interval_beats: parse(6)?,
            min_jump_spacing: parse(7)?,
        }
    } else {
        PatternThresholds {
            max_series_interval_beats: 0.34,
            series_interval_tolerance_beats: 0.04,
            stream_min_objects: 8,
            max_jump_interval_beats: 2.0,
            min_jump_spacing: 6.0 * radius,
        }
    };
    let tempos: Vec<_> = parsed
        .control_points
        .timing_points
        .iter()
        .map(|p| TempoPoint {
            time_ms: p.time,
            beat_length_ms: p.beat_len,
        })
        .collect();
    let objects = data["objects"].as_array().ok_or("missing objects")?;
    let mut counts = BTreeMap::<String, usize>::new();
    let mut transitions = 0;
    let mut circle_run = Vec::new();
    let mut runs = Vec::new();
    for o in objects {
        if o["kind"] == "circle" {
            circle_run.push(PatternObject {
                time_ms: o["time_ms"].as_f64().ok_or("missing object time")?,
                position: Some(Position {
                    x: o["x"].as_f64().ok_or("missing x")?,
                    y: o["y"].as_f64().ok_or("missing y")?,
                }),
            });
        } else if !circle_run.is_empty() {
            runs.push(std::mem::take(&mut circle_run));
        }
    }
    if !circle_run.is_empty() {
        runs.push(circle_run);
    }
    for run in &runs {
        let result = classify_patterns(run, &tempos, rate, thresholds)
            .map_err(|e| format!("pattern: {e:?}"))?;
        for segment in result.segments {
            *counts
                .entry(format!("{:?}", segment.pattern_type))
                .or_default() += 1;
        }
        transitions += result.transitions.len();
    }
    let client_version = u32::from_le_bytes(replay[1..5].try_into().unwrap());
    // The importer accepts lazer only when the legacy flags and the score
    // info both confirm no-mod. Stable must never use modern lazer rules.
    let is_lazer = client_version >= rosu_replay::Replay::FIRST_LAZER_VERSION;
    let is_supported = is_lazer && parsed.format_version >= 6 && rate == 1.;
    let matching = if is_supported {
        let map_objects: Vec<_> = objects
            .iter()
            .map(|o| {
                let time_ms = o["time_ms"].as_f64().unwrap_or(f64::NAN);
                let xy = |p: &serde_json::Value| Point {
                    x: p["x"].as_f64().unwrap_or(f64::NAN),
                    y: p["y"].as_f64().unwrap_or(f64::NAN),
                };
                let head = xy(o);
                let kind = match o["kind"].as_str() {
                    Some("circle") => Kind::Circle,
                    Some("slider") => Kind::Slider,
                    _ => Kind::Spinner,
                };
                let tail = if kind == Kind::Slider && o["spans"].as_u64().unwrap_or(0) % 2 == 1 {
                    o["path"]
                        .as_array()
                        .and_then(|path| path.last())
                        .map(xy)
                        .unwrap_or(Point {
                            x: f64::NAN,
                            y: f64::NAN,
                        })
                } else {
                    head
                };
                Object {
                    kind,
                    time_ms,
                    end_ms: o["end_time_ms"].as_f64().unwrap_or(time_ms),
                    head,
                    tail,
                }
            })
            .collect();
        let rules = NoMod {
            map_format: parsed.format_version,
            cs: parsed.circle_size,
            ar: parsed.approach_rate,
            od: parsed.overall_difficulty,
            stack_leniency: parsed.stack_leniency,
        };
        let (search, associations) = lazer::reconstruct(&frames, &map_objects, rules)
            .map_err(|e| format!("lazer match: {e:?}"))?;
        let mut observed = [0; 3];
        let mut counts = [0; 3];
        let mut pairs = [0; 3];
        let mut rejection_reasons = BTreeMap::<String, usize>::new();
        let mut rows = Vec::new();
        for (i, o) in map_objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.kind == Kind::Circle)
        {
            let c = &search.counts[i];
            pairs[0] += c.in_window_pairs;
            pairs[1] += c.outside_radius_pairs;
            pairs[2] += c.inside_radius_pairs;
            observed[search.candidates[i].len().min(2)] += 1;
            let position = search.geometry[i].center;
            let (status, reason, candidate) = match associations[i] {
                Association::Reconstructed(c) => {
                    counts[0] += 1;
                    (
                        "RECONSTRUCTED",
                        None,
                        Some(
                            serde_json::json!({"frame_index":c.frame_index,"map_time_ms":frames[c.frame_index].time_ms,"offset_ms":c.offset_ms,"distance":c.distance,
                                "measurement_provenance":{"time":"exported replay frame minus beatmap object start, map milliseconds","position":"exported replay frame versus reconstructed stacked circle center, osu playfield units","interpolated":false,"game_judgement":false},
                                "cursor":{"x":frames[c.frame_index].x,"y":frames[c.frame_index].y}}),
                        ),
                    )
                }
                Association::Unresolved(r) => {
                    *rejection_reasons.entry(format!("{r:?}")).or_default() += 1;
                    let group = match r {
                        Rejection::NoActionInWindow | Rejection::OutsideRadius => {
                            counts[2] += 1;
                            "UNMATCHED"
                        }
                        _ => {
                            counts[1] += 1;
                            "AMBIGUOUS"
                        }
                    };
                    (group, Some(format!("{r:?}")), None)
                }
            };
            rows.push(serde_json::json!({"object_index":i,"status":status,"reason":reason,"start_time_ms":o.time_ms,"stack_height":search.geometry[i].stack_height,"center":{"x":position.x,"y":position.y},"candidates_in_success_window":search.candidates[i].len(),"association":candidate}));
        }
        serde_json::json!({
            "model":"LazerNoModPartial","circle_count":rows.len(),"reconstructed":counts[0],"ambiguous":counts[1],"unmatched":counts[2],
            "action_frames":search.actions.len(),
            "primary_rejection_reasons":rejection_reasons,
            "stacked_objects": search.geometry.iter().filter(|g| g.stack_height != 0).count(),
            "radius":search.radius,"meh_window_map_ms":search.meh_window_ms,"preempt_map_ms":search.preempt_ms,
            "discovery":{"no_candidate":observed[0],"one_candidate":observed[1],"multiple_candidates":observed[2],
            "in_window_pairs":pairs[0],"outside_radius_pairs":pairs[1],"inside_radius_pairs":pairs[2]},
            "judgements":null,"circles":rows,
        })
    } else {
        serde_json::json!({"model":null,"reason":"Requires explicit lazer no-mod and map format >= 6","judgements":null})
    };
    let report = serde_json::json!({
        "schema":"replay-diagnostic-v3", "client":if is_lazer { "Lazer" } else { "Stable" },
        "osr_format_version":client_version,"map_hash":data["beatmap_hash"],"frames":frames.len(),"objects":objects.len(),"clock_rate":rate,
        "raw_input":{"presses":presses,"releases":input.events.len()-presses,"completed_holds":input.holds.len(),"k1_k2_overlaps":input.overlaps.len()},
        "matching":matching,
        "patterns":{"heuristic":true,"circle_runs_only":true,"segments":counts,"transitions":transitions,"thresholds":{
            "max_series_interval_beats":thresholds.max_series_interval_beats,"series_interval_tolerance_beats":thresholds.series_interval_tolerance_beats,
            "stream_min_objects":thresholds.stream_min_objects,"max_jump_interval_beats":thresholds.max_jump_interval_beats,"min_jump_spacing":thresholds.min_jump_spacing
        }},
        "mechanical_errors":null,
        "limitations":["Reconstructed associations are not game judgements","Slider heads may compete; body/ticks/tail and spinner results are not reconstructed","Raw-frame integer time and drawable dispatch can limit confidence","Pattern spacing uses unstacked start positions"]
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        process::exit(1);
    }
}

#[cfg(test)]
mod report_tests {
    #[test]
    fn synthetic_report_does_not_invent_judgements() {
        let report: serde_json::Value = serde_json::from_str(include_str!(
            "../fixtures/synthetic-report.json"
        ))
        .unwrap();
        assert_eq!(report["client"], "Lazer");
        let matching = &report["matching"];
        let total: u64 = ["reconstructed", "ambiguous", "unmatched"]
            .iter()
            .map(|key| matching[key].as_u64().unwrap())
            .sum();
        assert_eq!(total, matching["circle_count"].as_u64().unwrap());
        let reconstructed = matching["reconstructed"].as_u64().unwrap();
        assert!(reconstructed > 0);
        let rejected: u64 = matching["primary_rejection_reasons"]
            .as_object()
            .unwrap()
            .values()
            .map(|count| count.as_u64().unwrap())
            .sum();
        assert_eq!(total, reconstructed + rejected);
        let discovery = &matching["discovery"];
        let pairs = |key| discovery[key].as_u64().unwrap();
        assert_eq!(
            pairs("in_window_pairs"),
            pairs("outside_radius_pairs") + pairs("inside_radius_pairs")
        );
        let comparison = &report["comparison"]["counts_by_rust_status"]["RECONSTRUCTED"];
        assert_eq!(
            comparison["osra_same_tap_time"].as_u64().unwrap(),
            reconstructed
        );
        assert_eq!(
            comparison["critique_same_tap_offset"].as_u64().unwrap(),
            reconstructed
        );
        assert!(report["matching"]["judgements"].is_null());
        assert!(report["mechanical_errors"].is_null());
        assert_eq!(
            report["raw_input"]["presses"],
            report["raw_input"]["releases"]
        );
    }
}

#[cfg(test)]
#[path = "../../../src-tauri/src/coach_validation.rs"]
mod coach_validation;
