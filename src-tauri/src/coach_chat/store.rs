use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use serde_json::Value;
use std::{path::Path, time::Duration};

const MAX_THREADS: i64 = 20;
const MAX_TURNS: i64 = 30;
pub(super) const MAX_TURN_BYTES: usize = 96_000;
const FULL: &str = "Достигнут лимит сообщений. Начните новый диалог.";
const TOO_MANY: &str = "Достигнут лимит диалогов для этого реплея. Удалите ненужный диалог.";
pub(super) const ERROR: &str = "Локальное хранилище диалогов недоступно.";

#[derive(Serialize)]
pub(crate) struct Thread {
    pub id: i64,
    pub title: String,
    pub player: String,
}

#[derive(Serialize)]
pub(crate) struct Turn {
    pub id: i64,
    #[serde(flatten)]
    pub payload: Value,
}

pub(super) struct ChatStore(Connection);

pub(super) fn fit(payload: &mut Value) -> Result<(), String> {
    if payload.to_string().len() > MAX_TURN_BYTES {
        if let Some(obj) = payload.as_object_mut() {
            obj.remove("visual_answer_v1");
        }
        if payload.to_string().len() > MAX_TURN_BYTES {
            return Err("Ответ слишком велик. Изменения не сохранены.".into());
        }
    }
    Ok(())
}

