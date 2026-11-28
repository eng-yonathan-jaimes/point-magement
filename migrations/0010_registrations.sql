-- The sign-up workbook ("LAST V Transformación profunda depurada.xlsx"):
-- what each person filled in on the registration form, the follow-up of
-- minors' guardian permits, who withdrew, the staff list and the shirt
-- size replies. Loaded from the workbook by POST /v1/registrations/import,
-- which replaces all of it in one transaction, so the organisers keep
-- working in Excel and upload again. Only admins can read it: it holds
-- health and contact data, minors' included.
--
-- A form row is linked to the participant it describes, matched by name,
-- when that is unambiguous. Unlinked rows are kept and shown as such.
-- Deleting a participant only unlinks their rows.

-- "Respuestas de formulario 1": one row per form submission.
CREATE TABLE registration (
    id                   SERIAL PRIMARY KEY,
    participant_id       INT UNIQUE REFERENCES participant(id) ON DELETE SET NULL,
    -- The form's own time stamp, in the organisers' local time.
    submitted_at         TIMESTAMP,
    email                TEXT,
    filled_by            TEXT,     -- who filled the form in: the person, a parent, the pastor...
    first_name           TEXT NOT NULL,
    last_name            TEXT,
    sex                  TEXT,
    doc_type             TEXT,
    doc_number           TEXT,
    birthplace           TEXT,
    birth_date           DATE,
    age                  INT,
    address              TEXT,
    phone                TEXT,
    shirt_size           TEXT,
    health_insurance     TEXT,     -- EPS or ARS
    blood_type           TEXT,
    allergies            TEXT,
    medication           TEXT,
    church               TEXT,
    pastor               TEXT,
    youth_leader         TEXT,
    accepts_rules        TEXT,
    guardian_name        TEXT,
    guardian_doc_type    TEXT,
    guardian_doc_number  TEXT,
    guardian_authorizes  TEXT,
    guardian_doc_photo   TEXT      -- link to the photo of the guardian's ID
);

-- "doc": minors whose guardian permit is being followed up.
CREATE TABLE guardian_permit (
    id                   SERIAL PRIMARY KEY,
    participant_id       INT REFERENCES participant(id) ON DELETE SET NULL,
    first_name           TEXT NOT NULL,
    last_name            TEXT,
    age                  INT,
    church               TEXT,
    pastor               TEXT,
    leader               TEXT,
    conditions           TEXT,
    guardian_name        TEXT,
    guardian_doc_type    TEXT,
    guardian_doc_number  TEXT,
    authorizes           TEXT,
    status               TEXT      -- done, asked, waiting, no need
);
CREATE INDEX guardian_permit_participant_idx ON guardian_permit (participant_id);

-- "Names not going": people who signed up and withdrew.
CREATE TABLE withdrawn_person (
    id    SERIAL PRIMARY KEY,
    name  TEXT NOT NULL
);

-- "Games": the staff names listed there.
CREATE TABLE staff_name (
    id    SERIAL PRIMARY KEY,
    name  TEXT NOT NULL
);

-- "Sizes": replies with up to six sex/size pairs each.
CREATE TABLE size_reply (
    id            SERIAL PRIMARY KEY,
    submitted_at  TIMESTAMP,
    email         TEXT,
    filled_by     TEXT
);
CREATE TABLE size_reply_item (
    reply_id  INT NOT NULL REFERENCES size_reply(id) ON DELETE CASCADE,
    position  INT NOT NULL,
    sex       TEXT,
    size      TEXT,
    PRIMARY KEY (reply_id, position)
);

-- The API replaces these tables on every upload, so its role may write
-- them. Same function as in 0007, with the new tables added.
CREATE OR REPLACE FUNCTION grant_api_role(p_role TEXT, p_password TEXT)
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
                activity_scan_points, audit_log,
                registration, guardian_permit, withdrawn_person, staff_name,
                size_reply, size_reply_item TO %I', p_role);
    -- Deleting a stage clears the team its points were noted under; the
    -- points themselves stay as they are.
    EXECUTE format('GRANT UPDATE (team_id) ON point_audit TO %I', p_role);
    EXECUTE format('GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO %I', p_role);
END $$;

REVOKE EXECUTE ON FUNCTION grant_api_role(TEXT, TEXT) FROM PUBLIC;
