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
import { getUserProfile } from "../../shared/ipc/commands";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { CharacterPixels } from "../team/CharacterSprite";
import {
  CHARACTER_HEIGHT,
  CHARACTER_WIDTH,
  type CharacterFacing,
  type CharacterStep,
} from "../team/avatarCatalog";
import {
  type Rect,
  type RoomGrid,
  type Tile,
  TILE,
  buildGrid,
  findPath,
  isFree,
  nearestFree,
} from "./roomGrid";

/** Borde de la sala y alto de la pared: el suelo empieza ahí (ver `.mesa__seats` en CSS). */
const ROOM_BORDER = 4;
const WALL_HEIGHT = 52;
/** Píxeles de pantalla por píxel del personaje de la persona. */
const PLAYER_SCALE = 2;
/** Tiempo por baldosa al caminar hacia un clic. */
const STEP_MS = 110;

/** Lo que dura a la vista el cuadro de paso de un movimiento con las flechas. */
const KEY_STEP_MS = 160;
/** Salas recordadas en la sesión (ver `rememberedTiles`). */
const MAX_REMEMBERED_ROOMS = 200;

/**
 * Última baldosa del personaje en cada sala, mientras dure la sesión de la app (HU-044): es
 * estado de la vista, nunca se guarda en la base. La clave la da quien monta la sala.
 */
const rememberedTiles = new Map<string, Tile>();

function remember(roomKey: string, tile: Tile) {
  rememberedTiles.delete(roomKey);
  rememberedTiles.set(roomKey, tile);
  if (rememberedTiles.size > MAX_REMEMBERED_ROOMS) {
    const oldest = rememberedTiles.keys().next();
    if (!oldest.done) rememberedTiles.delete(oldest.value);
  }
}

/** Hacia dónde mira al ir de una baldosa a la contigua. */
function facingOf(dx: number, dy: number): CharacterFacing {
  if (dx < 0) return "left";
  if (dx > 0) return "right";
  return dy < 0 ? "up" : "down";
}

const nextStep = (step: CharacterStep): CharacterStep => (step === 1 ? 2 : 1);

const ARROWS: Record<string, readonly [number, number]> = {
  ArrowUp: [0, -1],
  ArrowDown: [0, 1],
  ArrowLeft: [-1, 0],
  ArrowRight: [1, 0],
};

interface Neighbour {
  button: HTMLButtonElement;
  name: string;
}

interface Layout {
  width: number;
  height: number;
  /** Origen del suelo dentro de la sala. */
  originX: number;
  originY: number;
  grid: RoomGrid;
  /** Personajes con los que se puede hablar y su sitio, en píxeles del suelo. */
  seats: { button: HTMLButtonElement; rect: Rect }[];
}

