-- One disposable result per replay. Older versions are replaced on successful
-- recomputation, not accumulated. The report/history tables remain independent.
CREATE TABLE analysis_cache (
    replay_id TEXT PRIMARY KEY NOT NULL REFERENCES replays(id) ON DELETE CASCADE,
    map_digest TEXT NOT NULL,
    analysis_version TEXT NOT NULL,
    format_version INTEGER NOT NULL,
    parameters TEXT NOT NULL,
    checksum BLOB NOT NULL CHECK (length(checksum) = 32),
    payload BLOB NOT NULL CHECK (length(payload) BETWEEN 1 AND 100663296)
) STRICT;
