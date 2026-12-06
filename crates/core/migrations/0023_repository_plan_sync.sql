-- HU-050: base de la última sincronización de la planificación con `kanbania/` de cada
-- repositorio vinculado. El cruce a tres bandas (local, paquete, base) de la importación del
-- repositorio usa este hash como base cuando existe; si no, el del manifiesto (HU-010). Sin
-- esta tabla, la base sería el estado de quien exportó y un cambio hecho en otra máquina
-- llegaría como «se conserva lo local».
--
-- - Se escribe al exportar al repositorio (hash de lo exportado) y al aplicar una importación
--   del repositorio (hash de la versión del paquete ya reconciliada). «Importar paquete»
--   (HU-010) no la lee ni la escribe, y la exportación de portabilidad no la incluye.
-- - Por vínculo: dos repositorios del mismo proyecto tienen bases distintas. Desvincular
--   borra sus filas (la siguiente importación vuelve a usar la base del manifiesto).
-- - `synced_at_ms`: reloj del núcleo (ms Unix); informativo.
CREATE TABLE repository_plan_sync (
    project_id TEXT NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    repository_id TEXT NOT NULL REFERENCES repository_links (id) ON DELETE CASCADE,
    entity_kind TEXT NOT NULL CHECK (entity_kind IN ('epic', 'story')),
    entity_id TEXT NOT NULL CHECK (length(entity_id) BETWEEN 1 AND 64),
    content_hash TEXT NOT NULL CHECK (length(content_hash) = 64),
    synced_at_ms INTEGER NOT NULL,
    PRIMARY KEY (project_id, repository_id, entity_kind, entity_id)
) STRICT;

CREATE INDEX repository_plan_sync_by_repository ON repository_plan_sync (repository_id);