impl ChatStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::initialize(Connection::open(path).map_err(|_| ERROR)?)
    }

    fn initialize(mut db: Connection) -> Result<Self, String> {
        db.busy_timeout(Duration::from_secs(3)).map_err(|_| ERROR)?;
        db.pragma_update(None, "foreign_keys", true)
            .map_err(|_| ERROR)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| ERROR)?;
        let version: u32 = tx
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|_| ERROR)?;
        match version {
            0 => tx.execute_batch(
                "CREATE TABLE threads (
                    id INTEGER PRIMARY KEY AUTOINCREMENT, replay TEXT NOT NULL, player TEXT NOT NULL,
                    title TEXT NOT NULL, updated INTEGER NOT NULL DEFAULT (unixepoch())
                 ) STRICT;
                 CREATE INDEX threads_replay ON threads(replay, updated, id);
                 CREATE TABLE turns (
                    id INTEGER PRIMARY KEY AUTOINCREMENT, thread INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
                    payload TEXT NOT NULL CHECK (length(CAST(payload AS BLOB)) <= 96000)
                 ) STRICT;
                 CREATE INDEX turns_thread ON turns(thread, id);
                 PRAGMA user_version=1;",
            ).map_err(|_| ERROR)?,
            1 => (),
            _ => return Err(ERROR.into()),
        }
        tx.commit().map_err(|_| ERROR)?;
        Ok(Self(db))
    }

    pub fn list(&self, replay: &str) -> Result<Vec<Thread>, String> {
        let mut query = self.0.prepare(
            "SELECT id, title, player FROM threads WHERE replay=?1 ORDER BY updated DESC, id DESC LIMIT ?2",
        ).map_err(|_| ERROR)?;
        let rows = query
            .query_map(params![replay, MAX_THREADS], |row| {
                Ok(Thread {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    player: row.get(2)?,
                })
            })
            .map_err(|_| ERROR)?;
        rows.collect::<Result<_, _>>().map_err(|_| ERROR.into())
    }

    pub fn turns(&self, replay: &str, id: i64) -> Result<Vec<Turn>, String> {
        self.ensure_thread(replay, id)?;
        let mut query = self
            .0
            .prepare("SELECT id, payload FROM turns WHERE thread=?1 ORDER BY id ASC LIMIT ?2")
            .map_err(|_| ERROR)?;
        let rows = query
            .query_map(params![id, MAX_TURNS], |row| {
                Ok((row.get(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| ERROR)?;
        rows.map(|row| {
            let (id, value) = row.map_err(|_| ERROR)?;
            let mut payload =
                crate::coach_provider::saved_turn_json(value.as_bytes()).map_err(|_| ERROR)?;
            let row = payload.as_object_mut().ok_or(ERROR)?;
            row.remove("id");
            row.remove("navigation_valid");
            Ok(Turn { id, payload })
        })
        .collect()
    }

    pub fn preflight(
        &self,
        replay: &str,
        thread: Option<i64>,
        replace: Option<i64>,
    ) -> Result<Vec<Turn>, String> {
        if let Some(thread) = thread {
            let rows = self.turns(replay, thread)?;
            if replace.is_none() && rows.len() >= MAX_TURNS as usize {
                return Err(FULL.into());
            }
            Ok(rows)
        } else if replace.is_some() {
            Err("Выберите сохранённый диалог.".into())
        } else if self.list(replay)?.len() >= MAX_THREADS as usize {
            Err(TOO_MANY.into())
        } else {
            Ok(vec![])
        }
    }

    pub fn delete(&self, replay: &str, id: i64) -> Result<(), String> {
        if self
            .0
            .execute(
                "DELETE FROM threads WHERE replay=?1 AND id=?2",
                params![replay, id],
            )
            .map_err(|_| ERROR)?
            == 1
        {
            Ok(())
        } else {
            Err("Диалог недоступен для этого реплея.".into())
        }
    }

    fn ensure_thread(&self, replay: &str, id: i64) -> Result<(), String> {
        let exists = self
            .0
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM threads WHERE replay=?1 AND id=?2)",
                params![replay, id],
                |row| row.get(0),
            )
            .map_err(|_| ERROR)?;
        if exists {
            Ok(())
        } else {
            Err("Диалог недоступен для этого реплея.".into())
        }
    }

    pub fn append(
        &mut self,
        replay: &str,
        player: &str,
        thread: Option<i64>,
        replace: Option<(i64, &str)>,
        payload: &Value,
    ) -> Result<(i64, i64), String> {
        let mut payload = payload.clone();
        fit(&mut payload)?;
        let encoded = serde_json::to_string(&payload).map_err(|_| ERROR)?;
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| ERROR)?;
        let thread = if let Some(thread) = thread {
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM threads WHERE replay=?1 AND id=?2)",
                    params![replay, thread],
                    |row| row.get(0),
                )
                .map_err(|_| ERROR)?;
            if !exists {
                return Err("Диалог недоступен для этого реплея.".into());
            }
            thread
        } else {
            let count: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM threads WHERE replay=?1",
                    [replay],
                    |row| row.get(0),
                )
                .map_err(|_| ERROR)?;
            if count >= MAX_THREADS {
                return Err(TOO_MANY.into());
            }
            let title: String = payload["question"]
                .as_str()
                .unwrap_or("Разбор реплея")
                .chars()
                .filter(|c| !c.is_control())
                .take(72)
                .collect();
            tx.execute(
                "INSERT INTO threads(replay, player, title) VALUES (?1, ?2, ?3)",
                params![replay, player, title],
            )
            .map_err(|_| ERROR)?;
            tx.last_insert_rowid()
        };
        let turn = if let Some((replace, expected)) = replace {
            let current: String = tx
                .query_row(
                    "SELECT payload FROM turns WHERE id=?1 AND thread=?2",
                    params![replace, thread],
                    |row| row.get(0),
                )
                .map_err(|_| ERROR)?;
            let row = crate::coach_provider::unique_json(current.as_bytes()).map_err(|_| ERROR)?;
            if replay_library::replay_id(row.to_string().as_bytes()) != expected {
                return Err("Сохранённый ответ изменился. Откройте диалог заново.".into());
            }
            // Regeneration replaces only the latest answer. An older response
            // could already have shaped the conversation that followed it.
            if tx.execute(
                "UPDATE turns SET payload=?1 WHERE id=?2 AND thread=?3 AND id=(SELECT MAX(id) FROM turns WHERE thread=?3)",
                params![encoded, replace, thread],
            ).map_err(|_| ERROR)? != 1 {
                return Err("Можно обновить только последний ответ текущего диалога.".into());
            }
            replace
        } else {
            let count: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM turns WHERE thread=?1",
                    [thread],
                    |row| row.get(0),
                )
                .map_err(|_| ERROR)?;
            if count >= MAX_TURNS {
                return Err(FULL.into());
            }
            tx.execute(
                "INSERT INTO turns(thread,payload) VALUES (?1,?2)",
                params![thread, encoded],
            )
            .map_err(|_| ERROR)?;
            tx.last_insert_rowid()
        };
        tx.execute(
            "UPDATE threads SET updated=unixepoch() WHERE id=?1",
            [thread],
        )
        .map_err(|_| ERROR)?;
        tx.commit().map_err(|_| ERROR)?;
        Ok((thread, turn))
    }
}

