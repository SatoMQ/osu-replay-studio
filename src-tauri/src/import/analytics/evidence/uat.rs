use super::*;
use serde_json::{json, Value};

fn cases(mut verify: impl FnMut(usize, Value)) {
    let root = std::path::PathBuf::from(std::env::var_os("COACH_UAT_DIR").unwrap());
    let read = |file: String| std::fs::read(root.join(file)).unwrap();
    for turn in [3, 4, 5] {
        let id = if turn == 5 { 5 } else { 3 };
        let old: Value = serde_json::from_slice(&read(format!("user-{turn}.json"))).unwrap();
        let map = read(format!("input-{id}.osu"));
        let mut data = crate::import::import(&read(format!("input-{id}.osr")), &map).unwrap();
        data.analytics
            .attach(serde_json::from_slice(&read(format!("input-{id}.json"))).unwrap());
        let source = data.coach_evidence().with_timing_points(&map);
        let mut absent = source.clone();
        absent.game = None;
        assert_ne!(source.fingerprint, absent.projection_hash(&map));
        let restored = crate::import::cache::restored_for_uat(&data)
            .coach_evidence()
            .with_timing_points(&map);
        assert_eq!(source.fingerprint, restored.fingerprint);
        if turn == 3 {
            for index in [89, 207] {
                let c = source
                    .context_for_question(
                        CoachScope::Object {
                            object_index: index,
                        },
                        "почему промах?",
                        4000,
                    )
                    .unwrap();
                let f = &c.findings["focus"];
                if index == 89 {
                    assert_eq!(f["samples"]["competing"], 1.);
                    assert_eq!(f["hypotheses"], json!([]));
                } else {
                    assert_eq!(f["samples"]["closest_radii"], 1.046);
                    assert_eq!(f["samples"]["max_gap_real_ms"], 18.);
                }
            }
        }
        if turn == 5 {
            let exact = source
                .context_for_question(
                    CoachScope::Pattern {
                        first_index: 42,
                        last_index: 49,
                    },
                    "stream",
                    4000,
                )
                .unwrap();
            assert!(exact.findings["focus"]["comparison"].is_null());
            let expanded = serde_json::from_value(json!({"kind":"pattern_map","first_index":42,"last_index":49})).unwrap();
            let wide=source.context_for_question(expanded,"stream",4000).unwrap();
            assert_eq!(wide.findings["focus"]["indices"],json!([42,49]));
            assert_eq!(wide.findings["focus"]["comparison"]["indices"],json!([85,92]));
            for (first, entry, exit, grade) in [
                (24, 18., 10., "300"),
                (52, -1., -17., "300"),
                (57, -5., -29., "100"),
            ] {
                let c = source
                    .context_for_question(
                        CoachScope::Pattern {
                            first_index: first,
                            last_index: first + 3,
                        },
                        "burst",
                        4000,
                    )
                    .unwrap();
                let p = &c.findings["focus"];
                assert_eq!(p["entry_ms"], entry);
                assert_eq!(p["exit_ms"], exit);
                assert_eq!(p["grades"][3], grade);
            }
        }
        for limit in [4000, 8000, 12000, 16000] {
            let scope = serde_json::from_value(old["evidence"]["scope"].clone()).unwrap();
            let c = source
                .context_for_question(scope, old["question"].as_str().unwrap(), limit)
                .unwrap();
            assert!(serde_json::to_vec(&c).unwrap().len() <= limit);
            let cached = restored
                .context_for_question(scope, old["question"].as_str().unwrap(), limit)
                .unwrap();
            let projected = serde_json::to_value(&c).unwrap();
            println!(
                "v1 {turn} {limit} {}",
                serde_json::to_vec(&c).unwrap().len()
            );
            let catalog = &projected["catalog"];
            assert_eq!(catalog["version"], 1);
            match turn {
                3 => {
                    assert_eq!(catalog["visuals"], json!(["miss", "slider"]));
                    assert_eq!(
                        projected["findings"]["focus"]["parts"][1],
                        json!(["tail", 8706., "hit"])
                    );
                }
                4 => assert_eq!(catalog["visuals"], json!(["accuracy"])),
                _ => assert_eq!(catalog["visuals"], json!(["timing", "analogue"])),
            }
            assert_eq!(
                serde_json::to_value(&c).unwrap(),
                serde_json::to_value(cached).unwrap()
            );
            verify(turn, serde_json::to_value(c).unwrap());
        }
    }
}

