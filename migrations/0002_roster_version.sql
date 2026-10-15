-- Phones cache every participant's name so a scan can show who was tapped
-- even with no signal. After the first full download they fetch only what
-- changed since their last copy, which needs a change time per participant
-- [plan section 3, "Working on a slow connection", measure 6].

ALTER TABLE participant ADD COLUMN updated_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp();

CREATE INDEX participant_updated_idx ON participant (updated_at);

-- clock_timestamp(), not now(): two edits in one transaction must not share a
-- time, or a phone that synced between them could miss the second.
CREATE FUNCTION trg_participant_touch() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.updated_at := clock_timestamp();
    RETURN NEW;
END $$;

CREATE TRIGGER participant_touch BEFORE UPDATE ON participant
    FOR EACH ROW EXECUTE FUNCTION trg_participant_touch();

-- Times travel on the wire as whole milliseconds since the Unix epoch.
-- Rounds down, never to nearest: the roster sync asks for rows changed after
-- a version, and rounding a version up could skip a row changed later in the
-- same millisecond, while rounding down at worst resends one.
CREATE FUNCTION epoch_ms(t TIMESTAMPTZ) RETURNS BIGINT
LANGUAGE sql IMMUTABLE AS $$
    SELECT floor(EXTRACT(EPOCH FROM t) * 1000)::BIGINT
$$;

CREATE FUNCTION from_epoch_ms(ms BIGINT) RETURNS TIMESTAMPTZ
LANGUAGE sql IMMUTABLE AS $$
    SELECT to_timestamp(ms::DOUBLE PRECISION / 1000.0)
$$;
