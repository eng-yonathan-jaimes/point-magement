-- Deleting a participant who has no points yet, such as someone who
-- withdrew before the event. The participant with the highest number then
-- takes the deleted number, so the numbers stay 1..N with no gap; nobody
-- else is renumbered. The one who moves keeps their chip and QR code (they
-- hold the person's code, not the number) but needs a new printed carnet,
-- and may change team, since teams follow the number.
--
-- Someone with any points history is never deleted: they are made inactive
-- instead, so the ledger keeps every point it ever gave.

-- Phones cache every participant by chip code and fetch only what changed
-- since their last copy. A deleted row cannot show up as changed, so each
-- deletion leaves a note here, and the roster sends it to the phones as an
-- inactive entry. Without it, the old person could still answer to their
-- number on a phone's keypad after someone else took it.
CREATE TABLE participant_removed (
    code                TEXT PRIMARY KEY,
    participant_number  INT  NOT NULL,
    name                TEXT NOT NULL,
    removed_at          TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX participant_removed_at_idx ON participant_removed (removed_at);

-- Runs with its owner's rights, as the point functions do (0007): the API's
-- role may not delete a score row itself.
-- status: 'ok', 'not_found' or 'has_points'. When someone moved, moved_id
-- and moved_from say who and from which number.
CREATE FUNCTION delete_participant(p_participant INT)
RETURNS TABLE (status TEXT, deleted_number INT, moved_id INT, moved_from INT)
LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE
    v      participant%ROWTYPE;
    v_last participant%ROWTYPE;
BEGIN
    -- The same lock as adding participants: no new number is handed out
    -- while the last one is moving.
    PERFORM pg_advisory_xact_lock(hashtext('pm.participant_number'));

    SELECT * INTO v FROM participant WHERE id = p_participant FOR UPDATE;
    IF NOT FOUND THEN
        RETURN QUERY SELECT 'not_found'::TEXT, NULL::INT, NULL::INT, NULL::INT;
        RETURN;
    END IF;
    IF EXISTS (SELECT 1 FROM point_audit WHERE participant_id = p_participant)
       OR EXISTS (SELECT 1 FROM scan WHERE participant_id = p_participant)
       OR EXISTS (SELECT 1 FROM manual_request WHERE participant_id = p_participant) THEN
        RETURN QUERY SELECT 'has_points'::TEXT, v.participant_number, NULL::INT, NULL::INT;
        RETURN;
    END IF;

    INSERT INTO participant_removed (code, participant_number, name)
    VALUES (v.code, v.participant_number, full_name(v.first_name, v.last_name))
    ON CONFLICT (code) DO UPDATE
        SET participant_number = excluded.participant_number,
            name = excluded.name,
            removed_at = clock_timestamp();
    DELETE FROM participant_score WHERE participant_id = p_participant;
    -- Their sign-up form and permit stay, unlinked (ON DELETE SET NULL).
    DELETE FROM participant WHERE id = p_participant;

    SELECT * INTO v_last FROM participant ORDER BY participant_number DESC LIMIT 1 FOR UPDATE;
    IF FOUND AND v_last.participant_number > v.participant_number THEN
        -- Changes its updated_at too, so phones fetch the new number.
        UPDATE participant SET participant_number = v.participant_number WHERE id = v_last.id;
        RETURN QUERY SELECT 'ok'::TEXT, v.participant_number, v_last.id, v_last.participant_number;
    ELSE
        RETURN QUERY SELECT 'ok'::TEXT, v.participant_number, NULL::INT, NULL::INT;
    END IF;
END $$;
