import { getUserProfile } from "../../shared/ipc/commands";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { CharacterPixels } from "./CharacterSprite";
import type { CharacterFacing, CharacterStep } from "./avatarCatalog";

/** Tiempo por paso al caminar hacia un clic. */
export const STEP_MS = 110;
/** Lo que dura a la vista el cuadro de paso de un movimiento con las flechas. */
export const KEY_STEP_MS = 160;

export function prefersReducedMotion(): boolean {
  return (
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

/** Hacia dónde mira al dar un paso en esa dirección. */
export function facingOf(dx: number, dy: number): CharacterFacing {
  if (dx < 0) return "left";
  if (dx > 0) return "right";
  return dy < 0 ? "up" : "down";
}

/** Alterna los dos cuadros de paso. */
export const nextStep = (step: CharacterStep): CharacterStep =>
  step === 1 ? 2 : 1;

/**
 * El personaje de la persona, con el avatar de su perfil (Equipo), para dibujarlo dentro de
 * un SVG de escena (mesa, edificio). Sin perfil leído no se dibuja a nadie: nunca un avatar
 * inventado. Nunca representa el estado de un agente.
 */
export function PlayerCharacter({
  className,
  x,
  y,
  scale,
  facing,
  step,
}: {
  className: string;
  x: number;
  y: number;
  scale: number;
  facing: CharacterFacing;
  step: CharacterStep;
}) {
  const profile = useIpcResource(getUserProfile);
  if (profile.state.status !== "ready") return null;
  return (
    <g
      className={className}
      data-facing={facing}
      data-step={step}
      transform={`translate(${String(x)} ${String(y)}) scale(${String(scale)})`}
    >
      <CharacterPixels
        spec={profile.state.data.avatar}
        facing={facing}
        step={step}
      />
    </g>
  );
}
