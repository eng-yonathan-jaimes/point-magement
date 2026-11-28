-- The staff role "Pastor de zona" is now called "Junta de zona"
-- (STAFF_ROLES in crates/server/src/routes/registrations.rs).
UPDATE staff_name SET roles = array_replace(roles, 'Pastor de zona', 'Junta de zona')
 WHERE 'Pastor de zona' = ANY (roles);
