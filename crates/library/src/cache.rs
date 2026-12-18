//! Opaque, disposable cache records. Interpretation belongs to the importer.
use super::{replay_id, Error, Library, Result};
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

pub const MAX_CACHE_BYTES: usize = 96 * 1024 * 1024;

pub struct CacheKey<'a> {
    replay: String,
    map: String,
    analysis: &'a str,
    format: u32,
    parameters: &'a str,
}

impl<'a> CacheKey<'a> {
    pub fn new(
        replay: &[u8],
        map: &[u8],
        analysis: &'a str,
        format: u32,
        parameters: &'a str,
    ) -> Self {
        Self {
            replay: replay_id(replay),
            map: replay_id(map),
            analysis,
            format,
            parameters,
        }
    }

    pub fn replay_id(&self) -> &str {
        &self.replay
    }

    pub fn map_digest(&self) -> &str {
        &self.map
    }

    fn checksum(&self, payload: &[u8]) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"osureplay-analysis-cache\0");
        hash.update(self.format.to_le_bytes());
        for field in [
            self.replay.as_bytes(),
            self.map.as_bytes(),
            self.analysis.as_bytes(),
            self.parameters.as_bytes(),
            payload,
        ] {
            hash.update((field.len() as u64).to_le_bytes());
            hash.update(field);
        }
        hash.finalize().into()
    }
}

pub enum CacheLookup {
    Miss,
    Invalidated,
    Corrupt,
    Hit(Vec<u8>),
}

impl Library {
    pub fn cached_analysis(&self, key: &CacheKey<'_>) -> Result<CacheLookup> {
        Ok(self.db.query_row(
            "SELECT map_digest = ?2 AND analysis_version = ?3 AND format_version = ?4 AND parameters = ?5,
                    CASE WHEN map_digest = ?2 AND analysis_version = ?3 AND format_version = ?4 AND parameters = ?5
                              AND length(payload) BETWEEN 1 AND ?6 AND length(checksum) = 32 THEN payload END,
                    CASE WHEN length(checksum) = 32 THEN checksum END
             FROM analysis_cache WHERE replay_id = ?1",
            params![key.replay, key.map, key.analysis, key.format, key.parameters, MAX_CACHE_BYTES as i64],
            |row| {
                if !row.get::<_, bool>(0)? {
                    return Ok(CacheLookup::Invalidated);
                }
                let (Some(payload), Some(checksum)): (Option<Vec<u8>>, Option<Vec<u8>>) = (row.get(1)?, row.get(2)?) else {
                    return Ok(CacheLookup::Corrupt);
                };
                Ok(if key.checksum(&payload) == checksum.as_slice() {
                    CacheLookup::Hit(payload)
                } else {
                    CacheLookup::Corrupt
                })
            },
        ).optional()?.unwrap_or(CacheLookup::Miss))
    }

    /// One SQLite statement/transaction publishes the entire record or leaves
    /// its prior value intact. Missing/deleted entries cannot acquire a cache.
    pub fn store_cached_analysis(&self, key: &CacheKey<'_>, payload: &[u8]) -> Result<()> {
        if payload.is_empty() || payload.len() > MAX_CACHE_BYTES {
            return Err(Error::InvalidAnalysis);
        }
        let checksum = key.checksum(payload);
        let changed = self.db.execute(
            "INSERT INTO analysis_cache (replay_id, map_digest, analysis_version, format_version, parameters, checksum, payload)
             SELECT id, map_digest, ?3, ?4, ?5, ?6, ?7 FROM replays WHERE id = ?1 AND map_digest = ?2
             ON CONFLICT(replay_id) DO UPDATE SET map_digest = excluded.map_digest,
               analysis_version = excluded.analysis_version, format_version = excluded.format_version,
               parameters = excluded.parameters, checksum = excluded.checksum, payload = excluded.payload",
            params![key.replay, key.map, key.analysis, key.format, key.parameters, checksum.as_slice(), payload],
        )?;
        if changed != 1 {
            return Err(Error::NotFound);
        }
        Ok(())
    }
}
