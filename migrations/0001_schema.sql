-- =====================================================================
-- Event points system, PostgreSQL 18.
--
-- Built from docs/schema.sql with the changes agreed in
-- docs/implementation_plan.md, section 4. The numbers in brackets, like
-- [plan 4.1], point at the item in that section that motivated a change.
--
-- Hierarchy: stage (grouping rule) -> contest -> activity (run live).
-- point_audit is the ledger and the source of truth. participant_score is a
-- cached total, updated in the same transaction as every ledger row.
--
-- All point changes go through the functions at the bottom of this file.
-- The API never writes points with plain INSERT or UPDATE.
-- =====================================================================

-- ---------- Enums ----------------------------------------------------
CREATE TYPE grouping_mode  AS ENUM ('individual', 'blocks', 'last_digit', 'even_odd');
-- 'manual' is a team activity: results are typed in per team, never scanned.
CREATE TYPE scoring_mode   AS ENUM ('ranked_scan', 'fixed_scan', 'manual');
CREATE TYPE user_role      AS ENUM ('admin', 'staff');
CREATE TYPE permission     AS ENUM ('scan', 'register_participants', 'manual_points', 'manage_schedule');
CREATE TYPE point_type     AS ENUM ('add', 'remove');
-- 'system' marks automatic corrections, such as a ranking shift caused by a
-- late scan arriving from a slow phone.
CREATE TYPE point_source   AS ENUM ('nfc', 'qr', 'manual', 'system');
-- Activities are started and ended live by the admin [plan 4.3].
CREATE TYPE activity_state AS ENUM ('pending', 'running', 'ended');

-- ---------- Church ---------------------------------------------------
CREATE TABLE church (
    id       SERIAL PRIMARY KEY,
    name     VARCHAR(150) NOT NULL,
    address  VARCHAR(255)
);

-- ---------- Users, sessions, settings --------------------------------
CREATE TABLE app_user (
    id                SERIAL PRIMARY KEY,
    first_name        VARCHAR(100) NOT NULL,
    last_name         VARCHAR(100) NOT NULL,
    church_id         INT REFERENCES church(id),
    username          VARCHAR(60)  NOT NULL UNIQUE,
    -- Argon2id PHC strings, hashed by the API, never by SQL [plan 4.13].
    password_hash     TEXT         NOT NULL,
    -- Per-staff access code for unlocking the phone app [plan 4.7].
    access_code_hash  TEXT,
    role              user_role    NOT NULL DEFAULT 'staff',
    is_active         BOOLEAN      NOT NULL DEFAULT TRUE,
    created_at        TIMESTAMPTZ  NOT NULL DEFAULT now()
);

-- Extra rights granted to staff individually. Admins have everything.
CREATE TABLE user_permission (
    user_id     INT        NOT NULL REFERENCES app_user(id) ON DELETE CASCADE,
    permission  permission NOT NULL,
    PRIMARY KEY (user_id, permission)
);

-- Revocable login sessions, so a lost phone can be cut off [plan 4.15].
CREATE TABLE session (
    id            BIGSERIAL PRIMARY KEY,
    token_hash    BYTEA        NOT NULL UNIQUE,   -- SHA-256 of the bearer token
    user_id       INT          NOT NULL REFERENCES app_user(id),
    device_label  VARCHAR(100),
    created_at    TIMESTAMPTZ  NOT NULL DEFAULT now(),
    last_seen_at  TIMESTAMPTZ  NOT NULL DEFAULT now(),
    expires_at    TIMESTAMPTZ  NOT NULL,
    revoked_at    TIMESTAMPTZ
);
CREATE INDEX session_user_idx ON session (user_id);

CREATE TABLE app_setting (
    key    VARCHAR(60) PRIMARY KEY,
    value  TEXT NOT NULL
);
-- How long after an activity ends a late tap may still change its ranking.
INSERT INTO app_setting (key, value) VALUES ('rank_grace_minutes', '30');

-- ---------- Participants --------------------------------------------
CREATE TABLE participant (
    id                  SERIAL PRIMARY KEY,
    participant_number  INT          NOT NULL UNIQUE CHECK (participant_number > 0),
    -- 16 random bytes as lowercase hex. The chip and the QR carry this code
    -- sealed with AES-GCM; see crates/core/src/chip.rs.
    code                TEXT         NOT NULL UNIQUE CHECK (code ~ '^[0-9a-f]{32}$'),
    first_name          VARCHAR(100) NOT NULL,
    last_name           VARCHAR(100) NOT NULL,
    age                 INT CHECK (age >= 0),
    church_id           INT REFERENCES church(id),
    -- No hard deletes: a participant with history is deactivated [plan 4.17].
    is_active           BOOLEAN      NOT NULL DEFAULT TRUE,
    created_by          INT REFERENCES app_user(id),
    created_at          TIMESTAMPTZ  NOT NULL DEFAULT now()
);

-- Cached totals, one row per participant, created by trigger.
CREATE TABLE participant_score (
    participant_id    INT PRIMARY KEY REFERENCES participant(id),
    total             INT NOT NULL DEFAULT 0 CHECK (total >= 0),   -- [plan 4.4]
    total_added       INT NOT NULL DEFAULT 0 CHECK (total_added >= 0),
    total_subtracted  INT NOT NULL DEFAULT 0 CHECK (total_subtracted >= 0),
    last_added        INT,
    last_subtracted   INT,
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (total = total_added - total_subtracted)
);

-- ---------- Stage / team / contest / activity ------------------------
CREATE TABLE stage (
    id             SERIAL PRIMARY KEY,
    name           VARCHAR(100) NOT NULL,
    sort_order     INT NOT NULL DEFAULT 0,
    grouping_mode  grouping_mode NOT NULL,
    block_size     INT CHECK (block_size > 0),       -- only for 'blocks', e.g. 20
    CHECK ((grouping_mode = 'blocks') = (block_size IS NOT NULL))
);

