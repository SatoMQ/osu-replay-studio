use super::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

const ANALYSIS: &str = r#"{
    "status":"observations_only",
    "coverage":{"frame_count":321,"circle_count":6,"reconstructed":0},
    "timing":{"count":0,"mean_ms":null},
    "circles":[]
}"#;
const MAP: &[u8] = b"matched .osu";
const VERSION: &str = "test-1";

fn meta<'a>(player: &'a str, title: &'a str, played_at_ms: i64) -> ReplayMetadata<'a> {
    ReplayMetadata {
        map_title: title,
        beatmap_hash: "map-md5",
        player,
        played_at_ms,
        mods: 0,
        client: "stable",
        client_version: 20190601,
    }
}

fn save(library: &mut Library, bytes: &[u8], name: &str, title: &str, played_at: i64) -> String {
    library
        .store(bytes, MAP, meta(name, title, played_at), VERSION, ANALYSIS)
        .unwrap()
}

fn rows(library: &Library, version: &str) -> Vec<ReplayEntry> {
    library.list("", Order::Newest, 0, version).unwrap()
}

struct TempDb(PathBuf);
impl TempDb {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "replay-library-{}-{}.sqlite3",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        Self(path)
    }
}
impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn sha256_identity_is_content_addressed() {
    assert_eq!(
        replay_id(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn bulk_profile_links_only_explicitly_approved_exact_unlinked_names() {
    let path = TempDb::new();
    assert!(Library::profile_links_writer(&path.0).is_err());
    assert!(
        !path.0.exists(),
        "an obsolete approval must not create storage"
    );
    let mut library = Library::open(&path.0).unwrap();
    let no_name = library.preview_profile_links().unwrap();
    assert!(no_name.profile_name.is_none() && no_name.snapshot.is_none() && no_name.count == 0);
    library.set_profile("Foo_Bar").unwrap();
    assert!(library.preview_profile_links().unwrap().snapshot.is_none());
    let first = save(&mut library, b"one", "foo_baR", "Map 1", 1);
    let two = save(&mut library, b"two", "Foo_Bar", "Map 2", 2);
    let linked = save(&mut library, b"linked", "FOO_BAR", "Already linked", 5);
    library.link(&linked, true).unwrap();
    for (i, alias) in ["Foo Bar", "Foo_Bar ", "FOO_BAR\0", "FOO_BAR!", "Fоо_Bar"]
        .iter()
        .enumerate()
    {
        let id = save(&mut library, alias.as_bytes(), alias, "Unrelated", i as i64);
        assert!(matches!(library.link(&id, true), Err(Error::NameMismatch)));
    }
    let bytes_before = fs::read(&path.0).unwrap();
    let preview = Library::reader(&path.0)
        .unwrap()
        .preview_profile_links()
        .unwrap();
    assert_eq!(fs::read(&path.0).unwrap(), bytes_before);
    assert_eq!(preview.profile_name.as_deref(), Some("Foo_Bar"));
    assert_eq!(preview.count, 2);
    assert_eq!(
        preview
            .examples
            .iter()
            .map(|x| x.id.as_str())
            .collect::<Vec<_>>(),
        vec![two.as_str(), first.as_str()]
    );
    assert_eq!(
        library.profile(VERSION).unwrap().imported,
        1,
        "preview never links anything"
    );
    let token = preview.snapshot.unwrap();
    assert_eq!(
        Library::profile_links_writer(&path.0)
            .unwrap()
            .confirm_profile_links(&token)
            .unwrap()
            .linked,
        2
    );
    assert_eq!(library.profile(VERSION).unwrap().imported, 3);
    assert!(matches!(
        library.confirm_profile_links(&token),
        Err(Error::StaleProfileLinks)
    ));
    assert!(library.preview_profile_links().unwrap().snapshot.is_none());
    assert_eq!(library.profile(VERSION).unwrap().imported, 3);
}

#[test]
fn bulk_profile_links_reject_changes_even_if_total_is_unchanged() {
    let path = TempDb::new();
    let mut library = Library::open(&path.0).unwrap();
    library.set_profile("Player").unwrap();
    let first = save(&mut library, b"first", "Player", "A", 100);
    save(&mut library, b"second", "Player", "B", 200);
    let mut other = Library::open(&path.0).unwrap();
    let snapshot = library.preview_profile_links().unwrap().snapshot.unwrap();
    other.set_profile("PLAYER").unwrap();
    assert!(matches!(
        library.confirm_profile_links(&snapshot),
        Err(Error::StaleProfileLinks)
    ));
    let snapshot = library.preview_profile_links().unwrap().snapshot.unwrap();
    other.link(&first, true).unwrap();
    save(&mut other, b"third", "player", "C", 300);
    assert_eq!(library.preview_profile_links().unwrap().count, 2);
    assert!(matches!(
        library.confirm_profile_links(&snapshot),
        Err(Error::StaleProfileLinks)
    ));
    assert_eq!(
        library.profile(VERSION).unwrap().imported,
        1,
        "only the independent single-link call mutated"
    );
    let fresh = library.preview_profile_links().unwrap().snapshot.unwrap();
    save(&mut other, b"outsider", "Other", "Foreign", 400);
    assert_eq!(library.confirm_profile_links(&fresh).unwrap().linked, 2);
    assert_eq!(other.profile(VERSION).unwrap().imported, 3);
}

#[test]
fn bulk_profile_links_snapshot_includes_unlisted_rows_and_is_all_or_none() {
    let mut library = Library::migrate(Connection::open_in_memory().unwrap()).unwrap();
    library.set_profile("Alice").unwrap();
    for i in 0_i64..130 {
        save(
            &mut library,
            &i.to_le_bytes(),
            "aLice",
            &format!("Map {i}"),
            i,
        );
    }
    let preview = library.preview_profile_links().unwrap();
    assert_eq!((preview.count, preview.examples.len()), (130, 5));
    assert_eq!(preview.examples[0].map_title, "Map 129");
    assert_eq!(preview.examples[4].played_at_ms, 125);
    let old = preview.snapshot.unwrap();
    let old_unlisted = replay_id(&0_i64.to_le_bytes());
    library.delete(&old_unlisted).unwrap();
    save(&mut library, b"replacement", "Alice", "New identity", 0);
    assert_eq!(library.preview_profile_links().unwrap().count, 130);
    assert!(matches!(
        library.confirm_profile_links(&old),
        Err(Error::StaleProfileLinks)
    ));
    let fresh = library.preview_profile_links().unwrap().snapshot.unwrap();
    library
        .db
        .execute_batch(
            "CREATE TRIGGER reject_one BEFORE UPDATE OF profile_id ON replays
        WHEN OLD.played_at_ms = 61 BEGIN SELECT RAISE(FAIL, 'test only'); END;",
        )
        .unwrap();
    assert!(matches!(
        library.confirm_profile_links(&fresh),
        Err(Error::Storage(_))
    ));
    assert_eq!(
        library.profile(VERSION).unwrap().imported,
        0,
        "including rows modified before RAISE(FAIL)"
    );
    library
        .db
        .execute_batch("DROP TRIGGER reject_one;")
        .unwrap();
    assert_eq!(library.confirm_profile_links(&fresh).unwrap().linked, 130);
}

#[test]
fn restart_preserves_copies_reports_and_manual_profile_assignment() {
    let path = TempDb::new();
    let id = {
        let mut library = Library::open(&path.0).unwrap();
        library.set_profile("Player").unwrap();
        let id = save(&mut library, b"input", "player", "Song", 1_000);
        assert_eq!(library.profile(VERSION).unwrap().imported, 0);
        library.link(&id, true).unwrap();
        id
    };
    let mut library = Library::open(&path.0).unwrap();
    let copies = library.copies(&id).unwrap();
    assert_eq!(copies.replay, b"input");
    assert_eq!(copies.map, MAP);
    assert_eq!(save(&mut library, b"input", "player", "Song", 1_000), id);
    let status = library.profile(VERSION).unwrap();
    assert_eq!(
        (status.name.as_deref(), status.imported, status.analyzed),
        (Some("Player"), 1, 1)
    );
    assert_eq!(status.history.len(), 1);
    let saved = &rows(&library, VERSION)[0];
    assert!(saved.linked && !saved.stale);
    assert!(saved.map_available && !saved.audio_available);
    assert_eq!(saved.frame_count, 321);
    assert_eq!(saved.mean_offset_ms, None);
    let report: String = library
        .db
        .query_row("SELECT report_json FROM analyses", [], |row| row.get(0))
        .unwrap();
    assert_eq!(report, ANALYSIS);
}

#[test]
fn refuses_name_mismatch_and_prevents_reassigning_a_linked_profile() {
    let mut library = Library::migrate(Connection::open_in_memory().unwrap()).unwrap();
    let alice = save(&mut library, b"alice", "Alice", "A", 10);
    let bob = save(&mut library, b"bob", "Bob", "B", 20);
    assert!(matches!(
        library.link(&alice, true),
        Err(Error::NameMismatch)
    ));
    library.set_profile(" Alice ").unwrap();
    assert!(matches!(library.link(&bob, true), Err(Error::NameMismatch)));
    library.link(&alice, true).unwrap();
    assert!(matches!(
        library.set_profile("Bob"),
        Err(Error::ProfileHasReplays)
    ));
    assert_eq!(library.profile(VERSION).unwrap().history[0].id, alice);
    library.link(&alice, false).unwrap();
    library.set_profile("Bob").unwrap();
    assert!(library.profile(VERSION).unwrap().history.is_empty());
}

#[test]
fn sorting_queries_and_stale_status_preserve_version_history() {
    let mut library = Library::migrate(Connection::open_in_memory().unwrap()).unwrap();
    let first = save(&mut library, b"first", "Alice", "Zeta", 10);
    let second = save(&mut library, b"second", "Bob", "Alpha", 20);
    assert_eq!(rows(&library, VERSION)[0].id, second);
    assert_eq!(
        library.list("", Order::Oldest, 0, VERSION).unwrap()[0].id,
        first
    );
    assert_eq!(
        library.list("ALPH", Order::Map, 0, VERSION).unwrap()[0].id,
        second
    );
    assert_eq!(
        library.list("alice", Order::Map, 0, VERSION).unwrap()[0].id,
        first
    );
    assert!(library
        .list("%", Order::Map, 0, VERSION)
        .unwrap()
        .is_empty());
    assert_eq!(
        library.list("", Order::Newest, 1, VERSION).unwrap()[0].id,
        first
    );
    assert!(rows(&library, "test-2").iter().all(|row| row.stale));
    library.store_analysis(&second, "test-2", ANALYSIS).unwrap();
    assert!(library.has_analysis(&second, VERSION).unwrap());
    assert!(!rows(&library, "test-2")[0].stale);
    assert!(rows(&library, "test-2")[1].stale);
}

#[test]
fn failures_roll_back_and_delete_keeps_unrelated_copies() {
    let mut library = Library::migrate(Connection::open_in_memory().unwrap()).unwrap();
    let invalid = library.store(b"invalid", MAP, meta("A", "A", 0), VERSION, "{}");
    assert!(matches!(invalid, Err(Error::InvalidAnalysis)));
    assert!(matches!(
        library.copies(&replay_id(b"invalid")),
        Err(Error::NotFound)
    ));
    let first = save(&mut library, b"first", "Alice", "A", 10);
    let second = save(&mut library, b"second", "Bob", "B", 10);
    assert!(matches!(
        library.store(
            b"second",
            b"alternate map",
            meta("Bob", "B", 10),
            VERSION,
            ANALYSIS
        ),
        Err(Error::MapMismatch)
    ));
    library.delete(&first).unwrap();
    assert!(matches!(library.copies(&first), Err(Error::NotFound)));
    assert!(matches!(
        library.store_analysis(&first, "test-2", ANALYSIS),
        Err(Error::NotFound)
    ));
    assert_eq!(library.copies(&second).unwrap().map, MAP);
    library.delete(&second).unwrap();
    for table in ["replays", "maps", "analyses"] {
        let count: u32 = library
            .db
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }
}

#[test]
fn incompatible_migration_leaves_existing_version_and_tables_unchanged() {
    let path = TempDb::new();
    let db = Connection::open(&path.0).unwrap();
    db.execute_batch("CREATE TABLE replays (sentinel TEXT);")
        .unwrap();
    assert!(matches!(Library::open(&path.0), Err(Error::Storage(_))));
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    let existing: u32 = db
        .query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE name = 'local_profile'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(existing, 0);
    db.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    assert!(matches!(Library::open(&path.0), Err(Error::FutureSchema)));
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION + 1
    );
}

#[test]
fn v1_migration_cache_keys_corruption_and_cascade() {
    let path = TempDb::new();
    let db = Connection::open(&path.0).unwrap();
    db.execute_batch(include_str!("schema.sql")).unwrap();
    db.pragma_update(None, "user_version", 1).unwrap();
    let metadata = meta("Nova", "fixture", 1);
    // Set up a real version-1 library, without the v2 migration.
    let mut legacy = Library { db };
    let id = legacy
        .store(b"replay", MAP, metadata, VERSION, ANALYSIS)
        .unwrap();
    legacy.set_profile("Nova").unwrap();
    legacy.link(&id, true).unwrap();
    drop(legacy);

    let mut library = Library::open(&path.0).unwrap();
    assert!(rows(&library, VERSION)[0].linked);
    assert!(library.has_analysis(&id, VERSION).unwrap());
    let key = CacheKey::new(b"replay", MAP, VERSION, 1, "defaults");
    assert!(matches!(
        library.cached_analysis(&key).unwrap(),
        CacheLookup::Miss
    ));
    library.store_cached_analysis(&key, b"complete").unwrap();
    assert!(
        matches!(library.cached_analysis(&key).unwrap(), CacheLookup::Hit(blob) if blob == b"complete")
    );
    for different in [
        CacheKey::new(b"replay", MAP, "new algorithm", 1, "defaults"),
        CacheKey::new(b"replay", MAP, VERSION, 2, "defaults"),
        CacheKey::new(b"replay", MAP, VERSION, 1, "other settings"),
        CacheKey::new(b"replay", b"different .osu", VERSION, 1, "defaults"),
    ] {
        assert!(matches!(
            library.cached_analysis(&different).unwrap(),
            CacheLookup::Invalidated
        ));
    }
    let different_input = CacheKey::new(b"changed replay", MAP, VERSION, 1, "defaults");
    assert!(matches!(
        library.cached_analysis(&different_input).unwrap(),
        CacheLookup::Miss
    ));
    library
        .db
        .execute(
            "UPDATE analysis_cache SET payload = ?1",
            [b"torn data".as_slice()],
        )
        .unwrap();
    assert!(matches!(
        library.cached_analysis(&key).unwrap(),
        CacheLookup::Corrupt
    ));
    library.db.execute_batch("PRAGMA ignore_check_constraints = ON; UPDATE analysis_cache SET payload = zeroblob(0);").unwrap();
    assert!(matches!(
        library.cached_analysis(&key).unwrap(),
        CacheLookup::Corrupt
    ));
    library.delete(&id).unwrap();
    assert!(matches!(
        library.cached_analysis(&key).unwrap(),
        CacheLookup::Miss
    ));
    assert!(library.store_cached_analysis(&key, b"too late").is_err());
}

#[test]
fn aborted_cache_writer_keeps_the_previous_complete_result() {
    const CHILD: &str = "REPLAY_LIBRARY_TEST_CRASH_DB";
    let key = CacheKey::new(b"replay", MAP, VERSION, 1, "defaults");
    if let Some(path) = std::env::var_os(CHILD) {
        let library = Library::open(Path::new(&path)).unwrap();
        library
            .db
            .execute_batch("PRAGMA cache_size = 8; BEGIN IMMEDIATE;")
            .unwrap();
        library
            .store_cached_analysis(&key, &vec![42; 512 * 1024])
            .unwrap();
        // Bypass destructors/ROLLBACK and leave SQLite to recover its journal.
        std::process::exit(73);
    }
    let path = TempDb::new();
    let mut library = Library::open(&path.0).unwrap();
    save(&mut library, b"replay", "Nova", "fixture", 1);
    library.store_cached_analysis(&key, b"committed").unwrap();
    drop(library);
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "tests::aborted_cache_writer_keeps_the_previous_complete_result",
            "--exact",
        ])
        .env(CHILD, &path.0)
        .output()
        .unwrap()
        .status;
    assert_eq!(status.code(), Some(73));
    let library = Library::open(&path.0).unwrap();
    assert!(
        matches!(library.cached_analysis(&key).unwrap(), CacheLookup::Hit(blob) if blob == b"committed")
    );
    assert_eq!(
        library
            .db
            .pragma_query_value(None, "quick_check", |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
}

#[test]
fn list_exposes_only_current_completed_local_gameplay_summaries() {
    let path = TempDb::new();
    let mut library = Library::open(&path.0).unwrap();
    let mut report: serde_json::Value = serde_json::from_str(ANALYSIS).unwrap();
    report["gameplay"] = serde_json::json!({
        "status": "ok",
        "reconstructed": {
            "accuracy": 0.9812,
            "maxCombo": 41,
            "completed": true,
            "judgementCounts": { "Great": 41 }
        }
    });
    let completed = library
        .store(
            b"completed",
            MAP,
            meta("Player", "Song", 1_000),
            VERSION,
            &report.to_string(),
        )
        .unwrap();
    report["gameplay"]["reconstructed"]["completed"] = serde_json::json!(false);
    let unresolved = library
        .store(
            b"incomplete",
            MAP,
            meta("Player", "Song", 2_000),
            VERSION,
            &report.to_string(),
        )
        .unwrap();
    report["gameplay"]["reconstructed"]["completed"] = serde_json::json!(true);
    report["gameplay"]["reconstructed"]["accuracy"] = serde_json::json!(1.99);
    let invalid = library
        .store(
            b"invalid",
            MAP,
            meta("Player", "Song", 3_000),
            VERSION,
            &report.to_string(),
        )
        .unwrap();
    let current = rows(&library, VERSION);
    let get = |id: &str| current.iter().find(|row| row.id == id).unwrap();
    let summary = get(&completed).gameplay_summary.as_ref().unwrap();
    assert_eq!(summary.source, SummarySource::Reconstructed);
    assert_eq!(
        (summary.accuracy, summary.max_combo, summary.misses),
        (0.9812, 41, 0)
    );
    assert!(get(&unresolved).gameplay_summary.is_none());
    assert!(get(&invalid).gameplay_summary.is_none());
    assert!(rows(&library, "new-version")
        .iter()
        .all(|row| row.gameplay_summary.is_none()));
}

#[test]
fn library_and_profile_show_the_recorded_score_even_when_the_engine_disagrees() {
    let path = TempDb::new();
    let mut library = Library::open(&path.0).unwrap();
    let mut report: serde_json::Value = serde_json::from_str(ANALYSIS).unwrap();
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../src-tauri/tests/fixtures/gameplay-v3.json"
    ))
    .unwrap();
    assert_eq!(fixture["reconstructed"]["mismatch"]["detected"], true);
    assert_eq!(fixture["reconstructed"]["judgementCounts"]["Miss"], 2);
    report["gameplay"] = fixture;
    let id = library
        .store(
            b"fixture-score",
            MAP,
            meta("Player", "Song", 1_000),
            VERSION,
            &report.to_string(),
        )
        .unwrap();
    library.set_profile("Player").unwrap();
    library.link(&id, true).unwrap();
    for entries in [
        rows(&library, VERSION),
        library.profile(VERSION).unwrap().history,
    ] {
        let score = entries[0].gameplay_summary.as_ref().unwrap();
        assert_eq!(
            (score.source, score.accuracy, score.max_combo, score.misses),
            (SummarySource::Recorded, 1.0, 0, 0)
        );
    }
    assert!(rows(&library, "different-version")[0]
        .gameplay_summary
        .is_none());
}

