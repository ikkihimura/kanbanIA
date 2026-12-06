import { useEffect, useId, useRef } from "react";
import type { Agent } from "../../contracts/generated/Agent";
import type { BuildingFloor } from "../../contracts/generated/BuildingFloor";
import type { FloorRun } from "../../contracts/generated/FloorRun";
import { listAgents } from "../../shared/ipc/commands";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { formatDateTime } from "../../shared/ui/format";
import { describeCost } from "../runs/runFormat";
import { CharacterSprite } from "../team/CharacterSprite";
import {
  agentLabel,
  isAwaitingInstruction,
  plural,
  runBadgeClass,
  runPeople,
  runStatus,
  subagentsText,
  type RunPeople,
} from "./floorRun";
import { useBuildingOverview } from "./useBuildingOverview";
import { WalkableBuilding } from "./WalkableBuilding";

// Las pruebas y quien monta la pantalla siguen importándolas de aquí.
export { BUILDING_BATCH_MS, BUILDING_POLL_MS } from "./useBuildingOverview";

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

/** Todo lo que dice una habitación, en una frase (nombre accesible y texto de la lista). */
function describeRun(run: FloorRun, people: RunPeople): string {
  const subagents = subagentsText(people);
  return (
    `#${String(run.storyNumber)} ${run.storyTitle} · Intento #${String(run.runNumber)} · ` +
    `${runStatus(run)} · coordinador ${people.coordinator.name}` +
    (subagents === null ? "" : ` · subagentes trabajando: ${subagents}`) +
    ` · coste estimado: ${describeCost(run.usage.costUsdMicros, run.costLimitUsdMicros)}`
  );
}

/** Insignias de la planta, siempre en texto; vacías si no hay nada pendiente. */
function floorBadges(floor: BuildingFloor): string[] {
  const badges: string[] = [];
  if (floor.waitingApprovals > 0)
    badges.push(
      `${String(floor.waitingApprovals)} ${floor.waitingApprovals === 1 ? "espera" : "esperan"} permiso`,
    );
  // Sesiones que esperan una indicación (HU-048): se cuentan entre los intentos leídos de la
  // planta, así que con la lista recortada puede haber más.
  const idle = floor.runs.filter(isAwaitingInstruction).length;
  if (idle > 0)
    badges.push(
      `${String(idle)}${floor.runsTruncated ? " o más" : ""} ${idle === 1 ? "espera" : "esperan"} tu indicación`,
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

  const { floors, error, refresh } = useBuildingOverview();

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
  const idle = floors.reduce(
    (n, f) => n + f.runs.filter(isAwaitingInstruction).length,
    0,
  );
  const stories = floors.reduce((n, f) => n + f.pendingDeliveries, 0);
  return [
    plural(floors.length, "proyecto", "proyectos"),
    `${plural(runs, "intento", "intentos")}${more ? " o más" : ""} en marcha`,
    `${String(waiting)} ${waiting === 1 ? "espera" : "esperan"} permiso`,
    // Solo si hay alguna (HU-048): son sesiones abiertas en las que nadie trabaja.
    ...(idle > 0
      ? [
          `${String(idle)}${more ? " o más" : ""} ${idle === 1 ? "espera" : "esperan"} tu indicación`,
        ]
      : []),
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
      <WalkableBuilding>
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
      </WalkableBuilding>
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
    <li
      className={`floor${quiet ? " floor--quiet" : ""}`}
      data-project={floor.projectId}
    >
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
                  people={runPeople(run, team)}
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
      {/* Pasillo por el que camina el personaje de la persona (HU-045): solo dibujo. */}
      <div className="floor__corridor" aria-hidden="true" />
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
  people: RunPeople;
  onOpen: () => void;
}) {
  const { coordinator } = people;
  return (
    <button
      type="button"
      className={`room${run.cancelRequested ? " room--cancelling" : run.waitingApproval ? " room--waiting" : run.waitingInstruction ? " room--idle" : ""}`}
      aria-label={`${describeRun(run, people)}. Abrir su mesa`}
      onClick={onOpen}
    >
      <span className="room__story">
        <span className="story-number">#{run.storyNumber}</span>{" "}
        {run.storyTitle}
      </span>
      {/* Escena: el coordinador y los subagentes del Equipo, de cuerpo entero (decorativo). */}
      <span className="room__scene">
        <CharacterSprite spec={coordinator.agent?.avatar ?? null} scale={3} />
        {people.subagents.map((agent) => (
          <CharacterSprite key={agent.id} spec={agent.avatar} scale={2} />
        ))}
      </span>
      <span className="room__people">
        <span className="room__coordinator">{coordinator.name}</span>
      </span>
      {subagentsText(people) !== null && (
        <span className="room__people room__people--subagents">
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
      {/* Lo que informa el agente; sin informar es «no disponible», nunca cero. */}
      <span className="room__cost">
        Coste estimado:{" "}
        {describeCost(run.usage.costUsdMicros, run.costLimitUsdMicros)}
      </span>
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
                        {describeRun(run, runPeople(run, team))}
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
