use super::*;
use crate::ReplayMetadata;
use serde_json::{json, Value};

const VERSION: &str = "current";
const MAP: &[u8] = b"map A";
const DT: u32 = 1 << 6;
const NC: u32 = 1 << 9;
const CLIENT_BUILD: u32 = 30_000_001;

fn library() -> Library {
    let mut lib = Library::migrate(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
    lib.set_profile("Player").unwrap();
    lib
}

fn meta(played_at_ms: i64, mods: u32) -> ReplayMetadata<'static> {
    ReplayMetadata {
        map_title: "Same title",
        beatmap_hash: "same-legacy-hash",
        player: "Player",
        played_at_ms,
        mods,
        client: "lazer",
        client_version: CLIENT_BUILD,
    }
}

fn store(
    lib: &mut Library,
    bytes: &[u8],
    map: &[u8],
    metadata: ReplayMetadata<'_>,
    version: &str,
    report: &Value,
    linked: bool,
) -> String {
    let id = lib
        .store(bytes, map, metadata, version, &report.to_string())
        .unwrap();
    if linked {
        lib.link(&id, true).unwrap();
    }
    id
}

fn partial() -> Value {
    json!({
        "status": "partial",
        "coverage": {"frame_count":321,"circle_count":6,"reconstructed":4},
        "timing": {"count":4,"mean_ms":-11.0, "ur_ms":4.0},
    })
}

fn report(rate: f64, hits: &[f64]) -> Value {
    let mut data = partial();
    data["contract_version"] = json!(1);
    data["provenance"] = json!({
        "client": "lazer", "client_version": CLIENT_BUILD, "clock_rate": rate,
        "map_format": 14, "interpolated": false,
    });
    let mut objects: Vec<_> = hits
        .iter()
        .enumerate()
        .map(|(i, v)| json!({"objectIndex":i,"result":"Great","timeOffset":v}))
        .collect();
    objects.push(json!({"objectIndex":hits.len(),"result":"Miss","timeOffset":null}));
    let recorded = json!({"accuracy":0.9138,"judgementCounts":{"Great":hits.len(),"Miss":1}});
    data["gameplay"] = json!({
        "engine":"ppy-osu","engineVersion":"2026.1204.0","engineRevision":"revision-a",
        "protocolVersion":3,"status":"ok",
        "runtime":{"executionMode":"SingleThread","referenceStepMs":16},
        "source":{"client":"lazer","replayFormatVersion":CLIENT_BUILD},
        "recorded":recorded,
        "reconstructed":{
            "completed":true,
            "mismatch":{"detected":false,"metrics":{
                "score":false,"maxCombo":false,"judgementCounts":false,"accuracy":false,"finalCombo":null
            }},
            "accuracy":0.9138,
            "judgementCounts":{"Great":hits.len(),"Miss":1,"LargeTickMiss":2,"SliderTailHit":1},
            "timing":{"count":hits.len()},"objects":objects
        }
    });
    data
}

fn read(lib: &Library, start_ms: i64, end_ms: i64, days: &[i64]) -> LocalProfileAnalytics {
    lib.local_profile_analytics(
        VERSION,
        &LocalProfileAnalyticsRequest {
            start_ms,
            end_ms,
            day_boundaries_ms: days.to_vec(),
        },
    )
    .unwrap()
}

#[test]
fn profile_scope_deduplicates_and_counts_beyond_page_size_on_utc_buckets() {
    let mut lib = library();
    let report = partial();
    let start = 1_779_586_800_000;
    let middle = start + 23 * 60 * 60 * 1000;
    let end = middle + 25 * 60 * 60 * 1000;
    for i in 0..104i64 {
        store(
            &mut lib,
            &i.to_le_bytes(),
            MAP,
            meta(start + i, 0),
            VERSION,
            &report,
            true,
        );
    }
    // Same bytes and recomputed analysis do not create an extra attempt.
    let id = store(
        &mut lib,
        &0i64.to_le_bytes(),
        MAP,
        meta(start, 0),
        VERSION,
        &report,
        true,
    );
    lib.store_analysis(&id, "different-version", &report.to_string())
        .unwrap();
    store(
        &mut lib,
        b"stale",
        MAP,
        meta(middle, 0),
        "old",
        &report,
        true,
    );
    store(
        &mut lib,
        b"current",
        MAP,
        meta(end - 1, 0),
        VERSION,
        &report,
        true,
    );
    store(
        &mut lib,
        b"before",
        MAP,
        meta(start - 1, 0),
        VERSION,
        &report,
        true,
    );
    store(
        &mut lib,
        b"after",
        MAP,
        meta(end, 0),
        VERSION,
        &report,
        true,
    );
    store(
        &mut lib,
        b"unlinked",
        MAP,
        meta(start, 0),
        VERSION,
        &report,
        false,
    );
    store(
        &mut lib,
        b"other person",
        MAP,
        ReplayMetadata {
            player: "Other",
            ..meta(start, 0)
        },
        VERSION,
        &report,
        false,
    );

    let answer = read(&lib, start, end, &[start, middle, end]);
    assert_eq!(
        answer.coverage,
        LocalProfileCoverage {
            linked: 106,
            current: 105,
            partial: 105,
            ..Default::default()
        }
    );
    assert_eq!(
        answer.activity.iter().map(|d| d.count).collect::<Vec<_>>(),
        [104, 2]
    );
    assert!(answer.cohorts.is_empty()); // heuristic timing is not gameplay timing
    assert_eq!(read(&lib, start, end, &[middle, end]).activity[0].count, 2);
}