-- Teams are generated from the stage rule. Membership is CALCULATED from
-- participant_number, never stored.
CREATE TABLE team (
    id        SERIAL PRIMARY KEY,
    stage_id  INT NOT NULL REFERENCES stage(id),
    team_key  VARCHAR(20)  NOT NULL,                 -- 'B0','B1'.. / 'D0'..'D9' / 'EVEN','ODD'
    name      VARCHAR(100) NOT NULL,                 -- '1–20', 'Terminan en 3', 'Pares'
    UNIQUE (stage_id, team_key)
);

CREATE TABLE contest (
    id           SERIAL PRIMARY KEY,
    stage_id     INT NOT NULL REFERENCES stage(id),
    name         VARCHAR(100) NOT NULL,
    description  TEXT,
    sort_order   INT NOT NULL DEFAULT 0
);

-- Placement ladder for team results (1st = 50, 2nd = 40, ...).
CREATE TABLE contest_points (
    contest_id  INT NOT NULL REFERENCES contest(id) ON DELETE CASCADE,
    position    INT NOT NULL CHECK (position > 0),
    points      INT NOT NULL CHECK (points >= 0),
    PRIMARY KEY (contest_id, position)
);

-- One activity runs at a time, started and ended live [plan 4.3].
-- start_at and end_at are the ACTUAL times the admin pressed the buttons;
-- the planned times are only a guide for the schedule screen.
CREATE TABLE activity (
    id              SERIAL PRIMARY KEY,
    contest_id      INT NOT NULL REFERENCES contest(id),
    name            VARCHAR(100) NOT NULL,
    sort_order      INT NOT NULL DEFAULT 0,
    scoring_mode    scoring_mode NOT NULL,
    fixed_points    INT CHECK (fixed_points >= 0),        -- 'fixed_scan'
    default_points  INT NOT NULL DEFAULT 1 CHECK (default_points >= 0), -- 'ranked_scan' past the ladder
    planned_start   TIMESTAMPTZ,
    planned_end     TIMESTAMPTZ,
    state           activity_state NOT NULL DEFAULT 'pending',
    start_at        TIMESTAMPTZ,
    end_at          TIMESTAMPTZ,
    started_by      INT REFERENCES app_user(id),
    ended_by        INT REFERENCES app_user(id),
    CHECK (scoring_mode <> 'fixed_scan' OR fixed_points IS NOT NULL),
    CHECK (planned_start IS NULL OR planned_end IS NULL OR planned_end > planned_start),
    CHECK (
        (state = 'pending' AND start_at IS NULL     AND end_at IS NULL) OR
        (state = 'running' AND start_at IS NOT NULL AND end_at IS NULL) OR
        (state = 'ended'   AND start_at IS NOT NULL AND end_at IS NOT NULL AND end_at > start_at)
    ),
    -- Actual run windows never overlap, so every tap time maps to at most one
    -- activity. A running activity's window is open-ended.
    EXCLUDE USING gist (
        tstzrange(start_at, COALESCE(end_at, 'infinity'::timestamptz), '[)') WITH &&
    ) WHERE (start_at IS NOT NULL)
);
-- At most one activity running at any moment [decision 1].
CREATE UNIQUE INDEX one_running_activity ON activity ((TRUE)) WHERE state = 'running';
CREATE INDEX activity_window_idx ON activity (start_at, end_at);

-- Individual scan-order ladder (1st scan = 10, 2nd = 9, ...).
CREATE TABLE activity_scan_points (
    activity_id  INT NOT NULL REFERENCES activity(id) ON DELETE CASCADE,
    position     INT NOT NULL CHECK (position > 0),
    points       INT NOT NULL CHECK (points >= 0),
    PRIMARY KEY (activity_id, position)
);

-- ---------- Scans ----------------------------------------------------
-- One row per physical tap [plan 4.1]. Positions move when a late scan with
-- an earlier tap time arrives, so they live here and not in the append-only
-- ledger.
CREATE TABLE scan (
    id                  BIGSERIAL PRIMARY KEY,
    client_scan_id      UUID         NOT NULL UNIQUE,   -- minted on the phone; retries are idempotent
    participant_id      INT          NOT NULL REFERENCES participant(id),
    activity_id         INT          NOT NULL REFERENCES activity(id),
    user_id             INT          NOT NULL REFERENCES app_user(id),
    source              point_source NOT NULL CHECK (source IN ('nfc', 'qr')),
    tapped_at           TIMESTAMPTZ  NOT NULL,          -- the ranking key, after bounding
    tapped_at_reported  TIMESTAMPTZ  NOT NULL,          -- exactly what the phone sent
    received_at         TIMESTAMPTZ  NOT NULL DEFAULT now(),
    position            INT CHECK (position > 0),       -- ranked activities only
    points              INT NOT NULL CHECK (points >= 0), -- what this scan currently holds
    -- Arrived after the ranking froze, so it was appended at the end.
    late                BOOLEAN      NOT NULL DEFAULT FALSE,
    cancelled_at        TIMESTAMPTZ,
    cancelled_by        INT REFERENCES app_user(id),
    cancel_reason       TEXT,
    -- One scan per participant per activity, even if cancelled [decision 5].
    UNIQUE (participant_id, activity_id)
);
CREATE INDEX scan_order_idx ON scan (activity_id, tapped_at, client_scan_id);

-- ---------- Team results ---------------------------------------------
-- One result per team per activity [plan 4.5, decision 6].
CREATE TABLE team_award (
    id                 SERIAL PRIMARY KEY,
    activity_id        INT NOT NULL REFERENCES activity(id),
    team_id            INT NOT NULL REFERENCES team(id),
    user_id            INT NOT NULL REFERENCES app_user(id),
    position           INT CHECK (position > 0),
    points             INT NOT NULL CHECK (points >= 0),   -- per member
    member_count       INT NOT NULL CHECK (member_count >= 0),
    reason             TEXT,
    client_request_id  UUID UNIQUE,                       -- makes a retried request safe
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (activity_id, team_id)
);

-- Which teams a staff member may enter results for [plan 4.6, decision 22].
CREATE TABLE staff_team (
    user_id  INT NOT NULL REFERENCES app_user(id) ON DELETE CASCADE,
    team_id  INT NOT NULL REFERENCES team(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, team_id)
);

