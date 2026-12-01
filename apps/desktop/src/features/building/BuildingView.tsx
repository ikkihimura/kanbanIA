import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { Agent } from "../../contracts/generated/Agent";
import type { BuildingFloor } from "../../contracts/generated/BuildingFloor";
import type { FloorRun } from "../../contracts/generated/FloorRun";
import {
  describeError,
  getBuilding,
  listAgents,
  onAgentChange,
  onRunActivity,
  onRunChange,
} from "../../shared/ipc/commands";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { formatDateTime } from "../../shared/ui/format";
import { GenericFigure } from "../team/GenericFigure";
import { PixelAvatar } from "../team/PixelAvatar";

/** Respaldo de los avisos: solo mientras hay intentos en marcha y la ventana se ve. */
export const BUILDING_POLL_MS = 15_000;

/**
 * Ventana única para agrupar los avisos (`run-change`, `agent-change`, `run-activity`): el
 * primero la abre y al cerrarla se relee una vez, lleguen los que lleguen por cualquier canal.
 */
export const BUILDING_BATCH_MS = 500;

export type BuildingMode = "building" | "list";

interface Props {
  /** Dibujo del edificio o lista equivalente; lo recuerda quien monta la pantalla. */
  mode: BuildingMode;
  onModeChange: (mode: BuildingMode) => void;
  onOpenProject: (projectId: string) => void;
  /** Abre la historia de un intento en marcha (aterriza en su «Mesa»). */
  onOpenStory: (projectId: string, storyId: string) => void;
  /** Ir a «Proyectos» (para crear el primero cuando el edificio está vacío). */
  onGoToProjects: () => void;
}

function plural(count: number, one: string, many: string): string {
  return `${String(count)} ${count === 1 ? one : many}`;
}

/** Insignia del estado: verde si trabaja, ámbar si espera permiso, neutra si se cancela. */
function runBadgeClass(run: FloorRun): string {
  if (run.cancelRequested) return "badge";
  return run.waitingApproval ? "badge badge--warn" : "badge badge--ok";
}

/**
 * Estado de un intento en marcha. «Espera permiso» sale solo de `waitingApproval` (una
 * petición vigente), no de `state`, que puede ir un paso por detrás.
 */
function runStatus(run: FloorRun): string {
  // Cancelación pedida que el supervisor aún no ha atendido: manda sobre lo demás.
  if (run.cancelRequested) return "Cancelando";
  if (run.waitingApproval) return "Espera permiso";
  return run.state === "preparing" ? "Preparando" : "En ejecución";
}

interface RoomPeople {
  coordinator: { name: string; agent: Agent | null };
  /** Subagentes del Equipo que figuran trabajando, ya resueltos. */
  subagents: Agent[];
  /** Identificadores de subagentes del Equipo que no se encuentran en él. */
  unknownSubagents: number;
  generic: number;
}

function roomPeople(run: FloorRun, team: Agent[] | null): RoomPeople {
  const find = (id: string) => team?.find((a) => a.id === id) ?? null;
  const agent = find(run.agentId);
  const subagents = run.workingSubagentIds
    .map(find)
    .filter((a): a is Agent => a !== null);
  return {
    coordinator: {
      name: `${agent?.name ?? run.agentName} (A-${String(agent?.number ?? run.agentNumber)})`,
      agent,
    },
    subagents,
    unknownSubagents: run.workingSubagentIds.length - subagents.length,
    generic: run.workingGenericSubagents,
  };
}

const agentLabel = (agent: Agent) =>
  `${agent.name} (A-${String(agent.number)})`;

/** Subagentes que trabajan ahora, en texto («Beto (A-2), 1 del Equipo, 2 genéricos»). */
function subagentsText(people: RoomPeople): string | null {
  const parts = people.subagents.map(agentLabel);
  if (people.unknownSubagents > 0)
    parts.push(`${String(people.unknownSubagents)} del Equipo`);
  if (people.generic > 0)
    parts.push(plural(people.generic, "genérico", "genéricos"));
  return parts.length === 0 ? null : parts.join(", ");
}

