use super::*;
use serde_json::json;
use std::collections::VecDeque;

const NOW: i64 = 1_798_000_000_000;
const ID: u64 = 9_100_000_001;
#[derive(Default)]
struct Memory {
    saved: Option<Cached>,
    writes: usize,
    reads: usize,
}
impl Cache for Memory {
    fn read(&mut self, q: &Query) -> Result<Option<Cached>, ClientError> {
        self.reads += 1;
        Ok(self
            .saved
            .as_ref()
            .filter(|v| q.matches(&v.profile))
            .cloned())
    }
    fn put(&mut self, v: &Cached) -> Result<(), ClientError> {
        self.writes += 1;
        self.saved = Some(v.clone());
        Ok(())
    }
}
enum Action {
    Code(u16, Option<u32>),
    Network,
    Raw(Value),
}
#[derive(Default)]
struct Script {
    actions: VecDeque<(&'static str, Action)>,
    calls: Vec<&'static str>,
    bad_id: bool,
    token_count: usize,
}
impl Script {
    fn fault(&mut self, at: &'static str, action: Action) {
        self.actions.push_back((at, action))
    }
    fn count(&self, k: &str) -> usize {
        self.calls.iter().filter(|n| **n == k).count()
    }
}
impl Transport for Script {
    fn send(&mut self, req: Request<'_>, _: i64) -> Result<Reply, TransportError> {
        let name = match &req {
            Request::Grant { .. } => "grant",
            Request::User { .. } => "user",
            Request::Scores {
                kind: ScoreList::Best,
                ..
            } => "best",
            Request::Scores {
                kind: ScoreList::Recent,
                ..
            } => "recent",
        };
        self.calls.push(name);
        if self.actions.front().is_some_and(|(k, _)| *k == name) {
            let (_, act) = self.actions.pop_front().unwrap();
            return match act {
                Action::Code(status, retry_after_secs) => Ok(Reply {
                    status,
                    retry_after_secs,
                    body: json!({"error":"private-error-never-forwarded"}),
                }),
                Action::Network => Err(TransportError),
                Action::Raw(body) => Ok(Reply {
                    status: 200,
                    retry_after_secs: None,
                    body,
                }),
            };
        }
        let body = match req {
            Request::Grant {
                credentials,
                grant_type,
                scope,
            } => {
                assert_eq!(grant_type, "client_credentials");
                assert_eq!(scope, "public");
                assert_eq!(credentials.client_id, DEMO_ID);
                assert_eq!(credentials.client_secret, DEMO_SECRET);
                self.token_count += 1;
                json!({"access_token":format!("nonsecret-test-token-{}",self.token_count),"token_type":"Bearer","expires_in":300})
            }
            Request::User { token, query } => {
                assert_eq!(token, format!("nonsecret-test-token-{}", self.token_count));
                assert!(matches!(query, Query::Name(_) | Query::Id(ID)));
                json!({"id":if self.bad_id {ID+1}else{ID},"username":"Rose Circuit","avatar_key":"rose","country_code":"KZ",
                       "statistics":{"pp":512.25,"hit_accuracy":97.75,"global_rank":123456,"country_rank":null},
                       "rank_history":{"data":[126000,123456],"end_ms":NOW}})
            }
            Request::Scores { token, id, kind } => {
                assert_eq!(token, format!("nonsecret-test-token-{}", self.token_count));
                assert_eq!(id, ID);
                json!([{"id":if kind==ScoreList::Best {17}else{19},"beatmapset":{"title":"Night"},"beatmap":{"version":"Dense"},
                        "rank":"A","mods":[{"acronym":"HD"}],"accuracy":0.9925,"pp":null,"played_at_ms":NOW-1000}])
            }
        };
        Ok(Reply {
            status: 200,
            retry_after_secs: None,
            body,
        })
    }
}
fn run(c: &mut Client, t: &mut Script, db: &mut Memory, force: bool, now: i64) -> Lookup {
    c.lookup(t, db, &Credentials::synthetic(), Query::Id(ID), force, now)
}
#[test]
fn credential_grant_percent_units_cache_canonical_id_and_privacy() {
    let (mut c, mut t, mut db) = (Client::default(), Script::default(), Memory::default());
    let first = c.lookup(
        &mut t,
        &mut db,
        &Credentials::synthetic(),
        Query::Name("  rOsE cirCUit  ".into()),
        false,
        NOW,
    );
    assert_eq!(first.status, "refreshed");
    assert_eq!(first.updated_at_ms, Some(NOW));
    let p = first.profile.as_ref().unwrap();
    assert_eq!(p.id, ID);
    assert_eq!(p.accuracy, Some(97.75));
    assert!((p.best[0].accuracy - 99.25).abs() < 1e-10);
    assert!(p.best[0].pp.is_none());
    assert_eq!(p.rank_history_end_ms, Some(NOW));
    assert!(p.country_rank.is_none());
    assert_eq!(t.calls, ["grant", "user", "best", "recent"]);
    let second = run(&mut c, &mut t, &mut db, false, NOW + FRESH_MS - 1);
    assert_eq!(second.status, "fresh_cache");
    assert_eq!(second.updated_at_ms, Some(NOW));
    assert_eq!(db.writes, 1);
    assert_eq!(t.calls.len(), 4);
    assert_eq!(
        Client::cached_status(&mut db, &Query::Id(ID), NOW + FRESH_MS)
            .unwrap()
            .unwrap()
            .status,
        "stale_cache"
    );
    let ui = serde_json::to_string(&second).unwrap();
    for forbidden in [
        "client_secret",
        DEMO_SECRET,
        "nonsecret-test-token",
        "access_token",
        "private-error",
    ] {
        assert!(!ui.contains(forbidden))
    }
}
#[test]
fn early_reissue_expiry_one_replay_and_reset() {
    let (mut c, mut t, mut db) = (Client::default(), Script::default(), Memory::default());
    for elapsed in [0, 269_999] {
        assert_eq!(
            run(&mut c, &mut t, &mut db, true, NOW + elapsed).status,
            "refreshed"
        )
    }
    assert_eq!(t.count("grant"), 1);
    assert_eq!(
        run(&mut c, &mut t, &mut db, true, NOW + 270_000).status,
        "refreshed"
    );
    assert_eq!(t.count("grant"), 2);
    t.fault("best", Action::Code(401, None));
    assert_eq!(
        run(&mut c, &mut t, &mut db, true, NOW + 270_010).status,
        "refreshed"
    );
    assert_eq!(t.count("grant"), 3);
    t.fault("user", Action::Code(401, None));
    t.fault("recent", Action::Code(401, None));
    let after = run(&mut c, &mut t, &mut db, true, NOW + 270_020);
    assert_eq!(after.status, "error");
    assert_eq!(after.error.unwrap().kind, "unauthorized");
    assert!(after.profile.is_none());
    assert_eq!(t.count("grant"), 4);
    assert_eq!(db.writes, 4);
    c.reset();
    assert_eq!(
        run(&mut c, &mut t, &mut db, true, NOW + 270_030).status,
        "refreshed"
    );
    assert_eq!(t.count("grant"), 5)
}
#[test]
fn cooldown_bounded_no_retry_storm_and_no_timestamp_advance() {
    let (mut c, mut t, mut db) = (Client::default(), Script::default(), Memory::default());
    run(&mut c, &mut t, &mut db, true, NOW);
    t.fault("user", Action::Code(429, Some(2)));
    let missing = run(&mut c, &mut t, &mut db, true, NOW + 100);
    assert_eq!(missing.status, "stale_cache");
    assert_eq!(missing.error.unwrap().retry_after_ms, Some(2000));
    assert_eq!(missing.updated_at_ms, Some(NOW));
    let before = t.calls.len();
    let blocked = run(&mut c, &mut t, &mut db, true, NOW + 150);
    assert_eq!(blocked.error.unwrap().retry_after_ms, Some(1950));
    assert_eq!(t.calls.len(), before);
    assert_eq!(
        run(&mut c, &mut t, &mut db, false, NOW + 200).status,
        "fresh_cache"
    );
    assert_eq!(t.calls.len(), before);
    assert_eq!(
        run(&mut c, &mut t, &mut db, true, NOW + 2100).status,
        "refreshed"
    );
    c.reset();
    t.fault("grant", Action::Code(429, Some(u32::MAX)));
    assert_eq!(
        run(&mut c, &mut t, &mut db, true, NOW + 2200)
            .error
            .unwrap()
            .retry_after_ms,
        Some(86_400_000)
    );
}
#[test]
fn temporary_failure_only_can_use_bounded_stale_and_not_other_identity() {
    let (mut c, mut t, mut db) = (Client::default(), Script::default(), Memory::default());
    run(&mut c, &mut t, &mut db, true, NOW);
    for failure in [Action::Code(503, None), Action::Network] {
        t.fault("recent", failure);
        let hit = run(&mut c, &mut t, &mut db, true, NOW + MAX_STALE_MS);
        assert_eq!(hit.status, "stale_cache");
        assert_eq!(hit.updated_at_ms, Some(NOW));
        assert_eq!(db.writes, 1);
    }
    t.fault("recent", Action::Network);
    let expired = run(&mut c, &mut t, &mut db, true, NOW + MAX_STALE_MS + 1);
    assert_eq!(expired.status, "error");
    assert!(expired.profile.is_none());
    assert_eq!(expired.error.unwrap().kind, "network");
    t.fault("user", Action::Network);
    let miss = c.lookup(
        &mut t,
        &mut db,
        &Credentials::synthetic(),
        Query::Name("different".into()),
        false,
        NOW + 1,
    );
    assert!(miss.profile.is_none());
    assert!(Client::cached_status(&mut db, &Query::Id(ID), NOW - 1)
        .unwrap()
        .is_none());
}
#[test]
fn authoritative_failures_never_serve_misidentified_or_partial_profile() {
    let (mut c, mut t, mut db) = (Client::default(), Script::default(), Memory::default());
    run(&mut c, &mut t, &mut db, true, NOW);
    for (status, kind) in [
        (403, "forbidden"),
        (404, "not_found"),
        (418, "invalid_response"),
    ] {
        t.fault("user", Action::Code(status, None));
        let v = run(&mut c, &mut t, &mut db, true, NOW + 1);
        assert_eq!(v.error.unwrap().kind, kind);
        assert!(v.profile.is_none());
    }
    t.bad_id = true;
    let v = run(&mut c, &mut t, &mut db, true, NOW + 2);
    assert_eq!(v.error.unwrap().kind, "invalid_response");
    t.bad_id = false;
    t.fault("recent", Action::Raw(json!([{"accuracy":999}])));
    let v = run(&mut c, &mut t, &mut db, true, NOW + 3);
    assert_eq!(v.error.unwrap().kind, "invalid_response");
    assert_eq!(db.writes, 1);
    assert_eq!(db.saved.as_ref().unwrap().updated_at_ms, NOW);
}
#[test]
fn invalid_inputs_never_reach_transport_and_token_errors_are_redacted() {
    let (mut c, mut t, mut db) = (Client::default(), Script::default(), Memory::default());
    for query in [
        Query::Name(" ".into()),
        Query::Name("bad\nname".into()),
        Query::Id(0),
    ] {
        assert_eq!(
            c.lookup(&mut t, &mut db, &Credentials::synthetic(), query, true, NOW)
                .error
                .unwrap()
                .kind,
            "invalid_input"
        );
    }
    let bogus = Credentials {
        client_id: "".into(),
        client_secret: "not-demo".into(),
    };
    assert_eq!(
        c.lookup(&mut t, &mut db, &bogus, Query::Id(ID), true, NOW)
            .error
            .unwrap()
            .kind,
        "invalid_credentials"
    );
    assert_eq!(t.calls.len(), 0);
    assert_eq!(db.reads, 0);
    t.fault("grant", Action::Code(401, None));
    let e = run(&mut c, &mut t, &mut db, true, NOW);
    assert_eq!(e.error.unwrap().kind, "invalid_credentials");
    t.fault(
        "grant",
        Action::Raw(json!({"access_token":"multi word","token_type":"Bearer","expires_in":30})),
    );
    assert_eq!(
        run(&mut c, &mut t, &mut db, true, NOW + 2)
            .error
            .unwrap()
            .kind,
        "invalid_response"
    );
    assert_eq!(db.writes, 0);
    assert_eq!(t.count("user"), 0);
}
#[test]
fn avatar_is_never_an_external_address_and_uncached_failed_response_is_atomic() {
    let (mut c, mut t, mut db) = (Client::default(), Script::default(), Memory::default());
    t.fault("user",Action::Raw(json!({"id":ID,"username":"Rose Circuit","avatar_key":"https://external.invalid/p.png","country_code":"KZ","statistics":{}})));
    assert_eq!(
        run(&mut c, &mut t, &mut db, true, NOW).error.unwrap().kind,
        "invalid_response"
    );
    assert_eq!(t.count("best"), 0);
    assert_eq!(db.writes, 0);
}
