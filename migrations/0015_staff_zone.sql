-- The zone each staff member serves in, printed large in the background of
-- their staff carnet ("ZONA 6"). Optional.
ALTER TABLE staff_name ADD COLUMN zone INT CHECK (zone BETWEEN 1 AND 99);
