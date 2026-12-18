//! Public profile domain. This module has no socket, URL, system vault or Tauri dependency.
//! Each operation captures one clock value; its caller serializes access to Client.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

pub const DEMO_ID: &str = "replay-studio-demo";
pub const DEMO_SECRET: &str = "synthetic-local-only";
pub const FRESH_MS: i64 = 15 * 60 * 1000;
pub const MAX_STALE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const MAX_TIMESTAMP: i64 = 253_402_300_799_999;
const MAX_ID: u64 = 9_007_199_254_740_991;

pub struct Credentials {
    pub client_id: String,
    pub client_secret: String,
}
impl Credentials {
    pub fn synthetic() -> Self {
        Self {
            client_id: DEMO_ID.into(),
            client_secret: DEMO_SECRET.into(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Query {
    Name(String),
    Id(u64),
}

impl Query {
    fn normalized(&self) -> Result<Self, ClientError> {
        match self {
            Self::Name(s) if usable_text(s.trim(), 64) => Ok(Self::Name(s.trim().to_owned())),
            Self::Id(id) if valid_id(*id) => Ok(self.clone()),
            _ => Err(ClientError::new("invalid_input")),
        }
    }
    fn matches(&self, p: &Profile) -> bool {
        match self {
            Self::Id(id) => *id == p.id,
            Self::Name(s) => s.eq_ignore_ascii_case(&p.username),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScoreList {
    Best,
    Recent,
}

// Requests and credentials deliberately have no Serialize/Debug implementations.
pub enum Request<'a> {
    Grant {
        credentials: &'a Credentials,
        grant_type: &'static str,
        scope: &'static str,
    },
    User {
        token: &'a str,
        query: &'a Query,
    },
    Scores {
        token: &'a str,
        id: u64,
        kind: ScoreList,
    },
}
pub struct Reply {
    pub status: u16,
    pub retry_after_secs: Option<u32>,
    pub body: Value,
}
#[derive(Debug)]
pub struct TransportError;
pub trait Transport {
    fn send(&mut self, req: Request<'_>, now_ms: i64) -> Result<Reply, TransportError>;
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Score {
    pub id: u64,
    pub title: String,
    pub difficulty: String,
    pub grade: String,
    pub mods: Vec<String>,
    /// Percent 0..100. The wire score uses a fraction; conversion is performed once.
    pub accuracy: f64,
    pub pp: Option<f64>,
    pub played_at_ms: i64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    pub id: u64,
    pub username: String,
    /// Local artwork identifier, never an address.
    pub avatar_key: String,
    pub country_code: String,
    pub pp: Option<f64>,
    /// Percent 0..100.
    pub accuracy: Option<f64>,
    pub global_rank: Option<u64>,
    pub country_rank: Option<u64>,
    /// Chronological daily observations ending at the explicit fixture timestamp.
    pub rank_history: Vec<u64>,
    pub rank_history_end_ms: Option<i64>,
    pub best: Vec<Score>,
    pub recent: Vec<Score>,
}

fn valid_id(id: u64) -> bool {
    (1..=MAX_ID).contains(&id)
}
fn valid_time(ms: i64) -> bool {
    (0..=MAX_TIMESTAMP).contains(&ms)
}
fn usable_text(s: &str, len: usize) -> bool {
    !s.trim().is_empty() && s.len() <= len && !s.chars().any(char::is_control)
}
fn percent(p: f64) -> bool {
    (0.0..=100.0).contains(&p)
}
fn pp_valid(value: Option<f64>) -> bool {
    value.is_none_or(|p| p.is_finite() && p >= 0.0)
}
fn valid_scores(scores: &[Score]) -> bool {
    let mut ids = HashSet::new();
    scores.len() <= 100
        && scores.iter().all(|s| {
            valid_id(s.id)
                && ids.insert(s.id)
                && usable_text(&s.title, 512)
                && usable_text(&s.difficulty, 256)
                && matches!(
                    s.grade.as_str(),
                    "XH" | "X" | "SH" | "S" | "A" | "B" | "C" | "D" | "F"
                )
                && s.mods.len() <= 16
                && s.mods.iter().all(|m| {
                    !m.is_empty()
                        && m.len() <= 5
                        && m.bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                })
                && percent(s.accuracy)
                && pp_valid(s.pp)
                && valid_time(s.played_at_ms)
        })
}
impl Profile {
    pub fn validate(&self) -> bool {
        valid_id(self.id)
            && usable_text(&self.username, 64)
            && self.username.trim() == self.username
            && (1..=64).contains(&self.avatar_key.len())
            && self
                .avatar_key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
            && self.country_code.len() == 2
            && self.country_code.bytes().all(|b| b.is_ascii_uppercase())
            && pp_valid(self.pp)
            && self.accuracy.is_none_or(percent)
            && self.global_rank.is_none_or(valid_id)
            && self.country_rank.is_none_or(valid_id)
            && self.rank_history.len() <= 366
            && self.rank_history.iter().all(|r| valid_id(*r))
            && match self.rank_history_end_ms {
                None => self.rank_history.is_empty(),
                Some(ms) => {
                    !self.rank_history.is_empty()
                        && valid_time(ms)
                        && ms >= (self.rank_history.len() as i64 - 1) * 86_400_000
                }
            }
            && valid_scores(&self.best)
            && valid_scores(&self.recent)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Cached {
    pub updated_at_ms: i64,
    pub profile: Profile,
}
pub trait Cache {
    fn read(&mut self, query: &Query) -> Result<Option<Cached>, ClientError>;
    /// One profile plus both score lists; never write a partial refresh.
    fn put(&mut self, value: &Cached) -> Result<(), ClientError>;
}
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ClientError {
    pub kind: String,
    /// Remaining delay, not a wall-clock timestamp.
    pub retry_after_ms: Option<i64>,
}
impl ClientError {
    pub fn new(kind: &'static str) -> Self {
        Self {
            kind: kind.to_owned(),
            retry_after_ms: None,
        }
    }
    fn cooldown(ms: i64) -> Self {
        Self {
            kind: "rate_limited".into(),
            retry_after_ms: Some(ms),
        }
    }
    fn permits_stale(&self) -> bool {
        matches!(self.kind.as_str(), "rate_limited" | "network" | "server")
    }
}
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Lookup {
    pub status: String,
    pub profile: Option<Profile>,
    pub updated_at_ms: Option<i64>,
    pub error: Option<ClientError>,
}
impl Lookup {
    fn from_cache(status: &'static str, v: Cached, error: Option<ClientError>) -> Self {
        Self {
            status: status.into(),
            profile: Some(v.profile),
            updated_at_ms: Some(v.updated_at_ms),
            error,
        }
    }
    pub fn failure(error: ClientError) -> Self {
        Self {
            status: "error".into(),
            profile: None,
            updated_at_ms: None,
            error: Some(error),
        }
    }
}

struct Access {
    value: String,
    issued_at: i64,
    renew_at: i64,
}
#[derive(Default)]
pub struct Client {
    access: Option<Access>,
    retry_at: Option<i64>,
}
impl Client {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn cached(
        cache: &mut dyn Cache,
        q: &Query,
        now: i64,
    ) -> Result<Option<(Cached, bool)>, ClientError> {
        if !valid_time(now) {
            return Err(ClientError::new("invalid_input"));
        }
        let Some(v) = cache.read(q)? else {
            return Ok(None);
        };
        if !valid_time(v.updated_at_ms) || !v.profile.validate() || !q.matches(&v.profile) {
            return Err(ClientError::new("storage"));
        }
        let age = now.saturating_sub(v.updated_at_ms);
        if !(0..=MAX_STALE_MS).contains(&age) {
            return Ok(None);
        }
        Ok(Some((v, age < FRESH_MS)))
    }

    /// Passive restore: never touches transport, vault or token. An expired-but-retained
    /// result is marked stale even if no refresh was attempted.
    pub fn cached_status(
        cache: &mut dyn Cache,
        query: &Query,
        now_ms: i64,
    ) -> Result<Option<Lookup>, ClientError> {
        let q = query.normalized()?;
        Ok(Self::cached(cache, &q, now_ms)?.map(|(v, fresh)| {
            Lookup::from_cache(if fresh { "fresh_cache" } else { "stale_cache" }, v, None)
        }))
    }

    pub fn lookup(
        &mut self,
        transport: &mut dyn Transport,
        cache: &mut dyn Cache,
        credentials: &Credentials,
        query: Query,
        force: bool,
        now_ms: i64,
    ) -> Lookup {
        match self.try_lookup(transport, cache, credentials, query, force, now_ms) {
            Ok(v) => v,
            Err(e) => Lookup::failure(e),
        }
    }
    fn try_lookup(
        &mut self,
        transport: &mut dyn Transport,
        cache: &mut dyn Cache,
        credentials: &Credentials,
        query: Query,
        force: bool,
        now: i64,
    ) -> Result<Lookup, ClientError> {
        // The vault and transport own credential identity; only structurally valid pairs are usable.
        if !usable_text(&credentials.client_id, 128)
            || !usable_text(&credentials.client_secret, 4096)
        {
            self.access = None;
            return Err(ClientError::new("invalid_credentials"));
        }
        let q = query.normalized()?;
        let cache_hit = Self::cached(cache, &q, now)?;
        if !force && cache_hit.as_ref().is_some_and(|(_, fresh)| *fresh) {
            if let Some((v, _)) = cache_hit {
                return Ok(Lookup::from_cache("fresh_cache", v, None));
            }
        }
        let fetched = if let Some(deadline) = self.retry_at.filter(|&t| t > now) {
            Err(ClientError::cooldown(deadline - now))
        } else {
            self.retry_at = None;
            self.fetch(transport, credentials, &q, now)
        };
        match fetched {
            Ok(profile) => {
                let entry = Cached {
                    updated_at_ms: now,
                    profile,
                };
                cache.put(&entry)?;
                Ok(Lookup::from_cache("refreshed", entry, None))
            }
            Err(error) => {
                if error.permits_stale() {
                    if let Some((v, _)) = cache_hit {
                        return Ok(Lookup::from_cache("stale_cache", v, Some(error)));
                    }
                }
                Err(error)
            }
        }
    }
    fn checked(
        &mut self,
        reply: Result<Reply, TransportError>,
        now: i64,
        grant: bool,
    ) -> Result<Value, ClientError> {
        let reply = reply.map_err(|_| ClientError::new("network"))?;
        match reply.status {
            200 => Ok(reply.body),
            400 | 401 if grant => Err(ClientError::new("invalid_credentials")),
            401 => Err(ClientError::new("unauthorized")),
            403 => Err(ClientError::new("forbidden")),
            404 => Err(ClientError::new("not_found")),
            429 => {
                let delay = i64::from(reply.retry_after_secs.unwrap_or(60).clamp(1, 86_400)) * 1000;
                self.retry_at = Some(now.saturating_add(delay));
                Err(ClientError::cooldown(delay))
            }
            500..=599 => Err(ClientError::new("server")),
            _ => Err(ClientError::new("invalid_response")),
        }
    }
    fn ensure_token(
        &mut self,
        tr: &mut dyn Transport,
        c: &Credentials,
        now: i64,
    ) -> Result<(), ClientError> {
        if self
            .access
            .as_ref()
            .is_some_and(|t| t.issued_at <= now && now < t.renew_at)
        {
            return Ok(());
        }
        // Drop the previous token *before* reissue so failed renewals cannot resurrect it.
        self.access = None;
        let reply = tr.send(
            Request::Grant {
                credentials: c,
                grant_type: "client_credentials",
                scope: "public",
            },
            now,
        );
        let wire: WireToken = decode(self.checked(reply, now, true)?)?;
        if wire.access_token.is_empty()
            || wire.access_token.len() > 4096
            || wire
                .access_token
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
            || !wire.token_type.eq_ignore_ascii_case("bearer")
            || wire.expires_in == 0
        {
            return Err(ClientError::new("invalid_response"));
        }
        let ttl = wire.expires_in.min(86_400) as i64 * 1000;
        self.access = Some(Access {
            value: wire.access_token,
            issued_at: now,
            renew_at: now + ttl - (ttl / 10).min(30_000),
        });
        Ok(())
    }
    fn read_op(
        &mut self,
        tr: &mut dyn Transport,
        c: &Credentials,
        op: Op<'_>,
        now: i64,
        replayed: &mut bool,
    ) -> Result<Value, ClientError> {
        loop {
            self.ensure_token(tr, c, now)?;
            let tok = &self
                .access
                .as_ref()
                .ok_or_else(|| ClientError::new("unauthorized"))?
                .value;
            let req = match op {
                Op::User(query) => Request::User { token: tok, query },
                Op::Scores(id, kind) => Request::Scores {
                    token: tok,
                    id,
                    kind,
                },
            };
            let reply = tr.send(req, now);
            if reply.as_ref().is_ok_and(|r| r.status == 401) {
                self.access = None;
                if !*replayed {
                    *replayed = true;
                    continue;
                }
            }
            return self.checked(reply, now, false);
        }
    }
    fn fetch(
        &mut self,
        tr: &mut dyn Transport,
        c: &Credentials,
        q: &Query,
        now: i64,
    ) -> Result<Profile, ClientError> {
        let mut replayed = false;
        let u: WireUser = decode(self.read_op(tr, c, Op::User(q), now, &mut replayed)?)?;
        let (rank_history, rank_history_end_ms) = match u.rank_history {
            Some(h) if !h.data.is_empty() => (h.data, h.end_ms),
            _ => (Vec::new(), None),
        };
        let mut p = Profile {
            id: u.id,
            username: u.username,
            avatar_key: u.avatar_key,
            country_code: u.country_code,
            pp: u.statistics.pp,
            accuracy: u.statistics.hit_accuracy,
            global_rank: u.statistics.global_rank,
            country_rank: u.statistics.country_rank,
            rank_history,
            rank_history_end_ms,
            best: vec![],
            recent: vec![],
        };
        if !p.validate() || !q.matches(&p) {
            return Err(ClientError::new("invalid_response"));
        }
        p.best =
            scores(self.read_op(tr, c, Op::Scores(p.id, ScoreList::Best), now, &mut replayed)?)?;
        p.recent = scores(self.read_op(
            tr,
            c,
            Op::Scores(p.id, ScoreList::Recent),
            now,
            &mut replayed,
        )?)?;
        if !p.validate() {
            return Err(ClientError::new("invalid_response"));
        }
        Ok(p)
    }
}
#[derive(Clone, Copy)]
enum Op<'a> {
    User(&'a Query),
    Scores(u64, ScoreList),
}
#[derive(Deserialize)]
struct WireToken {
    access_token: String,
    token_type: String,
    expires_in: u64,
}
#[derive(Deserialize)]
struct Stats {
    pp: Option<f64>,
    hit_accuracy: Option<f64>,
    global_rank: Option<u64>,
    country_rank: Option<u64>,
}
#[derive(Deserialize)]
struct History {
    data: Vec<u64>,
    end_ms: Option<i64>,
}
#[derive(Deserialize)]
struct WireUser {
    id: u64,
    username: String,
    avatar_key: String,
    country_code: String,
    statistics: Stats,
    rank_history: Option<History>,
}
#[derive(Deserialize)]
struct SetName {
    title: String,
}
#[derive(Deserialize)]
struct MapName {
    version: String,
}
#[derive(Deserialize)]
struct WireMod {
    acronym: String,
}
#[derive(Deserialize)]
struct WireScore {
    id: u64,
    beatmapset: SetName,
    beatmap: MapName,
    rank: String,
    mods: Vec<WireMod>,
    accuracy: f64,
    pp: Option<f64>,
    played_at_ms: i64,
}
fn decode<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, ClientError> {
    serde_json::from_value(v).map_err(|_| ClientError::new("invalid_response"))
}
fn scores(v: Value) -> Result<Vec<Score>, ClientError> {
    if v.as_array().is_none_or(|a| a.len() > 100) {
        return Err(ClientError::new("invalid_response"));
    }
    let list: Vec<WireScore> = decode(v)?;
    let list: Vec<_> = list
        .into_iter()
        .map(|r| Score {
            id: r.id,
            title: r.beatmapset.title,
            difficulty: r.beatmap.version,
            grade: r.rank,
            mods: r.mods.into_iter().map(|m| m.acronym).collect(),
            accuracy: r.accuracy * 100.0,
            pp: r.pp,
            played_at_ms: r.played_at_ms,
        })
        .collect();
    if valid_scores(&list) {
        Ok(list)
    } else {
        Err(ClientError::new("invalid_response"))
    }
}

#[cfg(test)]
#[path = "client/tests.rs"]
mod tests;
