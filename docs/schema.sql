-- =====================================================================
-- Event points system — PostgreSQL 14+ schema
-- Hierarchy: stage (grouping rule) -> contest -> activity (time window)
-- point_audit is the ledger (source of truth); participant_score is a
-- fast cached total updated in the same transaction.
-- =====================================================================

CREATE EXTENSION IF NOT EXISTS pgcrypto;  -- password / access-code hashing

-- ---------- Enums ----------------------------------------------------
CREATE TYPE grouping_mode AS ENUM ('individual', 'blocks', 'last_digit', 'even_odd');
CREATE TYPE scoring_mode  AS ENUM ('ranked_scan', 'fixed_scan', 'manual');
CREATE TYPE user_role     AS ENUM ('admin', 'staff');
CREATE TYPE permission    AS ENUM ('scan', 'register_participants', 'manual_points', 'manage_schedule');
CREATE TYPE point_type    AS ENUM ('add', 'remove');
CREATE TYPE point_source  AS ENUM ('nfc', 'qr', 'manual');

-- ---------- Church ---------------------------------------------------
CREATE TABLE church (
    id          SERIAL PRIMARY KEY,
    name        VARCHAR(150) NOT NULL,
    address     VARCHAR(255)
);

-- ---------- Users (admins and staff) --------------------------------
CREATE TABLE app_user (
    id             SERIAL PRIMARY KEY,
    first_name     VARCHAR(100) NOT NULL,
    last_name      VARCHAR(100) NOT NULL,
    church_id      INT REFERENCES church(id),
    username       VARCHAR(60)  NOT NULL UNIQUE,
    password_hash  TEXT         NOT NULL,           -- crypt(pw, gen_salt('bf'))
    role           user_role    NOT NULL DEFAULT 'staff',
    is_active      BOOLEAN      NOT NULL DEFAULT TRUE,
    created_at     TIMESTAMPTZ  NOT NULL DEFAULT now()
);

-- Extra rights granted to staff individually (admins have everything)
CREATE TABLE user_permission (
    user_id     INT        NOT NULL REFERENCES app_user(id) ON DELETE CASCADE,
    permission  permission NOT NULL,
    PRIMARY KEY (user_id, permission)
);

-- Global settings, e.g. the code required to unlock the mobile app
CREATE TABLE app_setting (
    key    VARCHAR(60) PRIMARY KEY,
    value  TEXT NOT NULL             -- store 'app_access_code' as a hash
);

-- ---------- Participants --------------------------------------------
CREATE TABLE participant (
    id                  SERIAL PRIMARY KEY,
    participant_number  INT          NOT NULL UNIQUE CHECK (participant_number > 0), -- drives team maths
    code                VARCHAR(64)  NOT NULL UNIQUE,  -- value on the NFC chip / QR code
    first_name          VARCHAR(100) NOT NULL,
    last_name           VARCHAR(100) NOT NULL,
    age                 INT CHECK (age >= 0),
    church_id           INT REFERENCES church(id),
    created_by          INT REFERENCES app_user(id),
    created_at          TIMESTAMPTZ  NOT NULL DEFAULT now()
);

