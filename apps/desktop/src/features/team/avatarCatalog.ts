// Catálogo de piezas del avatar: sprites originales de 16×16 dibujados por código, con una
// paleta limitada. El orden de cada lista es el índice que guarda el núcleo (AvatarSpec);
// las longitudes deben coincidir con contracts/generated/avatarLimits.json (hay prueba).
import type { AvatarSpec } from "../../contracts/generated/AvatarSpec";

export interface Swatch {
  name: string;
  color: string;
}

export const SKINS: Swatch[] = [
  { name: "Piel muy clara", color: "#f6d5b8" },
  { name: "Piel clara", color: "#e8b48a" },
  { name: "Piel media", color: "#c98e62" },
  { name: "Piel tostada", color: "#a0663f" },
  { name: "Piel oscura", color: "#6e4428" },
  { name: "Piel muy oscura", color: "#4a2c1a" },
  { name: "Acero", color: "#a9b4c9" },
  { name: "Cobre", color: "#d08a4e" },
];

export const HAIR_COLORS: Swatch[] = [
  { name: "Negro", color: "#1d1b2c" },
  { name: "Castaño", color: "#5a3a22" },
  { name: "Rubio", color: "#e6c25a" },
  { name: "Pelirrojo", color: "#c8582e" },
  { name: "Gris", color: "#9a9ab0" },
  { name: "Blanco", color: "#f2f2f2" },
  { name: "Azul", color: "#5aa0ff" },
  { name: "Rosa", color: "#ff7eb6" },
  { name: "Verde", color: "#5ad18a" },
  { name: "Morado", color: "#9a6bff" },
];

export const BACKGROUNDS: Swatch[] = [
  { name: "Noche", color: "#2a2a52" },
  { name: "Azul", color: "#3b5b8f" },
  { name: "Verde", color: "#2f6f5e" },
  { name: "Morado", color: "#6b3f7a" },
  { name: "Teja", color: "#8f4a3b" },
  { name: "Mostaza", color: "#8a7a2f" },
  { name: "Petróleo", color: "#1f4f6f" },
  { name: "Pizarra", color: "#5a5a6e" },
  { name: "Vino", color: "#7a2f4f" },
  { name: "Musgo", color: "#3f6f2f" },
];

export const HEADS = ["Redonda", "Cuadrada", "Robot", "Robot con cúpula"];
export const EYES = [
  "Puntos",
  "Grandes",
  "Alegres",
  "Entornados",
  "Visor",
  "Pantalla",
];
export const MOUTHS = ["Sonrisa", "Neutra", "Abierta", "Rejilla", "Sorpresa"];
export const HAIRS = [
  "Sin pelo",
  "Corto",
  "Largo",
  "Rizado",
  "Cresta",
  "Gorra",
  "Antena",
  "Casco",
];
export const ACCESSORIES = [
  "Ninguno",
  "Gafas",
  "Auriculares",
  "Bufanda",
  "Pendiente",
  "Insignia",
];

/** Número de opciones por pieza, para comparar con los límites del núcleo. */
export const CATALOG_SIZES = {
  head: HEADS.length,
  skin: SKINS.length,
  eyes: EYES.length,
  mouth: MOUTHS.length,
  hair: HAIRS.length,
  hairColor: HAIR_COLORS.length,
  accessory: ACCESSORIES.length,
  background: BACKGROUNDS.length,
} satisfies Record<keyof AvatarSpec, number>;

const INK = "#14142b";
const WHITE = "#f4f4ff";
const ACCENT = "#7ee0a1";
const VISOR = "#5ad6ff";
const GOLD = "#ffd166";
const SCARF = "#e05a5a";
const TONGUE = "#e8728a";
const GRILL = "#5a5a6e";

type Grid = (string | null)[][];

const SIZE = 16;
/** De lado solo se ve la cara hasta esta columna (la mitad delantera de la cabeza). */
const SIDE_FACE_LIMIT = 6;

function rect(
  grid: Grid,
  x0: number,
  y0: number,
  x1: number,
  y1: number,
  color: string,
) {
  for (let y = Math.max(0, y0); y <= Math.min(SIZE - 1, y1); y++) {
    const row = grid[y];
    if (!row) continue;
    for (let x = Math.max(0, x0); x <= Math.min(SIZE - 1, x1); x++)
      row[x] = color;
  }
}

function dot(grid: Grid, x: number, y: number, color: string) {
  rect(grid, x, y, x, y, color);
}

