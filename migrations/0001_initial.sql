-- Server-side log and projection.
--
-- `seq` is the global order every client pulls against. It is a BIGSERIAL,
-- which on its own is not safe to page through: transaction B can take
-- sequence 5 and commit before transaction A commits sequence 4, so a reader
-- polling "everything after 4" would skip 4 forever. The push handler
-- therefore takes a transaction-scoped advisory lock, making sequence
-- assignment and commit atomic with respect to other pushes. See
-- docs/adr/0003-global-sequence.md.

CREATE TABLE IF NOT EXISTS event (
    seq            BIGSERIAL PRIMARY KEY,
    -- Client-minted ULID. The UNIQUE constraint is what makes push
    -- idempotent: a retried batch conflicts instead of duplicating.
    id             TEXT        NOT NULL UNIQUE,
    member         TEXT        NOT NULL,
    device         TEXT        NOT NULL,
    kind           TEXT        NOT NULL,
    -- Device clock, decoded from the ULID. Not trusted for ordering.
    recorded_at_ms BIGINT      NOT NULL,
    -- Server clock. This is the one to use for audit questions.
    received_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    body           BYTEA       NOT NULL
);

CREATE INDEX IF NOT EXISTS event_member_idx ON event (member, seq);
CREATE INDEX IF NOT EXISTS event_device_idx ON event (device, seq);

-- Projection folded from `event`. Derived: safe to truncate and replay.
CREATE TABLE IF NOT EXISTS member (
    id            TEXT    PRIMARY KEY,
    display_name  TEXT    NOT NULL,
    external_ref  TEXT,
    balance       BIGINT  NOT NULL DEFAULT 0,
    active        BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at_ms BIGINT  NOT NULL
);

CREATE INDEX IF NOT EXISTS member_active_idx ON member (active, display_name);

-- A balance is never allowed to go negative on the server, whatever a device
-- believed while offline. This is the backstop behind the command checks.
ALTER TABLE member
    DROP CONSTRAINT IF EXISTS member_balance_non_negative;
ALTER TABLE member
    ADD CONSTRAINT member_balance_non_negative CHECK (balance >= 0);

-- Registered devices, so a push can be attributed and revoked.
CREATE TABLE IF NOT EXISTS device (
    id         TEXT        PRIMARY KEY,
    label      TEXT,
    first_seen TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen  TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked    BOOLEAN     NOT NULL DEFAULT FALSE
);