#[test]
fn emits_engine_real_ms_and_independent_root_and_accuracy_metrics() {
    let mut lib = library();
    let game = report(1.5, &[-15.0, 0.0, 15.0]);
    let id = store(&mut lib, b"game", MAP, meta(101, DT), VERSION, &game, true);
    let answer = read(&lib, 100, 103, &[]);
    let cohort = &answer.cohorts[0];
    assert_eq!(
        (cohort.mode, cohort.mods, cohort.clock_rate),
        ("osu!standard", DT, 1.5)
    );
    let attempt = &cohort.attempts[0];
    assert_eq!(attempt.id, id);
    let timing = attempt.timing.as_ref().unwrap();
    assert_eq!(
        (
            timing.count,
            timing.median_ms,
            timing.early,
            timing.late,
            timing.zero
        ),
        (3, 0.0, 1, 1, 1)
    );
    assert!((timing.ur_ms.unwrap() - 10.0 * (200.0f64 / 3.0).sqrt()).abs() < 1e-10);
    assert_eq!(
        attempt.judgements,
        Some(LocalProfileJudgements {
            count: 4,
            misses: 1
        })
    );
    assert_eq!(attempt.accuracy, Some(0.9138));
    assert_eq!(answer.coverage.timing, 1);
    assert_eq!(answer.coverage.accuracy, 1);
    assert_eq!(answer.coverage.judgements, 1);
    assert_eq!(
        answer.eligible_replays().collect::<Vec<_>>(),
        [(id.as_str(), 101)]
    );
}

