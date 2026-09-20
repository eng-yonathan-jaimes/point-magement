-- Local store, shared by the Windows, Android and browser shells.
--
-- STRICT tables are used throughout: SQLite will otherwise happily store a
-- string in an INTEGER column, and a silently coerced balance is the kind of
-- bug that only shows up in a reconciliation months later.

PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;

-- Device identity and the sync cursor.
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

-- The log. Append-only in normal operation; rows are deleted only when the
-- server rejects an event this device recorded while offline.
CREATE TABLE IF NOT EXISTS event (
    id             TEXT    PRIMARY KEY,  -- ULID, minted on the device
    member         TEXT    NOT NULL,     -- ULID
    device         TEXT    NOT NULL,     -- ULID of the originating install
    kind           TEXT    NOT NULL,     -- EventBody discriminator
    recorded_at_ms INTEGER NOT NULL,     -- decoded from the event ULID
    seq            INTEGER,              -- NULL until the server orders it
    pending        INTEGER NOT NULL,     -- 1 = awaiting push acknowledgement
    body           BLOB    NOT NULL      -- MessagePack EventBody
) STRICT;

-- Drives the push queue.
CREATE INDEX IF NOT EXISTS event_pending_idx
    ON event (id) WHERE pending = 1;

-- Drives per-member history views.
CREATE INDEX IF NOT EXISTS event_member_idx
    ON event (member, id);

-- The server order is a total order; two rows sharing a seq means we merged
-- two different servers, which we would rather fail loudly on.
CREATE UNIQUE INDEX IF NOT EXISTS event_seq_idx
    ON event (seq) WHERE seq IS NOT NULL;

-- Projection folded from `event`. Derived data: safe to drop and rebuild.
CREATE TABLE IF NOT EXISTS member (
    id             TEXT    PRIMARY KEY,
    display_name   TEXT    NOT NULL,
    external_ref   TEXT,
    balance        INTEGER NOT NULL,
    active         INTEGER NOT NULL,
    updated_at_ms  INTEGER NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS member_active_idx
    ON member (active, display_name);
