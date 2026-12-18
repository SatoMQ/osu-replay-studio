use super::*;
use crate::{gameplay::Gameplay, import::CoachScope, replay_library::persist_import};
use std::sync::atomic::AtomicBool;

const REPLAY: &[u8] = include_bytes!("../../../tests/fixtures/synthetic.osr");
const MAP: &[u8] = include_bytes!("../../../tests/fixtures/synthetic.osu");

fn fixture() -> Gameplay {
    serde_json::from_str(include_str!("../../../tests/fixtures/gameplay-v3.json")).unwrap()
}

#[test]
fn rejects_partial_unaligned_or_wrong_engine() {
    let data = crate::import::import(REPLAY, MAP).unwrap();
    assert!(data.accepts(&fixture()));
    let changes: [fn(&mut Gameplay); 7] = [
        |g| g.protocol_version += 1,
        |g| g.engine_revision.clear(),
        |g| g.runtime.reference_step_ms += 1,
        |g| g.source.client = "lazer".to_owned(),
        |g| g.reconstructed.completed = false,
        |g| g.reconstructed.objects[1].object_index = 0,
        |g| g.reconstructed.objects[0].time_offset = Some(f64::NAN),
    ];
    for change in changes {
        let mut game = fixture();
        change(&mut game);
        assert!(!data.accepts(&game));
    }
}

#[test]
fn failed_attempt_is_retryable_and_cannot_replace_a_complete_run() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.sqlite3");
    let mut db = Library::open(&path).unwrap();
    let inputs = Inputs::new(REPLAY, MAP).unwrap();
    let mut failed = crate::import::import(REPLAY, MAP).unwrap();
    failed.analytics.gameplay_error = Some("failed".into());
    let failed = Resolution::Computed(failed);
    persist_import(&mut db, &inputs, &failed).unwrap();
    assert!(matches!(
        db.cached_analysis(&inputs.key).unwrap(),
        CacheLookup::Miss
    ));
    let mut data = crate::import::import(REPLAY, MAP).unwrap();
    data.analytics.attach(fixture());
    persist_import(&mut db, &inputs, &Resolution::Computed(data)).unwrap();
    persist_import(&mut db, &inputs, &failed).unwrap();
    drop(db);
    let db = Library::open(&path).unwrap();
    let cached = inputs.gameplay(Some(&db), &AtomicBool::new(false)).unwrap();
    assert!(matches!(cached, Resolution::Restored(_)));
    let context = cached
        .into_playback()
        .coach_evidence()
        .context(CoachScope::Object { object_index: 1 })
        .unwrap();
    let official = context.entries.iter().find(|e| e.id == "gameplay").unwrap();
    assert_eq!(official.metric, "lazer_classic");
    assert_eq!(official.metrics["ok"], Some(1.0));
    assert!(!official.metrics.contains_key("score"));
    let other = CacheKey::new(
        REPLAY,
        MAP,
        crate::replay_library::ANALYSIS_VERSION,
        FORMAT_VERSION,
        "different-clock",
    );
    assert!(matches!(
        db.cached_analysis(&other).unwrap(),
        CacheLookup::Invalidated
    ));
}