-- ---------- Ledger ---------------------------------------------------
CREATE TABLE point_audit (
    id                BIGSERIAL PRIMARY KEY,
    participant_id    INT NOT NULL REFERENCES participant(id),
    activity_id       INT REFERENCES activity(id),       -- NULL for adjustments outside any activity
    team_id           INT REFERENCES team(id),           -- team the person was in, when known
    user_id           INT NOT NULL REFERENCES app_user(id),
    type              point_type   NOT NULL,
    points            INT NOT NULL CHECK (points > 0),   -- amount actually applied
    -- Set only when less was applied than asked, e.g. a removal capped at zero.
    requested_points  INT CHECK (requested_points > 0),
    source            point_source NOT NULL,
    scan_id           BIGINT REFERENCES scan(id),
    team_award_id     INT REFERENCES team_award(id),
    scan_position     INT,
    reason            TEXT,
    total_after       INT NOT NULL CHECK (total_after >= 0),  -- lets retries be answered exactly
    occurred_at       TIMESTAMPTZ NOT NULL DEFAULT now(),     -- tap time for scans
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX point_audit_participant_idx ON point_audit (participant_id);
CREATE INDEX point_audit_activity_idx    ON point_audit (activity_id);
CREATE INDEX point_audit_scan_idx        ON point_audit (scan_id) WHERE scan_id IS NOT NULL;
CREATE INDEX point_audit_award_idx       ON point_audit (team_award_id) WHERE team_award_id IS NOT NULL;

-- Everything that is not a point change: schedule, participants, permissions
-- [plan 4.16].
CREATE TABLE audit_log (
    id          BIGSERIAL PRIMARY KEY,
    user_id     INT REFERENCES app_user(id),
    action      TEXT  NOT NULL,
    entity      TEXT  NOT NULL,
    entity_id   TEXT,
    detail      JSONB NOT NULL DEFAULT '{}',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX audit_log_entity_idx ON audit_log (entity, entity_id);

-- =====================================================================
-- Team logic
-- =====================================================================

-- Team key of a participant number under a stage rule.
CREATE FUNCTION team_key_for(p_number INT, p_mode grouping_mode, p_block INT)
RETURNS VARCHAR LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE p_mode
        WHEN 'blocks'     THEN 'B' || ((p_number - 1) / p_block)
        WHEN 'last_digit' THEN 'D' || (p_number % 10)
        WHEN 'even_odd'   THEN CASE WHEN p_number % 2 = 0 THEN 'EVEN' ELSE 'ODD' END
        ELSE NULL
    END
$$;

-- Make sure the block team for one participant number exists.
CREATE FUNCTION ensure_block_team(p_stage_id INT, p_number INT)
RETURNS VOID LANGUAGE plpgsql AS $$
DECLARE
    s  stage%ROWTYPE;
    i  INT;
BEGIN
    SELECT * INTO s FROM stage WHERE id = p_stage_id;
    IF NOT FOUND OR s.grouping_mode <> 'blocks' THEN RETURN; END IF;
    i := (p_number - 1) / s.block_size;
    INSERT INTO team (stage_id, team_key, name)
    VALUES (s.id, 'B' || i, (i * s.block_size + 1) || '–' || ((i + 1) * s.block_size))
    ON CONFLICT (stage_id, team_key) DO NOTHING;
END $$;

-- Create the team rows of a stage from current turnout. Returns how many rows
-- were actually created, not counting ones that already existed.
CREATE FUNCTION generate_teams(p_stage_id INT)
RETURNS INT LANGUAGE plpgsql AS $$
DECLARE
    s        stage%ROWTYPE;
    max_num  INT;
    i        INT;
    n        INT;
    created  INT := 0;
BEGIN
    SELECT * INTO s FROM stage WHERE id = p_stage_id;
    IF NOT FOUND THEN RAISE EXCEPTION 'stage % not found', p_stage_id; END IF;

    IF s.grouping_mode = 'blocks' THEN
        SELECT COALESCE(MAX(participant_number), 0) INTO max_num FROM participant;
        FOR i IN 0 .. CEIL(max_num::numeric / s.block_size)::INT - 1 LOOP
            INSERT INTO team (stage_id, team_key, name)
            VALUES (s.id, 'B' || i, (i * s.block_size + 1) || '–' || ((i + 1) * s.block_size))
            ON CONFLICT (stage_id, team_key) DO NOTHING;
            GET DIAGNOSTICS n = ROW_COUNT;
            created := created + n;
        END LOOP;
    ELSIF s.grouping_mode = 'last_digit' THEN
        FOR i IN 0 .. 9 LOOP
            INSERT INTO team (stage_id, team_key, name)
            VALUES (s.id, 'D' || i, 'Terminan en ' || i)
            ON CONFLICT (stage_id, team_key) DO NOTHING;
            GET DIAGNOSTICS n = ROW_COUNT;
            created := created + n;
        END LOOP;
    ELSIF s.grouping_mode = 'even_odd' THEN
        INSERT INTO team (stage_id, team_key, name)
        VALUES (s.id, 'EVEN', 'Pares'), (s.id, 'ODD', 'Impares')
        ON CONFLICT (stage_id, team_key) DO NOTHING;
        GET DIAGNOSTICS n = ROW_COUNT;
        created := created + n;
    END IF;
    RETURN created;
END $$;

-- A new stage gets its teams immediately.
CREATE FUNCTION trg_stage_teams() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM generate_teams(NEW.id);
    RETURN NEW;
END $$;
CREATE TRIGGER stage_teams AFTER INSERT ON stage
    FOR EACH ROW EXECUTE FUNCTION trg_stage_teams();

-- A new participant gets a score row, and a block team if their number is
-- past the last block that existed [plan 4.11].
CREATE FUNCTION trg_participant_setup() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        INSERT INTO participant_score (participant_id) VALUES (NEW.id);
    END IF;
    PERFORM ensure_block_team(s.id, NEW.participant_number)
       FROM stage s WHERE s.grouping_mode = 'blocks';
    RETURN NEW;
END $$;
CREATE TRIGGER participant_setup AFTER INSERT OR UPDATE OF participant_number ON participant
    FOR EACH ROW EXECUTE FUNCTION trg_participant_setup();

-- Who is in which team, calculated live. Inactive participants are left out.
CREATE VIEW v_team_member AS
SELECT t.id AS team_id, t.stage_id, t.name AS team_name,
       p.id AS participant_id, p.participant_number
FROM team t
JOIN stage s       ON s.id = t.stage_id
JOIN participant p ON p.is_active
                  AND team_key_for(p.participant_number, s.grouping_mode, s.block_size) = t.team_key;

-- =====================================================================
-- Point-writing functions. All atomic; the API calls only these.
-- =====================================================================

-- Scan ladder value for a position, falling back to the activity default.
CREATE FUNCTION _ladder_points(p_activity INT, p_position INT, p_default INT)
RETURNS INT LANGUAGE sql STABLE AS $$
    SELECT COALESCE(
        (SELECT points FROM activity_scan_points
          WHERE activity_id = p_activity AND position = p_position),
        p_default)
$$;

-- Write one ledger row and update the cached total, under the score row lock.
-- A removal never takes the total below zero: it is capped at the current
-- total and the ledger records what was actually removed [decision 4].
-- A zero change writes nothing.
CREATE FUNCTION _apply_points(
    p_participant  INT,
    p_activity     INT,
    p_team         INT,
    p_user         INT,
    p_type         point_type,
    p_points       INT,
    p_source       point_source,
    p_scan         BIGINT,
    p_team_award   INT,
    p_position     INT,
    p_reason       TEXT,
    p_occurred_at  TIMESTAMPTZ,
    OUT applied      INT,
    OUT total_after  INT
) LANGUAGE plpgsql AS $$
DECLARE
    v_total    INT;
    v_applied  INT;
    v_after    INT;
BEGIN
    IF p_points < 0 THEN
        RAISE EXCEPTION '_apply_points: amount must not be negative (got %)', p_points;
    END IF;

    SELECT ps.total INTO v_total
      FROM participant_score ps
     WHERE ps.participant_id = p_participant
       FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'participant % has no score row', p_participant;
    END IF;

    v_applied := CASE WHEN p_type = 'remove' THEN LEAST(p_points, v_total) ELSE p_points END;
    v_after   := v_total + CASE WHEN p_type = 'add' THEN v_applied ELSE -v_applied END;

    applied := v_applied;
    total_after := v_after;
    IF v_applied = 0 THEN
        RETURN;
    END IF;

    UPDATE participant_score ps SET
        total            = v_after,
        total_added      = ps.total_added      + CASE WHEN p_type = 'add'    THEN v_applied ELSE 0 END,
        total_subtracted = ps.total_subtracted + CASE WHEN p_type = 'remove' THEN v_applied ELSE 0 END,
        last_added       = CASE WHEN p_type = 'add'    THEN v_applied ELSE ps.last_added END,
        last_subtracted  = CASE WHEN p_type = 'remove' THEN v_applied ELSE ps.last_subtracted END,
        updated_at       = now()
     WHERE ps.participant_id = p_participant;

    INSERT INTO point_audit (participant_id, activity_id, team_id, user_id, type, points,
                             requested_points, source, scan_id, team_award_id, scan_position,
                             reason, total_after, occurred_at)
    VALUES (p_participant, p_activity, p_team, p_user, p_type, v_applied,
            NULLIF(p_points, v_applied), p_source, p_scan, p_team_award, p_position,
            p_reason, v_after, COALESCE(p_occurred_at, now()));
END $$;

-- The answer to a scan that was already recorded, rebuilt from the original
-- rows so a phone that lost the first response sees the same numbers [plan 4.9].
CREATE FUNCTION _scan_replay(p_client_scan_id UUID)
RETURNS TABLE (status TEXT, participant_id INT, participant_name TEXT, activity_id INT,
               activity_name TEXT, previous_total INT, points_awarded INT, new_total INT,
               scan_position INT)
LANGUAGE sql STABLE AS $$
    SELECT 'already_processed',
           s.participant_id,
           p.first_name || ' ' || p.last_name,
           s.activity_id,
           a.name::TEXT,
           COALESCE(pa.total_after - pa.points, ps.total),
           COALESCE(pa.points, 0),
           COALESCE(pa.total_after, ps.total),
           s.position
      FROM scan s
      JOIN participant p        ON p.id = s.participant_id
      JOIN activity a           ON a.id = s.activity_id
      JOIN participant_score ps ON ps.participant_id = s.participant_id
      LEFT JOIN LATERAL (
            SELECT x.points, x.total_after
              FROM point_audit x
             WHERE x.scan_id = s.id AND x.source IN ('nfc', 'qr')
             ORDER BY x.id
             LIMIT 1
      ) pa ON TRUE
     WHERE s.client_scan_id = p_client_scan_id
$$;

-- Called for every NFC or QR read.
--
-- status: 'ok' | 'duplicate' | 'already_processed' | 'unknown_code' |
--         'no_active_activity'
--
-- Ranking follows TAP time, not arrival [decision 2]. When a scan arrives
-- whose tap time is earlier than scans already recorded, those later scans
-- move down one place, and anyone whose points change gets a correction
-- row in the ledger. That is allowed until the activity's end plus the grace
-- period [decision 23]; after that the ranking is frozen and a late scan is
-- appended at the end with the default points.
--
-- p_not_before lets the API refuse to let a phone backdate a tap to before
-- its last confirmed contact. Tap times are bounded, never rejected: a scan
-- must not be lost because a phone clock was wrong [plan 4.12].
CREATE FUNCTION record_scan(
    p_code            TEXT,
    p_user_id         INT,
    p_source          point_source,
    p_client_scan_id  UUID,
    p_tapped_at       TIMESTAMPTZ,
    p_not_before      TIMESTAMPTZ DEFAULT NULL
) RETURNS TABLE (status TEXT, participant_id INT, participant_name TEXT, activity_id INT,
                 activity_name TEXT, previous_total INT, points_awarded INT, new_total INT,
                 scan_position INT)
LANGUAGE plpgsql AS $$
#variable_conflict use_column
DECLARE
    v_part     participant%ROWTYPE;
    v_act      activity%ROWTYPE;
    v_stage    stage%ROWTYPE;
    v_scan_id  BIGINT;
    v_team     INT;
    v_tap      TIMESTAMPTZ;
    v_name     TEXT;
    v_pos      INT;
    v_pts      INT;
    v_grace    INTERVAL;
    v_frozen   BOOLEAN := FALSE;
    v_applied  INT;
    v_total    INT;
    v_new_pts  INT;
    v_fix      INT;
    r          RECORD;
BEGIN
    IF p_source NOT IN ('nfc', 'qr') THEN
        RAISE EXCEPTION 'record_scan is for nfc and qr reads only';
    END IF;

    -- A retry of something already stored: answer again, never count twice.
    RETURN QUERY SELECT * FROM _scan_replay(p_client_scan_id);
    IF FOUND THEN RETURN; END IF;

    SELECT * INTO v_part FROM participant p WHERE p.code = p_code AND p.is_active;
    IF NOT FOUND THEN
        RETURN QUERY SELECT 'unknown_code', NULL::INT, NULL::TEXT, NULL::INT, NULL::TEXT,
                            NULL::INT, NULL::INT, NULL::INT, NULL::INT;
        RETURN;
    END IF;
    v_name := v_part.first_name || ' ' || v_part.last_name;

    -- Bound the tap time: never in the future, never before the last contact.
    v_tap := LEAST(p_tapped_at, now());
    IF p_not_before IS NOT NULL THEN
        v_tap := GREATEST(v_tap, p_not_before);
    END IF;

    -- The activity is chosen by tap time, never by staff. FOR UPDATE
    -- serialises all scans of one activity, which is what makes positions exact.
    SELECT a.* INTO v_act
      FROM activity a
     WHERE a.start_at <= v_tap AND (a.end_at IS NULL OR v_tap < a.end_at)
       FOR UPDATE;
    IF NOT FOUND OR v_act.scoring_mode = 'manual' THEN
        RETURN QUERY SELECT 'no_active_activity', v_part.id, v_name, NULL::INT, NULL::TEXT,
                            ps.total, 0, ps.total, NULL::INT
                       FROM participant_score ps WHERE ps.participant_id = v_part.id;
        RETURN;
    END IF;

    -- Another copy of this same request may have committed while we waited.
    RETURN QUERY SELECT * FROM _scan_replay(p_client_scan_id);
    IF FOUND THEN RETURN; END IF;

    -- Second read of the same shirt: nothing is added or removed [decision 5].
    IF EXISTS (SELECT 1 FROM scan s
                WHERE s.participant_id = v_part.id AND s.activity_id = v_act.id) THEN
        RETURN QUERY SELECT 'duplicate', v_part.id, v_name, v_act.id, v_act.name::TEXT,
                            ps.total, 0, ps.total, NULL::INT
                       FROM participant_score ps WHERE ps.participant_id = v_part.id;
        RETURN;
    END IF;

    -- Record the participant's team for traceability.
    SELECT s.* INTO v_stage FROM stage s JOIN contest c ON c.stage_id = s.id
     WHERE c.id = v_act.contest_id;
    SELECT t.id INTO v_team FROM team t
     WHERE t.stage_id = v_stage.id
       AND t.team_key = team_key_for(v_part.participant_number,
                                     v_stage.grouping_mode, v_stage.block_size);

    IF v_act.scoring_mode = 'fixed_scan' THEN
        v_pos := NULL;
        v_pts := v_act.fixed_points;
    ELSE
        SELECT make_interval(mins => st.value::INT) INTO v_grace
          FROM app_setting st WHERE st.key = 'rank_grace_minutes';
        v_grace  := COALESCE(v_grace, INTERVAL '30 minutes');
        v_frozen := v_act.end_at IS NOT NULL AND now() > v_act.end_at + v_grace;

        IF v_frozen THEN
            SELECT COALESCE(MAX(s.position), 0) + 1 INTO v_pos
              FROM scan s WHERE s.activity_id = v_act.id;
            v_pts := v_act.default_points;
        ELSE
            SELECT COUNT(*) + 1 INTO v_pos
              FROM scan s
             WHERE s.activity_id = v_act.id
               AND (s.tapped_at, s.client_scan_id) < (v_tap, p_client_scan_id);
            v_pts := _ladder_points(v_act.id, v_pos, v_act.default_points);

            -- Everyone tapped after this scan moves down one place.
            FOR r IN
                UPDATE scan s SET position = s.position + 1
                 WHERE s.activity_id = v_act.id
                   AND (s.tapped_at, s.client_scan_id) > (v_tap, p_client_scan_id)
             RETURNING s.id, s.participant_id, s.position, s.points, s.cancelled_at
            LOOP
                -- A cancelled scan keeps its place but holds no points.
                CONTINUE WHEN r.cancelled_at IS NOT NULL;
                v_new_pts := _ladder_points(v_act.id, r.position, v_act.default_points);
                CONTINUE WHEN v_new_pts = r.points;

                SELECT o.applied INTO v_fix
                  FROM _apply_points(r.participant_id, v_act.id, NULL, p_user_id,
                                     CASE WHEN v_new_pts > r.points THEN 'add' ELSE 'remove' END::point_type,
                                     abs(v_new_pts - r.points), 'system', r.id, NULL, r.position,
                                     'Reclasificación: llegó un registro anterior; ahora puesto '
                                         || r.position,
                                     now()) o;
                UPDATE scan s
                   SET points = CASE WHEN v_new_pts > r.points THEN r.points + v_fix
                                     ELSE r.points - v_fix END
                 WHERE s.id = r.id;
            END LOOP;
        END IF;
    END IF;

    INSERT INTO scan (client_scan_id, participant_id, activity_id, user_id, source,
                      tapped_at, tapped_at_reported, position, points, late)
    VALUES (p_client_scan_id, v_part.id, v_act.id, p_user_id, p_source,
            v_tap, p_tapped_at, v_pos, v_pts, v_frozen)
    RETURNING id INTO v_scan_id;

    SELECT o.applied, o.total_after INTO v_applied, v_total
      FROM _apply_points(v_part.id, v_act.id, v_team, p_user_id, 'add', v_pts, p_source,
                         v_scan_id, NULL, v_pos, NULL, v_tap) o;

    RETURN QUERY SELECT 'ok', v_part.id, v_name, v_act.id, v_act.name::TEXT,
                        v_total - v_applied, v_applied, v_total, v_pos;
END $$;

-- Award a team result. Give p_position (uses the contest ladder; tied teams
-- choose the same position) or p_points (a typed value). Every current member
-- gets the full amount individually [decision 6].
--
-- status: 'ok' | 'already_processed' | 'already_awarded' | 'not_team_activity' |
--         'not_running' | 'wrong_stage' | 'not_assigned' | 'no_points_for_position'
CREATE FUNCTION award_team_points(
    p_activity_id        INT,
    p_team_id            INT,
    p_user_id            INT,
    p_position           INT  DEFAULT NULL,
    p_points             INT  DEFAULT NULL,
    p_reason             TEXT DEFAULT NULL,
    p_client_request_id  UUID DEFAULT NULL
) RETURNS TABLE (status TEXT, team_award_id INT, points INT, members INT,
                 awarded_by TEXT, awarded_at TIMESTAMPTZ)
LANGUAGE plpgsql AS $$
#variable_conflict use_column
DECLARE
    v_role   user_role;
    v_act    activity%ROWTYPE;
    v_pts    INT;
    v_n      INT;
    v_award  team_award%ROWTYPE;
    r        RECORD;
BEGIN
    IF p_client_request_id IS NOT NULL THEN
        RETURN QUERY
            SELECT 'already_processed', ta.id, ta.points, ta.member_count,
                   u.first_name || ' ' || u.last_name, ta.created_at
              FROM team_award ta JOIN app_user u ON u.id = ta.user_id
             WHERE ta.client_request_id = p_client_request_id;
        IF FOUND THEN RETURN; END IF;
    END IF;

    SELECT u.role INTO v_role FROM app_user u WHERE u.id = p_user_id AND u.is_active;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'user % not found or inactive', p_user_id;
    END IF;

    SELECT a.* INTO v_act FROM activity a WHERE a.id = p_activity_id FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'activity % not found', p_activity_id;
    END IF;

    IF v_act.scoring_mode <> 'manual' THEN
        RETURN QUERY SELECT 'not_team_activity', NULL::INT, NULL::INT, NULL::INT,
                            NULL::TEXT, NULL::TIMESTAMPTZ;
        RETURN;
    END IF;

    -- Staff only while it runs; after the end only an admin [decision 24].
    IF v_act.state = 'pending' OR (v_act.state = 'ended' AND v_role <> 'admin') THEN
        RETURN QUERY SELECT 'not_running', NULL::INT, NULL::INT, NULL::INT,
                            NULL::TEXT, NULL::TIMESTAMPTZ;
        RETURN;
    END IF;

    IF NOT EXISTS (SELECT 1 FROM team t JOIN contest c ON c.stage_id = t.stage_id
                    WHERE t.id = p_team_id AND c.id = v_act.contest_id) THEN
        RETURN QUERY SELECT 'wrong_stage', NULL::INT, NULL::INT, NULL::INT,
                            NULL::TEXT, NULL::TIMESTAMPTZ;
        RETURN;
    END IF;

    IF v_role <> 'admin' AND NOT EXISTS (
        SELECT 1 FROM staff_team st WHERE st.user_id = p_user_id AND st.team_id = p_team_id
    ) THEN
        RETURN QUERY SELECT 'not_assigned', NULL::INT, NULL::INT, NULL::INT,
                            NULL::TEXT, NULL::TIMESTAMPTZ;
        RETURN;
    END IF;

    -- Checked again under the lock: a retry may have landed while we waited.
    IF p_client_request_id IS NOT NULL THEN
        RETURN QUERY
            SELECT 'already_processed', ta.id, ta.points, ta.member_count,
                   u.first_name || ' ' || u.last_name, ta.created_at
              FROM team_award ta JOIN app_user u ON u.id = ta.user_id
             WHERE ta.client_request_id = p_client_request_id;
        IF FOUND THEN RETURN; END IF;
    END IF;

    RETURN QUERY
        SELECT 'already_awarded', ta.id, ta.points, ta.member_count,
               u.first_name || ' ' || u.last_name, ta.created_at
          FROM team_award ta JOIN app_user u ON u.id = ta.user_id
         WHERE ta.activity_id = p_activity_id AND ta.team_id = p_team_id;
    IF FOUND THEN RETURN; END IF;

    IF p_points IS NOT NULL THEN
        IF p_points < 0 THEN
            RAISE EXCEPTION 'points must not be negative';
        END IF;
        v_pts := p_points;
    ELSIF p_position IS NOT NULL THEN
        SELECT cp.points INTO v_pts FROM contest_points cp
         WHERE cp.contest_id = v_act.contest_id AND cp.position = p_position;
        IF NOT FOUND THEN
            RETURN QUERY SELECT 'no_points_for_position', NULL::INT, NULL::INT, NULL::INT,
                                NULL::TEXT, NULL::TIMESTAMPTZ;
            RETURN;
        END IF;
    ELSE
        RAISE EXCEPTION 'give a position or a number of points';
    END IF;

    SELECT COUNT(*) INTO v_n FROM v_team_member m WHERE m.team_id = p_team_id;

    INSERT INTO team_award (activity_id, team_id, user_id, position, points,
                            member_count, reason, client_request_id)
    VALUES (p_activity_id, p_team_id, p_user_id, p_position, v_pts,
            v_n, p_reason, p_client_request_id)
    RETURNING * INTO v_award;

    -- Members in id order, so two concurrent awards lock score rows in the
    -- same order and cannot deadlock [plan 4.5].
    IF v_pts > 0 THEN
        FOR r IN SELECT m.participant_id FROM v_team_member m
                  WHERE m.team_id = p_team_id ORDER BY m.participant_id
        LOOP
            PERFORM _apply_points(r.participant_id, p_activity_id, p_team_id, p_user_id,
                                  'add', v_pts, 'manual', NULL, v_award.id, p_position,
                                  p_reason, now());
        END LOOP;
    END IF;

    RETURN QUERY
        SELECT 'ok', v_award.id, v_pts, v_n, u.first_name || ' ' || u.last_name, v_award.created_at
          FROM app_user u WHERE u.id = p_user_id;
END $$;

-- Manual add or remove for one participant. A removal is capped so the
-- total stops at zero [decision 4]; the caller gets both the requested and
-- the applied amount. With no activity given, the running one is used.
CREATE FUNCTION adjust_points(
    p_participant_id  INT,
    p_user_id         INT,
    p_delta           INT,
    p_reason          TEXT,
    p_activity_id     INT DEFAULT NULL
) RETURNS TABLE (requested INT, applied INT, new_total INT)
LANGUAGE plpgsql AS $$
#variable_conflict use_column
DECLARE
    v_act      INT := p_activity_id;
    v_applied  INT;
    v_total    INT;
BEGIN
    IF p_delta = 0 THEN
        RAISE EXCEPTION 'delta cannot be zero';
    END IF;
    IF p_reason IS NULL OR btrim(p_reason) = '' THEN
        RAISE EXCEPTION 'a reason is required';
    END IF;
    IF v_act IS NULL THEN
        SELECT a.id INTO v_act FROM activity a WHERE a.state = 'running';
    END IF;

    SELECT o.applied, o.total_after INTO v_applied, v_total
      FROM _apply_points(p_participant_id, v_act, NULL, p_user_id,
                         CASE WHEN p_delta > 0 THEN 'add' ELSE 'remove' END::point_type,
                         abs(p_delta), 'manual', NULL, NULL, NULL, p_reason, now()) o;

    RETURN QUERY SELECT abs(p_delta), v_applied, v_total;
END $$;

-- Cancel a scan recorded by mistake [decision 20]. The person loses the
-- points that scan holds; nobody else's position or points change, and the
-- person still cannot be scanned again in that activity [decision 5].
--
-- status: 'ok' | 'already_cancelled'
CREATE FUNCTION cancel_scan(p_scan_id BIGINT, p_user_id INT, p_reason TEXT)
RETURNS TABLE (status TEXT, removed INT, new_total INT)
LANGUAGE plpgsql AS $$
#variable_conflict use_column
DECLARE
    v_scan     scan%ROWTYPE;
    v_applied  INT := 0;
    v_total    INT;
BEGIN
    IF p_reason IS NULL OR btrim(p_reason) = '' THEN
        RAISE EXCEPTION 'a reason is required';
    END IF;

    SELECT s.* INTO v_scan FROM scan s WHERE s.id = p_scan_id;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'scan % not found', p_scan_id;
    END IF;

    -- Same lock order as record_scan: activity first, then the scan.
    PERFORM 1 FROM activity a WHERE a.id = v_scan.activity_id FOR UPDATE;
    SELECT s.* INTO v_scan FROM scan s WHERE s.id = p_scan_id FOR UPDATE;

    IF v_scan.cancelled_at IS NOT NULL THEN
        RETURN QUERY SELECT 'already_cancelled', 0, ps.total
                       FROM participant_score ps WHERE ps.participant_id = v_scan.participant_id;
        RETURN;
    END IF;

    SELECT o.applied, o.total_after INTO v_applied, v_total
      FROM _apply_points(v_scan.participant_id, v_scan.activity_id, NULL, p_user_id, 'remove',
                         v_scan.points, 'manual', v_scan.id, NULL, v_scan.position,
                         'Registro anulado: ' || p_reason, now()) o;

    UPDATE scan s SET cancelled_at  = now(),
                      cancelled_by  = p_user_id,
                      cancel_reason = p_reason,
                      points        = s.points - v_applied
     WHERE s.id = p_scan_id;

    INSERT INTO audit_log (user_id, action, entity, entity_id, detail)
    VALUES (p_user_id, 'cancel_scan', 'scan', p_scan_id::TEXT,
            jsonb_build_object('reason', p_reason, 'removed', v_applied));

    RETURN QUERY SELECT 'ok', v_applied, v_total;
END $$;

-- =====================================================================
-- Live activity control [decision 17]
-- =====================================================================

-- Start an activity now. Times come from clock_timestamp() after taking a
-- lock, not now(): now() is the transaction's start time, and a start that
-- waited on the lock behind an end could otherwise be stamped before that
-- end and overlap it.
--
-- status: 'ok' | 'already_running' | 'already_ended' | 'other_running'
CREATE FUNCTION start_activity(p_activity_id INT, p_user_id INT)
RETURNS TABLE (status TEXT, activity_id INT, started_at TIMESTAMPTZ)
LANGUAGE plpgsql AS $$
#variable_conflict use_column
DECLARE
    v_act      activity%ROWTYPE;
    v_running  INT;
    v_now      TIMESTAMPTZ;
BEGIN
    PERFORM pg_advisory_xact_lock(hashtext('pm.activity_control'));

    SELECT a.* INTO v_act FROM activity a WHERE a.id = p_activity_id FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'activity % not found', p_activity_id;
    END IF;
    IF v_act.state = 'running' THEN
        RETURN QUERY SELECT 'already_running', v_act.id, v_act.start_at; RETURN;
    END IF;
    IF v_act.state = 'ended' THEN
        RETURN QUERY SELECT 'already_ended', v_act.id, v_act.start_at; RETURN;
    END IF;

    SELECT a.id INTO v_running FROM activity a WHERE a.state = 'running';
    IF FOUND THEN
        RETURN QUERY SELECT 'other_running', v_running, NULL::TIMESTAMPTZ; RETURN;
    END IF;

    v_now := clock_timestamp();
    UPDATE activity a SET state = 'running', start_at = v_now, started_by = p_user_id
     WHERE a.id = p_activity_id;

    INSERT INTO audit_log (user_id, action, entity, entity_id, detail)
    VALUES (p_user_id, 'start_activity', 'activity', p_activity_id::TEXT,
            jsonb_build_object('at', v_now));

    RETURN QUERY SELECT 'ok', p_activity_id, v_now;
END $$;

-- End the running activity now. Taps after this moment belong to nothing.
--
-- status: 'ok' | 'not_running'
CREATE FUNCTION end_activity(p_activity_id INT, p_user_id INT)
RETURNS TABLE (status TEXT, activity_id INT, ended_at TIMESTAMPTZ)
LANGUAGE plpgsql AS $$
#variable_conflict use_column
DECLARE
    v_act  activity%ROWTYPE;
    v_now  TIMESTAMPTZ;
BEGIN
    PERFORM pg_advisory_xact_lock(hashtext('pm.activity_control'));

    SELECT a.* INTO v_act FROM activity a WHERE a.id = p_activity_id FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'activity % not found', p_activity_id;
    END IF;
    IF v_act.state <> 'running' THEN
        RETURN QUERY SELECT 'not_running', v_act.id, v_act.end_at; RETURN;
    END IF;

    v_now := clock_timestamp();
    UPDATE activity a SET state = 'ended', end_at = v_now, ended_by = p_user_id
     WHERE a.id = p_activity_id;

    INSERT INTO audit_log (user_id, action, entity, entity_id, detail)
    VALUES (p_user_id, 'end_activity', 'activity', p_activity_id::TEXT,
            jsonb_build_object('at', v_now));

    RETURN QUERY SELECT 'ok', p_activity_id, v_now;
END $$;

-- =====================================================================
-- Views and checks
-- =====================================================================

-- Public leaderboard: number, first name and last initial only [decision 12].
CREATE VIEW v_leaderboard AS
SELECT RANK() OVER (ORDER BY ps.total DESC) AS rank,
       p.participant_number,
       p.first_name || ' ' || left(p.last_name, 1) || '.' AS display_name,
       ps.total,
       ps.total_added      AS points_won,
       ps.total_subtracted AS points_lost
  FROM participant p
  JOIN participant_score ps ON ps.participant_id = p.id
 WHERE p.is_active;

-- The running activity, if any, for the "what is running now" check.
CREATE VIEW v_current_activity AS
SELECT a.id, a.name, a.scoring_mode, a.state, a.start_at,
       c.id AS contest_id, c.name AS contest_name,
       s.id AS stage_id, s.name AS stage_name, s.grouping_mode
  FROM activity a
  JOIN contest c ON c.id = a.contest_id
  JOIN stage s   ON s.id = c.stage_id
 WHERE a.state = 'running';

-- Every rule the data must obey. Returns nothing when all is well. Run after
-- every test and periodically during the event.
CREATE FUNCTION check_invariants()
RETURNS TABLE (problem TEXT, detail TEXT)
LANGUAGE sql STABLE AS $$
    -- The cached total equals the ledger.
    SELECT 'score_mismatch',
           'participant ' || ps.participant_id || ': cached ' || ps.total
               || ', ledger ' || COALESCE(l.total, 0)
      FROM participant_score ps
      LEFT JOIN (SELECT pa.participant_id,
                        SUM(CASE WHEN pa.type = 'add' THEN pa.points ELSE -pa.points END) AS total
                   FROM point_audit pa GROUP BY pa.participant_id) l
             ON l.participant_id = ps.participant_id
     WHERE ps.total <> COALESCE(l.total, 0)

    UNION ALL
    -- Each scan holds exactly what its ledger rows add up to.
    SELECT 'scan_points_mismatch',
           'scan ' || s.id || ': holds ' || s.points || ', ledger ' || COALESCE(l.total, 0)
      FROM scan s
      LEFT JOIN (SELECT pa.scan_id,
                        SUM(CASE WHEN pa.type = 'add' THEN pa.points ELSE -pa.points END) AS total
                   FROM point_audit pa WHERE pa.scan_id IS NOT NULL GROUP BY pa.scan_id) l
             ON l.scan_id = s.id
     WHERE s.points <> COALESCE(l.total, 0)

    UNION ALL
    -- Ranked positions are exactly 1..n with no gaps or repeats.
    SELECT 'ranking_gap', 'activity ' || x.activity_id
      FROM (SELECT s.activity_id, COUNT(*) AS n, COUNT(DISTINCT s.position) AS d,
                   MIN(s.position) AS lo, MAX(s.position) AS hi
              FROM scan s JOIN activity a ON a.id = s.activity_id
             WHERE a.scoring_mode = 'ranked_scan'
             GROUP BY s.activity_id) x
     WHERE x.n <> x.d OR x.lo <> 1 OR x.hi <> x.n

    UNION ALL
    -- Scans that arrived in time are ranked in tap order.
    SELECT 'ranking_order', 'activity ' || o.activity_id || ', scan ' || o.id
      FROM (SELECT s.id, s.activity_id, s.position,
                   ROW_NUMBER() OVER (PARTITION BY s.activity_id
                                      ORDER BY s.tapped_at, s.client_scan_id) AS rn
              FROM scan s JOIN activity a ON a.id = s.activity_id
             WHERE a.scoring_mode = 'ranked_scan' AND NOT s.late) o
     WHERE o.position <> o.rn

    UNION ALL
    -- Uncancelled, in-time ranked scans hold their ladder value, unless a
    -- removal was capped at zero.
    SELECT 'ranking_points', 'scan ' || s.id
      FROM scan s JOIN activity a ON a.id = s.activity_id
     WHERE a.scoring_mode = 'ranked_scan' AND NOT s.late AND s.cancelled_at IS NULL
       AND s.points <> _ladder_points(a.id, s.position, a.default_points)
       AND NOT EXISTS (SELECT 1 FROM point_audit pa
                        WHERE pa.scan_id = s.id AND pa.requested_points IS NOT NULL)

    UNION ALL
    -- One activity at most is running.
    SELECT 'several_running', COUNT(*)::TEXT
      FROM activity a WHERE a.state = 'running'
    HAVING COUNT(*) > 1
$$;
