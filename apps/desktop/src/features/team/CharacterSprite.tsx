import { useMemo } from "react";
import type { AvatarSpec } from "../../contracts/generated/AvatarSpec";
import {
  CHARACTER_HEIGHT,
  CHARACTER_WIDTH,
  type CharacterFacing,
  type CharacterPose,
  type CharacterStep,
  characterRuns,
} from "./avatarCatalog";

interface Props {
  /** Avatar del agente del Equipo; `null` = silueta genérica, sin identidad. */
  spec: AvatarSpec | null;
  /** Píxeles de pantalla por píxel del dibujo. */
  scale?: number;
  /** Sentado en una silla (mesa) o de pie. */
  pose?: CharacterPose;
  /** Hacia dónde mira (solo de pie). */
  facing?: CharacterFacing;
  /** Cuadro de paso al caminar (solo de pie); 0 = quieto. */
  step?: CharacterStep;
}

/**
 * Personaje de cuerpo entero para las escenas (mesa, edificio). Siempre decorativo: quien lo
 * usa pone el nombre al lado como texto. Sin `spec` dibuja una silueta de un solo tono.
 */
export function CharacterSprite({ spec, scale = 4, pose = "standing" }: Props) {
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
      <CharacterPixels spec={spec} pose={pose} />
    </svg>
  );
}

/** Los píxeles del personaje (con su sombra) para dibujarlos dentro de un SVG propio. */
export function CharacterPixels({
  spec,
  pose = "standing",
  facing = "down",
  step = 0,
}: Pick<Props, "spec" | "pose" | "facing" | "step">) {
  const runs = useMemo(
    () => characterRuns(spec, pose, { facing, step }),
    [spec, pose, facing, step],
  );
  return (
    <>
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
    </>
  );
}