/** Todo lo que dice una habitación, en una frase (nombre accesible y texto de la lista). */
function describeRun(run: FloorRun, people: RoomPeople): string {
  const subagents = subagentsText(people);
  return (
    `#${String(run.storyNumber)} ${run.storyTitle} · Intento #${String(run.runNumber)} · ` +
    `${runStatus(run)} · coordinador ${people.coordinator.name}` +
    (subagents === null ? "" : ` · subagentes trabajando: ${subagents}`)
  );
}

/** Insignias de la planta, siempre en texto; vacías si no hay nada pendiente. */
function floorBadges(floor: BuildingFloor): string[] {
  const badges: string[] = [];
  if (floor.waitingApprovals > 0)
    badges.push(
      `${String(floor.waitingApprovals)} ${floor.waitingApprovals === 1 ? "espera" : "esperan"} permiso`,
    );
  if (floor.pendingDeliveries > 0)
    // El número cuenta historias con una entrega pendiente, no entregas.
    badges.push(
      `${plural(floor.pendingDeliveries, "historia", "historias")} por revisar`,
    );
  return badges;
}

function describeFloor(floor: BuildingFloor): string {
  const running =
    floor.runs.length === 0
      ? "sin actividad ahora"
      : `${plural(floor.runs.length, "intento", "intentos")}${floor.runsTruncated ? " o más" : ""} en marcha`;
  return `Proyecto ${floor.projectName}: ${[running, ...floorBadges(floor)].join(", ")}`;
}

/**
 * Edificio de proyectos (HU-034): la pantalla de inicio. Una planta por proyecto, en el orden
 * que da el núcleo, con una habitación por intento en marcha.
 *
 * Solo se dibuja lo que devuelve el núcleo: una planta sin intentos está vacía y lo dice, sin
 * personajes ni estados simulados. `lastActivityAt` es la fecha del último cambio, no una
 * señal de que alguien trabaje.
 */
