//! Local replay data only. SQLite never stores credentials or external account statistics.
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

mod cache;
mod profile_analytics;
mod profile_links;
pub use cache::{CacheKey, CacheLookup, MAX_CACHE_BYTES};
pub use profile_analytics::{
    LocalProfileActivity, LocalProfileAnalytics, LocalProfileAnalyticsRequest, LocalProfileAttempt,
    LocalProfileCohort, LocalProfileCoverage, LocalProfileJudgements, LocalProfileTiming,
    LocalProfileTrend,
};
pub use profile_links::{ProfileLinkExample, ProfileLinksConfirmed, ProfileLinksPreview};

const SCHEMA_VERSION: i64 = 2;
const PAGE_SIZE: u32 = 100;
const PROFILE_ID: i32 = 1;
const PAGE_SQL: &str = "
    SELECT r.id, r.player, r.map_title, r.beatmap_hash, r.played_at_ms, r.mods, r.client,
        r.client_version, a.status, a.version, a.frame_count, a.circle_count,
        a.reconstructed_count, a.timing_count, a.mean_offset_ms, r.profile_id IS NOT NULL,
        CASE WHEN a.version = ?1 AND json_valid(a.report_json) THEN
          CASE WHEN json_extract(a.report_json, '$.gameplay.status') = 'ok'
            AND json_type(a.report_json, '$.gameplay.reconstructed.completed') = 'true'
          THEN CASE
            WHEN json_type(a.report_json, '$.gameplay.recorded') = 'object' THEN
              json_object('source', 'recorded', 'score', a.report_json -> '$.gameplay.recorded')
            WHEN coalesce(json_type(a.report_json, '$.gameplay.recorded'), 'null') = 'null'
              AND (json_type(a.report_json, '$.gameplay.reconstructed.mismatch') IS NULL OR (
                json_type(a.report_json, '$.gameplay.reconstructed.mismatch.detected') = 'false'
                AND coalesce(json_type(a.report_json, '$.gameplay.reconstructed.mismatch.metrics'), 'object') = 'object'
                AND NOT EXISTS (SELECT 1 FROM json_each(a.report_json, '$.gameplay.reconstructed.mismatch.metrics')
                                WHERE type NOT IN ('false', 'null')))) THEN
              json_object('source', 'reconstructed', 'score', json_object(
                'accuracy', a.report_json -> '$.gameplay.reconstructed.accuracy',
                'maxCombo', a.report_json -> '$.gameplay.reconstructed.maxCombo',
                'judgementCounts', a.report_json -> '$.gameplay.reconstructed.judgementCounts'))
          END END
        END
    FROM replays r
    JOIN analyses a ON a.replay_id = r.id AND a.version = (
        SELECT version FROM analyses WHERE replay_id = r.id
        ORDER BY (version = ?1) DESC, created_at_ms DESC, version DESC LIMIT 1
    )
    WHERE (?2 = '' OR instr(lower(r.map_title), lower(?2)) > 0 OR instr(lower(r.player), lower(?2)) > 0)
      AND (NOT ?3 OR r.profile_id = 1)";

#[derive(Debug)]
pub enum Error {
    Storage(rusqlite::Error),
    FutureSchema,
    NotFound,
    InvalidName,
    NameMismatch,
    ProfileHasReplays,
    MapMismatch,
    InvalidAnalysis,
    InvalidProfileWindow,
    StaleProfileLinks,
}

impl From<rusqlite::Error> for Error {
    fn from(value: rusqlite::Error) -> Self {
        Self::Storage(value)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(match self {
            Self::Storage(_) => "Локальное хранилище реплеев недоступно.",
            Self::FutureSchema => "Библиотека сохранена более новой версией приложения.",
            Self::NotFound => "Запись не найдена в библиотеке.",
            Self::InvalidName => "Введите имя игрока (1–64 символа без управляющих символов).",
            Self::NameMismatch => "Имя в реплее не совпадает с именем локального профиля.",
            Self::ProfileHasReplays => "Перед сменой имени отвяжите реплеи от текущего профиля.",
            Self::MapMismatch => "Эта запись уже сохранена с другой копией карты.",
            Self::InvalidAnalysis => "Не удалось сохранить результат анализа.",
            Self::InvalidProfileWindow => "Некорректный диапазон локальной аналитики.",
            Self::StaleProfileLinks => {
                "Список реплеев или имя профиля изменились. Проверьте список и подтвердите заново."
            }
        })
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Deserialize)]
pub struct AnalysisSummary {
    pub status: String,
    pub coverage: Coverage,
    pub timing: Timing,
}

