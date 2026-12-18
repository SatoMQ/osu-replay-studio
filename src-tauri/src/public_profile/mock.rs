//! In-process protocol fixture. No sockets, HTTP client, operating-system credentials or remote avatars.
use super::client::{
    Credentials, Query, Reply, Request, ScoreList, Transport, TransportError, DEMO_ID, DEMO_SECRET,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;

const TOKEN_TTL_SECONDS: u32 = 300;
const RETRY_AFTER_SECONDS: u32 = 30;

#[derive(Deserialize)]
struct Fixture {
    user: Value,
    best: Value,
    recent: Value,
}

fn library() -> &'static [Fixture; 2] {
    static DATA: OnceLock<[Fixture; 2]> = OnceLock::new();
    DATA.get_or_init(|| {
        [
            include_str!("mock/rose-circuit.json"),
            include_str!("mock/slate-echo.json"),
        ]
        .map(|json| serde_json::from_str(json).expect("bundled synthetic profile fixture"))
    })
}

fn lookup(query: &Query) -> Option<&'static Fixture> {
    library().iter().find(|f| match query {
        Query::Name(name) => f.user["username"]
            .as_str()
            .is_some_and(|n| n.eq_ignore_ascii_case(name.trim())),
        Query::Id(id) => f.user["id"].as_u64() == Some(*id),
    })
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Scenario {
    #[default]
    Ok,
    UnauthorizedOnce,
    Unauthorized,
    Forbidden,
    NotFound,
    RateLimited,
    ServerError,
    NetworkError,
}

// Tokens on this fixture are obvious non-secrets, unusable anywhere else. They and their
// expiry exist only in this object. Debug intentionally not implemented on state containing tokens.
#[derive(Default)]
pub struct MockTransport {
    scenario: Scenario,
    fail_once: bool,
    serial: u64,
    token: Option<(String, i64)>,
}

fn reply(status: u16, body: Value) -> Reply {
    Reply {
        status,
        retry_after_secs: None,
        body,
    }
}
fn rejected(status: u16, error: &'static str) -> Reply {
    reply(status, json!({ "error": error }))
}

impl MockTransport {
    /// Set from an explicit mock-control UI action. Unknown strings leave the previous scenario untouched.
    pub fn set_scenario(&mut self, value: &str) -> bool {
        let scenario = match value {
            "ok" => Scenario::Ok,
            "unauthorized_once" => Scenario::UnauthorizedOnce,
            "unauthorized" => Scenario::Unauthorized,
            "forbidden" => Scenario::Forbidden,
            "not_found" => Scenario::NotFound,
            "rate_limited" => Scenario::RateLimited,
            "server_error" => Scenario::ServerError,
            "network_error" => Scenario::NetworkError,
            _ => return false,
        };
        self.scenario = scenario;
        self.fail_once = scenario == Scenario::UnauthorizedOnce;
        true
    }

    pub fn scenario(&self) -> &'static str {
        match self.scenario {
            Scenario::Ok => "ok",
            Scenario::UnauthorizedOnce => "unauthorized_once",
            Scenario::Unauthorized => "unauthorized",
            Scenario::Forbidden => "forbidden",
            Scenario::NotFound => "not_found",
            Scenario::RateLimited => "rate_limited",
            Scenario::ServerError => "server_error",
            Scenario::NetworkError => "network_error",
        }
    }

    fn grant(
        &mut self,
        credentials: &Credentials,
        grant_type: &str,
        scope: &str,
        now: i64,
    ) -> Reply {
        if grant_type != "client_credentials" || scope != "public" {
            return rejected(400, "unsupported_grant_or_scope");
        }
        if credentials.client_id != DEMO_ID || credentials.client_secret != DEMO_SECRET {
            return rejected(401, "invalid_client");
        }
        let Some(next) = self.serial.checked_add(1) else {
            return rejected(503, "fixture_token_limit");
        };
        let Some(expires_at) = now.checked_add(i64::from(TOKEN_TTL_SECONDS) * 1000) else {
            return rejected(400, "fixture_clock_out_of_range");
        };
        self.serial = next;
        let token = format!("replay-studio-fixture-{next}");
        self.token = Some((token.clone(), expires_at));
        reply(
            200,
            json!({"access_token": token, "token_type": "Bearer", "expires_in": TOKEN_TTL_SECONDS}),
        )
    }

    fn authorization_error(&mut self, bearer: &str, now: i64) -> Option<Reply> {
        if !self
            .token
            .as_ref()
            .is_some_and(|(issued, expires)| now < *expires && issued == bearer)
        {
            return Some(rejected(401, "invalid_token"));
        }
        match self.scenario {
            Scenario::UnauthorizedOnce if self.fail_once => {
                self.fail_once = false;
                self.token = None;
                Some(rejected(401, "invalid_token"))
            }
            Scenario::Unauthorized => Some(rejected(401, "invalid_token")),
            Scenario::Forbidden => Some(rejected(403, "forbidden")),
            Scenario::NotFound => Some(rejected(404, "not_found")),
            Scenario::RateLimited => Some(Reply {
                status: 429,
                retry_after_secs: Some(RETRY_AFTER_SECONDS),
                body: json!({"error":"rate_limited"}),
            }),
            Scenario::ServerError => Some(rejected(503, "fixture_service_unavailable")),
            _ => None,
        }
    }
}

