-- Accept typed scans (see 0004) everywhere a chip or QR read is accepted.
-- The two functions are copied from 0001 unchanged except for the lists of
-- scan sources.

ALTER TABLE scan
    DROP CONSTRAINT scan_source_check,
    ADD CONSTRAINT scan_source_check CHECK (source IN ('nfc', 'qr', 'typed'));

CREATE OR REPLACE FUNCTION _scan_replay(p_client_scan_id UUID)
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
             WHERE x.scan_id = s.id AND x.source IN ('nfc', 'qr', 'typed')
             ORDER BY x.id
             LIMIT 1
      ) pa ON TRUE
     WHERE s.client_scan_id = p_client_scan_id
$$;

-- Called for every NFC, QR or typed read.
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
CREATE OR REPLACE FUNCTION record_scan(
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
    IF p_source NOT IN ('nfc', 'qr', 'typed') THEN
        RAISE EXCEPTION 'record_scan is for nfc, qr and typed reads only';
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
