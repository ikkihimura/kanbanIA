// Recorrido del edificio (HU-045): cada planta tiene un pasillo dividido en tramos iguales;
// el primero es la puerta de la planta y el último, la escalera que une todas las plantas.
// Modelo puro, sin DOM. Las plantas van de arriba (0) abajo, como en la pantalla.

/** Ancho de un tramo del pasillo, en píxeles. */
export const SLOT = 32;

export interface WalkSpot {
  floor: number;
  slot: number;
}

/** Tramo de la puerta de la planta. */
export const DOOR_SLOT = 0;

/** Tramo de la escalera: el último del pasillo. */
export function stairSlot(slots: number): number {
  return slots - 1;
}

/** El sitio más cercano que existe en un edificio de esas medidas. */
export function clampSpot(
  spot: WalkSpot,
  floors: number,
  slots: number,
): WalkSpot {
  return {
    floor: Math.min(Math.max(spot.floor, 0), floors - 1),
    slot: Math.min(Math.max(spot.slot, 0), slots - 1),
  };
}

/**
 * Un paso: a los lados por el pasillo; arriba o abajo solo desde la escalera. Devuelve el
 * mismo sitio si no se puede.
 */
export function moveSpot(
  spot: WalkSpot,
  dx: number,
  dy: number,
  floors: number,
  slots: number,
): WalkSpot {
  if (dx !== 0) {
    const slot = spot.slot + Math.sign(dx);
    return slot < 0 || slot >= slots ? spot : { floor: spot.floor, slot };
  }
  if (dy !== 0 && spot.slot === stairSlot(slots)) {
    const floor = spot.floor + Math.sign(dy);
    return floor < 0 || floor >= floors ? spot : { floor, slot: spot.slot };
  }
  return spot;
}

/** Pasos de un sitio a otro: por el pasillo y, si cambia de planta, por la escalera. */
export function walkPath(
  from: WalkSpot,
  to: WalkSpot,
  floors: number,
  slots: number,
): WalkSpot[] {
  const target = clampSpot(to, floors, slots);
  const path: WalkSpot[] = [];
  let { floor, slot } = clampSpot(from, floors, slots);
  const along = (goal: number) => {
    while (slot !== goal) {
      slot += Math.sign(goal - slot);
      path.push({ floor, slot });
    }
  };
  if (floor !== target.floor) {
    along(stairSlot(slots));
    while (floor !== target.floor) {
      floor += Math.sign(target.floor - floor);
      path.push({ floor, slot });
    }
  }
  along(target.slot);
  return path;
}
