import { useMemo } from "react";
import type { AvatarSpec } from "../../contracts/generated/AvatarSpec";
import {
  CHARACTER_HEIGHT,
  CHARACTER_WIDTH,
  renderCharacter,
} from "./avatarCatalog";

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

const OUTLINE = "#14142b";

interface Props {
  /** Avatar del agente del Equipo; `null` = silueta genérica, sin identidad. */
  spec: AvatarSpec | null;
  /** Píxeles de pantalla por píxel del dibujo. */
  scale?: number;
}

/**
 * Personaje de cuerpo entero para las escenas (mesa). Siempre decorativo: quien lo usa pone el
 * nombre al lado como texto. Sin `spec` dibuja una silueta de un solo tono.
 */
export function CharacterSprite({ spec, scale = 4 }: Props) {
  const runs = useMemo(() => {
    const out: { x: number; y: number; w: number; color: string }[] = [];
    renderCharacter(spec ?? GENERIC_SPEC).forEach((row, y) => {
      let x = 0;
      while (x < row.length) {
        const cell = row[x];
        // La silueta genérica solo conserva la forma: contorno y un relleno uniforme.
        const color =
          cell == null || spec !== null
            ? cell
            : cell === OUTLINE
              ? OUTLINE
              : "currentColor";
        let end = x;
        while (end + 1 < row.length) {
          const next = row[end + 1];
          const nextColor =
            next == null || spec !== null
              ? next
              : next === OUTLINE
                ? OUTLINE
                : "currentColor";
          if (nextColor !== color) break;
          end++;
        }
        if (color) out.push({ x, y, w: end - x + 1, color });
        x = end + 1;
      }
    });
    return out;
  }, [spec]);

  return (
    <svg
      className={`character-sprite${spec === null ? " character-sprite--generic" : ""}`}
      width={CHARACTER_WIDTH * scale}
      height={(CHARACTER_HEIGHT + 1) * scale}
      viewBox={`0 0 ${String(CHARACTER_WIDTH)} ${String(CHARACTER_HEIGHT + 1)}`}
      shapeRendering="crispEdges"
      aria-hidden="true"
      {...(spec === null ? { "data-testid": "generic-figure" } : {})}
    >
      {/* Sombra en el suelo. */}
      <rect
        className="character-sprite__shadow"
        x={3}
        y={CHARACTER_HEIGHT - 1}
        width={CHARACTER_WIDTH - 6}
        height={2}
      />
      {runs.map((run) => (
        <rect
          key={`${String(run.x)}-${String(run.y)}`}
          x={run.x}
          y={run.y}
          width={run.w}
          height={1}
          fill={run.color}
        />
      ))}
    </svg>
  );
}
