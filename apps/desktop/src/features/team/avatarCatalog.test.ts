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
});
