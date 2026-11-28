-- The staff role "Hermano(a)" is no longer used (STAFF_ROLES in
-- crates/server/src/routes/registrations.rs).
UPDATE staff_name SET roles = array_remove(roles, 'Hermano(a)')
 WHERE 'Hermano(a)' = ANY (roles);
