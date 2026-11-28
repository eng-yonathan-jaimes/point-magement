-- Block teams the way the printed carnets show them: when the last block
-- would be short (fewer than half a block), it joins the one before. With
-- 142 numbers in blocks of 20 that is seven teams, the last "121–142",
-- not "121–140" plus a two-person "141–160". Ten or more left over form
-- their own block, as before. Same rule as GROUP_MIN_LAST in
-- idcard/generar_carnets (2).py.
--
-- Membership is still calculated from the number, never stored; it now
-- also depends on the highest participant number (inactive ones count, as
-- their numbers are taken), so team_key_for is STABLE instead of IMMUTABLE.

-- The index of the last block for the current numbers.
-- (blocks of 20, highest number 142) -> 6
CREATE FUNCTION last_block_index(p_block INT)
RETURNS INT LANGUAGE sql STABLE AS $$
    SELECT CASE
             WHEN m.n / p_block = 0          THEN 0
             WHEN m.n % p_block >= p_block / 2 THEN m.n / p_block
             ELSE m.n / p_block - 1
           END
      FROM (SELECT COALESCE(MAX(participant_number), 0) AS n FROM participant) m
$$;

CREATE OR REPLACE FUNCTION team_key_for(p_number INT, p_mode grouping_mode, p_block INT)
RETURNS VARCHAR LANGUAGE sql STABLE AS $$
    SELECT CASE p_mode
        WHEN 'blocks'     THEN 'B' || LEAST((p_number - 1) / p_block, last_block_index(p_block))
        WHEN 'last_digit' THEN 'D' || (p_number % 10)
        WHEN 'even_odd'   THEN CASE WHEN p_number % 2 = 0 THEN 'EVEN' ELSE 'ODD' END
        ELSE NULL
    END
$$;

-- Block teams up to the last block, the last one named up to the highest
-- number ("121–142"); names are refreshed as numbers are added.
CREATE OR REPLACE FUNCTION generate_teams(p_stage_id INT)
RETURNS INT LANGUAGE plpgsql AS $$
DECLARE
    s        stage%ROWTYPE;
    max_num  INT;
    last_i   INT;
    i        INT;
    n        INT;
    created  INT := 0;
BEGIN
    SELECT * INTO s FROM stage WHERE id = p_stage_id;
    IF NOT FOUND THEN RAISE EXCEPTION 'stage % not found', p_stage_id; END IF;

    IF s.grouping_mode = 'blocks' THEN
        SELECT COALESCE(MAX(participant_number), 0) INTO max_num FROM participant;
        IF max_num = 0 THEN RETURN 0; END IF;
        last_i := last_block_index(s.block_size);
        FOR i IN 0 .. last_i LOOP
            INSERT INTO team (stage_id, team_key, name)
            VALUES (s.id, 'B' || i, (i * s.block_size + 1) || '–' || ((i + 1) * s.block_size))
            ON CONFLICT (stage_id, team_key) DO NOTHING;
            GET DIAGNOSTICS n = ROW_COUNT;
            created := created + n;
        END LOOP;
        -- The last block reaches the highest number: "121–142".
        UPDATE team SET name = (last_i * s.block_size + 1) || '–' || max_num
         WHERE stage_id = s.id AND team_key = 'B' || last_i;
        -- A block that is no longer last gets its plain name back.
        UPDATE team SET name = (substr(team_key, 2)::INT * s.block_size + 1) || '–' || ((substr(team_key, 2)::INT + 1) * s.block_size)
         WHERE stage_id = s.id AND team_key LIKE 'B%' AND substr(team_key, 2)::INT < last_i;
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

-- A new or renumbered participant: refresh the block teams, which may add
-- a block or stretch the last one's name.
CREATE OR REPLACE FUNCTION ensure_block_team(p_stage_id INT, p_number INT)
RETURNS VOID LANGUAGE plpgsql AS $$
BEGIN
    PERFORM generate_teams(s.id) FROM stage s WHERE s.id = p_stage_id AND s.grouping_mode = 'blocks';
END $$;
