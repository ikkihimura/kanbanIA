import {
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import {
  CHARACTER_HEIGHT,
  CHARACTER_WIDTH,
  type CharacterFacing,
  type CharacterStep,
} from "../team/avatarCatalog";
import {
  KEY_STEP_MS,
  PlayerCharacter,
  STEP_MS,
  facingOf,
  nextStep,
  prefersReducedMotion,
} from "../team/PlayerCharacter";
import {
  DOOR_SLOT,
  SLOT,
  type WalkSpot,
  clampSpot,
  moveSpot,
  stairSlot,
  walkPath,
} from "./buildingWalk";

/** Píxeles de pantalla por píxel del personaje de la persona. */
const PLAYER_SCALE = 2;
/** Separación entre los pies y el borde inferior del pasillo. */
const FEET_MARGIN = 4;

const ARROWS: Record<string, readonly [number, number]> = {
  ArrowUp: [0, -1],
  ArrowDown: [0, 1],
  ArrowLeft: [-1, 0],
  ArrowRight: [1, 0],
};

interface RoomDoor {
  button: HTMLButtonElement;
  left: number;
  right: number;
  bottom: number;
  label: string;
}

interface FloorLayout {
  projectId: string;
  name: string;
  /** Pasillo de la planta, en píxeles del recorrido. */
  left: number;
  top: number;
  bottom: number;
  enter: HTMLButtonElement | null;
  rooms: RoomDoor[];
}

interface Layout {
  width: number;
  height: number;
  slots: number;
  floors: FloorLayout[];
}

/** Dónde está la persona: la planta se recuerda por proyecto, porque las plantas se reordenan. */
interface Place {
  projectId: string | null;
  slot: number | null;
}

/** Último sitio del personaje en el edificio durante la sesión de la app; nunca en la base. */
let remembered: Place = { projectId: null, slot: null };

/** Olvida el sitio recordado (para las pruebas: cada una entra por el portal). */
export function forgetBuildingPlace() {
  remembered = { projectId: null, slot: null };
}

/** Mide los pasillos y lo que hay ante ellos (puerta de la planta y habitaciones). */
function measure(walk: HTMLElement): Layout | null {
  const box = walk.getBoundingClientRect();
  const floors: FloorLayout[] = [];
  let slots = Number.POSITIVE_INFINITY;
  for (const item of Array.from(
    walk.querySelectorAll<HTMLElement>("li.floor"),
  )) {
    const corridor = item.querySelector(".floor__corridor");
    const projectId = item.dataset.project;
    if (corridor === null || projectId === undefined) continue;
    const rect = corridor.getBoundingClientRect();
    slots = Math.min(slots, Math.floor(rect.width / SLOT));
    floors.push({
      projectId,
      name: item.querySelector(".floor__name")?.textContent ?? "",
      left: rect.left - box.left,
      top: rect.top - box.top,
      bottom: rect.bottom - box.top,
      enter: item.querySelector<HTMLButtonElement>("button.floor__enter"),
      rooms: Array.from(
        item.querySelectorAll<HTMLButtonElement>("button.room"),
      ).map((button) => {
        const r = button.getBoundingClientRect();
        return {
          button,
          left: r.left - box.left,
          right: r.right - box.left,
          bottom: r.bottom - box.top,
          label: button.querySelector(".room__story")?.textContent ?? "",
        };
      }),
    });
  }
  // Hace falta sitio al menos para la puerta y la escalera.
  if (floors.length === 0 || slots < 2 || !Number.isFinite(slots)) return null;
  return { width: box.width, height: box.height, slots, floors };
}

function same(a: Layout | null, b: Layout | null): boolean {
  if (a === null || b === null) return a === b;
  return (
    a.width === b.width &&
    a.height === b.height &&
    a.slots === b.slots &&
    a.floors.length === b.floors.length &&
    a.floors.every((floor, i) => {
      const other = b.floors[i];
      if (other === undefined) return false;
      return (
        floor.projectId === other.projectId &&
        floor.name === other.name &&
        floor.left === other.left &&
        floor.bottom === other.bottom &&
        floor.enter === other.enter &&
        floor.rooms.length === other.rooms.length &&
        floor.rooms.every(
          (room, j) =>
            room.button === other.rooms[j]?.button &&
            room.left === other.rooms[j].left &&
            room.right === other.rooms[j].right &&
            room.label === other.rooms[j].label,
        )
      );
    })
  );
}

interface Near {
  button: HTMLButtonElement | null;
  text: string;
}

/** Lo que la persona tiene delante: la puerta de la planta, una habitación o la escalera. */
function nearOf(layout: Layout, spot: WalkSpot): Near | null {
  const floor = layout.floors[spot.floor];
  if (floor === undefined) return null;
  if (spot.slot === DOOR_SLOT && floor.enter !== null)
    return {
      button: floor.enter,
      text: `Estás en la puerta de ${floor.name}: pulsa Intro para entrar.`,
    };
  const centre = floor.left + spot.slot * SLOT + SLOT / 2;
  // Con varias filas de habitaciones, la más cercana al pasillo.
  const room = floor.rooms
    .filter((r) => r.left <= centre && centre <= r.right)
    .sort((a, b) => b.bottom - a.bottom)[0];
  if (room !== undefined)
    return {
      button: room.button,
      text: `Estás ante ${room.label}: pulsa Intro para abrir su mesa.`,
    };
  if (spot.slot === stairSlot(layout.slots) && layout.floors.length > 1)
    return {
      button: null,
      text: "Estás en la escalera: sube o baja con las flechas.",
    };
  return null;
}

/**
 * Recorrido del edificio (HU-045): la persona mueve su personaje por el pasillo de cada
 * planta (flechas a los lados, o un clic en una planta) y cambia de planta por la escalera
 * del final del pasillo. Ante la puerta de la planta o una habitación, Intro pulsa su botón.
 * Es una capa añadida: no cambia los controles del edificio, y sin medidas (pruebas sin
 * maquetación) no dibuja nada.
 */
export function WalkableBuilding({ children }: { children: ReactNode }) {
  const id = useId();
  const walk = useRef<HTMLDivElement>(null);
  const [layout, setLayout] = useState<Layout | null>(null);
  const [place, setPlace] = useState<Place>(remembered);
  const [path, setPath] = useState<WalkSpot[]>([]);
  const [facing, setFacing] = useState<CharacterFacing>("down");
  const [step, setStep] = useState<CharacterStep>(0);
  const stepReset = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(
    () => () => {
      if (stepReset.current !== null) clearTimeout(stepReset.current);
    },
    [],
  );

  const remeasure = useCallback(() => {
    if (walk.current === null) return;
    const next = measure(walk.current);
    setLayout((current) => (same(current, next) ? current : next));
  }, []);
  useLayoutEffect(() => {
    remeasure();
    const element = walk.current;
    if (element === null) return;
    const resize =
      typeof ResizeObserver === "undefined"
        ? null
        : new ResizeObserver(remeasure);
    resize?.observe(element);
    const mutation = new MutationObserver(remeasure);
    mutation.observe(element, {
      childList: true,
      subtree: true,
      characterData: true,
    });
    return () => {
      resize?.disconnect();
      mutation.disconnect();
    };
  }, [remeasure]);

  // Sitio actual: la planta del proyecto recordado si sigue en el edificio; si no (o al
  // entrar), el portal: la planta baja, en mitad del pasillo.
  let spot: WalkSpot | null = null;
  if (layout !== null) {
    const index = layout.floors.findIndex(
      (f) => f.projectId === place.projectId,
    );
    spot = clampSpot(
      {
        floor: index === -1 ? layout.floors.length - 1 : index,
        slot: place.slot ?? Math.floor(layout.slots / 2),
      },
      layout.floors.length,
      layout.slots,
    );
  }
  const floorIndex = spot?.floor ?? null;
  const slot = spot?.slot ?? null;

  const goTo = useCallback(
    (next: WalkSpot) => {
      const projectId = layout?.floors[next.floor]?.projectId;
      if (projectId === undefined) return;
      remembered = { projectId, slot: next.slot };
      setPlace(remembered);
    },
    [layout],
  );

  // Camina un tramo (o una planta, por la escalera) cada `STEP_MS` hacia donde se hizo clic.
  useEffect(() => {
    if (path.length === 0) return;
    const timer = setTimeout(() => {
      const [next, ...rest] = path;
      if (next === undefined || layout === null) return;
      if (next.floor < layout.floors.length && next.slot < layout.slots) {
        if (floorIndex !== null && slot !== null)
          setFacing(facingOf(next.slot - slot, next.floor - floorIndex));
        setStep(rest.length === 0 ? 0 : nextStep);
        goTo(next);
        setPath(rest);
      } else {
        // El edificio cambió mientras caminaba: se queda donde está.
        setStep(0);
        setPath([]);
      }
    }, STEP_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [path, layout, floorIndex, slot, goTo]);

  const near =
    layout !== null && spot !== null && path.length === 0
      ? nearOf(layout, spot)
      : null;

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    // Solo con el recorrido enfocado: dentro de un botón, las teclas son suyas.
    if (event.target !== event.currentTarget) return;
    if (layout === null || spot === null) return;
    const move = ARROWS[event.key];
    if (move !== undefined) {
      event.preventDefault();
      setPath([]);
      setFacing(facingOf(move[0], move[1]));
      if (stepReset.current !== null) clearTimeout(stepReset.current);
      const next = moveSpot(
        spot,
        move[0],
        move[1],
        layout.floors.length,
        layout.slots,
      );
      if (next !== spot) {
        goTo(next);
        if (!prefersReducedMotion()) {
          setStep(nextStep);
          stepReset.current = setTimeout(() => {
            setStep(0);
          }, KEY_STEP_MS);
          return;
        }
      }
      setStep(0);
      return;
    }
    if (
      (event.key === "Enter" || event.key === " ") &&
      near !== null &&
      near.button !== null
    ) {
      event.preventDefault();
      near.button.click();
    }
  };

  const onClick = (event: MouseEvent<HTMLDivElement>) => {
    if (layout === null || spot === null) return;
    if (!(event.target instanceof Element)) return;
    // Un clic en una habitación o en la placa de la planta es de ese control.
    if (event.target.closest("button, a") !== null) return;
    const item = event.target.closest<HTMLElement>("li.floor");
    const floor = layout.floors.findIndex(
      (f) => f.projectId === item?.dataset.project,
    );
    const target = layout.floors[floor];
    if (target === undefined) return;
    event.currentTarget.focus();
    const box = event.currentTarget.getBoundingClientRect();
    const route = walkPath(
      spot,
      {
        floor,
        slot: Math.floor((event.clientX - box.left - target.left) / SLOT),
      },
      layout.floors.length,
      layout.slots,
    );
    if (stepReset.current !== null) clearTimeout(stepReset.current);
    if (prefersReducedMotion()) {
      // Sin animación: aparece en el destino, mirando hacia donde habría llegado.
      setPath([]);
      setStep(0);
      const last = route.at(-1);
      if (last !== undefined) {
        const before = route.at(-2) ?? spot;
        setFacing(facingOf(last.slot - before.slot, last.floor - before.floor));
        goTo(last);
      }
    } else {
      if (route.length > 0) setStep(1);
      setPath(route);
    }
  };

  const here = spot === null ? undefined : layout?.floors[spot.floor];
  const several = (layout?.floors.length ?? 0) > 1;

  return (
    <>
      <div
        ref={walk}
        className="building__walk"
        role="group"
        aria-label="Recorrido del edificio"
        aria-describedby={layout !== null ? `${id}-help` : undefined}
        // Solo es un destino de tabulación si hay pasillo por el que moverse.
        tabIndex={layout !== null ? 0 : undefined}
        onKeyDown={onKeyDown}
        onClick={onClick}
      >
        {children}
        {layout !== null && spot !== null && here !== undefined && (
          <svg
            className="building__walker"
            width={layout.width}
            height={layout.height}
            viewBox={`0 0 ${String(layout.width)} ${String(layout.height)}`}
            shapeRendering="crispEdges"
            aria-hidden="true"
          >
            {layout.floors.map((floor) => (
              <g key={floor.projectId}>
                {/* Puerta de la planta, en el primer tramo. */}
                <rect
                  className="building__walk-door"
                  x={floor.left + 4}
                  y={floor.bottom - FEET_MARGIN - 40}
                  width={SLOT - 8}
                  height={40}
                />
                <rect
                  className="building__walk-knob"
                  x={floor.left + SLOT - 12}
                  y={floor.bottom - FEET_MARGIN - 22}
                  width={4}
                  height={4}
                />
                {/* Escalera, en el último tramo: peldaños que suben hacia la derecha. */}
                {several &&
                  [0, 1, 2, 3].map((n) => (
                    <rect
                      key={n}
                      className="building__walk-stair"
                      x={floor.left + stairSlot(layout.slots) * SLOT + n * 8}
                      y={floor.bottom - FEET_MARGIN - (n + 1) * 10}
                      width={SLOT - n * 8}
                      height={10}
                    />
                  ))}
              </g>
            ))}
            <PlayerCharacter
              className="building__player"
              scale={PLAYER_SCALE}
              x={
                here.left +
                spot.slot * SLOT +
                (SLOT - CHARACTER_WIDTH * PLAYER_SCALE) / 2
              }
              y={here.bottom - FEET_MARGIN - CHARACTER_HEIGHT * PLAYER_SCALE}
              facing={facing}
              step={step}
            />
          </svg>
        )}
      </div>
      {layout !== null && (
        <p id={`${id}-help`} className="field__hint">
          Tu personaje: con el recorrido enfocado, camina por el pasillo con las
          flechas{several && " y cambia de planta en la escalera del final"}; o
          haz clic en una planta. Ante una puerta, Intro la abre.
        </p>
      )}
      <p className="building__near" role="status">
        {near?.text}
      </p>
    </>
  );
}
