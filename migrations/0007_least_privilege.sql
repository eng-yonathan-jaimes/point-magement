-- Least privilege for the API [plan 4.15].
--
-- On the server, the API logs in as its own role, not as the database
-- owner. That role may read everything and write the admin tables, but it
-- cannot touch the points ledger (scan, point_audit, participant_score,
-- team_award, manual_request) except through the point functions. So even
-- a compromised API cannot quietly edit a total: every change of points
-- still goes through the rules and lands in the ledger.
--
-- The point functions the API calls therefore run with their owner's
-- rights (SECURITY DEFINER), with a fixed search_path so a caller cannot
-- slip in look-alike tables. Internal helpers are not callable at all.
-- Development and tests keep connecting as the owner; nothing changes there.

DO $$
DECLARE
    f regprocedure;
BEGIN
    FOR f IN
        SELECT p.oid::regprocedure
          FROM pg_proc p
          JOIN pg_namespace n ON n.oid = p.pronamespace
         WHERE n.nspname = 'public'
           AND p.proname IN ('record_scan', 'award_team_points', 'adjust_points_once',
                             'cancel_scan', 'reset_activity', 'wipe_activity',
                             -- Creates each new participant's score row.
                             'trg_participant_setup')
    LOOP
        EXECUTE format('ALTER FUNCTION %s SECURITY DEFINER SET search_path = public, pg_temp', f);
    END LOOP;

    -- Writers the API never calls directly: only the functions above may.
    FOR f IN
        SELECT p.oid::regprocedure
          FROM pg_proc p
          JOIN pg_namespace n ON n.oid = p.pronamespace
         WHERE n.nspname = 'public'
           AND p.proname IN ('_apply_points', 'adjust_points')
    LOOP
        EXECUTE format('REVOKE EXECUTE ON FUNCTION %s FROM PUBLIC', f);
    END LOOP;
END $$;

-- Creates or refreshes the API's role and its rights. Run by
-- `pm-server migrate` as the owner on every deploy, after the migrations,
-- so tables added later are covered too. Safe to repeat.
CREATE FUNCTION grant_api_role(p_role TEXT, p_password TEXT)
RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = p_role) THEN
        EXECUTE format('CREATE ROLE %I LOGIN PASSWORD %L', p_role, p_password);
    ELSE
        EXECUTE format('ALTER ROLE %I LOGIN PASSWORD %L', p_role, p_password);
    END IF;

    EXECUTE format('GRANT CONNECT ON DATABASE %I TO %I', current_database(), p_role);
    EXECUTE format('GRANT USAGE ON SCHEMA public TO %I', p_role);
    EXECUTE format('REVOKE ALL ON ALL TABLES IN SCHEMA public FROM %I', p_role);
    EXECUTE format('GRANT SELECT ON ALL TABLES IN SCHEMA public TO %I', p_role);
    EXECUTE format(
        'GRANT INSERT, UPDATE, DELETE ON app_user, user_permission, session, church,
                participant, stage, team, staff_team, contest, contest_points, activity,
                activity_scan_points, audit_log TO %I', p_role);
    -- Deleting a stage clears the team its points were noted under; the
    -- points themselves stay as they are.
    EXECUTE format('GRANT UPDATE (team_id) ON point_audit TO %I', p_role);
    EXECUTE format('GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO %I', p_role);
END $$;

REVOKE EXECUTE ON FUNCTION grant_api_role(TEXT, TEXT) FROM PUBLIC;
