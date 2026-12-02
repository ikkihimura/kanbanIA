-- Modelos locales (HU-037): Codex contra un servicio compatible con la API de OpenAI
-- (`/v1/responses`) que corre en el equipo de la persona (p. ej. Ollama en Docker).
--
-- - URL base del servicio tal como la normaliza el núcleo: solo `http://`, host `127.0.0.1`,
--   `localhost` o `[::1]`, puerto explícito y ruta opcional, sin barra final (≤ 200). Nula = no
--   configurado. La validación completa la hace el núcleo; la base solo limita la longitud.
ALTER TABLE run_settings ADD COLUMN local_model_base_url TEXT
    CHECK (local_model_base_url IS NULL OR length(local_model_base_url) BETWEEN 1 AND 200);

-- - Nombre del modelo en ese servicio (`[A-Za-z0-9._:/-]`, 1..100). Nulo = no configurado.
ALTER TABLE run_settings ADD COLUMN local_model_name TEXT
    CHECK (local_model_name IS NULL OR length(local_model_name) BETWEEN 1 AND 100);
