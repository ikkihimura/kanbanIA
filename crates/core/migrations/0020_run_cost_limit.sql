-- Uso y coste por intento (HU-038).
--
-- - Tokens de entrada leídos o escritos en la caché del proveedor (lectura + escritura), aparte
--   de `input_tokens` (que no los incluye). Nulo = no informado, nunca 0. Total acumulado.
ALTER TABLE runs ADD COLUMN cached_input_tokens INTEGER
    CHECK (cached_input_tokens IS NULL OR cached_input_tokens >= 0);

-- - Tope de gasto del intento en millonésimas de dólar (0,01–1 000 USD), fijado al crearlo y
--   sin vía para cambiarlo. Nulo = sin tope. Se compara con el coste **estimado** que informa
--   el agente: un agente que no informa coste no puede respetarlo.
ALTER TABLE runs ADD COLUMN cost_limit_usd_micros INTEGER
    CHECK (cost_limit_usd_micros IS NULL
           OR cost_limit_usd_micros BETWEEN 10000 AND 1000000000);

-- - Tope por defecto que la app propone al preparar un intento. Nulo = sin tope.
ALTER TABLE run_settings ADD COLUMN default_cost_limit_usd_micros INTEGER
    CHECK (default_cost_limit_usd_micros IS NULL
           OR default_cost_limit_usd_micros BETWEEN 10000 AND 1000000000);
