import { describe, expect, it } from "vitest";
import limits from "../../contracts/generated/avatarLimits.json";
import {
  BACKGROUNDS,
  CATALOG_SIZES,
  CHARACTER_HEIGHT,
  CHARACTER_WIDTH,
  HAIR_COLORS,
  SKINS,
  describeAvatar,
  renderAvatar,
  renderCharacter,
} from "./avatarCatalog";

describe("catálogo de avatar", () => {
  it("tiene exactamente las opciones que valida el núcleo", () => {
    expect(CATALOG_SIZES).toEqual(limits);
  });

  it("dibuja una matriz 16×16 completa para todas las combinaciones de forma", () => {
    for (let head = 0; head < limits.head; head++) {
      for (let hair = 0; hair < limits.hair; hair++) {
        for (let accessory = 0; accessory < limits.accessory; accessory++) {
          const grid = renderAvatar({
            head,
            skin: 0,
            eyes: (head + hair) % limits.eyes,
            mouth: (hair + accessory) % limits.mouth,
            hair,
            hairColor: 0,
            accessory,
            background: 0,
          });
          expect(grid).toHaveLength(16);
          for (const row of grid) {
            expect(row).toHaveLength(16);
            expect(row.every((c) => typeof c === "string")).toBe(true);
          }
        }
      }
    }
  });

  it("usa una paleta limitada con nombres para lectores de pantalla", () => {
    for (const swatch of [...SKINS, ...HAIR_COLORS, ...BACKGROUNDS]) {
      expect(swatch.color).toMatch(/^#[0-9a-f]{6}$/);
      expect(swatch.name.length).toBeGreaterThan(0);
    }
    expect(
      describeAvatar({
        head: 2,
        skin: 6,
        eyes: 4,
        mouth: 3,
        hair: 6,
        hairColor: 7,
        accessory: 5,
        background: 3,
      }),
    ).toBe("cabeza robot, ojos visor, antena, insignia");
  });
});

describe("personaje de cuerpo entero", () => {
  const spec = {
    head: 0,
    skin: 1,
    eyes: 0,
    mouth: 0,
    hair: 1,
    hairColor: 2,
    accessory: 0,
    background: 4,
  };

  it("tiene el tamaño anunciado, sin fondo y con la ropa del color del avatar", () => {
    const grid = renderCharacter(spec);
    expect(grid).toHaveLength(CHARACTER_HEIGHT);
    for (const row of grid) expect(row).toHaveLength(CHARACTER_WIDTH);
    // Las esquinas quedan vacías: no hay fondo.
    expect(grid[0]?.[0]).toBeNull();
    expect(grid[CHARACTER_HEIGHT - 1]?.[0]).toBeNull();
    const colors = new Set(grid.flat());
    expect(colors.has(BACKGROUNDS[spec.background]?.color ?? "")).toBe(true);
    expect(colors.has(SKINS[spec.skin]?.color ?? "")).toBe(true);
  });

  it("conserva la cara del avatar", () => {
    const avatar = renderAvatar(spec);
    const character = renderCharacter(spec);
    // Ojos y boca: mismas posiciones, desplazadas por el margen del contorno.
    for (const [x, y] of [
      [6, 7],
      [9, 7],
      [7, 10],
    ] as const)
      expect(character[y + 1]?.[x + 1]).toBe(avatar[y]?.[x]);
  });

  it("de lado, de espaldas y al caminar son dibujos distintos del mismo tamaño (HU-044)", () => {
    const INK = "#14142b";
    const front = renderCharacter(spec);
    const back = renderCharacter(spec, "standing", { facing: "up" });
    const left = renderCharacter(spec, "standing", { facing: "left" });
    const right = renderCharacter(spec, "standing", { facing: "right" });
    for (const grid of [back, left, right]) {
      expect(grid).toHaveLength(CHARACTER_HEIGHT);
      for (const row of grid) expect(row).toHaveLength(CHARACTER_WIDTH);
      expect(grid).not.toEqual(front);
    }
    // De espaldas no hay cara: donde estaban los ojos y la boca no queda tinta.
    for (const [x, y] of [
      [6, 7],
      [9, 7],
      [7, 10],
    ] as const) {
      expect(front[y + 1]?.[x + 1]).toBe(INK);
      expect(back[y + 1]?.[x + 1]).not.toBe(INK);
    }
    // La derecha es la izquierda reflejada.
    expect(right).toEqual(left.map((row) => [...row].reverse()));

    // Dos cuadros de paso, distintos entre sí y del personaje quieto, en cada orientación.
    for (const facing of ["down", "up", "left", "right"] as const) {
      const still = renderCharacter(spec, "standing", { facing });
      const one = renderCharacter(spec, "standing", { facing, step: 1 });
      const two = renderCharacter(spec, "standing", { facing, step: 2 });
      expect(one).not.toEqual(still);
      expect(one).not.toEqual(two);
      // La cabeza no cambia al caminar.
      expect(one.slice(0, 14)).toEqual(still.slice(0, 14));
    }
  });

  it("sentado siempre va de frente y quieto", () => {
    expect(
      renderCharacter(spec, "sitting", { facing: "left", step: 1 }),
    ).toEqual(renderCharacter(spec, "sitting"));
  });
});
