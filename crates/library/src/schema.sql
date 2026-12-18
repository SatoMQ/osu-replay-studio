CREATE TABLE local_profile (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    name TEXT NOT NULL
) STRICT;

CREATE TABLE maps (
    digest TEXT PRIMARY KEY NOT NULL,
    bytes BLOB NOT NULL
) STRICT;

CREATE TABLE replays (
    id TEXT PRIMARY KEY NOT NULL,
    map_digest TEXT NOT NULL REFERENCES maps(digest),
    map_title TEXT NOT NULL,
    beatmap_hash TEXT NOT NULL,
    bytes BLOB NOT NULL,
    player TEXT NOT NULL,
    played_at_ms INTEGER NOT NULL,
    mods INTEGER NOT NULL,
    client TEXT NOT NULL,
    client_version INTEGER NOT NULL,
    profile_id INTEGER REFERENCES local_profile(singleton) ON DELETE SET NULL
) STRICT;

CREATE TABLE analyses (
    replay_id TEXT NOT NULL REFERENCES replays(id) ON DELETE CASCADE,
    version TEXT NOT NULL,
    status TEXT NOT NULL,
    frame_count INTEGER NOT NULL,
    circle_count INTEGER NOT NULL,
    reconstructed_count INTEGER NOT NULL,
    timing_count INTEGER NOT NULL,
    mean_offset_ms REAL,
    report_json TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (replay_id, version)
) STRICT;

CREATE INDEX replay_date ON replays (played_at_ms DESC, id);
CREATE INDEX replay_profile ON replays (profile_id, played_at_ms DESC);
CREATE INDEX replay_map ON replays (map_digest);
CREATE INDEX analysis_recency ON analyses (replay_id, created_at_ms DESC);
