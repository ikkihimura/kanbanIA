// Tope de gasto de un intento (HU-038): límites, lectura de lo que escribe la persona y texto
// para rellenar el campo. El núcleo vuelve a validar: aquí solo se avisa antes de enviar.

/**
 * Iguales que `MIN_COST_LIMIT_USD_MICROS` y `MAX_COST_LIMIT_USD_MICROS` del núcleo
 * (`crates/core/src/features/runs`): 0,01–1 000 USD en millonésimas de dólar.
 */
export const COST_LIMIT_USD_MICROS = {
  min: 10_000,
  max: 1_000_000_000,
} as const;

/** Mensaje del error de campo cuando lo escrito no es un tope válido. */
export const COST_LIMIT_ERROR =
  "Escribe un importe en dólares entre 0,01 y 1000 (por ejemplo 2,50), o déjalo vacío para no poner tope.";

/** El agente informa una estimación, y no todos lo hacen. */
export const COST_LIMIT_HINT =
  "Entre 0,01 y 1000 USD; vacío = sin tope. Se compara con el coste estimado que informa el agente (no es una factura). Codex no informa coste: con Codex el tope no se aplica. Claude Code con clave de API lo exige.";

export type ParsedCostLimit =
  { ok: true; micros: number | null } | { ok: false };

/**
 * Lee un importe en dólares con coma o punto decimal (hasta 6 decimales). Vacío = sin tope
 * (`null`). Fuera de rango o con otro formato → no válido.
 */
export function parseCostLimit(text: string): ParsedCostLimit {
  const trimmed = text.trim();
  if (trimmed === "") return { ok: true, micros: null };
  const match = /^(\d{1,7})(?:[.,](\d{1,6}))?$/.exec(trimmed);
  if (!match) return { ok: false };
  // Con enteros: sin errores de coma flotante al pasar a millonésimas.
  const micros =
    Number(match[1]) * 1_000_000 + Number((match[2] ?? "").padEnd(6, "0"));
  return micros >= COST_LIMIT_USD_MICROS.min &&
    micros <= COST_LIMIT_USD_MICROS.max
    ? { ok: true, micros }
    : { ok: false };
}

/** Texto para el campo: «2,50», «0,015», «1000,00»; vacío si no hay tope. */
export function costLimitText(micros: number | null): string {
  if (micros === null) return "";
  const whole = Math.floor(micros / 1_000_000);
  const fraction = String(micros % 1_000_000)
    .padStart(6, "0")
    .replace(/0+$/, "")
    .padEnd(2, "0");
  return `${String(whole)},${fraction}`;
}