#[derive(Debug, Deserialize)]
pub struct Coverage {
    pub frame_count: u32,
    pub circle_count: u32,
    pub reconstructed: u32,
}
#[derive(Debug, Deserialize)]
pub struct Timing {
    pub count: u32,
    pub mean_ms: Option<f64>,
}

// Required contextual dimensions for identifying or comparing a local analysis.
pub struct ReplayMetadata<'a> {
    pub map_title: &'a str,
    pub beatmap_hash: &'a str,
    pub player: &'a str,
    pub played_at_ms: i64,
    pub mods: u32,
    pub client: &'a str,
    pub client_version: u32,
}

pub struct Copies {
    pub map_digest: String,
    pub replay: Vec<u8>,
    pub map: Vec<u8>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SummarySource {
    Recorded,
    Reconstructed,
}

#[derive(Debug, Serialize)]
struct LocalGameplaySummary {
    source: SummarySource,
    accuracy: f64,
    max_combo: u32,
    misses: u32,
}

fn local_gameplay_summary(json: &str) -> Option<LocalGameplaySummary> {
    #[derive(Deserialize)]
    struct Projection {
        source: SummarySource,
        score: Score,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Score {
        accuracy: f64,
        max_combo: u32,
        judgement_counts: std::collections::BTreeMap<String, u32>,
    }
    let Projection { source, score } = serde_json::from_str(json).ok()?;
    if !(0.0..=1.0).contains(&score.accuracy) {
        return None;
    }
    // The .osr header always has an explicit Miss counter. Only the engine's
    // sparse judgement histogram may omit zero; empty/unknown histograms are not a score.
    let misses = score.judgement_counts.get("Miss").copied().or_else(|| {
        (source == SummarySource::Reconstructed
            && ["Great", "Ok", "Meh"]
                .iter()
                .any(|key| score.judgement_counts.get(*key).is_some_and(|n| *n > 0)))
        .then_some(0)
    })?;
    Some(LocalGameplaySummary {
        source,
        accuracy: score.accuracy,
        max_combo: score.max_combo,
        misses,
    })
}

#[derive(Debug, Serialize)]
pub struct ReplayEntry {
    id: String,
    player: String,
    map_title: String,
    beatmap_hash: String,
    played_at_ms: i64,
    mods: u32,
    client: String,
    client_version: u32,
    analysis_status: String,
    analysis_version: String,
    stale: bool,
    map_available: bool,
    audio_available: bool,
    linked: bool,
    frame_count: u32,
    circle_count: u32,
    reconstructed_count: u32,
    timing_count: u32,
    mean_offset_ms: Option<f64>,
    gameplay_summary: Option<LocalGameplaySummary>,
}

#[derive(Debug, Serialize)]
pub struct Profile {
    name: Option<String>,
    imported: u32,
    analyzed: u32,
    history: Vec<ReplayEntry>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    #[default]
    Newest,
    Oldest,
    Map,
}

pub struct Library {
    db: Connection,
}

pub fn replay_id(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(&mut hex, "{byte:02x}").expect("formatting into String is infallible");
    }
    hex
}

impl Library {
    /// Background comparisons only read an existing, already migrated library.
    pub fn reader(path: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if db.pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))? != SCHEMA_VERSION {
            return Err(Error::FutureSchema);
        }
        Ok(Self { db })
    }

    pub fn open(path: &Path) -> Result<Self> {
        Self::migrate(Connection::open(path)?)
    }

    fn migrate(mut db: Connection) -> Result<Self> {
        db.busy_timeout(Duration::from_secs(3))?;
        db.pragma_update(None, "foreign_keys", true)?;
        db.pragma_update(None, "secure_delete", true)?;
        let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version != SCHEMA_VERSION {
            // Re-read under a write lock, so concurrent opens cannot run the same migration.
            let migration = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let version: i64 =
                migration.pragma_query_value(None, "user_version", |row| row.get(0))?;
            match version {
                0 => {
                    migration.execute_batch(include_str!("schema.sql"))?;
                    migration.execute_batch(include_str!("cache.sql"))?;
                }
                1 => migration.execute_batch(include_str!("cache.sql"))?,
                SCHEMA_VERSION => {}
                _ => return Err(Error::FutureSchema),
            }
            migration.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            migration.commit()?;
        }
        Ok(Self { db })
    }

    /// Retain the immutable inputs and append, rather than relabel, a different
    /// analytical version. Importing the same bytes never changes assignment.
    pub fn store(
        &mut self,
        replay: &[u8],
        map: &[u8],
        metadata: ReplayMetadata<'_>,
        version: &str,
        report: &str,
    ) -> Result<String> {
        let id = replay_id(replay);
        let map_digest = replay_id(map);
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO maps (digest, bytes) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            params![map_digest, map],
        )?;
        tx.execute(
            "INSERT INTO replays (
                id, map_digest, map_title, beatmap_hash, bytes, player, played_at_ms, mods, client, client_version
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) ON CONFLICT DO NOTHING",
            params![
                id, map_digest, metadata.map_title, metadata.beatmap_hash, replay,
                metadata.player, metadata.played_at_ms, metadata.mods, metadata.client, metadata.client_version
            ],
        )?;
        // Never attach analysis from an alternative .osu to an existing replay
        // (e.g. intentional MD5 collision in a legacy beatmap association).
        let matched: bool = tx.query_row(
            "SELECT map_digest = ?2 FROM replays WHERE id = ?1",
            params![id, map_digest],
            |row| row.get(0),
        )?;
        if !matched {
            return Err(Error::MapMismatch);
        }
        insert_analysis(&tx, &id, version, report)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn store_analysis(&mut self, id: &str, version: &str, report: &str) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM replays WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if !exists {
            return Err(Error::NotFound);
        }
        insert_analysis(&tx, id, version, report)?;
        tx.commit()?;
        Ok(())
    }

    pub fn has_analysis(&self, id: &str, version: &str) -> Result<bool> {
        self.db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM analyses WHERE replay_id = ?1 AND version = ?2)",
                params![id, version],
                |r| r.get(0),
            )
            .map_err(Error::from)
    }

    pub fn copies(&self, id: &str) -> Result<Copies> {
        self.db
            .query_row(
                "SELECT r.bytes, m.bytes, m.digest FROM replays r JOIN maps m ON m.digest = r.map_digest WHERE r.id = ?1",
                [id],
                |row| Ok(Copies { replay: row.get(0)?, map: row.get(1)?, map_digest: row.get(2)? }),
            )
            .optional()?
            .ok_or(Error::NotFound)
    }

    pub fn list(
        &self,
        query: &str,
        order: Order,
        offset: u32,
        version: &str,
    ) -> Result<Vec<ReplayEntry>> {
        self.page(query, order, offset, version, false)
    }

    fn page(
        &self,
        query: &str,
        order: Order,
        offset: u32,
        version: &str,
        assigned: bool,
    ) -> Result<Vec<ReplayEntry>> {
        let order_clause = match order {
            Order::Newest => "r.played_at_ms DESC, r.id",
            Order::Oldest => "r.played_at_ms ASC, r.id",
            Order::Map => "r.map_title COLLATE NOCASE ASC, r.played_at_ms DESC, r.id",
        };
        let sql = format!("{PAGE_SQL} ORDER BY {order_clause} LIMIT ?4 OFFSET ?5");
        let mut stmt = self.db.prepare(&sql)?;
        let rows = stmt.query_map(
            params![version, query, assigned, PAGE_SIZE, offset],
            |row| entry(row, version),
        )?;
        rows.collect::<rusqlite::Result<_>>().map_err(Error::from)
    }

    pub fn delete(&mut self, id: &str) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let digest: String = tx
            .query_row("SELECT map_digest FROM replays WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?
            .ok_or(Error::NotFound)?;
        tx.execute("DELETE FROM replays WHERE id = ?1", [id])?;
        tx.execute(
            "DELETE FROM maps WHERE digest = ?1 AND NOT EXISTS (SELECT 1 FROM replays WHERE map_digest = ?1)",
            [digest],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_profile(&mut self, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(Error::InvalidName);
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<String> = tx
            .query_row(
                "SELECT name FROM local_profile WHERE singleton = 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if current.is_some_and(|current| !current.eq_ignore_ascii_case(name))
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM replays WHERE profile_id = 1)",
                [],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Err(Error::ProfileHasReplays);
        }
        tx.execute(
            "INSERT INTO local_profile (singleton, name) VALUES (1, ?1)
             ON CONFLICT(singleton) DO UPDATE SET name = excluded.name",
            [name],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn link(&mut self, id: &str, linked: bool) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let recorded_name: String = tx
            .query_row("SELECT player FROM replays WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?
            .ok_or(Error::NotFound)?;
        if linked {
            let name: Option<String> = tx
                .query_row(
                    "SELECT name FROM local_profile WHERE singleton = 1",
                    [],
                    |row| row.get(0),
                )
                .optional()?;
            if !name.is_some_and(|name| name.eq_ignore_ascii_case(&recorded_name)) {
                return Err(Error::NameMismatch);
            }
        }
        let assignment = linked.then_some(PROFILE_ID);
        tx.execute(
            "UPDATE replays SET profile_id = ?1 WHERE id = ?2",
            params![assignment, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn profile(&self, version: &str) -> Result<Profile> {
        let name = self
            .db
            .query_row(
                "SELECT name FROM local_profile WHERE singleton = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let (imported, analyzed) = self.db.query_row(
            "SELECT COUNT(*), COUNT(a.replay_id) FROM replays r
             LEFT JOIN analyses a ON r.id = a.replay_id AND a.version = ?1
             WHERE r.profile_id = 1",
            [version],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let history = self.page("", Order::Newest, 0, version, true)?;
        Ok(Profile {
            name,
            imported,
            analyzed,
            history,
        })
    }
}

fn insert_analysis(db: &Connection, id: &str, version: &str, report: &str) -> Result<()> {
    let summary: AnalysisSummary =
        serde_json::from_str(report).map_err(|_| Error::InvalidAnalysis)?;
    db.execute(
        "INSERT INTO analyses (
            replay_id, version, status, frame_count, circle_count, reconstructed_count,
            timing_count, mean_offset_ms, report_json, created_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, CAST(unixepoch('subsec') * 1000 AS INTEGER))
           ON CONFLICT(replay_id, version) DO UPDATE SET
             status = excluded.status, frame_count = excluded.frame_count,
             circle_count = excluded.circle_count, reconstructed_count = excluded.reconstructed_count,
             timing_count = excluded.timing_count, mean_offset_ms = excluded.mean_offset_ms,
             report_json = excluded.report_json, created_at_ms = excluded.created_at_ms
           WHERE json_type(excluded.report_json, '$.gameplay') = 'object'",
        params![
            id,
            version,
            summary.status,
            summary.coverage.frame_count,
            summary.coverage.circle_count,
            summary.coverage.reconstructed,
            summary.timing.count,
            summary.timing.mean_ms,
            report,
        ],
    )?;
    Ok(())
}

fn entry(row: &Row<'_>, version: &str) -> rusqlite::Result<ReplayEntry> {
    let analysis_version: String = row.get(9)?;
    let stale = analysis_version != version;
    Ok(ReplayEntry {
        id: row.get(0)?,
        player: row.get(1)?,
        map_title: row.get(2)?,
        beatmap_hash: row.get(3)?,
        played_at_ms: row.get(4)?,
        mods: row.get(5)?,
        client: row.get(6)?,
        client_version: row.get(7)?,
        analysis_status: row.get(8)?,
        analysis_version,
        stale,
        map_available: true,
        audio_available: false,
        frame_count: row.get(10)?,
        circle_count: row.get(11)?,
        reconstructed_count: row.get(12)?,
        timing_count: row.get(13)?,
        mean_offset_ms: row.get(14)?,
        linked: row.get(15)?,
        gameplay_summary: row
            .get::<_, Option<String>>(16)?
            .as_deref()
            .and_then(local_gameplay_summary),
    })
}

#[cfg(test)]
mod tests;