-- Cached totals (your original "point" table), one row per participant
CREATE TABLE participant_score (
    participant_id    INT PRIMARY KEY REFERENCES participant(id) ON DELETE CASCADE,
    total             INT NOT NULL DEFAULT 0,
    total_added       INT NOT NULL DEFAULT 0,
    total_subtracted  INT NOT NULL DEFAULT 0,
    last_added        INT,
    last_subtracted   INT,
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ---------- Stage / team / contest / activity ------------------------
CREATE TABLE stage (
    id             SERIAL PRIMARY KEY,
    name           VARCHAR(100) NOT NULL,
    grouping_mode  grouping_mode NOT NULL,
    block_size     INT CHECK (block_size > 0),       -- only for 'blocks', e.g. 20
    CHECK ((grouping_mode = 'blocks') = (block_size IS NOT NULL))
);

-- Teams are generated from the stage rule (see generate_teams);
-- membership is CALCULATED from participant_number, never stored.
CREATE TABLE team (
    id        SERIAL PRIMARY KEY,
    stage_id  INT NOT NULL REFERENCES stage(id) ON DELETE CASCADE,
    team_key  VARCHAR(20)  NOT NULL,                 -- 'B0','B1'.. / 'D0'..'D9' / 'EVEN','ODD'
    name      VARCHAR(100) NOT NULL,                 -- '1-20', 'Ends in 3', 'Even'
    UNIQUE (stage_id, team_key)
);

CREATE TABLE contest (
    id           SERIAL PRIMARY KEY,
    stage_id     INT NOT NULL REFERENCES stage(id) ON DELETE CASCADE,
    name         VARCHAR(100) NOT NULL,
    description  TEXT
);

-- Placement ladder for TEAM results in a contest (1st=50, 2nd=40, ...).
-- Ties: tied teams receive the same position's value.
CREATE TABLE contest_points (
    contest_id  INT NOT NULL REFERENCES contest(id) ON DELETE CASCADE,
    position    INT NOT NULL CHECK (position > 0),
    points      INT NOT NULL CHECK (points >= 0),
    PRIMARY KEY (contest_id, position)
);

CREATE TABLE activity (
    id              SERIAL PRIMARY KEY,
    contest_id      INT NOT NULL REFERENCES contest(id) ON DELETE CASCADE,
    name            VARCHAR(100) NOT NULL,
    start_at        TIMESTAMPTZ  NOT NULL,
    end_at          TIMESTAMPTZ  NOT NULL,
    scoring_mode    scoring_mode NOT NULL,
    fixed_points    INT CHECK (fixed_points >= 0),    -- for 'fixed_scan'
    default_points  INT NOT NULL DEFAULT 1,           -- 'ranked_scan': everyone past the ladder
    CHECK (end_at > start_at),
    CHECK (scoring_mode <> 'fixed_scan' OR fixed_points IS NOT NULL)
);
CREATE INDEX activity_window_idx ON activity (start_at, end_at);

-- Individual scan-order ladder (1st scan=10, 2nd=9, ...)
CREATE TABLE activity_scan_points (
    activity_id  INT NOT NULL REFERENCES activity(id) ON DELETE CASCADE,
    position     INT NOT NULL CHECK (position > 0),
    points       INT NOT NULL CHECK (points >= 0),
    PRIMARY KEY (activity_id, position)
);

-- ---------- Ledger ---------------------------------------------------
CREATE TABLE point_audit (
    id              BIGSERIAL PRIMARY KEY,
    participant_id  INT NOT NULL REFERENCES participant(id),
    activity_id     INT REFERENCES activity(id),      -- NULL for free admin adjustments
    team_id         INT REFERENCES team(id),          -- set when the award was for a team
    user_id         INT NOT NULL REFERENCES app_user(id),
    type            point_type   NOT NULL,
    points          INT NOT NULL CHECK (points >= 0),
    source          point_source NOT NULL,
    scan_position   INT,                              -- order within a ranked activity
    client_scan_id  UUID UNIQUE,                      -- generated on the phone: retries are idempotent
    reason          TEXT,
    scanned_at      TIMESTAMPTZ NOT NULL DEFAULT now(), -- when it happened (phone time if queued offline)
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()  -- when the server stored it
);
-- One scan per participant per activity, enforced by the database
CREATE UNIQUE INDEX one_scan_per_activity
    ON point_audit (participant_id, activity_id)
    WHERE source IN ('nfc', 'qr') AND type = 'add';
CREATE INDEX point_audit_participant_idx ON point_audit (participant_id);
CREATE INDEX point_audit_activity_idx    ON point_audit (activity_id);

-- =====================================================================
-- Team logic
-- =====================================================================

-- Team key of a participant number under a stage rule
CREATE FUNCTION team_key_for(p_number INT, p_mode grouping_mode, p_block INT)
RETURNS VARCHAR LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE p_mode
        WHEN 'blocks'     THEN 'B' || ((p_number - 1) / p_block)
        WHEN 'last_digit' THEN 'D' || (p_number % 10)
        WHEN 'even_odd'   THEN CASE WHEN p_number % 2 = 0 THEN 'EVEN' ELSE 'ODD' END
        ELSE NULL
    END
$$;

-- Create/refresh the team rows of a stage from current turnout.
-- 100 participants in blocks of 20 -> 5 teams; 200 -> 10 teams.
CREATE FUNCTION generate_teams(p_stage_id INT) RETURNS INT
LANGUAGE plpgsql AS $$
DECLARE
    s        stage%ROWTYPE;
    max_num  INT;
    i        INT;
    created  INT := 0;
BEGIN
    SELECT * INTO s FROM stage WHERE id = p_stage_id;
    IF NOT FOUND THEN RAISE EXCEPTION 'Stage % not found', p_stage_id; END IF;
    SELECT COALESCE(MAX(participant_number), 0) INTO max_num FROM participant;

    IF s.grouping_mode = 'blocks' THEN
        FOR i IN 0 .. GREATEST(CEIL(max_num::numeric / s.block_size)::INT - 1, -1) LOOP
            INSERT INTO team (stage_id, team_key, name)
            VALUES (s.id, 'B' || i, (i * s.block_size + 1) || '-' || ((i + 1) * s.block_size))
            ON CONFLICT DO NOTHING;
            created := created + 1;
        END LOOP;
    ELSIF s.grouping_mode = 'last_digit' THEN
        FOR i IN 0 .. 9 LOOP
            INSERT INTO team (stage_id, team_key, name)
            VALUES (s.id, 'D' || i, 'Ends in ' || i) ON CONFLICT DO NOTHING;
            created := created + 1;
        END LOOP;
    ELSIF s.grouping_mode = 'even_odd' THEN
        INSERT INTO team (stage_id, team_key, name)
        VALUES (s.id, 'EVEN', 'Even'), (s.id, 'ODD', 'Odd') ON CONFLICT DO NOTHING;
        created := 2;
    END IF;
    RETURN created;
END $$;

-- Who is in which team, calculated live
CREATE VIEW v_team_member AS
SELECT t.id AS team_id, t.stage_id, t.name AS team_name, p.id AS participant_id, p.participant_number
FROM team t
JOIN stage s       ON s.id = t.stage_id
JOIN participant p ON team_key_for(p.participant_number, s.grouping_mode, s.block_size) = t.team_key;

-- =====================================================================
-- Point-writing functions (all atomic; use these from the API)
-- =====================================================================

-- Internal: write one ledger row and update the cached total
CREATE FUNCTION _apply_points(
    p_participant INT, p_activity INT, p_team INT, p_user INT,
    p_type point_type, p_points INT, p_source point_source,
    p_position INT, p_client_scan UUID, p_reason TEXT, p_scanned_at TIMESTAMPTZ
) RETURNS VOID LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO point_audit (participant_id, activity_id, team_id, user_id, type, points,
                             source, scan_position, client_scan_id, reason, scanned_at)
    VALUES (p_participant, p_activity, p_team, p_user, p_type, p_points,
            p_source, p_position, p_client_scan, p_reason, COALESCE(p_scanned_at, now()));

    INSERT INTO participant_score AS ps (participant_id, total, total_added, total_subtracted,
                                         last_added, last_subtracted, updated_at)
    VALUES (p_participant,
            CASE WHEN p_type = 'add' THEN p_points ELSE -p_points END,
            CASE WHEN p_type = 'add' THEN p_points ELSE 0 END,
            CASE WHEN p_type = 'remove' THEN p_points ELSE 0 END,
            CASE WHEN p_type = 'add' THEN p_points END,
            CASE WHEN p_type = 'remove' THEN p_points END,
            now())
    ON CONFLICT (participant_id) DO UPDATE SET
        total            = ps.total + EXCLUDED.total,
        total_added      = ps.total_added + EXCLUDED.total_added,
        total_subtracted = ps.total_subtracted + EXCLUDED.total_subtracted,
        last_added       = COALESCE(EXCLUDED.last_added, ps.last_added),
        last_subtracted  = COALESCE(EXCLUDED.last_subtracted, ps.last_subtracted),
        updated_at       = now();
END $$;

-- Called by the phone for every NFC / QR read.
-- status: 'ok' | 'duplicate' | 'already_processed' | 'unknown_code' | 'no_active_activity'
CREATE FUNCTION record_scan(
    p_code TEXT, p_user_id INT, p_source point_source,
    p_client_scan_id UUID, p_scanned_at TIMESTAMPTZ DEFAULT now()
) RETURNS TABLE (status TEXT, participant_name TEXT, activity_name TEXT,
                 previous_total INT, points_awarded INT, new_total INT)
LANGUAGE plpgsql AS $$
DECLARE
    v_part  participant%ROWTYPE;
    v_act   activity%ROWTYPE;
    v_stage stage%ROWTYPE;
    v_team  INT;
    v_pos   INT;
    v_pts   INT;
    v_prev  INT;
BEGIN
    IF p_source = 'manual' THEN RAISE EXCEPTION 'record_scan is for nfc/qr only'; END IF;

    SELECT * INTO v_part FROM participant WHERE code = p_code;
    IF NOT FOUND THEN
        RETURN QUERY SELECT 'unknown_code', NULL, NULL, NULL::INT, NULL::INT, NULL::INT; RETURN;
    END IF;

    SELECT COALESCE(total, 0) INTO v_prev FROM participant_score WHERE participant_id = v_part.id;
    v_prev := COALESCE(v_prev, 0);

    -- Retried request from the phone: answer again, don't double count
    IF EXISTS (SELECT 1 FROM point_audit WHERE client_scan_id = p_client_scan_id) THEN
        RETURN QUERY SELECT 'already_processed', v_part.first_name || ' ' || v_part.last_name,
                            NULL::TEXT, v_prev, 0, v_prev; RETURN;
    END IF;

    -- Activity is chosen by time, never by the staff member.
    -- FOR UPDATE serialises scans of the same activity so scan order is exact.
    SELECT * INTO v_act FROM activity
    WHERE p_scanned_at >= start_at AND p_scanned_at < end_at
      AND scoring_mode IN ('ranked_scan', 'fixed_scan')
    ORDER BY start_at DESC LIMIT 1
    FOR UPDATE;
    IF NOT FOUND THEN
        RETURN QUERY SELECT 'no_active_activity', v_part.first_name || ' ' || v_part.last_name,
                            NULL::TEXT, v_prev, 0, v_prev; RETURN;
    END IF;

    IF EXISTS (SELECT 1 FROM point_audit
               WHERE participant_id = v_part.id AND activity_id = v_act.id
                 AND source IN ('nfc', 'qr') AND type = 'add') THEN
        RETURN QUERY SELECT 'duplicate', v_part.first_name || ' ' || v_part.last_name,
                            v_act.name::TEXT, v_prev, 0, v_prev; RETURN;
    END IF;

    -- Record the participant's team for traceability when the stage uses teams
    SELECT s.* INTO v_stage FROM stage s JOIN contest c ON c.stage_id = s.id WHERE c.id = v_act.contest_id;
    SELECT id INTO v_team FROM team
    WHERE stage_id = v_stage.id
      AND team_key = team_key_for(v_part.participant_number, v_stage.grouping_mode, v_stage.block_size);

    IF v_act.scoring_mode = 'fixed_scan' THEN
        v_pts := v_act.fixed_points;
    ELSE
        SELECT COUNT(*) + 1 INTO v_pos FROM point_audit
        WHERE activity_id = v_act.id AND source IN ('nfc', 'qr') AND type = 'add';
        SELECT points INTO v_pts FROM activity_scan_points
        WHERE activity_id = v_act.id AND position = v_pos;
        v_pts := COALESCE(v_pts, v_act.default_points);
    END IF;

    PERFORM _apply_points(v_part.id, v_act.id, v_team, p_user_id, 'add', v_pts,
                          p_source, v_pos, p_client_scan_id, NULL, p_scanned_at);

    RETURN QUERY SELECT 'ok', v_part.first_name || ' ' || v_part.last_name,
                        v_act.name::TEXT, v_prev, v_pts, v_prev + v_pts;
END $$;

-- Award a team result. Give p_position (uses the contest ladder; tied teams
-- get the same position) OR p_points (custom value). Every member is credited.
CREATE FUNCTION award_team_points(
    p_activity_id INT, p_team_id INT, p_user_id INT,
    p_position INT DEFAULT NULL, p_points INT DEFAULT NULL, p_reason TEXT DEFAULT NULL
) RETURNS INT LANGUAGE plpgsql AS $$
DECLARE
    v_pts INT := p_points;
    v_n   INT := 0;
    r     RECORD;
BEGIN
    IF v_pts IS NULL THEN
        SELECT cp.points INTO v_pts FROM contest_points cp
        JOIN activity a ON a.contest_id = cp.contest_id
        WHERE a.id = p_activity_id AND cp.position = p_position;
        IF v_pts IS NULL THEN RAISE EXCEPTION 'No points defined for position %', p_position; END IF;
    END IF;

    FOR r IN SELECT participant_id FROM v_team_member WHERE team_id = p_team_id LOOP
        PERFORM _apply_points(r.participant_id, p_activity_id, p_team_id, p_user_id, 'add', v_pts,
                              'manual', p_position, NULL, p_reason, now());
        v_n := v_n + 1;
    END LOOP;
    RETURN v_n;  -- number of participants credited
END $$;

-- Manual add/remove for one participant (admin or permitted staff)
CREATE FUNCTION adjust_points(
    p_participant_id INT, p_user_id INT, p_delta INT, p_reason TEXT, p_activity_id INT DEFAULT NULL
) RETURNS INT LANGUAGE plpgsql AS $$
DECLARE v_total INT;
BEGIN
    IF p_delta = 0 THEN RAISE EXCEPTION 'Delta cannot be zero'; END IF;
    PERFORM _apply_points(p_participant_id, p_activity_id, NULL, p_user_id,
                          CASE WHEN p_delta > 0 THEN 'add' ELSE 'remove' END::point_type,
                          ABS(p_delta), 'manual', NULL, NULL, p_reason, now());
    SELECT total INTO v_total FROM participant_score WHERE participant_id = p_participant_id;
    RETURN v_total;
END $$;

-- Public leaderboard
CREATE VIEW v_leaderboard AS
SELECT RANK() OVER (ORDER BY COALESCE(ps.total, 0) DESC) AS rank,
       p.participant_number, p.first_name, p.last_name,
       COALESCE(ps.total, 0)            AS total,
       COALESCE(ps.total_added, 0)      AS points_won,
       COALESCE(ps.total_subtracted, 0) AS points_lost
FROM participant p
LEFT JOIN participant_score ps ON ps.participant_id = p.id;
