-- Initial schema.
--
-- Discord IDs are stored as SQLite integers (64-bit). Times are Unix
-- timestamps in seconds.

-- Per-server settings, created when a server first changes one.
CREATE TABLE guild_settings (
    guild_id          INTEGER PRIMARY KEY,
    alert_channel_id  INTEGER,
    default_role_id   INTEGER,
    default_message   TEXT,
    updated_at        INTEGER NOT NULL
);

-- A car one server wants to hear about.
CREATE TABLE watches (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    guild_id        INTEGER NOT NULL REFERENCES guild_settings (guild_id) ON DELETE CASCADE,
    make_id         TEXT NOT NULL,
    make_name       TEXT NOT NULL,
    model_id        TEXT NOT NULL,
    model_name      TEXT NOT NULL,
    role_id         INTEGER,
    message         TEXT,
    min_year        INTEGER,
    max_year        INTEGER,
    max_price_jpy   INTEGER,
    max_mileage_km  INTEGER,
    enabled         INTEGER NOT NULL DEFAULT 1,
    created_by      INTEGER NOT NULL,
    created_at      INTEGER NOT NULL,
    last_match_at   INTEGER,
    match_count     INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX watches_by_guild ON watches (guild_id);
CREATE INDEX watches_enabled ON watches (enabled);

-- Listings the bot has already seen, so each is announced at most once.
CREATE TABLE seen_listings (
    source         TEXT NOT NULL,
    listing_id     TEXT NOT NULL,
    first_seen_at  INTEGER NOT NULL,
    PRIMARY KEY (source, listing_id)
) WITHOUT ROWID;

-- Searches that have run at least once. The first run of a search only
-- records what is listed; later runs announce what is new.
CREATE TABLE query_seeds (
    query_key   TEXT PRIMARY KEY,
    seeded_at   INTEGER NOT NULL
);

-- What happened on the last visits to each site.
CREATE TABLE source_health (
    source                TEXT PRIMARY KEY,
    last_attempt_at       INTEGER,
    last_success_at       INTEGER,
    consecutive_failures  INTEGER NOT NULL DEFAULT 0,
    last_error            TEXT,
    last_listing_count    INTEGER
);
