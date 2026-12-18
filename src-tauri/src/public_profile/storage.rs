//! Synthetic public profile storage. Never opens the replay/Coach databases.
use super::client::{
    Cache, Cached, ClientError, Credentials, Profile, Query, DEMO_ID, DEMO_SECRET,
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::path::{Path, PathBuf};

const CACHE_FILE: &str = "public-profile-synthetic-v1.sqlite3";
const ORIGIN: &str = "replay-studio-synthetic-v1";
const APPLICATION_ID: i32 = 0x5253504d; // RSPM: Replay Studio public mock.
const SCHEMA: i32 = 1;
const MAX_PAYLOAD: usize = 256 * 1024;
const MAX_RECORDS: i64 = 32;

fn storage_error<T>(_: T) -> ClientError {
    ClientError::new("storage")
}
fn vault_error<T>(_: T) -> ClientError {
    ClientError::new("vault")
}

fn store_dir(root: &Path) -> Result<PathBuf, ClientError> {
    if !root.is_absolute() {
        return Err(ClientError::new("storage"));
    }
    std::fs::create_dir_all(root).map_err(storage_error)?;
    root.canonicalize().map_err(storage_error)
}

pub(crate) struct DemoStore {
    db: Connection,
}

impl DemoStore {
    pub fn open(root: &Path) -> Result<Self, ClientError> {
        let path = store_dir(root)?.join(CACHE_FILE);
        Self::open_file(&path, true)
    }

    /// Disconnect never creates an empty database or adopts a foreign/obsolete store.
    pub fn clear_existing(root: &Path) -> Result<(), ClientError> {
        if !root.is_absolute() {
            return Err(ClientError::new("storage"));
        }
        let path = root.join(CACHE_FILE);
        if !path.try_exists().map_err(storage_error)? {
            return Ok(());
        }
        Self::open_file(&path, false)?.clear()
    }

    fn open_file(path: &Path, create: bool) -> Result<Self, ClientError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | if create {
                OpenFlags::SQLITE_OPEN_CREATE
            } else {
                OpenFlags::empty()
            };
        let mut db = Connection::open_with_flags(path, flags).map_err(storage_error)?;
        db.busy_timeout(std::time::Duration::from_secs(2))
            .map_err(storage_error)?;
        db.pragma_update(None, "trusted_schema", false)
            .map_err(storage_error)?;
        db.pragma_update(None, "foreign_keys", true)
            .map_err(storage_error)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let app: i32 = tx
            .pragma_query_value(None, "application_id", |r| r.get(0))
            .map_err(storage_error)?;
        let ver: i32 = tx
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(storage_error)?;
        if create && app == 0 && ver == 0 {
            let count: i64 = tx
                .query_row("SELECT COUNT(*) FROM sqlite_schema", [], |r| r.get(0))
                .map_err(storage_error)?;
            if count != 0 {
                return Err(ClientError::new("storage"));
            }
            tx.execute_batch(
                "CREATE TABLE mock_profiles (
                    id INTEGER PRIMARY KEY CHECK(id > 0),
                    origin TEXT NOT NULL CHECK(origin = 'replay-studio-synthetic-v1'),
                    username TEXT NOT NULL COLLATE NOCASE UNIQUE,
                    updated_ms INTEGER NOT NULL CHECK(updated_ms >= 0),
                    profile_json TEXT NOT NULL
                 );
                 CREATE TABLE mock_selection (
                    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                    id INTEGER NOT NULL REFERENCES mock_profiles(id) ON DELETE CASCADE
                 );",
            )
            .map_err(storage_error)?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)
                .map_err(storage_error)?;
            tx.pragma_update(None, "user_version", SCHEMA)
                .map_err(storage_error)?;
        } else if app != APPLICATION_ID || ver != SCHEMA {
            return Err(ClientError::new("storage"));
        }
        tx.commit().map_err(storage_error)?;
        Ok(Self { db })
    }

    pub fn selected_id(&self) -> Result<Option<u64>, ClientError> {
        let id: Option<i64> = self
            .db
            .query_row("SELECT id FROM mock_selection WHERE singleton=1", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(storage_error)?;
        id.map(|id| {
            if id > 0 {
                Ok(id as u64)
            } else {
                Err(ClientError::new("storage"))
            }
        })
        .transpose()
    }

    /// Keep a numeric public fixture reference, never a login or proof of ownership.
    pub fn select(&mut self, id: u64) -> Result<(), ClientError> {
        let id = i64::try_from(id).map_err(storage_error)?;
        self.db
            .execute(
                "INSERT INTO mock_selection (singleton,id) VALUES (1,?1)
                         ON CONFLICT(singleton) DO UPDATE SET id=excluded.id",
                [id],
            )
            .map_err(storage_error)?;
        Ok(())
    }

    pub fn clear(&mut self) -> Result<(), ClientError> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        tx.execute("DELETE FROM mock_selection", [])
            .map_err(storage_error)?;
        tx.execute("DELETE FROM mock_profiles", [])
            .map_err(storage_error)?;
        tx.commit().map_err(storage_error)
    }
}