pub(super) fn player(path: &Path, replay: &str) -> Result<String, String> {
    let db =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|_| ERROR)?;
    db.query_row("SELECT player FROM replays WHERE id=?1", [replay], |row| {
        row.get(0)
    })
    .optional()
    .map_err(|_| ERROR)?
    .ok_or_else(|| "Реплей больше не сохранён в библиотеке.".into())
}

#[derive(Serialize, PartialEq)]
pub(crate) struct Candidate {
    pub id: String,
    pub played_at_ms: i64,
    pub original_ms: i64,
    #[serde(skip)]
    pub digest: String,
}

// Unlike the previous-plays summary sent with an opt-in map question, these
// local addresses are for a later play and must never enter provider context.
pub(super) fn next_attempts(path: &Path, replay: &str) -> Result<Vec<Candidate>, String> {
    let db =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|_| ERROR)?;
    let mut query = db
        .prepare(
            "SELECT b.id, b.played_at_ms, a.played_at_ms, a.map_digest
         FROM replays a JOIN replays b ON a.profile_id=b.profile_id AND a.map_digest=b.map_digest
           AND a.client=b.client AND a.client_version=b.client_version AND a.mods=b.mods
           AND b.id<>a.id AND b.played_at_ms>a.played_at_ms
         JOIN analyses x ON x.replay_id=a.id AND x.version=?2
         JOIN analyses y ON y.replay_id=b.id AND y.version=x.version
         WHERE a.id=?1 AND a.client='lazer' AND a.mods=0
         ORDER BY b.played_at_ms, b.id LIMIT 32",
        )
        .map_err(|_| ERROR)?;
    let rows = query
        .query_map(
            params![replay, crate::replay_library::ANALYSIS_VERSION],
            |row| {
                Ok(Candidate {
                    id: row.get(0)?,
                    played_at_ms: row.get(1)?,
                    original_ms: row.get(2)?,
                    digest: row.get(3)?,
                })
            },
        )
        .map_err(|_| ERROR)?;
    rows.collect::<Result<_, _>>().map_err(|_| ERROR.into())
}