export function BuildingView({
  mode,
  onModeChange,
  onOpenProject,
  onOpenStory,
  onGoToProjects,
}: Props) {
  const id = useId();
  const agents = useIpcResource(listAgents);

  // Última lectura buena del edificio; un error posterior no la borra.
  const [floors, setFloors] = useState<BuildingFloor[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  // Planificador único de relecturas. Los tres avisos y el intervalo pasan por aquí:
  // - una sola ventana de agrupación (`BUILDING_BATCH_MS`);
  // - nunca más de una lectura en vuelo: si llega algo con una en curso, queda pendiente y se
  //   relee una vez al terminar (ninguna respuesta se descarta);
  // - con la ventana oculta no se lee: queda pendiente y se relee una vez al volver.
  const scheduler = useRef({
    alive: false,
    inFlight: false,
    pending: false,
    timer: undefined as ReturnType<typeof setTimeout> | undefined,
  });
  const readNow = useCallback(() => {
    const state = scheduler.current;
    if (!state.alive) return;
    if (state.inFlight) {
      state.pending = true;
      return;
    }
    read();

    function read(): void {
      state.inFlight = true;
      state.pending = false;
      getBuilding().then(
        (data) => {
          if (state.alive) {
            setFloors(data.floors);
            setError(null);
          }
          done();
        },
        (failure: unknown) => {
          if (state.alive) setError(describeError(failure));
          done();
        },
      );
    }
    function done(): void {
      state.inFlight = false;
      // Lo que llegó durante la lectura se atiende ahora, una sola vez. Con la ventana
      // oculta sigue pendiente hasta `visibilitychange`.
      if (
        state.alive &&
        state.pending &&
        document.visibilityState === "visible"
      )
        read();
    }
  }, []);
  /** Relectura por un aviso o por el intervalo: agrupada y solo con la ventana visible. */
  const requestRead = useCallback(() => {
    const state = scheduler.current;
    if (!state.alive || state.timer !== undefined) return;
    state.timer = setTimeout(() => {
      state.timer = undefined;
      if (document.visibilityState !== "visible") state.pending = true;
      else readNow();
    }, BUILDING_BATCH_MS);
  }, [readNow]);
  /** Relectura pedida por la persona («Actualizar», «Reintentar»): sin esperar la ventana. */
  const refresh = useCallback(() => {
    const state = scheduler.current;
    if (state.timer !== undefined) {
      clearTimeout(state.timer);
      state.timer = undefined;
    }
    readNow();
  }, [readNow]);

  useEffect(() => {
    const state = scheduler.current;
    state.alive = true;
    readNow();

    const stops: (() => void)[] = [];
    const listen = (subscription: Promise<() => void>) => {
      void subscription.then(
        (stop) => {
          if (state.alive) stops.push(stop);
          else stop();
        },
        () => {
          // Sin eventos la app sigue funcionando: quedan el intervalo y «Actualizar».
        },
      );
    };
    // Los avisos no llevan datos útiles aquí: de cualquier proyecto o intento, solo piden releer.
    listen(onRunChange(requestRead));
    listen(onAgentChange(requestRead));
    listen(onRunActivity(requestRead));

    const onVisibility = () => {
      if (document.visibilityState === "visible" && state.pending) readNow();
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      state.alive = false;
      if (state.timer !== undefined) clearTimeout(state.timer);
      state.timer = undefined;
      state.inFlight = false;
      state.pending = false;
      document.removeEventListener("visibilitychange", onVisibility);
      for (const stop of stops) stop();
    };
  }, [readNow, requestRead]);

  // Respaldo de los avisos, solo mientras hay intentos en marcha.
  const running = floors?.some((f) => f.runs.length > 0) ?? false;
  useEffect(() => {
    if (!running) return;
    const timer = setInterval(requestRead, BUILDING_POLL_MS);
    return () => {
      clearInterval(timer);
    };
  }, [running, requestRead]);

  // Al entrar en la pantalla el foco va a su título, como en el resto de vistas.
  const titleRef = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    titleRef.current?.focus();
  }, []);

  const team = agents.state.status === "ready" ? agents.state.data : null;

  return (
    <main className="view building-view">
      <header className="building-view__header">
        <h1 className="view__title" ref={titleRef} tabIndex={-1}>
          Edificio
        </h1>
        <div className="tabs" role="group" aria-label="Vista">
          <button
            type="button"
            className="tabs__tab"
            aria-pressed={mode === "building"}
            onClick={() => {
              onModeChange("building");
            }}
          >
            Edificio
          </button>
          <button
            type="button"
            className="tabs__tab"
            aria-pressed={mode === "list"}
            onClick={() => {
              onModeChange("list");
            }}
          >
            Lista
          </button>
        </div>
        <button
          type="button"
          className="button button--secondary"
          onClick={refresh}
        >
          Actualizar <span className="visually-hidden">el edificio</span>
        </button>
        {floors !== null && (
          <p id={`${id}-summary`} className="building-view__summary">
            {summary(floors)}
          </p>
        )}
      </header>

      {floors === null && error === null && (
        <p className="panel__muted" role="status">
          Cargando el edificio…
        </p>
      )}
      {error !== null && (
        <div role="alert" className="panel panel__error">
          <p>
            No se pudo leer el edificio: {error}
            {floors !== null &&
              " Se muestra lo último que se leyó; puede haber cambiado."}
          </p>
          <button type="button" className="button" onClick={refresh}>
            Reintentar
          </button>
        </div>
      )}
      {agents.state.status === "error" && (
        <div role="alert" className="panel__error">
          <p>
            No se pudo leer el Equipo: {agents.state.message} Los agentes se
            muestran sin avatar.
          </p>
          <button
            type="button"
            className="button"
            onClick={() => {
              agents.run();
            }}
          >
            Reintentar leer el Equipo
          </button>
        </div>
      )}

      {floors !== null &&
        (floors.length === 0 ? (
          <div className="panel building-view__empty">
            <p>
              El edificio está vacío: todavía no hay proyectos. Crea el primero
              y tendrá su planta aquí.
            </p>
            <button type="button" className="button" onClick={onGoToProjects}>
              Ir a Proyectos
            </button>
          </div>
        ) : (
          <div
            className="building-view__scroll"
            role="region"
            aria-label={
              mode === "building"
                ? "Edificio de proyectos"
                : "Lista de proyectos"
            }
            aria-describedby={`${id}-summary`}
          >
            {mode === "building" ? (
              <Building
                floors={floors}
                team={team}
                onOpenProject={onOpenProject}
                onOpenStory={onOpenStory}
              />
            ) : (
              <FloorTable
                floors={floors}
                team={team}
                onOpenProject={onOpenProject}
                onOpenStory={onOpenStory}
              />
            )}
          </div>
        ))}
    </main>
  );
}

