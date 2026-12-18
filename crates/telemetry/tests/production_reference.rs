use replay_telemetry::{lazer, timing_stats, Frame, Point};

const REFERENCE: &str = include_str!("../../../tests/reference/osu-standard.json");

fn reference() -> serde_json::Value {
    serde_json::from_str(REFERENCE).expect("shared osu-standard reference JSON is valid")
}

#[test]
fn production_timing_stats_match_unstable_rate_reference() {
    let fixture = reference();
    let vector = fixture["independentVectors"]["unstableRate"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "stable-map-time-versus-lazer-real-time")
        .unwrap();
    let vectors: Vec<f64> = vector["input"]["realTimeErrorsMs"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    let stats = timing_stats(&vectors).unwrap();
    let expected_ur = vector["expected"]["stableNmUr"].as_f64().unwrap();
    assert!((stats.ur_ms.unwrap() - expected_ur).abs() < 1e-10);

    // Stable pre-lazer time-domain vectors scale with playback rate; modern
    // lazer's real-time statistic stays unchanged. The production function
    // accepts the already-normalized error domain by design.
    let dt_map_errors: Vec<_> = vectors.iter().map(|value| value * vector["input"]["rates"]["DT"].as_f64().unwrap()).collect();
    let ht_map_errors: Vec<_> = vectors.iter().map(|value| value * vector["input"]["rates"]["HT"].as_f64().unwrap()).collect();
    assert!(
        (timing_stats(&dt_map_errors).unwrap().ur_ms.unwrap() - vector["expected"]["stableDtMapTimeUr"].as_f64().unwrap()).abs() < 1e-10
    );
    assert!(
        (timing_stats(&ht_map_errors).unwrap().ur_ms.unwrap() - vector["expected"]["stableHtMapTimeUr"].as_f64().unwrap()).abs() < 1e-10
    );
}

#[test]
fn production_lazer_settings_match_od5_window_and_ar8_preempt() {
    let fixture = reference();
    let base = fixture["independentVectors"]["difficultyAndMods"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "base-od5")
        .unwrap();
    let rules = lazer::NoMod {
        map_format: 14,
        cs: 5.0,
        ar: 8.0,
        od: 5.0,
        stack_leniency: 0.7,
    };
    let object = lazer::Object {
        kind: lazer::Kind::Circle,
        time_ms: 3000.0,
        end_ms: 3000.0,
        head: Point { x: 256.0, y: 192.0 },
        tail: Point { x: 256.0, y: 192.0 },
    };
    let search = lazer::find_candidates(&[], &[object], rules).unwrap();
    assert_eq!(
        search.preempt_ms,
        base["expected"]["preemptMsMap"].as_f64().unwrap()
    );
    assert_eq!(
        search.meh_window_ms,
        base["expected"]["hitWindowsFlooredMinusHalfMs"]["50"]
            .as_f64()
            .unwrap()
    );
    // Pinned lazer's CS radius includes the 1.00041 legacy playfield correction.
    assert!((search.radius - 32.01312).abs() < 1e-5);
}

#[test]
fn production_lazer_find_candidates_obeys_pinned_od_boundary_vectors() {
    let fixture = reference();
    let vector = fixture["independentVectors"]["objectAndJudgementCases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "lazer-successful-head-window-boundaries")
        .unwrap();
    for boundary in vector["expected"].as_array().unwrap() {
        let od = boundary["od"].as_f64().unwrap() as f32;
        let inside = boundary["largestIncludedIntegerOffsetMs"].as_f64().unwrap();
        let outside = boundary["smallestExcludedIntegerOffsetMs"]
            .as_f64()
            .unwrap();
        let object = lazer::Object {
            kind: lazer::Kind::Circle,
            time_ms: 3000.0,
            end_ms: 3000.0,
            head: Point { x: 256.0, y: 192.0 },
            tail: Point { x: 256.0, y: 192.0 },
        };
        let rules = lazer::NoMod {
            map_format: 14,
            cs: 5.0,
            ar: 8.0,
            od,
            stack_leniency: 0.7,
        };
        for (offset, should_include) in [
            (inside, true),
            (outside, false),
            (-inside, true),
            (-outside, false),
        ] {
            let frames = [
                Frame {
                    time_ms: 0.0,
                    x: 0.0,
                    y: 0.0,
                    keys: 0,
                },
                Frame {
                    time_ms: 3000.0 + offset,
                    x: 256.0,
                    y: 192.0,
                    keys: 1,
                },
            ];
            let search = lazer::find_candidates(&frames, &[object], rules).unwrap();
            assert_eq!(
                search.candidates[0].len(),
                usize::from(should_include),
                "OD {od}, offset {offset}"
            );
        }
    }
}

#[test]
fn production_cursor_motion_applies_clock_rate_to_map_time() {
    let fixture = reference();
    assert!(fixture["independentVectors"]["difficultyAndMods"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["id"] == "dt-and-ht-map-time"));
    let frames = [
        Frame {
            time_ms: 0.0,
            x: 0.0,
            y: 0.0,
            keys: 0,
        },
        Frame {
            time_ms: 100.0,
            x: 10.0,
            y: 0.0,
            keys: 0,
        },
    ];
    let dt = replay_telemetry::cursor_motion(&frames, 1.5).unwrap();
    let ht = replay_telemetry::cursor_motion(&frames, 0.75).unwrap();
    assert_eq!(dt[0].speed, Some(150.0));
    assert_eq!(ht[0].speed, Some(75.0));
}