function headMask(head: number): Grid {
  const mask: Grid = Array.from({ length: SIZE }, () =>
    Array<string | null>(SIZE).fill(null),
  );
  switch (head) {
    case 0: // redonda
      rect(mask, 5, 3, 10, 3, "h");
      rect(mask, 4, 4, 11, 10, "h");
      rect(mask, 5, 11, 10, 11, "h");
      break;
    case 1: // cuadrada
      rect(mask, 4, 3, 11, 11, "h");
      break;
    case 2: // robot
      rect(mask, 3, 3, 12, 11, "h");
      break;
    default: // robot con cúpula
      rect(mask, 6, 3, 9, 3, "h");
      rect(mask, 5, 4, 10, 4, "h");
      rect(mask, 4, 5, 11, 11, "h");
  }
  return mask;
}

/** Píxeles del avatar: matriz 16×16 de colores (fila por fila). */
export function renderAvatar(spec: AvatarSpec): Grid {
  // Índices fuera de rango (no deberían llegar: el núcleo valida) caen en un color neutro.
  const bg = BACKGROUNDS[spec.background]?.color ?? "#2a2a52";
  return drawBust(spec, bg, spec.head >= 2 ? "#7a8499" : "#4b4b8f");
}

/** Hacia dónde mira el personaje de cuerpo entero: abajo = de frente (hacia quien mira). */
export type CharacterFacing = "down" | "up" | "left" | "right";

/**
 * Busto 16×16 (cabeza, cuello y hombros) sobre `bg`; `null` = sin fondo. De espaldas (`up`)
 * no hay cara y el pelo cubre la nuca; de lado (`left`) se ve media cara y el pelo cubre la
 * parte de atrás (el lado derecho se obtiene reflejando el izquierdo).
 */
