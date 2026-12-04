import { describe, expect, it } from "vitest";
import { clampSpot, moveSpot, stairSlot, walkPath } from "./buildingWalk";

// Edificio de 3 plantas con pasillos de 6 tramos: puerta en el 0 y escalera en el 5.
const FLOORS = 3;
const SLOTS = 6;

describe("recorrido del edificio", () => {
  it("por el pasillo se camina a los lados sin salirse", () => {
    expect(moveSpot({ floor: 1, slot: 2 }, 1, 0, FLOORS, SLOTS)).toEqual({
      floor: 1,
      slot: 3,
    });
    const door = { floor: 1, slot: 0 };
    expect(moveSpot(door, -1, 0, FLOORS, SLOTS)).toBe(door);
    const stairs = { floor: 1, slot: stairSlot(SLOTS) };
    expect(moveSpot(stairs, 1, 0, FLOORS, SLOTS)).toBe(stairs);
  });

  it("solo se cambia de planta desde la escalera, y sin salir del edificio", () => {
    const corridor = { floor: 1, slot: 2 };
    expect(moveSpot(corridor, 0, -1, FLOORS, SLOTS)).toBe(corridor);
    expect(moveSpot({ floor: 1, slot: 5 }, 0, -1, FLOORS, SLOTS)).toEqual({
      floor: 0,
      slot: 5,
    });
    const top = { floor: 0, slot: 5 };
    expect(moveSpot(top, 0, -1, FLOORS, SLOTS)).toBe(top);
    const bottom = { floor: 2, slot: 5 };
    expect(moveSpot(bottom, 0, 1, FLOORS, SLOTS)).toBe(bottom);
  });

  it("el camino a otra planta pasa por la escalera, planta a planta", () => {
    expect(
      walkPath({ floor: 2, slot: 3 }, { floor: 0, slot: 4 }, FLOORS, SLOTS),
    ).toEqual([
      { floor: 2, slot: 4 },
      { floor: 2, slot: 5 },
      { floor: 1, slot: 5 },
      { floor: 0, slot: 5 },
      { floor: 0, slot: 4 },
    ]);
    // En la misma planta no pisa la escalera.
    expect(
      walkPath({ floor: 1, slot: 3 }, { floor: 1, slot: 1 }, FLOORS, SLOTS),
    ).toEqual([
      { floor: 1, slot: 2 },
      { floor: 1, slot: 1 },
    ]);
    expect(
      walkPath({ floor: 1, slot: 3 }, { floor: 1, slot: 3 }, FLOORS, SLOTS),
    ).toEqual([]);
  });

  it("un destino fuera del edificio se ajusta al sitio más cercano", () => {
    expect(clampSpot({ floor: 9, slot: -4 }, FLOORS, SLOTS)).toEqual({
      floor: 2,
      slot: 0,
    });
    expect(
      walkPath({ floor: 2, slot: 1 }, { floor: 2, slot: 99 }, FLOORS, SLOTS).at(
        -1,
      ),
    ).toEqual({ floor: 2, slot: 5 });
  });
});
