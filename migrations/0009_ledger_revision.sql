-- A participant's points history is sent in full once, then only the rows
-- written since (GET /v1/participants/{id}/history?after=…&revision=…).
-- That is enough while rows already sent never change, and only two things
-- change them: cancelling a scan marks its row, and wiping an activity
-- (resetting it, or deleting one that ran) deletes and rewrites rows. Both
-- write an audit_log entry in the same transaction, so counting those
-- entries tells a client whether the rows it holds are still current.
--
-- Anything new that changes rows already in point_audit must log one of
-- these actions too, or open histories will not notice.

-- How many times rows already in the ledger have changed. A count, not the
-- newest entry's id: ids are taken before commit, so two changes committing
-- out of order could leave the newest id where a client last saw it, while
-- every change that commits adds one to the count.
CREATE FUNCTION ledger_revision() RETURNS BIGINT LANGUAGE sql STABLE AS $$
    SELECT COUNT(*) FROM audit_log
     WHERE action IN ('cancel_scan', 'reset_activity', 'delete_activity')
$$;

-- Same condition as above, so counting reads only these entries, a few
-- dozen in a whole event, not every other kind.
CREATE INDEX audit_log_ledger_rewrites_idx ON audit_log (id)
    WHERE action IN ('cancel_scan', 'reset_activity', 'delete_activity');