function summary(floors: readonly BuildingFloor[]): string {
  const runs = floors.reduce((n, f) => n + f.runs.length, 0);
  const more = floors.some((f) => f.runsTruncated);
  const waiting = floors.reduce((n, f) => n + f.waitingApprovals, 0);
  const stories = floors.reduce((n, f) => n + f.pendingDeliveries, 0);
  return [
    plural(floors.length, "proyecto", "proyectos"),
    `${plural(runs, "intento", "intentos")}${more ? " o más" : ""} en marcha`,
    `${String(waiting)} ${waiting === 1 ? "espera" : "esperan"} permiso`,
    `${plural(stories, "historia", "historias")} por revisar`,
  ].join(" · ");
}

interface FloorsProps {
  floors: readonly BuildingFloor[];
  team: Agent[] | null;
  onOpenProject: (projectId: string) => void;
  onOpenStory: (projectId: string, storyId: string) => void;
}

/** El dibujo: azotea con rótulo, una planta por proyecto y el portal. */
function Building({ floors, team, onOpenProject, onOpenStory }: FloorsProps) {
  return (
    <div className="building">
      <div className="building__roof" aria-hidden="true">
        <span className="building__antenna" />
        <span className="building__sign">KANBAN IA</span>
      </div>
      <ol role="list" className="building__floors" aria-label="Plantas">
        {floors.map((floor) => (
          <Floor
            key={floor.projectId}
            floor={floor}
            team={team}
            onOpenProject={onOpenProject}
            onOpenStory={onOpenStory}
          />
        ))}
      </ol>
      <div className="building__ground" aria-hidden="true">
        <span className="building__door" />
      </div>
    </div>
  );
}

function Floor({
  floor,
  team,
  onOpenProject,
  onOpenStory,
}: Omit<FloorsProps, "floors"> & { floor: BuildingFloor }) {
  const quiet = floor.runs.length === 0;
  const badges = floorBadges(floor);
  return (
    <li className={`floor${quiet ? " floor--quiet" : ""}`}>
      <div className="floor__plate">
        <button
          type="button"
          className="floor__enter"
          aria-label={`${describeFloor(floor)}. Entrar`}
          onClick={() => {
            onOpenProject(floor.projectId);
          }}
        >
          <span className="floor__name">{floor.projectName}</span>
          <span className="floor__enter-hint">Entrar</span>
        </button>
        {badges.map((badge) => (
          <span key={badge} className="badge badge--warn">
            {badge}
          </span>
        ))}
      </div>
      {quiet ? (
        <div className="floor__quiet">
          {/* Ventanas apagadas: decoración, nunca personajes. */}
          <span className="floor__windows" aria-hidden="true">
            <span className="floor__window" />
            <span className="floor__window" />
            <span className="floor__window" />
          </span>
          <p className="floor__quiet-text">
            Sin actividad ahora
            {floor.lastActivityAt !== null &&
              ` · Última actividad: ${formatDateTime(floor.lastActivityAt)}`}
          </p>
        </div>
      ) : (
        <>
          <ul
            role="list"
            className="floor__rooms"
            aria-label={`Intentos en marcha de ${floor.projectName}`}
          >
            {floor.runs.map((run) => (
              <li key={run.runId}>
                <Room
                  run={run}
                  people={roomPeople(run, team)}
                  onOpen={() => {
                    onOpenStory(floor.projectId, run.storyId);
                  }}
                />
              </li>
            ))}
          </ul>
          {floor.runsTruncated && (
            <p className="floor__more">y más intentos…</p>
          )}
        </>
      )}
    </li>
  );
}