impl Transport for MockTransport {
    fn send(&mut self, req: Request<'_>, now_ms: i64) -> Result<Reply, TransportError> {
        if self.scenario == Scenario::NetworkError {
            return Err(TransportError);
        }
        Ok(match req {
            Request::Grant {
                credentials,
                grant_type,
                scope,
            } => self.grant(credentials, grant_type, scope, now_ms),
            Request::User { token, query } => {
                if let Some(error) = self.authorization_error(token, now_ms) {
                    return Ok(error);
                }
                lookup(query).map_or_else(
                    || rejected(404, "not_found"),
                    |f| reply(200, f.user.clone()),
                )
            }
            Request::Scores { token, id, kind } => {
                if let Some(error) = self.authorization_error(token, now_ms) {
                    return Ok(error);
                }
                lookup(&Query::Id(id)).map_or_else(
                    || rejected(404, "not_found"),
                    |f| {
                        reply(
                            200,
                            match kind {
                                ScoreList::Best => f.best.clone(),
                                ScoreList::Recent => f.recent.clone(),
                            },
                        )
                    },
                )
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn issued(m: &mut MockTransport, now: i64) -> String {
        let r = m
            .send(
                Request::Grant {
                    credentials: &Credentials {
                        client_id: DEMO_ID.into(),
                        client_secret: DEMO_SECRET.into(),
                    },
                    grant_type: "client_credentials",
                    scope: "public",
                },
                now,
            )
            .ok()
            .unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body["token_type"], "Bearer");
        assert_eq!(r.body["expires_in"], TOKEN_TTL_SECONDS);
        r.body["access_token"].as_str().unwrap().into()
    }
    fn user(m: &mut MockTransport, bearer: &str, query: Query, now: i64) -> Reply {
        m.send(
            Request::User {
                token: bearer,
                query: &query,
            },
            now,
        )
        .ok()
        .unwrap()
    }
    #[test]
    fn rejects_nonfixture_grants_and_tokens_expire_at_exact_boundary() {
        let mut m = MockTransport::default();
        for (client_id, secret, flow, scope, status) in [
            ("wrong", DEMO_SECRET, "client_credentials", "public", 401),
            (DEMO_ID, "wrong", "client_credentials", "public", 401),
            (DEMO_ID, DEMO_SECRET, "authorization_code", "public", 400),
            (DEMO_ID, DEMO_SECRET, "client_credentials", "identify", 400),
        ] {
            let r = m
                .send(
                    Request::Grant {
                        credentials: &Credentials {
                            client_id: client_id.into(),
                            client_secret: secret.into(),
                        },
                        grant_type: flow,
                        scope,
                    },
                    0,
                )
                .ok()
                .unwrap();
            assert_eq!(r.status, status);
            assert!(r.body.get("access_token").is_none());
        }
        let token = issued(&mut m, 42);
        let id = || Query::Id(9_100_000_001);
        assert_eq!(user(&mut m, "arbitrary", id(), 50).status, 401);
        assert_eq!(user(&mut m, &token, id(), 300_041).status, 200);
        assert_eq!(user(&mut m, &token, id(), 300_042).status, 401);
        assert_ne!(issued(&mut m, 300_043), token);
    }
    #[test]
    fn exact_nick_and_canonical_id_resolve_same_profile_and_bounded_score_sets() {
        let mut m = MockTransport::default();
        let token = issued(&mut m, 0);
        for (name, id) in [
            (" ROSE circuit ", 9_100_000_001u64),
            ("slate echo", 9_100_000_002),
        ] {
            let a = user(&mut m, &token, Query::Name(name.into()), 1);
            let b = user(&mut m, &token, Query::Id(id), 1);
            assert_eq!(a.status, 200);
            assert_eq!(a.body, b.body);
            assert_eq!(b.body["id"], id);
            assert_eq!(
                b.body["rank_history"]["data"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap(),
                &b.body["statistics"]["global_rank"]
            );
            assert!(b.body["rank_history"]["end_ms"].as_i64().is_some());
            for kind in [ScoreList::Best, ScoreList::Recent] {
                let r = m
                    .send(
                        Request::Scores {
                            token: &token,
                            id,
                            kind,
                        },
                        1,
                    )
                    .ok()
                    .unwrap();
                assert_eq!(r.status, 200);
                let items = r.body.as_array().unwrap();
                assert!((3..=5).contains(&items.len()));
                assert!(items.iter().all(|s| s["accuracy"]
                    .as_f64()
                    .is_some_and(|v| (0.0..=1.0).contains(&v))));
                match kind {
                    ScoreList::Best => assert!(items
                        .windows(2)
                        .all(|p| p[0]["pp"].as_f64() >= p[1]["pp"].as_f64())),
                    ScoreList::Recent => {
                        assert!(items.windows(2).all(
                            |p| p[0]["played_at_ms"].as_i64() >= p[1]["played_at_ms"].as_i64()
                        ));
                        assert!(items.iter().any(|s| s["pp"].is_null()));
                    }
                }
            }
        }
        assert_eq!(
            user(&mut m, &token, Query::Name("Rose".into()), 2).status,
            404
        );
        assert_eq!(user(&mut m, &token, Query::Id(1), 2).status, 404);
        assert_eq!(
            m.send(
                Request::Scores {
                    token: &token,
                    id: 1,
                    kind: ScoreList::Best
                },
                2
            )
            .ok()
            .unwrap()
            .status,
            404
        );
    }
    #[test]
    fn injected_failures_and_one_shot_unauthorized_do_not_change_fixture_contents() {
        let mut m = MockTransport::default();
        let token = issued(&mut m, 0);
        let q = || Query::Id(9_100_000_002);
        for (scenario, status) in [
            ("forbidden", 403),
            ("not_found", 404),
            ("rate_limited", 429),
            ("server_error", 503),
            ("unauthorized", 401),
        ] {
            assert!(m.set_scenario(scenario));
            assert_eq!(m.scenario(), scenario);
            let r = user(&mut m, &token, q(), 1);
            assert_eq!(r.status, status);
            assert_eq!(
                r.retry_after_secs,
                (status == 429).then_some(RETRY_AFTER_SECONDS)
            );
        }
        assert!(!m.set_scenario("other"));
        assert_eq!(m.scenario(), "unauthorized");
        assert!(m.set_scenario("network_error"));
        assert!(m
            .send(
                Request::User {
                    token: &token,
                    query: &q()
                },
                1
            )
            .is_err());
        assert!(m.set_scenario("unauthorized_once"));
        assert_eq!(user(&mut m, &token, q(), 1).status, 401);
        assert_eq!(user(&mut m, &token, q(), 2).status, 401);
        let replacement = issued(&mut m, 3);
        assert_eq!(user(&mut m, &replacement, q(), 4).status, 200);
        assert!(m.set_scenario("ok"));
        assert_eq!(
            user(&mut m, &replacement, q(), 5).body["username"],
            "Slate Echo"
        );
    }
}