function drawBust(
  spec: AvatarSpec,
  bg: string | null,
  shoulders: string,
  facing: "down" | "up" | "left" = "down",
): Grid {
  const back = facing === "up";
  const side = facing === "left";
  const skin = SKINS[spec.skin]?.color ?? "#e8b48a";
  const hairColor = HAIR_COLORS[spec.hairColor]?.color ?? "#1d1b2c";
  const robot = spec.head >= 2;
  const grid: Grid = Array.from({ length: SIZE }, () =>
    Array<string | null>(SIZE).fill(bg),
  );

  // Hombros (de lado, el cuerpo es más estrecho).
  if (side) rect(grid, 5, 13, 10, 15, shoulders);
  else rect(grid, 2, 13, 13, 15, shoulders);
  rect(grid, 6, 12, 9, 12, skin);

  // Cabeza con contorno.
  const mask = headMask(spec.head);
  for (let y = 0; y < SIZE; y++) {
    for (let x = 0; x < SIZE; x++) {
      if (mask[y]?.[x]) {
        dot(grid, x, y, skin);
      } else {
        const neighbour = [
          [x - 1, y],
          [x + 1, y],
          [x, y - 1],
          [x, y + 1],
        ].some(([nx, ny]) => mask[ny ?? -1]?.[nx ?? -1]);
        if (neighbour) dot(grid, x, y, INK);
      }
    }
  }
  if (robot) {
    if (back) {
      // Rejilla de ventilación en la nuca.
      rect(grid, 6, 6, 9, 9, GRILL);
      for (let y = 6; y <= 9; y += 2) rect(grid, 6, y, 9, y, INK);
    } else {
      // Remaches (de lado solo se ve el de delante).
      dot(grid, spec.head === 2 ? 4 : 5, 10, GRILL);
      if (!side) dot(grid, spec.head === 2 ? 11 : 10, 10, GRILL);
    }
  }

  // Pelo o tocado.
  switch (spec.hair) {
    case 1: // corto
      rect(grid, 4, 2, 11, 3, hairColor);
      dot(grid, 4, 4, hairColor);
      dot(grid, 11, 4, hairColor);
      if (back) rect(grid, 4, 4, 11, 6, hairColor);
      if (side) rect(grid, 9, 4, 11, 6, hairColor);
      break;
    case 2: // largo
      rect(grid, 4, 2, 11, 3, hairColor);
      // De lado, el mechón de delante no tapa la cara.
      if (!side) rect(grid, 3, 4, 4, 12, hairColor);
      rect(grid, 11, 4, 12, 12, hairColor);
      if (back) rect(grid, 4, 4, 11, 12, hairColor);
      if (side) rect(grid, 9, 4, 11, 12, hairColor);
      break;
    case 3: // rizado
      for (let x = 3; x <= 12; x += 2) rect(grid, x, 1, x, 3, hairColor);
      rect(grid, 4, 2, 11, 3, hairColor);
      dot(grid, 3, 5, hairColor);
      dot(grid, 12, 5, hairColor);
      if (back) rect(grid, 4, 4, 11, 7, hairColor);
      if (side) rect(grid, 9, 4, 11, 7, hairColor);
      break;
    case 4: // cresta
      rect(grid, 7, 0, 8, 3, hairColor);
      if (back) rect(grid, 7, 4, 8, 8, hairColor);
      break;
    case 5: // gorra
      rect(grid, 4, 1, 11, 3, hairColor);
      // La visera apunta hacia donde mira; de espaldas no se ve.
      if (side) rect(grid, 2, 4, 6, 4, hairColor);
      else if (!back) rect(grid, 9, 4, 13, 4, hairColor);
      else rect(grid, 4, 4, 11, 4, hairColor);
      dot(grid, 7, 1, WHITE);
      break;
    case 6: // antena
      rect(grid, 7, 1, 8, 2, INK);
      rect(grid, 6, 0, 9, 0, hairColor);
      break;
    case 7: // casco
      rect(grid, 4, 1, 11, 4, hairColor);
      rect(grid, 3, 3, 12, 4, hairColor);
      dot(grid, 5, 2, WHITE);
      if (back) rect(grid, 4, 5, 11, 7, hairColor);
      if (side) rect(grid, 9, 5, 11, 7, hairColor);
      break;
    default:
      break;
  }

  // La cara (ojos, boca, gafas) se dibuja aparte: de frente va tal cual; de lado, desplazada
  // y recortada a la mitad delantera de la cabeza; de espaldas no se ve.
  const face: Grid =
    facing === "down"
      ? grid
      : Array.from({ length: SIZE }, () =>
          Array<string | null>(SIZE).fill(null),
        );

  // Ojos.
  switch (spec.eyes) {
    case 0:
      dot(face, 6, 7, INK);
      dot(face, 9, 7, INK);
      break;
    case 1:
      rect(face, 5, 6, 6, 7, WHITE);
      rect(face, 9, 6, 10, 7, WHITE);
      dot(face, 6, 7, INK);
      dot(face, 9, 7, INK);
      break;
    case 2:
      dot(face, 5, 7, INK);
      dot(face, 6, 6, INK);
      dot(face, 7, 7, INK);
      dot(face, 8, 7, INK);
      dot(face, 9, 6, INK);
      dot(face, 10, 7, INK);
      break;
    case 3:
      rect(face, 5, 7, 6, 7, INK);
      rect(face, 9, 7, 10, 7, INK);
      break;
    case 4:
      rect(face, 4, 6, 11, 7, VISOR);
      rect(face, 5, 6, 6, 6, WHITE);
      break;
    default:
      rect(face, 5, 6, 6, 7, INK);
      rect(face, 9, 6, 10, 7, INK);
      dot(face, 5, 6, ACCENT);
      dot(face, 9, 6, ACCENT);
  }

  // Boca.
  switch (spec.mouth) {
    case 0:
      dot(face, 6, 9, INK);
      dot(face, 9, 9, INK);
      rect(face, 7, 10, 8, 10, INK);
      break;
    case 1:
      rect(face, 6, 10, 9, 10, INK);
      break;
    case 2:
      rect(face, 6, 9, 9, 9, INK);
      rect(face, 6, 10, 9, 10, TONGUE);
      break;
    case 3:
      rect(face, 5, 9, 10, 10, GRILL);
      for (let x = 6; x <= 9; x += 2) rect(face, x, 9, x, 10, INK);
      break;
    default:
      rect(face, 7, 9, 8, 10, INK);
  }

  // Accesorio.
  switch (spec.accessory) {
    case 1: // gafas
      for (const x0 of [4, 8]) {
        rect(face, x0, 5, x0 + 3, 5, INK);
        rect(face, x0, 8, x0 + 3, 8, INK);
        rect(face, x0, 6, x0, 7, INK);
        rect(face, x0 + 3, 6, x0 + 3, 7, INK);
      }
      break;
    case 2: // auriculares
      rect(grid, 3, 1, 12, 1, INK);
      rect(grid, 2, 2, 2, 5, INK);
      rect(grid, 13, 2, 13, 5, INK);
      rect(grid, 1, 6, 2, 9, ACCENT);
      rect(grid, 13, 6, 14, 9, ACCENT);
      break;
    case 3: // bufanda
      if (side) {
        // De lado, ceñida al cuerpo estrecho y con el cabo a la espalda.
        rect(grid, 5, 12, 10, 13, SCARF);
        rect(grid, 10, 14, 10, 15, SCARF);
      } else {
        rect(grid, 3, 12, 12, 13, SCARF);
        rect(grid, 10, 14, 11, 15, SCARF);
      }
      break;
    case 4: // pendiente
      if (!back) dot(grid, 12, 10, GOLD);
      break;
    case 5: // insignia
      if (!back && !side) rect(grid, 10, 14, 11, 15, GOLD);
      break;
    default:
      break;
  }

  if (side) {
    for (let y = 0; y < SIZE; y++) {
      for (let x = 1; x <= SIDE_FACE_LIMIT + 1; x++) {
        const cell = face[y]?.[x];
        if (cell != null && mask[y]?.[x - 1]) dot(grid, x - 1, y, cell);
      }
    }
  }

  return grid;
}