/** Una habitación: un intento en marcha. Toda ella es el control que abre la mesa. */
function Room({
  run,
  people,
  onOpen,
}: {
  run: FloorRun;
  people: RoomPeople;
  onOpen: () => void;
}) {
  const { coordinator } = people;
  return (
    <button
      type="button"
      className={`room${run.cancelRequested ? " room--cancelling" : run.waitingApproval ? " room--waiting" : ""}`}
      aria-label={`${describeRun(run, people)}. Abrir su mesa`}
      onClick={onOpen}
    >
      <span className="room__story">
        <span className="story-number">#{run.storyNumber}</span>{" "}
        {run.storyTitle}
      </span>
      <span className="room__people">
        {coordinator.agent !== null ? (
          <PixelAvatar
            spec={coordinator.agent.avatar}
            name={coordinator.agent.name}
            size={32}
            decorative
          />
        ) : (
          <GenericFigure size={32} />
        )}
        <span className="room__coordinator">{coordinator.name}</span>
      </span>
      {subagentsText(people) !== null && (
        <span className="room__people room__people--subagents">
          {people.subagents.map((agent) => (
            <PixelAvatar
              key={agent.id}
              spec={agent.avatar}
              name={agent.name}
              size={16}
              decorative
            />
          ))}
          <span className="room__subagents">
            {people.subagents.length > 0 &&
              people.subagents.map(agentLabel).join(", ")}
            {people.unknownSubagents > 0 &&
              ` +${String(people.unknownSubagents)} del Equipo`}
            {people.generic > 0 &&
              ` +${plural(people.generic, "genérico", "genéricos")}`}
          </span>
        </span>
      )}
      <span className={runBadgeClass(run)}>{runStatus(run)}</span>
    </button>
  );
}

/** Lista equivalente al dibujo: los mismos datos y los mismos destinos, en una tabla. */
function FloorTable({ floors, team, onOpenProject, onOpenStory }: FloorsProps) {
  return (
    <table className="building-table">
      <caption className="visually-hidden">
        Proyectos, en el mismo orden que las plantas del edificio
      </caption>
      <thead>
        <tr>
          <th scope="col">Proyecto</th>
          <th scope="col">Intentos en marcha</th>
          <th scope="col">Esperan permiso</th>
          <th scope="col">Historias por revisar</th>
          <th scope="col">Última actividad</th>
        </tr>
      </thead>
      <tbody>
        {floors.map((floor) => (
          <tr key={floor.projectId}>
            <th scope="row">
              <button
                type="button"
                className="link-button"
                // Nombre corto: el lector ya lee el resto de la fila celda a celda.
                aria-label={`Entrar en ${floor.projectName}`}
                onClick={() => {
                  onOpenProject(floor.projectId);
                }}
              >
                {floor.projectName}
              </button>
            </th>
            <td>
              {floor.runs.length === 0 ? (
                "Sin actividad ahora"
              ) : (
                <ul role="list" className="building-table__runs">
                  {floor.runs.map((run) => (
                    <li key={run.runId}>
                      <button
                        type="button"
                        className="link-button building-table__run"
                        onClick={() => {
                          onOpenStory(floor.projectId, run.storyId);
                        }}
                      >
                        {describeRun(run, roomPeople(run, team))}
                      </button>
                    </li>
                  ))}
                  {floor.runsTruncated && <li>y más intentos…</li>}
                </ul>
              )}
            </td>
            <td>{floor.waitingApprovals}</td>
            <td>{floor.pendingDeliveries}</td>
            <td>
              {floor.lastActivityAt === null
                ? "Sin intentos"
                : formatDateTime(floor.lastActivityAt)}
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