#[test]
#[ignore = "requires private UAT turn exports"]
fn uat_analysis() {
    cases(|turn, c| {
        let f = &c["findings"];
        if turn == 4 {
            let a = &f["accuracy"];
            assert_eq!(a["earned"], 86090);
            assert_eq!(a["possible"], 97890);
            assert_eq!(
                a["loss"],
                json!({"100":8800,"50":750,"miss":2100,"tick":0,"repeat":0,"tail":150})
            );
            assert_eq!(a["timing"]["100"], json!({"early":9,"late":35}));
            assert_eq!(a["worst_section"]["lost"], 3450);
            assert_eq!(a["worst_section"]["late_100"], 13);
            assert_eq!(a["pattern_loss"]["jump"], 4600);
            assert_eq!(a["main_loss"], "100");
            assert_eq!(a["total_lost"], 11800);
            assert_eq!(a["worst_section"]["indices"], json!([223, 262]));
        }
        if turn == 5 {
            let p = &f["focus"];
            assert_eq!(p["bpm"], 211.);
            assert_eq!(
                p["input_gaps_ms"],
                json!([50., 82., 72., 73., 73., 63., 61.])
            );
            assert_eq!(
                p["target_gaps_ms"],
                json!([72., 71., 71., 71., 71., 71., 71.])
            );
            assert_eq!(
                p["offset_ms"],
                json!([42., 20., 31., 32., 34., 36., 28., 18.])
            );
            assert_eq!(p["comparison"]["indices"], json!([85, 92]));
            assert_eq!(p["late_100"], 5);
            assert_eq!(p["exit_300_run"], 2);
            assert_eq!(p["progression"], "late_entry_recovered");
            assert_eq!(p["late_100_run"], json!([3, 6]));
            assert_eq!(p["drift_ms"], json!([-22., 11., 1., 2., 2., -8., -10.]));
            assert_eq!(
                p["comparison"]["offset_ms"],
                json!([-3., -11., -8., -9., -8., -27., -26., -25.])
            );
        }
    });
}

#[test]
fn slider_coverage_excludes_ambiguous_times_and_keeps_the_tail() {
    let mut parts = vec![json!({"type":"SliderHeadCircle","result":"Miss","timeOffset":108})];
    let event = |time: i32, result: &str| json!({"objectIndex":0,"time":time,"result":result,"classicScore":0,"combo":0,"score":0,"accuracy":0,"samples":[]});
    let mut playback = vec![event(1108, "Miss")];
    for i in 0..36 {
        parts.push(json!({"type":"SliderTick","result":"LargeTickHit","timeOffset":0}));
        playback.push(event(1200 + i * 100, "LargeTickHit"));
    }
    parts.push(json!({"type":"SliderTailCircle","result":"SliderTailHit","timeOffset":0}));
    playback.push(event(5200, "SliderTailHit"));
    for mixed in [false, true] {
        if mixed {
            parts[3]["type"] = json!("SliderRepeat");
        }
        let run=serde_json::from_value(json!({"score":0,"accuracy":0,"maxCombo":0,"finalCombo":0,"completed":true,"judgementCounts":{},"mismatch":{"detected":false,"metrics":{}},"timing":{"count":0},"playback":playback,"objects":[{"objectIndex":0,"objectType":"Slider","result":"Miss","startTime":1000,"judgements":parts}]})).unwrap();
        let rows = findings::project(&run, &[], 1., 32., 5., true, &mut 1000);
        assert_eq!(rows[0].parts.last(), Some(&("tail", 5200., "hit")));
        assert_eq!(rows[0].parts.len(), if mixed { 2 } else { 32 });
        assert_eq!(rows[0].slider_parts, 37);
    }
}

#[test]
fn ignored_tail_is_a_lost_component_but_bonus_and_head_are_not() {
    let event = serde_json::from_value(
        json!({"objectIndex":0,"objectType":"Slider","result":"Miss","startTime":1000,
      "judgements":[{"type":"SliderHeadCircle","result":"Miss","timeOffset":108},
      {"type":"SliderTick","result":"LargeTickHit","timeOffset":0},
      {"type":"SliderRepeat","result":"LargeTickMiss","timeOffset":0},
      {"type":"SliderTailCircle","result":"IgnoreMiss","timeOffset":0}]}),
    )
    .unwrap();
    let o = Outcome::from_game(&event, 1., 32.);
    assert_eq!((o.slider_parts, o.slider_part_misses), (3, 2));
}

#[test]
#[ignore = "requires private UAT turn exports"]
fn uat_focus() {
    cases(|turn, c| {
        let game = &c["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == "gameplay")
            .unwrap()["metrics"];
        let f = &c["findings"]["focus"];
        match turn {
            3 => {
                assert_eq!(f["index"], 17);
                assert_eq!(f["judged_ms"], 8550.);
                assert_eq!(f["neighbors"], json!([[16, "300", -2.], [18, "300", -3.]]));
                assert_eq!(f["slider"]["head"], "miss");
                assert_eq!(f["slider"]["tail"], "hit");
                assert_eq!(f["slider"]["tracking_ms"], json!([[8448., 8742.]]));
                assert_eq!(f["samples"]["press_real_ms"], -17.);
                assert_eq!(f["samples"]["press_radii"], 1.133);
                assert_eq!(f["samples"]["first_inside_real_ms"], 17.);
                assert_eq!(f["samples"]["held_at_entry"], 1.);
                assert_eq!(f["finding"], "head_missed_tail_hit");
            }
            4 => assert_eq!(game["slider_parts"], 129.),
            _ => {
                assert_eq!(game["slider_parts"], 56.);
                assert_eq!(f["indices"], json!([42, 49]));
                assert_eq!(
                    f["grades"],
                    json!(["100", "300", "100", "100", "100", "100", "300", "300"])
                );
            }
        }
        if turn != 3 {
            assert_eq!(game["slider_part_misses"], 1.);
        }
    });
}