/** Tamaño del personaje de cuerpo entero, con un píxel de margen para el contorno. */
export const CHARACTER_WIDTH = SIZE + 2;
export const CHARACTER_HEIGHT = 26;

const BODY_ROWS = CHARACTER_HEIGHT - 2 - SIZE;

/** Oscurece un color `#rrggbb` (sombras de la ropa). */
function shade(color: string, factor: number): string {
  const channel = (i: number) =>
    Math.round(parseInt(color.slice(i, i + 2), 16) * factor)
      .toString(16)
      .padStart(2, "0");
  return `#${channel(1)}${channel(3)}${channel(5)}`;
}

export type CharacterPose = "standing" | "sitting";

/** Cuadro al caminar: 0 = quieto; 1 y 2 = los dos cuadros de paso. */
export type CharacterStep = 0 | 1 | 2;

/** Orientación y cuadro de paso de un personaje de pie (sentado siempre va de frente). */
export interface CharacterView {
  facing?: CharacterFacing;
  step?: CharacterStep;
}

const CHAIR = "#a86a3a";
const CHAIR_DARK = "#7a4a26";

/**
 * Personaje de cuerpo entero (18×26) para las escenas: el mismo busto del avatar, sin fondo,
 * sobre un cuerpo pequeño cuya ropa toma el color de fondo del avatar, y todo con contorno
 * oscuro. Sentado, va en una silla de madera vista de frente (respaldo a los lados, piernas
 * dobladas). Sprite original dibujado por código, como el resto del catálogo.
 */