pub(super) fn comparable(path: &Path, replay: &str) -> Result<Value, String> {
    let db =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|_| ERROR)?;
    let mut query = db
        .prepare(
            "WITH active AS (
           SELECT r.*, a.version FROM replays r JOIN analyses a ON a.replay_id=r.id
           WHERE r.id=?1 ORDER BY a.created_at_ms DESC LIMIT 1
         )
         SELECT a.timing_count, a.reconstructed_count, a.circle_count, a.mean_offset_ms
         FROM active x JOIN replays r ON r.profile_id=x.profile_id AND r.map_digest=x.map_digest
           AND r.mods=x.mods AND r.client=x.client AND r.client_version=x.client_version
           AND r.id<>x.id AND r.played_at_ms<x.played_at_ms
         JOIN analyses a ON a.replay_id=r.id AND a.version=x.version
         WHERE a.timing_count>0 AND a.mean_offset_ms IS NOT NULL
         ORDER BY r.played_at_ms DESC, r.id LIMIT 4",
        )
        .map_err(|_| ERROR)?;
    let rows = query
        .query_map([replay], |row| {
            Ok(serde_json::json!({
                "timing_count": row.get::<_, i64>(0)?, "reconstructed_count": row.get::<_, i64>(1)?,
                "circle_count": row.get::<_, i64>(2)?, "mean_offset_ms": row.get::<_, f64>(3)?,
            }))
        })
        .map_err(|_| ERROR)?;
    Ok(Value::Array(
        rows.collect::<Result<_, _>>().map_err(|_| ERROR)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn p4_requires_explicit_links_newer_play_same_conditions_and_current_analysis() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("library.db");
        let mut db = replay_library::Library::open(&path).unwrap();
        let map = include_bytes!("../../tests/fixtures/synthetic.osu");
        let data = crate::import::import(include_bytes!("../../tests/fixtures/synthetic.osr"), map)
            .unwrap();
        let report = serde_json::to_string(&data.analytics).unwrap();
        db.set_profile("Test").unwrap();
        let mut ids = Vec::new();
        for i in 0..7 {
            let meta = replay_library::ReplayMetadata {
                map_title: "map",
                beatmap_hash: "0123456789abcdef0123456789abcdef",
                player: "Test",
                played_at_ms: if i == 2 { 0 } else { i },
                mods: u32::from(i == 3),
                client_version: 30000001,
                client: "lazer",
            };
            let id = db
                .store(
                    &[i as u8],
                    if i == 4 { b"other" } else { map },
                    meta,
                    if i == 5 {
                        "old"
                    } else {
                        crate::replay_library::ANALYSIS_VERSION
                    },
                    &report,
                )
                .unwrap();
            if i != 6 {
                db.link(&id, true).unwrap();
            }
            ids.push(id);
        }
        let found = next_attempts(&path, &ids[0]).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, ids[1]);
        db.link(&ids[0], false).unwrap();
        assert!(next_attempts(&path, &ids[0]).unwrap().is_empty());
    }

    fn revision(payload: &Value) -> String {
        replay_library::replay_id(payload.to_string().as_bytes())
    }

    #[test]
    fn p3_duplicate_visual_keeps_prose_and_other_turns_but_loses_navigation() {
        let mut db = ChatStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
        let good = json!({"question":"Q", "markdown":"first"});
        let (thread, _) = db.append("R", "P", None, None, &good).unwrap();
        let (_, id) = db.append("R", "P", Some(thread), None, &good).unwrap();
        let map = include_bytes!("../../tests/fixtures/synthetic.osu");
        let data = crate::import::import(include_bytes!("../../tests/fixtures/synthetic.osr"), map)
            .unwrap();
        let source = data.coach_evidence().with_timing_points(map);
        for fields in [
            r#""visual_answer_v1":{"version":1,"vers\u0069on":1}"#,
            r#""visual_answer_v1":{"nested":[{"a":1,"a":2}]}"#,
            r#""visual_answer_v1":{},"visual_answer_v1":{}"#,
        ] {
            let raw = format!(
                r#"{{"markdown":"second","navigation_valid":true,"report":{{"cards":[1],"evidence_refs":[2]}},{fields}}}"#
            );
            db.0.execute("UPDATE turns SET payload=?1 WHERE id=?2", params![raw, id])
                .unwrap();
            let mut rows = db.preflight("R", Some(thread), None).unwrap();
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].payload, good);
            let payload = &mut rows[1].payload;
            assert!(payload.get("visual_answer_v1").is_none());
            super::super::visual::restore(payload, "R", &source);
            assert_eq!(payload["markdown"], "second");
            assert_eq!(payload["navigation_valid"], false);
            assert_eq!(payload["report"]["cards"], json!([]));
            assert_eq!(payload["report"]["evidence_refs"], json!([]));
        }
        for raw in [
            r#"{"markdown":"a","markdown":"b","visual_answer_v1":{}}"#,
            r#"{"report":{"visual_answer_v1":{"a":1,"a":2}},"visual_answer_v1":{"x":1,"x":2}}"#,
            r#"{"visual_answer_v1":{"x":1,"x":2},"report":{"cards":[],"cards":[]}}"#,
        ] {
            db.0.execute("UPDATE turns SET payload=?1 WHERE id=?2", params![raw, id])
                .unwrap();
            assert!(db.turns("R", thread).is_err());
        }
    }

    #[test]
    fn p3_replace_rejects_changed_payload_with_unchanged_row_id() {
        let mut db = ChatStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
        let old = json!({"question":"Q","markdown":"A"});
        let (thread, id) = db.append("A", "P", None, None, &old).unwrap();
        db.0.execute("UPDATE turns SET payload='{}' WHERE id=?1", [id])
            .unwrap();
        assert!(db
            .append("A", "P", Some(thread), Some((id, &revision(&old))), &old)
            .is_err());
        assert_eq!(db.turns("A", thread).unwrap()[0].payload, json!({}));
    }

    #[test]
    fn p3_history_limits_replacement_rollback_and_optional_blocks() {
        let mut db = ChatStore::initialize(Connection::open_in_memory().unwrap()).unwrap();
        let payload = json!({"question":"ещё"});
        for _ in 0..19 {
            db.append("A", "P", None, None, &payload).unwrap();
        }
        assert_eq!(db.list("A").unwrap().len(), 19);
        db.preflight("A", None, None).unwrap();
        let (thread, mut last) = db.append("A", "P", None, None, &payload).unwrap();
        assert_eq!(db.list("A").unwrap().len(), 20);
        assert!(db.preflight("A", None, None).is_err());
        assert!(db.append("A", "P", None, None, &payload).is_err());
        assert!(db.append("B", "P", None, None, &payload).is_ok());
        for _ in 1..29 {
            last = db.append("A", "P", Some(thread), None, &payload).unwrap().1;
        }
        assert_eq!(db.turns("A", thread).unwrap().len(), 29);
        db.preflight("A", Some(thread), None).unwrap();
        let sized = |n: usize| json!({"question":"x".repeat(n-15)});
        assert_eq!(sized(96000).to_string().len(), 96000);
        let (_, id) = db
            .append("A", "P", Some(thread), None, &sized(95999))
            .unwrap();
        assert!(db.preflight("A", Some(thread), None).is_err());
        db.preflight("A", Some(thread), Some(id)).unwrap();
        assert!(db.append("A", "P", Some(thread), None, &payload).is_err());
        assert!(db
            .append(
                "A",
                "P",
                Some(thread),
                Some((last, &revision(&payload))),
                &payload
            )
            .is_err());
        db.append(
            "A",
            "P",
            Some(thread),
            Some((id, &revision(&sized(95999)))),
            &sized(96000),
        )
        .unwrap();
        let old = revision(&sized(96000));
        assert!(db
            .append("A", "P", Some(thread), Some((id, &old)), &sized(96001))
            .is_err());
        db.0.execute_batch("CREATE TRIGGER fail BEFORE UPDATE ON threads BEGIN SELECT RAISE(ABORT, 'rollback'); END;").unwrap();
        assert!(db
            .append("A", "P", Some(thread), Some((id, &old)), &payload)
            .is_err());
        let rows = db.turns("A", thread).unwrap();
        assert_eq!(rows.len(), 30);
        assert_eq!(rows.last().unwrap().payload, sized(96000));
        db.0.execute_batch("DROP TRIGGER fail").unwrap();
        let mut optional = sized(95999);
        optional["visual_answer_v1"] = json!({"visuals":["timing"]});
        db.append("A", "P", Some(thread), Some((id, &old)), &optional)
            .unwrap();
        assert_eq!(
            db.turns("A", thread).unwrap().last().unwrap().payload,
            sized(95999)
        );
    }

    #[test]
    fn replay_scoped_persistence_regeneration_and_delete() {
        let file = std::env::temp_dir().join(format!(
            "replay-coach-{}-{}.sqlite3",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut db = ChatStore::open(&file).unwrap();
        let data = json!({"question":"Тайминг?", "report":{"cards":[]}});
        let (thread, first) = db.append("replay", "Player", None, None, &data).unwrap();
        let (_, second) = db
            .append("replay", "Player", Some(thread), None, &data)
            .unwrap();
        assert!(db
            .append(
                "replay",
                "Player",
                Some(thread),
                Some((first, &revision(&data))),
                &data
            )
            .is_err());
        assert!(db
            .append("other", "Other", Some(thread), None, &data)
            .is_err());
        assert!(db.turns("other", thread).is_err());
        assert!(db.list("other").unwrap().is_empty());
        drop(db);
        let mut db = ChatStore::open(&file).unwrap();
        assert_eq!(db.list("replay").unwrap()[0].title, "Тайминг?");
        let update = json!({"question":"Следующий вопрос"});
        assert_eq!(
            db.append(
                "replay",
                "Player",
                Some(thread),
                Some((second, &revision(&data))),
                &update
            )
            .unwrap(),
            (thread, second)
        );
        assert_eq!(db.turns("replay", thread).unwrap()[1].payload, update);
        db.delete("replay", thread).unwrap();
        assert!(db.turns("replay", thread).is_err());
        drop(db);
        std::fs::remove_file(file).unwrap();
    }
}
