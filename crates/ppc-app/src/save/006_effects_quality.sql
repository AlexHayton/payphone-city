ALTER TABLE career ADD COLUMN effects_quality INTEGER NOT NULL DEFAULT 2;
UPDATE career SET effects_quality = CASE WHEN water_reflections != 0 THEN 2 ELSE 1 END;
ALTER TABLE career DROP COLUMN water_reflections;