function prefersReducedMotion(): boolean {
  return (
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

/** Mide la sala: suelo, obstáculos (mesa, personajes, textos) y con quién se puede hablar. */
function measure(room: HTMLElement): Layout | null {
  const list = room.querySelector<HTMLElement>(".mesa__seats");
  if (list === null) return null;
  const box = list.getBoundingClientRect();
  const originX = ROOM_BORDER;
  const originY = ROOM_BORDER + WALL_HEIGHT;
  const relative = (el: Element): Rect => {
    const r = el.getBoundingClientRect();
    return {
      left: r.left - box.left - originX,
      top: r.top - box.top - originY,
      right: r.right - box.left - originX,
      bottom: r.bottom - box.top - originY,
    };
  };
  const obstacles: Rect[] = [];
  const seats: Layout["seats"] = [];
  for (const item of Array.from(list.children)) {
    if (item.classList.contains("mesa__table")) {
      obstacles.push(relative(item));
      continue;
    }
    for (const part of Array.from(item.children)) {
      // El hueco del globo solo estorba si hay globo.
      const target =
        part.classList.contains("mesa__bubble-slot") &&
        part.firstElementChild !== null
          ? part.firstElementChild
          : part;
      if (target.classList.contains("mesa__bubble-slot")) continue;
      const rect = relative(target);
      obstacles.push(rect);
      if (part instanceof HTMLButtonElement) seats.push({ button: part, rect });
    }
  }
  const grid = buildGrid(
    list.clientWidth,
    list.clientHeight - WALL_HEIGHT,
    obstacles,
  );
  return {
    width: box.width,
    height: box.height,
    originX,
    originY,
    grid,
    seats,
  };
}

/** Misma sala: mismas medidas, mismas baldosas y los mismos personajes en el mismo sitio. */
function same(a: Layout | null, b: Layout | null): boolean {
  if (a === null || b === null) return a === b;
  return (
    a.width === b.width &&
    a.height === b.height &&
    a.grid.cols === b.grid.cols &&
    a.grid.blocked.join() === b.grid.blocked.join() &&
    a.seats.length === b.seats.length &&
    a.seats.every(
      (seat, i) =>
        seat.button === b.seats[i]?.button &&
        seat.rect.left === b.seats[i].rect.left &&
        seat.rect.top === b.seats[i].rect.top,
    )
  );
}

/** Personaje sentado junto a la baldosa (a una baldosa de distancia como mucho). */
function neighbourOf(layout: Layout, tile: Tile): Neighbour | null {
  const left = (tile.col - 1) * TILE;
  const right = (tile.col + 2) * TILE;
  const top = (tile.row - 1) * TILE;
  const bottom = (tile.row + 2) * TILE;
  for (const seat of layout.seats) {
    const { rect } = seat;
    if (
      rect.left < right &&
      rect.right > left &&
      rect.top < bottom &&
      rect.bottom > top
    ) {
      const label = seat.button.getAttribute("aria-label") ?? "";
      return {
        button: seat.button,
        name: label.replace(/^Ver conversación de /, ""),
      };
    }
  }
  return null;
}

/**
 * Sala por la que la persona mueve su propio personaje (HU-042): con las flechas (con la sala
 * enfocada) o haciendo clic en una baldosa. Junto a un agente, Intro abre su conversación (el
 * mismo botón del personaje). Es una capa añadida: no cambia el orden de tabulación ni los
 * controles de la mesa, y sin medidas (pruebas sin maquetación) no dibuja nada. El personaje
 * mira hacia donde se mueve y alterna dos cuadros de paso (HU-044); con `roomKey`, la sala
 * recuerda su baldosa durante la sesión.
 */
export function WalkableRoom({
  children,
  roomKey,
}: {
  children: ReactNode;
  /** Identifica la sala para recordar la posición (p. ej. el id de la historia). */
  roomKey?: string;
}) {
  const id = useId();
  const room = useRef<HTMLDivElement>(null);
  const [layout, setLayout] = useState<Layout | null>(null);
  const [tile, setTile] = useState<Tile | null>(() =>
    roomKey === undefined ? null : (rememberedTiles.get(roomKey) ?? null),
  );
  const [path, setPath] = useState<Tile[]>([]);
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
    if (room.current === null) return;
    const next = measure(room.current);
    // Solo se guarda si cambió algo: los avisos llegan también por cambios propios.
    setLayout((current) => (same(current, next) ? current : next));
  }, []);
  // Se mide al montar y cada vez que la sala cambia de tamaño o de contenido (asientos que
  // llegan, globos que aparecen, textos que cambian).
  useLayoutEffect(() => {
    remeasure();
    const element = room.current;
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

  const grid = layout?.grid ?? null;
  const usable = grid !== null && grid.cols > 0 && grid.rows > 0;
  // Sitio actual: el elegido si sigue libre; si no (o al entrar), el más cercano a la puerta.
  const position =
    grid === null || !usable
      ? null
      : tile !== null && isFree(grid, tile.col, tile.row)
        ? tile
        : nearestFree(
            grid,
            tile?.col ?? Math.floor(grid.cols / 2),
            tile?.row ?? grid.rows - 1,
          );

  const col = position?.col ?? null;
  const row = position?.row ?? null;
  // La sala recuerda dónde quedó el personaje (solo en esta sesión).
  useEffect(() => {
    if (roomKey !== undefined && col !== null && row !== null)
      remember(roomKey, { col, row });
  }, [roomKey, col, row]);

  // Camina una baldosa cada `STEP_MS` hacia donde se hizo clic, mirando hacia donde va y
  // alternando los dos cuadros de paso; al llegar se queda quieto.
  useEffect(() => {
    if (path.length === 0) return;
    const timer = setTimeout(() => {
      const [next, ...rest] = path;
      if (next === undefined || grid === null) return;
      if (isFree(grid, next.col, next.row)) {
        if (col !== null && row !== null)
          setFacing(facingOf(next.col - col, next.row - row));
        setStep(rest.length === 0 ? 0 : nextStep);
        setTile(next);
        setPath(rest);
      } else {
        setStep(0);
        setPath([]);
      }
    }, STEP_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [path, grid, col, row]);

  const neighbour =
    layout !== null && position !== null && path.length === 0
      ? neighbourOf(layout, position)
      : null;

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    // Solo con la sala enfocada: dentro de un botón o un globo, las teclas son suyas.
    if (event.target !== event.currentTarget) return;
    if (grid === null || position === null) return;
    const move = ARROWS[event.key];
    if (move !== undefined) {
      event.preventDefault();
      setPath([]);
      // Mira hacia donde se le pide aunque no pueda pasar.
      setFacing(facingOf(move[0], move[1]));
      if (stepReset.current !== null) clearTimeout(stepReset.current);
      const next = { col: position.col + move[0], row: position.row + move[1] };
      if (isFree(grid, next.col, next.row)) {
        setTile(next);
        if (!prefersReducedMotion()) {
          // Un cuadro de paso por pulsación; al soltar, vuelve a estar quieto.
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
    if ((event.key === "Enter" || event.key === " ") && neighbour !== null) {
      event.preventDefault();
      neighbour.button.click();
    }
  };

  const onClick = (event: MouseEvent<HTMLDivElement>) => {
    if (layout === null || grid === null || position === null) return;
    // Un clic en un personaje, un globo o un texto es de ese control, no del suelo.
    if (
      event.target instanceof Element &&
      event.target.closest("button, [role='tooltip'], a") !== null
    )
      return;
    // La sala toma el foco: después del clic, las flechas siguen moviendo al personaje.
    event.currentTarget.focus();
    const box = event.currentTarget.getBoundingClientRect();
    const target = {
      col: Math.floor((event.clientX - box.left - layout.originX) / TILE),
      row: Math.floor((event.clientY - box.top - layout.originY) / TILE),
    };
    if (target.row < 0 || target.col < 0) return;
    const route = findPath(grid, position, target);
    if (stepReset.current !== null) clearTimeout(stepReset.current);
    if (prefersReducedMotion()) {
      // Sin animación: aparece en el destino, mirando hacia donde habría llegado.
      setPath([]);
      setStep(0);
      const last = route.at(-1);
      if (last !== undefined) {
        const before = route.at(-2) ?? position;
        setFacing(facingOf(last.col - before.col, last.row - before.row));
        setTile(last);
      }
    } else {
      if (route.length > 0) setStep(1);
      setPath(route);
    }
  };

  return (
    <>
      <div
        ref={room}
        className="mesa__room"
        role="group"
        aria-label="Sala de la mesa"
        aria-describedby={usable ? `${id}-help` : undefined}
        // Solo es un destino de tabulación si hay suelo por el que moverse.
        tabIndex={usable ? 0 : undefined}
        onKeyDown={onKeyDown}
        onClick={onClick}
      >
        {children}
        {layout !== null && position !== null && (
          <svg
            className={`mesa__walker${path.length > 0 ? " mesa__walker--moving" : ""}`}
            width={layout.width}
            height={layout.height}
            viewBox={`0 0 ${String(layout.width)} ${String(layout.height)}`}
            shapeRendering="crispEdges"
            aria-hidden="true"
          >
            {path.length > 0 && (
              <rect
                className="mesa__walker-target"
                x={layout.originX + (path.at(-1)?.col ?? 0) * TILE + 4}
                y={layout.originY + (path.at(-1)?.row ?? 0) * TILE + 4}
                width={TILE - 8}
                height={TILE - 8}
              />
            )}
            <Player
              x={
                layout.originX +
                position.col * TILE +
                (TILE - CHARACTER_WIDTH * PLAYER_SCALE) / 2
              }
              y={
                layout.originY +
                (position.row + 1) * TILE -
                CHARACTER_HEIGHT * PLAYER_SCALE
              }
              facing={facing}
              step={step}
            />
          </svg>
        )}
      </div>
      {usable && (
        <p id={`${id}-help`} className="field__hint">
          Tu personaje: con la sala enfocada, muévelo con las flechas; o haz
          clic en una baldosa. Junto a un agente, Intro abre su conversación.
        </p>
      )}
      <p className="mesa__near" role="status">
        {neighbour !== null &&
          `Estás junto a ${neighbour.name}: pulsa Intro para ver su conversación.`}
      </p>
    </>
  );
}

/** El personaje de la persona, con el avatar de su perfil (Equipo). */
function Player({
  x,
  y,
  facing,
  step,
}: {
  x: number;
  y: number;
  facing: CharacterFacing;
  step: CharacterStep;
}) {
  const profile = useIpcResource(getUserProfile);
  // Sin perfil leído no se dibuja a nadie: nunca un avatar inventado.
  if (profile.state.status !== "ready") return null;
  return (
    <g
      className="mesa__player"
      data-facing={facing}
      data-step={step}
      transform={`translate(${String(x)} ${String(y)}) scale(${String(PLAYER_SCALE)})`}
    >
      <CharacterPixels
        spec={profile.state.data.avatar}
        facing={facing}
        step={step}
      />
    </g>
  );
}
