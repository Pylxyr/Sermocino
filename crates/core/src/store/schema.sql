-- Sermocino's database schema, version 1. migrate.rs runs it on a new, empty
-- database and records the version in PRAGMA user_version.
--
-- viewer_stats   one row per viewer: points, watch time, daily and follow bonuses
-- timers         chat messages posted on a schedule
-- settings       app settings as key/value pairs
-- filter_lists   the chat filter's lists, one row per entry
-- command_usage  how often each command has been used, and when last
-- meta           facts about the database itself

CREATE TABLE viewer_stats (
    user_id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    points INTEGER NOT NULL DEFAULT 0,
    watch_seconds INTEGER NOT NULL DEFAULT 0,
    updated_at REAL NOT NULL,
    last_daily_at REAL NOT NULL DEFAULT 0,
    follow_bonus_claimed INTEGER NOT NULL DEFAULT 0,
    login TEXT NOT NULL DEFAULT ''
);

CREATE INDEX idx_viewer_points ON viewer_stats (points DESC);
CREATE INDEX idx_viewer_name ON viewer_stats (display_name COLLATE NOCASE);
CREATE INDEX idx_viewer_login ON viewer_stats (login COLLATE NOCASE);

CREATE TABLE timers (
    name TEXT PRIMARY KEY,
    message TEXT NOT NULL,
    interval_minutes INTEGER NOT NULL,
    min_messages INTEGER NOT NULL DEFAULT 5,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_by TEXT NOT NULL,
    created_at REAL NOT NULL
);

CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE filter_lists (
    kind TEXT NOT NULL,
    value TEXT NOT NULL,
    created_by TEXT NOT NULL,
    created_at REAL NOT NULL,
    PRIMARY KEY (kind, value)
);

CREATE TABLE command_usage (
    name TEXT PRIMARY KEY,
    uses INTEGER NOT NULL DEFAULT 0,
    last_used_at REAL NOT NULL DEFAULT 0
);

CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

INSERT INTO meta (key, value) VALUES ('app', 'sermocino');
