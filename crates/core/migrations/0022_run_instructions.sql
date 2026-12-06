-- HU-048: un intento ACP pasa a ser una sesión de varios turnos. Al terminar un turno queda
-- «esperando tu indicación» con el adaptador vivo; una persona envía otra indicación (otro
-- turno en la misma sesión) o termina la sesión.
--
-- - `runs` no se reconstruye nunca (triggers de inmutabilidad, claves foráneas): su CHECK de
--   `state` no admite valores nuevos. La espera es una columna: en la base el estado sigue
--   siendo 'running' y el núcleo lo lee como `waiting_instruction` mientras
--   `waiting_instruction_since_ms` no sea nula. Así todo lo que ya trata 'running' como activo
--   (índice de intento activo único, concurrencia, edificio, interrupciones) lo incluye.
-- - Horas en milisegundos Unix del reloj del núcleo.

-- Desde cuándo espera una indicación; nula salvo mientras espera. Toda transición que sale de
-- la espera la pone a NULL (el CHECK lo impone: solo puede tener valor en 'running').
ALTER TABLE runs ADD COLUMN waiting_instruction_since_ms INTEGER
    CHECK (waiting_instruction_since_ms IS NULL OR state = 'running');

-- Una persona pidió terminar la sesión mientras esperaba: el supervisor cierra el adaptador y
-- registra `completed`. Se conserva cuando el intento termina.
ALTER TABLE runs ADD COLUMN end_requested_at_ms INTEGER;

-- Minutos que una sesión espera una indicación antes de cerrarse sola (decisión del
-- propietario: 10, configurable entre 1 y 120). `timeout_minutes` pasa a ser por turno.
ALTER TABLE run_settings ADD COLUMN idle_minutes INTEGER NOT NULL DEFAULT 10
    CHECK (idle_minutes BETWEEN 1 AND 120);

-- Indicaciones de una persona al coordinador de un intento. Solo adición: el texto no cambia y
-- las filas no se borran; `delivered_at_ms` se escribe una sola vez, cuando el supervisor la
-- entrega al agente (en la misma transacción que devuelve el intento a 'running'). Una
-- indicación sin entregar de un intento que termina no se entrega nunca.
CREATE TABLE run_instructions (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL REFERENCES runs (id),
    -- «Indicación #n» dentro del intento; nunca se reutiliza.
    number INTEGER NOT NULL CHECK (number >= 1),
    -- Texto de la persona, ya validado por el núcleo (sin secretos ni formato invisible).
    text TEXT NOT NULL CHECK (length(text) BETWEEN 1 AND 4000),
    text_sha256 TEXT NOT NULL CHECK (length(text_sha256) = 64),
    created_at_ms INTEGER NOT NULL,
    delivered_at_ms INTEGER,
    UNIQUE (run_id, number)
) STRICT;

-- Como mucho una indicación sin entregar por intento, aunque fallara la comprobación previa.
CREATE UNIQUE INDEX run_instructions_one_pending ON run_instructions (run_id)
    WHERE delivered_at_ms IS NULL;

CREATE TRIGGER run_instructions_immutable
BEFORE UPDATE OF id, run_id, number, text, text_sha256, created_at_ms ON run_instructions
BEGIN
    SELECT RAISE(ABORT, 'run instructions are append-only');
END;

CREATE TRIGGER run_instructions_delivered_once
BEFORE UPDATE OF delivered_at_ms ON run_instructions
WHEN OLD.delivered_at_ms IS NOT NULL OR NEW.delivered_at_ms IS NULL
BEGIN
    SELECT RAISE(ABORT, 'a run instruction is delivered once');
END;

CREATE TRIGGER run_instructions_never_deleted
BEFORE DELETE ON run_instructions
BEGIN
    SELECT RAISE(ABORT, 'run instructions are never deleted');
END;