export function renderCharacter(
  spec: AvatarSpec,
  pose: CharacterPose = "standing",
  view: CharacterView = {},
): Grid {
  const facing = pose === "sitting" ? "down" : (view.facing ?? "down");
  const step = pose === "sitting" ? 0 : (view.step ?? 0);
  const side = facing === "left" || facing === "right";
  const shirt = BACKGROUNDS[spec.background]?.color ?? "#2a2a52";
  const skin = SKINS[spec.skin]?.color ?? "#e8b48a";
  const robot = spec.head >= 2;
  const fold = shade(shirt, 0.7);
  const legs = robot ? "#7a8499" : "#3a3a5c";
  const shoes = robot ? GRILL : "#5a3a22";
  const body: Grid = Array.from({ length: BODY_ROWS }, () =>
    Array<string | null>(SIZE).fill(null),
  );
  if (side) {
    // De lado: tronco estrecho y un brazo por delante.
    rect(body, 5, 0, 10, 2, shirt);
    rect(body, 7, 0, 8, 1, fold);
    rect(body, 7, 2, 8, 2, skin);
  } else {
    // Torso y brazos; el pliegue separa los brazos del tronco.
    rect(body, 2, 0, 13, 1, shirt);
    rect(body, 4, 2, 11, 2, shirt);
    rect(body, 4, 0, 4, 2, fold);
    rect(body, 11, 0, 11, 2, fold);
    // Manos.
    rect(body, 2, 2, 3, 2, skin);
    rect(body, 12, 2, 13, 2, skin);
  }
  const bust = drawBust(spec, null, shirt, side ? "left" : facing);
  if (pose === "sitting") {
    // Asiento a los lados de los muslos, pies colgando y patas de la silla.
    rect(body, 2, 3, 13, 4, CHAIR);
    rect(body, 4, 3, 11, 4, legs);
    rect(body, 7, 3, 8, 4, shade(legs, 0.6));
    rect(body, 4, 5, 7, 5, shoes);
    rect(body, 8, 5, 11, 5, shoes);
    rect(body, 2, 5, 3, 7, CHAIR_DARK);
    rect(body, 12, 5, 13, 7, CHAIR_DARK);
    // Postes del respaldo, solo donde no hay personaje.
    for (let y = 9; y < SIZE + 3; y++) {
      const row = y < SIZE ? bust[y] : body[y - SIZE];
      if (!row) continue;
      for (const x of [1, 14]) row[x] ??= y === 9 ? CHAIR_DARK : CHAIR;
    }
  } else if (side) {
    rect(body, 5, 3, 10, 3, shade(legs, 0.6));
    if (step === 1) {
      // Zancada: una pierna delante y otra detrás.
      rect(body, 5, 4, 10, 4, legs);
      rect(body, 4, 5, 6, 6, legs);
      rect(body, 9, 5, 11, 6, legs);
      rect(body, 3, 7, 6, 7, shoes);
      rect(body, 8, 7, 11, 7, shoes);
    } else {
      rect(body, 6, 4, 9, 6, legs);
      rect(body, 5, 7, 9, 7, shoes);
    }
  } else {
    // Cinturón, piernas y calzado; al dar un paso, una pierna se levanta un píxel.
    const lift = (leg: 1 | 2) => (step === leg ? 1 : 0);
    rect(body, 4, 3, 11, 3, shade(legs, 0.6));
    rect(body, 4, 4, 7, 6 - lift(1), legs);
    rect(body, 8, 4, 11, 6 - lift(2), legs);
    rect(body, 7, 5, 7, 6 - lift(1), shade(legs, 0.6));
    rect(body, 8, 5, 8, 6 - lift(2), shade(legs, 0.6));
    rect(body, 3, 7 - lift(1), 7, 7 - lift(1), shoes);
    rect(body, 8, 7 - lift(2), 12, 7 - lift(2), shoes);
  }

  const drawn = [...bust, ...body];
  // Mirando a la derecha es el mismo dibujo reflejado.
  const inner =
    facing === "right" ? drawn.map((row) => [...row].reverse()) : drawn;
  const out: Grid = Array.from({ length: CHARACTER_HEIGHT }, () =>
    Array<string | null>(CHARACTER_WIDTH).fill(null),
  );
  const at = (x: number, y: number) => inner[y]?.[x] ?? null;
  // El contorno rodea lo que tiene color; la cabeza ya trae el suyo y no se engrosa.
  const solid = (x: number, y: number) => {
    const cell = at(x, y);
    return cell !== null && cell !== INK;
  };
  for (let y = -1; y <= inner.length; y++) {
    for (let x = -1; x <= SIZE; x++) {
      const own = at(x, y);
      const row = out[y + 1];
      if (!row) continue;
      if (own !== null) row[x + 1] = own;
      else if (
        solid(x - 1, y) ||
        solid(x + 1, y) ||
        solid(x, y - 1) ||
        solid(x, y + 1)
      )
        row[x + 1] = INK;
    }
  }
  return out;
}

/** Forma de la silueta genérica: no corresponde al avatar de ningún agente del Equipo. */
const GENERIC_SPEC: AvatarSpec = {
  head: 0,
  skin: 0,
  eyes: 0,
  mouth: 1,
  hair: 0,
  hairColor: 0,
  accessory: 0,
  background: 0,
};

export interface PixelRun {
  x: number;
  y: number;
  w: number;
  color: string;
}

/**
 * El personaje como tramos horizontales de un color (un `rect` de SVG por tramo). Sin `spec`
 * es la silueta genérica: solo la forma, con contorno y un relleno `currentColor`.
 */
export function characterRuns(
  spec: AvatarSpec | null,
  pose: CharacterPose = "standing",
  view: CharacterView = {},
): PixelRun[] {
  const tone = (cell: string | null | undefined) =>
    cell == null || spec !== null
      ? (cell ?? null)
      : cell === INK
        ? INK
        : "currentColor";
  const out: PixelRun[] = [];
  renderCharacter(spec ?? GENERIC_SPEC, pose, view).forEach((row, y) => {
    let x = 0;
    while (x < row.length) {
      const color = tone(row[x]);
      let end = x;
      while (end + 1 < row.length && tone(row[end + 1]) === color) end++;
      if (color) out.push({ x, y, w: end - x + 1, color });
      x = end + 1;
    }
  });
  return out;
}

/** Descripción textual para lectores de pantalla. */
export function describeAvatar(spec: AvatarSpec): string {
  const parts = [
    `cabeza ${HEADS[spec.head]?.toLowerCase() ?? ""}`,
    `ojos ${EYES[spec.eyes]?.toLowerCase() ?? ""}`,
  ];
  if (spec.hair > 0) parts.push(HAIRS[spec.hair]?.toLowerCase() ?? "");
  if (spec.accessory > 0)
    parts.push(ACCESSORIES[spec.accessory]?.toLowerCase() ?? "");
  return parts.join(", ");
}
