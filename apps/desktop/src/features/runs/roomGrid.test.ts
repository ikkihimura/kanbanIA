import { describe, expect, it } from "vitest";
import { TILE, buildGrid, findPath, isFree, nearestFree } from "./roomGrid";

// Sala de 5 × 4 baldosas con un mueble en el centro (columnas 1..3, fila 1).
const grid = buildGrid(5 * TILE, 4 * TILE, [
  { left: TILE, top: TILE, right: 4 * TILE, bottom: 2 * TILE },
]);

describe("rejilla de la sala", () => {
  it("bloquea solo las baldosas que pisa un obstáculo", () => {
    expect(grid.cols).toBe(5);
    expect(grid.rows).toBe(4);
    expect(isFree(grid, 0, 1)).toBe(true);
    expect(isFree(grid, 1, 1)).toBe(false);
    expect(isFree(grid, 3, 1)).toBe(false);
    expect(isFree(grid, 4, 1)).toBe(true);
    expect(isFree(grid, 2, 0)).toBe(true);
    // Fuera de la sala nunca es libre.
    expect(isFree(grid, -1, 0)).toBe(false);
    expect(isFree(grid, 5, 0)).toBe(false);
  });

  it("un obstáculo que solo roza una baldosa no la bloquea", () => {
    const touching = buildGrid(3 * TILE, TILE, [
      { left: TILE - 3, top: 0, right: 2 * TILE + 3, bottom: TILE },
    ]);
    expect(isFree(touching, 0, 0)).toBe(true);
    expect(isFree(touching, 1, 0)).toBe(false);
    expect(isFree(touching, 2, 0)).toBe(true);
  });

  it("rodea el mueble por baldosas libres contiguas", () => {
    const path = findPath(grid, { col: 2, row: 3 }, { col: 2, row: 0 });
    expect(path.at(-1)).toEqual({ col: 2, row: 0 });
    let previous = { col: 2, row: 3 };
    for (const step of path) {
      expect(isFree(grid, step.col, step.row)).toBe(true);
      expect(
        Math.abs(step.col - previous.col) + Math.abs(step.row - previous.row),
      ).toBe(1);
      previous = step;
    }
  });

  it("hacia una baldosa ocupada, se queda en la libre más cercana", () => {
    const path = findPath(grid, { col: 0, row: 3 }, { col: 2, row: 1 });
    expect(path.at(-1)).toEqual({ col: 2, row: 2 });
    expect(findPath(grid, { col: 2, row: 2 }, { col: 2, row: 1 })).toEqual([]);
  });

  it("busca la baldosa libre más cercana", () => {
    expect(nearestFree(grid, 2, 1)).toEqual({ col: 2, row: 0 });
    expect(nearestFree(grid, 0, 0)).toEqual({ col: 0, row: 0 });
    expect(nearestFree(buildGrid(0, 0, []), 0, 0)).toBeNull();
  });
});
