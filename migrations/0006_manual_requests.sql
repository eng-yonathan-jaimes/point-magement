-- Points added or removed by hand must count once, even when the request
-- arrives twice: a double tap, or a retry after an answer was lost on a weak
-- signal. Scans and team results already carry a client-minted id for this;
-- this gives manual changes the same guarantee.
--
-- The first copy of a request inserts its id, does the work and records the
-- result. A second copy's insert waits for the first to commit, finds the
-- id taken, and gets the recorded result back without touching any points.

CREATE TABLE manual_request (
    client_request_id  UUID PRIMARY KEY,
    participant_id     INT NOT NULL REFERENCES participant(id),
    user_id            INT NOT NULL REFERENCES app_user(id),
    delta              INT NOT NULL,
    requested          INT,
    applied            INT,
    new_total          INT,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- adjust_points (0001) with a request id. Same answer; a repeat is a no-op.
CREATE FUNCTION adjust_points_once(
    p_client_request_id  UUID,
    p_participant_id     INT,
    p_user_id            INT,
    p_delta              INT,
    p_reason             TEXT
) RETURNS TABLE (requested INT, applied INT, new_total INT)
LANGUAGE plpgsql AS $$
#variable_conflict use_column
DECLARE
    r  RECORD;
BEGIN
    INSERT INTO manual_request (client_request_id, participant_id, user_id, delta)
    VALUES (p_client_request_id, p_participant_id, p_user_id, p_delta)
    ON CONFLICT (client_request_id) DO NOTHING;

    IF NOT FOUND THEN
        RETURN QUERY SELECT m.requested, m.applied, m.new_total
                       FROM manual_request m
                      WHERE m.client_request_id = p_client_request_id;
        RETURN;
    END IF;

    SELECT * INTO r FROM adjust_points(p_participant_id, p_user_id, p_delta, p_reason);

    UPDATE manual_request m
       SET requested = r.requested, applied = r.applied, new_total = r.new_total
     WHERE m.client_request_id = p_client_request_id;

    RETURN QUERY SELECT r.requested, r.applied, r.new_total;
END $$;
