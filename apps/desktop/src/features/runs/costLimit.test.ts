// HU-038: lectura del tope de gasto que escribe la persona y formato del coste.
import { describe, expect, it } from "vitest";
import {
  COST_LIMIT_USD_MICROS,
  costLimitText,
  parseCostLimit,
} from "./costLimit";
import {
  describeCost,
  describeUsage,
  formatCost,
  formatCostLimit,
  formatTokens,
} from "./runFormat";

describe("tope de gasto escrito por la persona", () => {
  it("vacío es «sin tope»", () => {
    expect(parseCostLimit("")).toEqual({ ok: true, micros: null });
    expect(parseCostLimit("   ")).toEqual({ ok: true, micros: null });
  });

  it("acepta coma o punto decimal y lo pasa a millonésimas sin errores de redondeo", () => {
    expect(parseCostLimit("2,50")).toEqual({ ok: true, micros: 2_500_000 });
    expect(parseCostLimit("2.5")).toEqual({ ok: true, micros: 2_500_000 });
    expect(parseCostLimit(" 10 ")).toEqual({ ok: true, micros: 10_000_000 });
    expect(parseCostLimit("0,1")).toEqual({ ok: true, micros: 100_000 });
    expect(parseCostLimit("0.07")).toEqual({ ok: true, micros: 70_000 });
    expect(parseCostLimit("0,015")).toEqual({ ok: true, micros: 15_000 });
  });

  it("los límites son los del núcleo: 0,01 y 1000 dólares, ambos incluidos", () => {
    expect(COST_LIMIT_USD_MICROS).toEqual({ min: 10_000, max: 1_000_000_000 });
    expect(parseCostLimit("0,01")).toEqual({ ok: true, micros: 10_000 });
    expect(parseCostLimit("1000")).toEqual({ ok: true, micros: 1_000_000_000 });
    expect(parseCostLimit("0,009999")).toEqual({ ok: false });
    expect(parseCostLimit("0")).toEqual({ ok: false });
    expect(parseCostLimit("1000,000001")).toEqual({ ok: false });
    expect(parseCostLimit("1001")).toEqual({ ok: false });
  });

  it("rechaza lo que no es un importe", () => {
    for (const text of [
      "abc",
      "-1",
      "+2",
      "1e3",
      "2,5,0",
      "1.000,50",
      ",5",
      "5,",
      "2,5 USD",
      "$2",
      "0,0000001",
    ])
      expect(parseCostLimit(text)).toEqual({ ok: false });
  });

  it("el texto del campo vuelve a leerse igual", () => {
    expect(costLimitText(null)).toBe("");
    expect(costLimitText(2_500_000)).toBe("2,50");
    expect(costLimitText(10_000)).toBe("0,01");
    expect(costLimitText(15_000)).toBe("0,015");
    expect(costLimitText(1_000_000_000)).toBe("1000,00");
    for (const micros of [10_000, 15_000, 123_456, 2_500_000, 1_000_000_000])
      expect(parseCostLimit(costLimitText(micros))).toEqual({
        ok: true,
        micros,
      });
  });
});

describe("formato del uso y del coste", () => {
  it("lo no informado es «no disponible»; un cero informado es un cero", () => {
    expect(formatCost(null)).toBe("no disponible");
    expect(formatTokens(null)).toBe("no disponible");
    expect(formatCost(0)).toMatch(/^0,00 USD$/);
    expect(formatTokens(0)).toBe("0");
  });

  it("dos decimales; cuatro si no llega a un céntimo", () => {
    expect(formatCost(2_500_000)).toMatch(/^2,50 USD$/);
    expect(formatCost(1_234_567)).toMatch(/^1,23 USD$/);
    expect(formatCost(10_000)).toMatch(/^0,01 USD$/);
    expect(formatCost(9_999)).toMatch(/^0,0100 USD$/);
    expect(formatCost(4_200)).toMatch(/^0,0042 USD$/);
    expect(formatCost(1_000_000_000)).toMatch(/^1000,00 USD$/);
  });

  it("coste frente a tope", () => {
    expect(formatCostLimit(null)).toBe("sin tope");
    expect(formatCostLimit(2_500_000)).toMatch(/^2,50 USD$/);
    expect(describeCost(null, null)).toBe("no disponible (sin tope)");
    expect(describeCost(null, 2_500_000)).toMatch(
      /^no disponible de 2,50 USD$/,
    );
    expect(describeCost(420_000, 2_500_000)).toMatch(/^0,42 USD de 2,50 USD$/);
    expect(describeCost(420_000, null)).toMatch(/^0,42 USD \(sin tope\)$/);
  });

  it("el evento de uso nombra cada dato, también la caché", () => {
    expect(
      describeUsage({
        inputTokens: 1200,
        outputTokens: null,
        cachedInputTokens: 0,
        costUsdMicros: null,
      }),
    ).toBe(
      "tokens de entrada: 1200; tokens de salida: no disponible; tokens de caché: 0; coste estimado: no disponible",
    );
  });
});