#[test]
fn separates_cohorts_by_digest_client_build_mods_rate_and_report_engine() {
    let mut lib = library();
    let fast = report(1.5, &[-1.0, 2.0]);
    let slow = report(0.75, &[-1.0, 2.0]);
    for (i, map, mods, report) in [
        (1, MAP, DT | NC, &fast),
        (2, MAP, NC, &fast),                 // canonical NC
        (3, b"map B".as_slice(), NC, &fast), // same name and legacy hash
        (4, MAP, DT, &fast),                 // different even at the same clock rate
        (5, MAP, 1 << 8, &slow),
        (6, MAP, 0, &fast), // impossible under current import version
    ] {
        store(
            &mut lib,
            &[i],
            map,
            meta(i.into(), mods),
            VERSION,
            report,
            true,
        );
    }
    let mut new_revision = fast.clone();
    new_revision["gameplay"]["engineRevision"] = json!("revision-b");
    store(
        &mut lib,
        b"rev",
        MAP,
        meta(7, NC),
        VERSION,
        &new_revision,
        true,
    );
    let mut new_build = fast.clone();
    let different_build = CLIENT_BUILD + 1;
    new_build["provenance"]["client_version"] = json!(different_build);
    new_build["gameplay"]["source"]["replayFormatVersion"] = json!(different_build);
    store(
        &mut lib,
        b"build",
        MAP,
        ReplayMetadata {
            client_version: different_build,
            ..meta(8, NC)
        },
        VERSION,
        &new_build,
        true,
    );
    let mut stable = fast.clone();
    stable["provenance"]["client"] = json!("stable");
    stable["gameplay"]["source"]["client"] = json!("stable");
    stable["gameplay"]["reconstructed"]["mismatch"]["metrics"]["score"] = Value::Null;
    store(
        &mut lib,
        b"stable",
        MAP,
        ReplayMetadata {
            client: "stable",
            ..meta(9, NC)
        },
        VERSION,
        &stable,
        true,
    );
    let answer = read(&lib, 0, 20, &[]);
    assert_eq!(answer.coverage.linked, 9);
    assert_eq!(answer.coverage.eligible, 8);
    assert_eq!(answer.coverage.invalid, 1);
    assert_eq!(answer.cohorts.len(), 7);
    let same = answer
        .cohorts
        .iter()
        .find(|c| c.attempts.len() == 2)
        .unwrap();
    assert_eq!(same.mods, NC);
    assert_eq!(
        same.attempts
            .iter()
            .map(|a| a.played_at_ms)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(same.id, read(&lib, 1, 2, &[]).cohorts[0].id);
}

#[test]
fn excludes_incomplete_mismatch_and_unavailable_metrics_without_inventing_zero() {
    let mut lib = library();
    let base = report(1.0, &[-10.0, 10.0]);
    let mut unfinished = base.clone();
    unfinished["gameplay"]["reconstructed"]["completed"] = json!(false);
    let mut mismatch = base.clone();
    // Fail closed even if flags disagree about the reconciliation result.
    mismatch["gameplay"]["reconstructed"]["mismatch"]["metrics"]["accuracy"] = json!(true);
    let mut missing_check = base.clone();
    missing_check["gameplay"]["reconstructed"]["mismatch"]["metrics"]["judgementCounts"] =
        Value::Null;
    let mut timing_inconsistent = base.clone();
    timing_inconsistent["gameplay"]["reconstructed"]["timing"]["count"] = json!(7);
    let mut accuracy_inconsistent = base.clone();
    accuracy_inconsistent["gameplay"]["recorded"]["accuracy"] = json!(0.9);
    let mut conflicting_object = base.clone();
    conflicting_object["gameplay"]["reconstructed"]["objects"][1]["objectIndex"] = json!(0);
    let one_offset = report(1.0, &[0.0]);
    for (index, report) in [
        &unfinished,
        &mismatch,
        &missing_check,
        &timing_inconsistent,
        &accuracy_inconsistent,
        &conflicting_object,
        &one_offset,
    ]
    .into_iter()
    .enumerate()
    {
        store(
            &mut lib,
            &[index as u8],
            MAP,
            meta(index as i64, 0),
            VERSION,
            report,
            true,
        );
    }
    let answer = read(&lib, 0, 10, &[]);
    assert_eq!(
        answer.coverage,
        LocalProfileCoverage {
            linked: 7,
            current: 7,
            complete: 6,
            partial: 1,
            eligible: 4,
            mismatched: 1,
            invalid: 1,
            timing: 2,
            accuracy: 2,
            judgements: 3,
        }
    );
    let attempts = &answer.cohorts[0].attempts;
    assert!(attempts[0].timing.is_none());
    assert!(attempts[1].accuracy.is_none());
    assert!(attempts[2].judgements.is_none());
    let single = attempts[3].timing.as_ref().unwrap();
    assert_eq!((single.count, single.zero, single.ur_ms), (1, 1, None));
}

#[test]
fn trend_uses_per_attempt_medians_only_above_the_five_by_twenty_gate() {
    let mut lib = library();
    for (index, value) in [-10.0, -1.0, 4.0, 7.0].into_iter().enumerate() {
        store(
            &mut lib,
            &[index as u8],
            MAP,
            meta(index as i64, 0),
            VERSION,
            &report(1.0, &[value; 20]),
            true,
        );
    }
    store(
        &mut lib,
        b"small",
        MAP,
        meta(4, 0),
        VERSION,
        &report(1.0, &[-999.0; 19]),
        true,
    );
    assert!(read(&lib, 0, 10, &[]).cohorts[0].trend.is_none());
    store(
        &mut lib,
        b"last",
        MAP,
        meta(5, 0),
        VERSION,
        &report(1.0, &[8.0; 120]),
        true,
    );
    let answer = read(&lib, 0, 10, &[]);
    assert_eq!(answer.cohorts[0].attempts.len(), 6);
    assert_eq!(
        answer.cohorts[0].trend,
        Some(LocalProfileTrend {
            attempt_count: 5,
            median_ms: 4.0,
            median_ur_ms: 0.0,
        })
    );
}

#[test]
fn rejects_invalid_half_open_windows_and_bucket_boundaries() {
    let lib = library();
    for (start_ms, end_ms, day_boundaries_ms) in [
        (2, 2, vec![]),
        (0, 10, vec![1]),
        (0, 10, vec![0, 7, 5]),
        (0, 10, vec![0, 0, 10]),
        (0, 10, vec![-1, 10]),
        (0, 10, vec![0, 11]),
        (0, 1000, (0..368).collect()),
        (i64::MIN, 10, vec![]),
    ] {
        assert!(matches!(
            lib.local_profile_analytics(
                VERSION,
                &LocalProfileAnalyticsRequest {
                    start_ms,
                    end_ms,
                    day_boundaries_ms
                }
            ),
            Err(Error::InvalidProfileWindow)
        ));
    }
    let empty = read(&lib, 0, 10, &[0, 10]);
    assert_eq!(empty.activity[0].count, 0);
    assert_eq!(empty.coverage, LocalProfileCoverage::default());
    let fresh = LocalProfileAnalytics::empty(&LocalProfileAnalyticsRequest {
        start_ms: 0,
        end_ms: 10,
        day_boundaries_ms: vec![0, 10],
    })
    .unwrap();
    assert_eq!(fresh.activity, empty.activity);
    assert_eq!(fresh.coverage, empty.coverage);
    assert!(matches!(
        LocalProfileAnalytics::empty(&LocalProfileAnalyticsRequest {
            start_ms: 0,
            end_ms: 0,
            day_boundaries_ms: Vec::new(),
        }),
        Err(Error::InvalidProfileWindow),
    ));
}
