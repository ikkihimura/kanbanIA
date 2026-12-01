-- Edificio de proyectos (HU-034): la última actividad de cada proyecto es el `updated_at_ms`
-- más reciente de sus intentos. `runs` no se purga nunca, así que sin este índice esa
-- consulta recorrería todo el historial del proyecto (y su instantánea JSON) en cada lectura.
CREATE INDEX runs_by_project_activity ON runs (project_id, updated_at_ms);
