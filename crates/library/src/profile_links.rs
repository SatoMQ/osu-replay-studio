//! Explicit batch linking of offline replay copies. A nickname is not an account credential.
use super::{
    Connection, Digest, Error, Library, OptionalExtension, Result, Sha256, TransactionBehavior,
    PROFILE_ID,
};
use serde::Serialize;
use std::{fmt::Write as _, path::Path};

const EXAMPLE_LIMIT: usize = 5;
// This library uses bundled SQLite's ASCII-only NOCASE. Unlike eq_ignore_ascii_case,
// NOCASE stops at embedded NUL; a valid profile name cannot contain NUL.
const ELIGIBLE: &str =
    "profile_id IS NULL AND player = ?1 COLLATE NOCASE AND instr(player, char(0)) = 0";

#[derive(Default, Debug, Serialize)]
pub struct ProfileLinksPreview {
    pub profile_name: Option<String>,
    pub count: usize,
    pub snapshot: Option<String>,
    pub examples: Vec<ProfileLinkExample>,
}

#[derive(Debug, Serialize)]
pub struct ProfileLinkExample {
    pub id: String,
    pub map_title: String,
    pub played_at_ms: i64,
}

#[derive(Debug, Serialize)]
pub struct ProfileLinksConfirmed {
    pub linked: usize,
}

fn hash_field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

// Both queries use one SQLite snapshot. Do not query report JSON, load replay bytes or
// keep the complete candidate list in memory; confirmation covers more than one page.
fn preview(db: &Connection) -> Result<ProfileLinksPreview> {
    let profile_name: Option<String> = db
        .query_row(
            "SELECT name FROM local_profile WHERE singleton = 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let Some(name) = profile_name else {
        return Ok(ProfileLinksPreview::default());
    };
    let mut hash = Sha256::new();
    hash.update(b"osureplay-local-profile-links-v1\0");
    hash_field(&mut hash, name.as_bytes());
    let mut stmt = db.prepare(&format!(
        "SELECT id, map_title, played_at_ms FROM replays WHERE {ELIGIBLE}
         ORDER BY played_at_ms DESC, id ASC"
    ))?;
    let mut rows = stmt.query([&name])?;
    let mut count = 0;
    let mut examples = Vec::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        hash_field(&mut hash, id.as_bytes());
        if count < EXAMPLE_LIMIT {
            let map_title: String = row.get(1)?;
            let played_at_ms: i64 = row.get(2)?;
            hash_field(&mut hash, map_title.as_bytes());
            hash.update(played_at_ms.to_le_bytes());
            examples.push(ProfileLinkExample {
                id,
                map_title,
                played_at_ms,
            });
        }
        count += 1;
    }
    let snapshot = (count > 0).then(|| {
        let mut token = String::with_capacity(64);
        for byte in hash.finalize() {
            write!(&mut token, "{byte:02x}").expect("writing to a String");
        }
        token
    });
    Ok(ProfileLinksPreview {
        profile_name: Some(name),
        count,
        snapshot,
        examples,
    })
}

impl Library {
    pub fn preview_profile_links(&self) -> Result<ProfileLinksPreview> {
        let tx = self.db.unchecked_transaction()?;
        let result = preview(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    /// Opening a stale confirmation must not create an empty database or migrate an old one.
    pub fn profile_links_writer(path: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        db.pragma_update(None, "foreign_keys", true)?;
        if db.pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))?
            != super::SCHEMA_VERSION
        {
            return Err(Error::FutureSchema);
        }
        Ok(Self { db })
    }

    pub fn confirm_profile_links(&mut self, snapshot: &str) -> Result<ProfileLinksConfirmed> {
        if snapshot.len() != 64 || !snapshot.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::StaleProfileLinks);
        }
        // Take the write lock *before* validating membership. A concurrent import, rename or
        // manual link cannot slip between approval and UPDATE.
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = preview(&tx)?;
        if now.snapshot.as_deref() != Some(snapshot) {
            return Err(Error::StaleProfileLinks);
        }
        let linked = tx.execute(
            &format!("UPDATE replays SET profile_id = ?2 WHERE {ELIGIBLE}"),
            rusqlite::params![now.profile_name, PROFILE_ID],
        )?;
        if linked != now.count {
            return Err(Error::StaleProfileLinks);
        }
        tx.commit()?;
        Ok(ProfileLinksConfirmed { linked })
    }
}
