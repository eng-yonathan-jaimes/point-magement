-- Small helpers the API's queries share, so a name, a sign or a local time
-- is written one way everywhere instead of in each query. Plain SQL
-- functions: PostgreSQL inlines them, so they cost nothing at run time.

-- "Ana Gómez".
CREATE FUNCTION full_name(p_first TEXT, p_last TEXT)
RETURNS TEXT LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT p_first || ' ' || p_last
$$;

-- "#12 Ana Gómez".
CREATE FUNCTION participant_label(p_number INT, p_first TEXT, p_last TEXT)
RETURNS TEXT LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT '#' || p_number || ' ' || p_first || ' ' || p_last
$$;

-- A ledger row's points with their sign: positive added, negative removed.
CREATE FUNCTION signed_points(p_type point_type, p_points INT)
RETURNS INT LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE WHEN p_type = 'add' THEN p_points ELSE -p_points END
$$;

-- Seconds since 1970 on the event's own clock, Bogotá, for spreadsheets,
-- which have no time zones. STABLE, not IMMUTABLE: zone rules can change.
CREATE FUNCTION event_local_epoch(p_at TIMESTAMPTZ)
RETURNS BIGINT LANGUAGE sql STABLE PARALLEL SAFE AS $$
    SELECT EXTRACT(EPOCH FROM p_at AT TIME ZONE 'America/Bogota')::BIGINT
$$;

-- Whether an activity ever gave anything: started, or any scan, team result
-- or row of points. Deleting such a contest or stage takes points back, so
-- only the admin may; one definition keeps the two deletions agreeing.
CREATE FUNCTION activity_used(p_activity INT)
RETURNS BOOLEAN LANGUAGE sql STABLE AS $$
    SELECT EXISTS (SELECT 1 FROM activity a WHERE a.id = p_activity AND a.state <> 'pending')
        OR EXISTS (SELECT 1 FROM scan s WHERE s.activity_id = p_activity)
        OR EXISTS (SELECT 1 FROM team_award w WHERE w.activity_id = p_activity)
        OR EXISTS (SELECT 1 FROM point_audit p WHERE p.activity_id = p_activity)
$$;

-- Never used: the API reads the running activity itself (load_activity).
DROP VIEW v_current_activity;

-- The leaderboard's version check takes MAX(updated_at) on every request;
-- participant already has this index (0002), the scores did not.
CREATE INDEX participant_score_updated_idx ON participant_score (updated_at);