#[test]
fn summary_rejects_malformed_or_conflicting_totals_instead_of_inventing_zero() {
    use serde_json::{json, Value};
    let path = TempDb::new();
    let mut library = Library::open(&path.0).unwrap();
    let mut report: Value = serde_json::from_str(ANALYSIS).unwrap();
    let reconstruction =
        json!({"accuracy":1.0,"maxCombo":12,"completed":true,"judgementCounts":{"Great":12}});
    let incomplete_record = json!({"accuracy":1.0,"maxCombo":12,"judgementCounts":{"Great":12}}); // no Miss in .osr header
    let mut empty_reconstruction = reconstruction.clone();
    empty_reconstruction["judgementCounts"] = json!({});
    for (key, recorded, reconstructed) in [
        ("empty-engine", Value::Null, empty_reconstruction),
        ("bad-record", incomplete_record, reconstruction.clone()),
        (
            "bad-type",
            json!({"accuracy":true,"maxCombo":0,"judgementCounts":{"Miss":0}}),
            reconstruction.clone(),
        ),
        ("explicit-mismatch", Value::Null, {
            let mut r = reconstruction.clone();
            r["mismatch"] = json!({"detected":true});
            r
        }),
        ("metric-mismatch", Value::Null, {
            let mut r = reconstruction.clone();
            r["mismatch"] = json!({"detected":false,"metrics":{"accuracy":true}});
            r
        }),
    ] {
        report["gameplay"] =
            json!({"status":"ok","recorded":recorded,"reconstructed":reconstructed});
        library
            .store(
                key.as_bytes(),
                MAP,
                meta("Player", "Song", 1_000),
                VERSION,
                &report.to_string(),
            )
            .unwrap();
    }
    assert!(rows(&library, VERSION)
        .iter()
        .all(|row| row.gameplay_summary.is_none()));
}
