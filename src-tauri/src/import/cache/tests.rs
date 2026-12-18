use super::*;
use crate::import::CoachScope;
use crate::replay_library::persist_import;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

const REPLAY: &[u8] = include_bytes!("../../../tests/fixtures/synthetic.osr");
const MAP: &[u8] = include_bytes!("../../../tests/fixtures/synthetic.osu");

#[test]
#[ignore = "requires private pairs and local diagnostic sidecar reports"]
fn offline_coach_cases() {
    use serde_json::Value;
    let root=std::path::Path::new("../.tmp");
    let read=|p:&str| std::fs::read(root.join(p)).unwrap();
    let cases:Vec<Value>=serde_json::from_slice(&read("../tools/coach-eval/cases.json")).unwrap();
    assert_eq!(cases.len(),8);
    for (id,stem) in [("R1","p1-bench/real-1"),("R2","p1-bench/real-2"),("R4","gameplay-fixtures/domino"),("R5","gameplay-fixtures/deafheaven"),("R6","gameplay-fixtures/minimal-replay")] {
        let mut data=crate::import::import(&read(&format!("{stem}.osr")),&read(&format!("{stem}.osu"))).unwrap();
        let mut game:crate::gameplay::Gameplay=serde_json::from_slice(&read(&format!("diagnostic-{id}.json"))).unwrap();
        assert!(data.accepts(&game),"{id}");
        let first=game.reconstructed.objects.iter().position(|o|o.target.is_some()).unwrap();
        game.reconstructed.objects[first].target.as_mut().unwrap().rate=None;
        assert!(data.accepts(&game),"optional diagnostics must not invalidate gameplay");
        game.reconstructed.objects[first].target.as_mut().unwrap().rate=Some(data.clock_rate);
        let historical:Value=serde_json::from_slice(&read(&format!("coach-eval/{id}.json"))).unwrap();
        for (i,e) in game.reconstructed.objects.iter().enumerate() {
            let old=&historical["reconstructed"]["objects"][i];
            assert_eq!(old["result"],e.result);
            assert_eq!(old["timeOffset"].as_f64(),e.time_offset);
            if let Some(g)=&e.target {
                assert!(g.valid(data.clock_rate,data.circle_size));
                if id=="R6" && e.result=="Miss" {
                    assert_eq!((g.x,g.y,g.rate,g.window_map_ms),(424.,377.,Some(1.5),99.5));
                    assert_eq!((data.objects[i].x,data.objects[i].y),(424.,377.));
                }
                if let (Some(x),Some(y))=(e.center_x,e.center_y) {assert_eq!((x,y),(g.x,g.y));}
            }
        }
        data.analytics.attach(game);
        let bytes=codec().serialize(&data).unwrap();
        let cached:PlaybackData=codec().deserialize(&bytes).unwrap();
        assert!(cached.valid_cache(),"cache {id}");
        let src=cached.coach_evidence();
        for c in cases.iter().filter(|c|c["replay"]==id) {
            let name=c["id"].as_str().unwrap();
            let scope:CoachScope=serde_json::from_value(c["scope"].clone()).unwrap();
            for limit in [4000,8000,12000,16000] {
                let ctx=src.context_for_question(scope,c["question"].as_str().unwrap(),limit).unwrap_or_else(|err| panic!("{name} {limit}: {err}"));
                assert!(serde_json::to_vec(&ctx).unwrap().len()<=limit);
                let entry=|id:&str| &ctx.entries.iter().find(|e|e.id==id).unwrap_or_else(||panic!("{name} {limit}: {id}")).metrics;
                let m=entry("gameplay");
                let (roots,miss,timed)=match name {
                    "whole"=>{assert_eq!(entry("timing")["eligible_hits"],Some(1132.));assert_eq!(entry("position")["eligible_hits"],Some(1132.));assert!(ctx.entries.iter().any(|e|e.metric=="section" && e.metrics["miss"]==Some(14.)));(1225.,91.,1132.)},
                    "aim"=>(5.,2.,3.),
                    "timing"=>{assert_eq!(entry("circle-association")["associated_circles"],Some(5.));(78.,7.,71.)},
                    "stream"=>{assert_eq!(m["first_miss_ms"],Some(201205.));(50.,8.,42.)},
                    "mismatch"=>{assert_eq!(ctx.status,"gameplay_mismatch");(1355.,14.,1341.)},
                    "jump-control"=>{assert_eq!(entry("outcome-jump")["object_count"],Some(20.));(35.,0.,35.)},
                    "jumps"=>{assert_eq!(entry("outcome-jump")["miss"],Some(3.));(48.,5.,43.)},
                    "ambiguous"=>{assert_eq!(ctx.status,"gameplay_mismatch");assert!(ctx.entries.iter().all(|e|e.hypotheses.is_empty()));assert_eq!(entry("timing")["ur_ms"],None);(2.,1.,1.)},
                    _=>panic!("unexpected case"),
                };
                assert_eq!((m["judged_roots"],m["miss"],entry("timing")["count"]),(Some(roots),Some(miss),Some(timed)),"{name}");
                if miss>0. {assert_eq!(m["examined_misses"].unwrap()+m["unexamined_misses"].unwrap(),miss);}
            }
        }
    }
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "osureplay-cache-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn first_import_then_hit_on_same_connection_and_after_reopen() {
    let scratch = Scratch::new();
    let path = scratch.0.join("library.sqlite3");
    let inputs = Inputs::new(REPLAY, MAP).unwrap();
    let mut library = Library::open(&path).unwrap();
    let mut calls = 0;
    let result = inputs
        .resolve_with(Some(&library), |replay, map| {
            calls += 1;
            crate::import::import(replay, map)
        })
        .unwrap();
    assert!(matches!(result, Resolution::Computed(_)));
    assert_eq!(calls, 1);
    let id = persist_import(&mut library, &inputs, &result).unwrap();
    let original = result.into_playback();
    let no_engine = |_: &[u8], _: &[u8]| panic!("a cache hit must not call the engine");
    assert!(matches!(
        inputs.resolve_with(Some(&library), no_engine).unwrap(),
        Resolution::Restored(_)
    ));

    drop(library);
    let library = Library::open(&path).unwrap();
    let copies = library.copies(&id).unwrap();
    let reopened_inputs = Inputs::new(&copies.replay, &copies.map).unwrap();
    let restored = reopened_inputs
        .resolve_with(Some(&library), no_engine)
        .unwrap()
        .into_playback();
    assert_eq!(
        codec().serialize(&original).unwrap(),
        codec().serialize(&restored).unwrap(),
        "float bits and full native data"
    );
    assert_eq!(
        serde_json::to_string(&original).unwrap(),
        serde_json::to_string(&restored).unwrap(),
        "IPC payload"
    );
    for scope in [
        CoachScope::Map {},
        CoachScope::Object { object_index: 0 },
        CoachScope::Moment { time_ms: 1000.0 },
    ] {
        let before = original.coach_evidence().context(scope).unwrap();
        let after = restored.coach_evidence().context(scope).unwrap();
        assert_eq!(
            serde_json::to_vec(&before).unwrap(),
            serde_json::to_vec(&after).unwrap()
        );
        assert_eq!(
            serde_json::to_vec(
                &crate::coach_validation::local(&serde_json::to_value(&before).unwrap()).unwrap()
            )
            .unwrap(),
            serde_json::to_vec(
                &crate::coach_validation::local(&serde_json::to_value(&after).unwrap()).unwrap()
            )
            .unwrap()
        );
    }
}

