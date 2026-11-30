-- Subagentes desde el Equipo (HU-031). Decisión del propietario: los subagentes de un intento
-- son agentes del Equipo, no archivos del repositorio.
--
-- - Especialidad (una línea, p. ej. «frontend»); vacía = sin especialidad.
ALTER TABLE agents ADD COLUMN specialty TEXT NOT NULL DEFAULT ''
    CHECK (length(specialty) <= 40);

-- - Instrucciones propias del agente cuando actúa como subagente (varias líneas). Validadas en
--   el núcleo: sin formato invisible ni nada con forma de secreto. Nunca se sirven a agentes
--   por el servicio local ni por MCP.
ALTER TABLE agents ADD COLUMN instructions TEXT NOT NULL DEFAULT ''
    CHECK (length(instructions) <= 4000);
