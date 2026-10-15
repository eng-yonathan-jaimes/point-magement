-- =====================================================================
-- Wiping an activity's results, so the admin can delete an activity that
-- already ran, or put it back to "not started" and run it again.
--
-- Every scan, team result and ledger row of the activity goes, including
-- manual changes made while it ran. What remains of each affected person's
-- ledger is then replayed in order, as if the wiped activity never
-- happened: a removal is capped at the running total [decision 4], exactly
-- as _apply_points would have capped it, and one that would now remove
-- nothing is dropped, as _apply_points would never have written it.
--
-- The ledger rows are deleted, not reversed: a wiped activity must be
-- deletable, and reversal rows would still point at it. Everything removed
-- is kept in audit_log.
-- =====================================================================

CREATE FUNCTION wipe_activity(p_activity_id INT, p_user_id INT, p_action TEXT)
RETURNS TABLE (participants INT, points INT)
LANGUAGE plpgsql AS $$
#variable_conflict use_column
DECLARE
    v_people   INT[];
    v_points   INT;
    v_scans    INT;
    v_awards   INT;
    v_row      RECORD;
    v_person   INT := NULL;
    v_running  INT := 0;
    v_asked    INT;
    v_applied  INT;
BEGIN
    -- Same lock as starting and ending, then the activity: no scan or
    -- result can land in it while it is being emptied.
    PERFORM pg_advisory_xact_lock(hashtext('pm.activity_control'));
    PERFORM 1 FROM activity a WHERE a.id = p_activity_id FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'activity % not found', p_activity_id;
    END IF;

    -- Every ledger row of the activity, however it was written.
    CREATE TEMP TABLE _wiped ON COMMIT DROP AS
    SELECT pa.* FROM point_audit pa
     WHERE pa.activity_id = p_activity_id
        OR pa.scan_id IN (SELECT s.id FROM scan s WHERE s.activity_id = p_activity_id)
        OR pa.team_award_id IN (SELECT w.id FROM team_award w WHERE w.activity_id = p_activity_id);

    SELECT ARRAY(SELECT DISTINCT w.participant_id FROM _wiped w ORDER BY 1) INTO v_people;
    SELECT COALESCE(SUM(CASE WHEN w.type = 'add' THEN w.points ELSE -w.points END), 0)
      INTO v_points FROM _wiped w;

    -- Score rows in id order, as everywhere else.
    PERFORM 1 FROM participant_score ps
     WHERE ps.participant_id = ANY (v_people)
     ORDER BY ps.participant_id FOR UPDATE;

    DELETE FROM point_audit pa WHERE pa.id IN (SELECT w.id FROM _wiped w);
    DELETE FROM scan s WHERE s.activity_id = p_activity_id;
    GET DIAGNOSTICS v_scans = ROW_COUNT;
    DELETE FROM team_award w WHERE w.activity_id = p_activity_id;
    GET DIAGNOSTICS v_awards = ROW_COUNT;

    -- Replay what remains, person by person, in the order it was written.
    FOR v_row IN
        SELECT pa.id, pa.participant_id, pa.type, pa.points, pa.requested_points, pa.total_after
          FROM point_audit pa
         WHERE pa.participant_id = ANY (v_people)
         ORDER BY pa.participant_id, pa.id
    LOOP
        IF v_person IS DISTINCT FROM v_row.participant_id THEN
            v_person  := v_row.participant_id;
            v_running := 0;
        END IF;

        v_asked   := COALESCE(v_row.requested_points, v_row.points);
        v_applied := CASE WHEN v_row.type = 'remove' THEN LEAST(v_asked, v_running)
                          ELSE v_row.points END;

        IF v_applied = 0 THEN
            DELETE FROM point_audit pa WHERE pa.id = v_row.id;
            CONTINUE;
        END IF;

        v_running := v_running + CASE WHEN v_row.type = 'add' THEN v_applied ELSE -v_applied END;
        IF v_applied <> v_row.points OR v_running <> v_row.total_after THEN
            UPDATE point_audit pa SET points           = v_applied,
                                      requested_points = NULLIF(v_asked, v_applied),
                                      total_after      = v_running
             WHERE pa.id = v_row.id;
        END IF;
    END LOOP;

    -- A scan holds what its ledger rows add up to.
    UPDATE scan s SET points = COALESCE(
               (SELECT SUM(CASE WHEN pa.type = 'add' THEN pa.points ELSE -pa.points END)
                  FROM point_audit pa WHERE pa.scan_id = s.id), 0)
     WHERE s.participant_id = ANY (v_people);

    -- Rebuild each affected total from the ledger.
    UPDATE participant_score ps SET
        total            = l.added - l.removed,
        total_added      = l.added,
        total_subtracted = l.removed,
        last_added       = (SELECT pa.points FROM point_audit pa
                             WHERE pa.participant_id = ps.participant_id AND pa.type = 'add'
                             ORDER BY pa.id DESC LIMIT 1),
        last_subtracted  = (SELECT pa.points FROM point_audit pa
                             WHERE pa.participant_id = ps.participant_id AND pa.type = 'remove'
                             ORDER BY pa.id DESC LIMIT 1),
        updated_at       = now()
      FROM (SELECT p.id,
                   COALESCE((SELECT SUM(pa.points) FROM point_audit pa
                              WHERE pa.participant_id = p.id AND pa.type = 'add'), 0) AS added,
                   COALESCE((SELECT SUM(pa.points) FROM point_audit pa
                              WHERE pa.participant_id = p.id AND pa.type = 'remove'), 0) AS removed
              FROM unnest(v_people) AS p(id)) l
     WHERE ps.participant_id = l.id;

    INSERT INTO audit_log (user_id, action, entity, entity_id, detail)
    VALUES (p_user_id, p_action, 'activity', p_activity_id::TEXT,
            jsonb_build_object('participants', cardinality(v_people), 'points', v_points,
                               'scans', v_scans, 'team_results', v_awards,
                               'ledger', (SELECT COALESCE(jsonb_agg(to_jsonb(w) ORDER BY w.id), '[]')
                                            FROM _wiped w)));

    DROP TABLE _wiped;
    RETURN QUERY SELECT cardinality(v_people), v_points;
END $$;

-- Put an activity back to "not started", empty, so it can be run again.
CREATE FUNCTION reset_activity(p_activity_id INT, p_user_id INT)
RETURNS TABLE (participants INT, points INT)
LANGUAGE plpgsql AS $$
#variable_conflict use_column
DECLARE
    v_people  INT;
    v_points  INT;
BEGIN
    SELECT w.participants, w.points INTO v_people, v_points
      FROM wipe_activity(p_activity_id, p_user_id, 'reset_activity') w;
    UPDATE activity a SET state = 'pending', start_at = NULL, end_at = NULL,
                          started_by = NULL, ended_by = NULL
     WHERE a.id = p_activity_id;
    RETURN QUERY SELECT v_people, v_points;
END $$;