#[test]
fn previous_analysis_version_is_recomputed_and_replaced() {
    let scratch = Scratch::new();
    let path = scratch.0.join("library.sqlite3");
    let inputs = Inputs::new(REPLAY, MAP).unwrap();
    let mut library = Library::open(&path).unwrap();
    let first = inputs.resolve(Some(&library)).unwrap();
    persist_import(&mut library, &inputs, &first).unwrap();
    let playback = crate::import::import(REPLAY, MAP).unwrap();
    let old = CacheKey::new(REPLAY, MAP, "analytics-1.1.0", FORMAT_VERSION, PARAMETERS);
    library.store_cached_analysis(&old, &codec().serialize(&playback).unwrap()).unwrap();
    let result = inputs.resolve(Some(&library)).unwrap();
    assert!(matches!(result, Resolution::Computed(_)));
    persist_import(&mut library, &inputs, &result).unwrap();
    drop(library);
    let library = Library::open(&path).unwrap();
    assert!(matches!(inputs.resolve(Some(&library)).unwrap(), Resolution::Restored(_)));
}

#[test]
fn malformed_incompatible_and_semantically_invalid_payloads_recompute_and_repair() {
    let scratch = Scratch::new();
    let path = scratch.0.join("library.sqlite3");
    let inputs = Inputs::new(REPLAY, MAP).unwrap();
    let mut library = Library::open(&path).unwrap();
    let first = inputs.resolve(Some(&library)).unwrap();
    persist_import(&mut library, &inputs, &first).unwrap();
    let mut original = first.into_playback();
    let good = codec().serialize(&original).unwrap();
    let mut trailing = good.clone();
    trailing.push(0);
    original.objects[0].kind = "unsupported";
    let unknown_label = codec().serialize(&original).unwrap();
    let mut bad_frame = crate::import::import(REPLAY, MAP).unwrap();
    bad_frame.input_events[0].frame_index = usize::MAX;
    let bad_reference = codec().serialize(&bad_frame).unwrap();
    bad_frame.input_events[0].frame_index = 1;
    bad_frame.duration_ms = f64::NAN;
    let nan = codec().serialize(&bad_frame).unwrap();

    for payload in [
        &good[..good.len() - 1],
        &trailing,
        &unknown_label,
        &bad_reference,
        &nan,
    ] {
        // Write with a valid SHA-256: these are codec/domain failures, not just checksum failures.
        library.store_cached_analysis(&inputs.key, payload).unwrap();
        let result = inputs.resolve(Some(&library)).unwrap();
        assert!(matches!(&result, Resolution::Computed(_)));
        persist_import(&mut library, &inputs, &result).unwrap();
        assert!(matches!(
            inputs.resolve(Some(&library)).unwrap(),
            Resolution::Restored(_)
        ));
    }

    let old = CacheKey::new(
        REPLAY,
        MAP,
        crate::replay_library::ANALYSIS_VERSION,
        FORMAT_VERSION + 1,
        PARAMETERS,
    );
    library.store_cached_analysis(&old, &good).unwrap();
    assert!(matches!(
        inputs.resolve(Some(&library)).unwrap(),
        Resolution::Computed(_)
    ));
    // Broken optional cache storage must not suppress the import.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("DROP TABLE analysis_cache", [])
        .unwrap();
    assert!(matches!(
        inputs.resolve(Some(&library)).unwrap(),
        Resolution::Computed(_)
    ));
}

#[path = "benchmark.rs"]
mod benchmark;
