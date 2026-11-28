-- What each staff member does at the event, for their staff carnet. Several
-- at once: "Pastor", "Líder de zona"... The allowed names are checked by the
-- API (STAFF_ROLES in crates/server/src/routes/registrations.rs), in the
-- order they print.
ALTER TABLE staff_name ADD COLUMN roles TEXT[] NOT NULL DEFAULT '{}';