impl Cache for DemoStore {
    fn read(&mut self, query: &Query) -> Result<Option<Cached>, ClientError> {
        // The size guard applies *before* a potentially corrupt large blob reaches Rust.
        const PROJECTION: &str = "SELECT id,username,origin,updated_ms,
           CASE WHEN length(CAST(profile_json AS BLOB)) <= ?2 THEN profile_json END FROM mock_profiles ";
        let (predicate, value): (&str, rusqlite::types::Value) = match query {
            Query::Id(id) => (
                "WHERE id=?1",
                i64::try_from(*id).map_err(storage_error)?.into(),
            ),
            Query::Name(name) => (
                "WHERE username=?1 COLLATE NOCASE AND instr(?1,char(0))=0",
                name.clone().into(),
            ),
        };
        let row: Option<(i64, String, String, i64, String)> = self
            .db
            .query_row(
                &(PROJECTION.to_owned() + predicate),
                params![value, MAX_PAYLOAD as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(storage_error)?;
        let Some((id, username, origin, updated_at_ms, json)) = row else {
            return Ok(None);
        };
        if id <= 0 || origin != ORIGIN || updated_at_ms < 0 {
            return Err(ClientError::new("storage"));
        }
        let profile: Profile = serde_json::from_str(&json).map_err(storage_error)?;
        if profile.id != id as u64 || profile.username != username || !profile.validate() {
            return Err(ClientError::new("storage"));
        }
        Ok(Some(Cached {
            updated_at_ms,
            profile,
        }))
    }

    fn put(&mut self, value: &Cached) -> Result<(), ClientError> {
        let p = &value.profile;
        let id = i64::try_from(p.id).map_err(storage_error)?;
        if !p.validate() || id <= 0 || value.updated_at_ms < 0 || p.username.contains('\0') {
            return Err(ClientError::new("storage"));
        }
        let json = serde_json::to_string(p).map_err(storage_error)?;
        if json.len() > MAX_PAYLOAD {
            return Err(ClientError::new("storage"));
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        tx.execute("INSERT INTO mock_profiles(id,origin,username,updated_ms,profile_json) VALUES(?1,?2,?3,?4,?5)
                    ON CONFLICT(id) DO UPDATE SET origin=excluded.origin,username=excluded.username,
                    updated_ms=excluded.updated_ms,profile_json=excluded.profile_json",
                    params![id, ORIGIN, p.username, value.updated_at_ms, json]).map_err(storage_error)?;
        // Bound the cache; preserve both the current fetch and the previously selected fixture.
        tx.execute("DELETE FROM mock_profiles WHERE id IN (SELECT id FROM mock_profiles
                    ORDER BY CASE WHEN id=?1 OR id IN(SELECT id FROM mock_selection) THEN 0 ELSE 1 END,
                    updated_ms DESC,id DESC LIMIT -1 OFFSET ?2)", params![id,MAX_RECORDS]).map_err(storage_error)?;
        tx.commit().map_err(storage_error)
    }
}

/// A scoped wrapper around the existing Windows Credential Manager implementation.
/// No public method accepts a secret, a provider URL or a credential target.
pub(crate) struct MockCredentialVault {
    scope: String,
}

// Only this exact, versioned pair may be installed or returned. There is deliberately
// no parser for an arbitrary client ID/secret supplied by a caller or another program.
fn mock_credential_record() -> String {
    format!("replay-studio-mock-credentials/v1\n{DEMO_ID}\n{DEMO_SECRET}")
}

impl MockCredentialVault {
    pub fn for_install(root: &Path) -> Result<Self, ClientError> {
        let dir = store_dir(root)?;
        let normalized = dir
            .to_str()
            .ok_or_else(|| ClientError::new("vault"))?
            .to_lowercase();
        let bytes: Vec<u8> = normalized
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        // Non-secret install discriminator; Coach scopes start with an http(s) URL.
        Ok(Self {
            scope: format!("public-profile:synthetic-v1:{:x}", md5::compute(bytes)),
        })
    }

    pub fn read(&self) -> Result<Option<Credentials>, ClientError> {
        match crate::coach_secret::read(&self.scope).map_err(vault_error)? {
            None => Ok(None),
            Some(value) if value == mock_credential_record() => Ok(Some(Credentials::synthetic())),
            // Never hand unexpected contents to the caller, even on our own mock target.
            _ => Err(ClientError::new("vault")),
        }
    }

    pub fn install(&self) -> Result<(), ClientError> {
        if self.read()?.is_none() {
            crate::coach_secret::write(&self.scope, &mock_credential_record())
                .map_err(vault_error)?;
        }
        Ok(())
    }

    pub fn clear(&self) -> Result<(), ClientError> {
        if self.read()?.is_some() {
            crate::coach_secret::clear(&self.scope).map_err(vault_error)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn sample(id: u64, username: &str, time: i64) -> Cached {
        Cached {
            updated_at_ms: time,
            profile: Profile {
                id,
                username: username.into(),
                avatar_key: "rose".into(),
                country_code: "KZ".into(),
                pp: None,
                accuracy: None,
                global_rank: None,
                country_rank: None,
                rank_history: vec![],
                rank_history_end_ms: None,
                best: vec![],
                recent: vec![],
            },
        }
    }

    #[test]
    fn replay_or_foreign_schema_never_adopted_and_empty_clear_never_creates_directory() {
        let d = tempdir().unwrap();
        let missing = d.path().join("not-created");
        DemoStore::clear_existing(&missing).unwrap();
        assert!(!missing.exists());
        let file = d.path().join(CACHE_FILE);
        let db = Connection::open(&file).unwrap();
        db.execute_batch("CREATE TABLE replays(id INTEGER);INSERT INTO replays VALUES(99);")
            .unwrap();
        drop(db);
        let before = std::fs::read(&file).unwrap();
        assert!(DemoStore::open(d.path()).is_err());
        assert!(DemoStore::clear_existing(d.path()).is_err());
        assert_eq!(before, std::fs::read(&file).unwrap());
    }

    #[test]
    fn snapshot_and_binding_roundtrip_with_rename_and_scoped_clear() {
        let d = tempdir().unwrap();
        let untouched = d.path().join("replay-library.sqlite3");
        std::fs::write(&untouched, b"untouched sibling sentinel").unwrap();
        let mut db = DemoStore::open(d.path()).unwrap();
        let first = sample(91, "Demo Rose", 1234);
        assert!(db.selected_id().unwrap().is_none());
        assert!(db.select(42).is_err());
        db.put(&first).unwrap();
        db.select(91).unwrap();
        assert_eq!(
            db.read(&Query::Name("demo ROSE".into())).unwrap().unwrap(),
            first
        );
        assert!(db
            .read(&Query::Name("Demo Rose\0other".into()))
            .unwrap()
            .is_none());
        drop(db);
        let mut reopened = DemoStore::open(d.path()).unwrap();
        assert_eq!(reopened.selected_id().unwrap(), Some(91));
        let renamed = sample(91, "New Name", 4567);
        reopened.put(&renamed).unwrap();
        assert!(reopened
            .read(&Query::Name("Demo Rose".into()))
            .unwrap()
            .is_none());
        assert_eq!(reopened.read(&Query::Id(91)).unwrap(), Some(renamed));
        let invalid = sample(0, "Bogus", 4568);
        assert!(reopened.put(&invalid).is_err());
        assert_eq!(reopened.selected_id().unwrap(), Some(91));
        drop(reopened);
        DemoStore::clear_existing(d.path()).unwrap();
        let mut clean = DemoStore::open(d.path()).unwrap();
        assert!(clean.read(&Query::Id(91)).unwrap().is_none());
        assert!(clean.selected_id().unwrap().is_none());
        assert_eq!(
            &std::fs::read(untouched).unwrap()[..],
            b"untouched sibling sentinel"
        );
        let bytes = std::fs::read(d.path().join(CACHE_FILE)).unwrap();
        assert!(!bytes
            .windows(DEMO_SECRET.len())
            .any(|w| w == DEMO_SECRET.as_bytes()));
    }

    #[test]
    fn cache_bounds_preserve_selection_and_reject_corrupt_source_or_identity() {
        let d = tempdir().unwrap();
        let mut db = DemoStore::open(d.path()).unwrap();
        for n in 1..=35 {
            db.put(&sample(n, &format!("Fixture {n}"), n as i64))
                .unwrap();
            if n == 1 {
                db.select(1).unwrap();
            }
        }
        let n: i64 = db
            .db
            .query_row("SELECT COUNT(*) FROM mock_profiles", [], |row| row.get(0))
            .unwrap();
        assert_eq!(n, MAX_RECORDS);
        assert_eq!(db.selected_id().unwrap(), Some(1));
        assert!(db.read(&Query::Id(1)).unwrap().is_some());
        assert!(db.read(&Query::Id(35)).unwrap().is_some());
        assert!(db.read(&Query::Id(2)).unwrap().is_none());
        db.db
            .execute(
                "UPDATE mock_profiles SET username='not the payload' WHERE id=35",
                [],
            )
            .unwrap();
        assert!(db.read(&Query::Id(35)).is_err());
        db.db
            .pragma_update(None, "ignore_check_constraints", true)
            .unwrap();
        db.db
            .execute(
                "UPDATE mock_profiles SET origin='different-source' WHERE id=1",
                [],
            )
            .unwrap();
        assert!(db.read(&Query::Id(1)).is_err());
        db.db
            .execute(
                "UPDATE mock_profiles SET profile_json=zeroblob(?1) WHERE id=34",
                [MAX_PAYLOAD as i64 + 1],
            )
            .unwrap();
        assert!(db.read(&Query::Id(34)).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn native_vault_roundtrip_uses_unique_mock_targets_and_deletes_only_its_own() {
        let a = tempdir().unwrap();
        let b = tempdir().unwrap();
        let va = MockCredentialVault::for_install(a.path()).unwrap();
        let vb = MockCredentialVault::for_install(b.path()).unwrap();
        assert_ne!(va.scope, vb.scope);
        assert!(va.read().unwrap().is_none());
        assert!(vb.read().unwrap().is_none());
        struct Cleanup<'a>(&'a MockCredentialVault);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = self.0.clear();
            }
        }
        let _cleanup_a = Cleanup(&va);
        let _cleanup_b = Cleanup(&vb);
        va.install().unwrap();
        va.install().unwrap();
        let stored = crate::coach_secret::read(&va.scope).unwrap().unwrap();
        assert!(stored
            .lines()
            .eq(["replay-studio-mock-credentials/v1", DEMO_ID, DEMO_SECRET]));
        assert!(vb.read().unwrap().is_none());
        let same_target = MockCredentialVault::for_install(a.path()).unwrap();
        let creds = same_target
            .read()
            .unwrap()
            .expect("assigned synthetic credential");
        assert!(
            creds.client_id == super::super::client::DEMO_ID && creds.client_secret == DEMO_SECRET
        );
        vb.install().unwrap();
        va.clear().unwrap();
        va.clear().unwrap();
        assert!(va.read().unwrap().is_none());
        assert!(vb.read().unwrap().is_some());
        vb.clear().unwrap();
        assert!(vb.read().unwrap().is_none());
        assert!(!a.path().join(CACHE_FILE).exists());
        assert!(!b.path().join(CACHE_FILE).exists());
    }
}
