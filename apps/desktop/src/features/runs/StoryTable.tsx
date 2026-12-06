import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import type { Agent } from "../../contracts/generated/Agent";
import type { RunActivityKind } from "../../contracts/generated/RunActivityKind";
import type { RunParticipant } from "../../contracts/generated/RunParticipant";
import type { RunParticipantState } from "../../contracts/generated/RunParticipantState";
import type { RunState } from "../../contracts/generated/RunState";
import type { RunSummary } from "../../contracts/generated/RunSummary";
import type { StoryClaim } from "../../contracts/generated/StoryClaim";
import {
  getRun,
  getRunParticipants,
  listActiveClaims,
  listAgents,
  listStoryRuns,
} from "../../shared/ipc/commands";
import {
  useAgentChanges,
  useRefreshSignal,
} from "../../shared/ipc/useAgentChanges";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { ModalPortal } from "../../shared/ui/ModalLayer";
import { useUnexpiredClaims } from "../claims/useUnexpiredClaims";
import { CharacterSprite } from "../team/CharacterSprite";
import { GenericFigure } from "../team/GenericFigure";
import { PixelAvatar } from "../team/PixelAvatar";
import { RunConversationDialog } from "./RunConversationDialog";
import { OUTPUT_POLL_MS } from "./RunOutputPanel";
import {
  ACTIVITY_KIND_LABEL,
  PARTICIPANT_STATE_LABEL,
  TEST_PROCESS_LABEL,
  describeCost,
  isActiveRun,
  runStatusLabel,
} from "./runFormat";
import { InstructionForm } from "./RunInstruction";
import { useRunActivity } from "./useRunActivity";
import { useRunChanges } from "./useRunChanges";
import { StartFromTable } from "./StartFromTable";
import { WalkableRoom } from "./WalkableRoom";

/**
 * Estados en los que el intento tiene (o está a punto de tener) un proceso en marcha. Esperando
 * una indicación (HU-048) el proceso y la sesión siguen abiertos, aunque nadie trabaje.
 */
const WORKING_STATES: ReadonlySet<RunState> = new Set<RunState>([
  "preparing",
  "running",
  "waiting_approval",
  "waiting_instruction",
]);

/**
 * Estados en los que hay una sesión de agente que observar. En cualquier otro estado activo
 * (en cola, preparando) todavía no trabaja nadie, diga lo que diga una foto de participantes.
 */
const SESSION_STATES: ReadonlySet<RunState> = new Set<RunState>([
  "running",
  "waiting_approval",
  "waiting_instruction",
]);

const NO_CLAIMS: StoryClaim[] = [];

/**
 * Intento que muestra la mesa: el que está en marcha; si no, el que espera en cola; si no, el
 * último terminado (el de mayor número). `null` = la historia no tiene intentos.
 */
export function pickTableRun(runs: readonly RunSummary[]): RunSummary | null {
  const latest = (candidates: readonly RunSummary[]): RunSummary | null =>
    candidates.reduce<RunSummary | null>(
      (best, run) => (best === null || run.number > best.number ? run : best),
      null,
    );
  return (
    latest(runs.filter((run) => WORKING_STATES.has(run.state))) ??
    latest(runs.filter((run) => isActiveRun(run.state))) ??
    latest(runs)
  );
}

interface Props {
  projectId: string;
  storyId: string;
  /** La pestaña «Mesa» está a la vista: oculta no se relee por intervalo. */
  visible: boolean;
  /** Cambia cuando conviene volver a leerlo todo (p. ej. al volver a la pestaña). */
  refreshSignal?: number;
  /**
   * Se abre o se cierra la conversación de un personaje (diálogo modal): quien monta la mesa
   * vuelve inerte el resto de su vista mientras esté abierta.
   */
  onConversationOpenChange?: (open: boolean) => void;
  /**
   * Se llegó con la intención de empezar (atajo «Iniciar» del tablero, HU-049): el formulario
   * «Empezar a trabajar» aparece desplegado y con el foco en la indicación.
   */
  startRequested?: boolean;
  /**
   * La historia está aceptada o archivada: no se ofrece empezar (el núcleo lo rechazaría).
   * `null` o ausente = abierta o aún no se sabe.
   */
  closed?: "accepted" | "archived" | null;
}

/** Personaje cuya conversación se abre (HU-033). */
interface ConversationTarget {
  runId: string;
  runNumber: number;
  participant: number;
  name: string;
  /** «Subagente n» si `name` es el de un agente del Equipo; `null` si no hace falta. */
  seatLabel: string | null;
  outputRemovedAt: string | null;
}

/** Marca del botón de un personaje, para devolverle el foco al cerrar su conversación. */
function seatKey(runId: string, participant: number): string {
  return `${runId}:${String(participant)}`;
}

/**
 * Mesa de la historia (HU-032): escena con el coordinador y los subagentes del intento en
 * marcha (o del último terminado), cada uno con su estado en texto y, si trabaja, un globo de
 * pensamiento con lo que dice estar haciendo.
 *
 * Solo se dibuja lo que el núcleo devuelve: sin participantes no hay personajes, y nunca se
 * muestra a nadie «trabajando» en un intento terminado. Tipos, encargos y actividad son datos
 * del agente y se muestran como texto plano. La identidad de un subagente sale solo de
 * `participant.agentId`.
 */
export function StoryTable({
  projectId,
  storyId,
  visible,
  refreshSignal,
  onConversationOpenChange,
  startRequested = false,
  closed = null,
}: Props) {
  const id = useId();
  const loadRuns = useCallback(
    () => listStoryRuns(projectId, storyId),
    [projectId, storyId],
  );
  const runs = useIpcResource(loadRuns);
  // Última lista leída: si una relectura falla, la escena sigue con lo último conocido.
  const [lastRuns, setLastRuns] = useState<RunSummary[] | null>(null);
  if (runs.state.status === "ready" && runs.state.data !== lastRuns)
    setLastRuns(runs.state.data);
  const agents = useIpcResource(listAgents);
  const loadClaims = useCallback(
    () => listActiveClaims(projectId),
    [projectId],
  );
  const claims = useIpcResource(loadClaims);
  // Señal para la escena: vuelve a leer el detalle y los participantes del intento.
  const [epoch, setEpoch] = useState(0);

  const runRuns = runs.run;
  const runAgents = agents.run;
  const runClaims = claims.run;
  const reloadRuns = useCallback(() => {
    runRuns(loadRuns, { keepData: true });
  }, [runRuns, loadRuns]);
  const reloadClaims = useCallback(() => {
    runClaims(loadClaims, { keepData: true });
  }, [runClaims, loadClaims]);
  const reloadAll = useCallback(() => {
    reloadRuns();
    reloadClaims();
    runAgents(listAgents, { keepData: true });
    setEpoch((n) => n + 1);
  }, [reloadRuns, reloadClaims, runAgents]);

  useRefreshSignal(refreshSignal, reloadAll);
  useRunChanges((change) => {
    if (!change.storyIds.includes(storyId)) return;
    reloadRuns();
    // Oculta no relee la escena: al volver a la pestaña se relee todo.
    if (visible) setEpoch((n) => n + 1);
  });
  // Reclamar, renovar o entregar por MCP cambia quién aparece «fuera de la mesa».
  useAgentChanges(projectId, (change) => {
    if (!change.storyIds.includes(storyId)) return;
    reloadClaims();
    reloadRuns();
  });

  const unexpired = useUnexpiredClaims(
    claims.state.status === "ready" ? claims.state.data : NO_CLAIMS,
  );
  const claim = unexpired.find((c) => c.storyId === storyId) ?? null;
  const team = agents.state.status === "ready" ? agents.state.data : null;
  const shownRuns =
    runs.state.status === "ready"
      ? runs.state.data
      : runs.state.status === "error"
        ? lastRuns
        : null;

  // Conversación abierta (HU-033). Sigue abierta aunque cambie el intento que muestra la mesa.
  const [conversation, setConversation] = useState<ConversationTarget | null>(
    null,
  );
  const sectionRef = useRef<HTMLElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  // Personaje al que vuelve el foco al cerrar; se resuelve tras pintar (ya sin `inert`).
  const returnFocusTo = useRef<string | null>(null);
  const openConversation = useCallback(
    (target: ConversationTarget) => {
      setConversation(target);
      onConversationOpenChange?.(true);
    },
    [onConversationOpenChange],
  );
  const closeConversation = useCallback(() => {
    setConversation((current) => {
      if (current !== null)
        returnFocusTo.current = seatKey(current.runId, current.participant);
      return null;
    });
    onConversationOpenChange?.(false);
  }, [onConversationOpenChange]);
  useEffect(() => {
    if (conversation !== null || returnFocusTo.current === null) return;
    const key = returnFocusTo.current;
    returnFocusTo.current = null;
    // Tras pintar: para entonces la app ya retiró `inert` y el foco se puede mover. Si el
    // personaje ya no está (cambió el intento), va al título de la mesa.
    const frame = requestAnimationFrame(() => {
      const opener = Array.from(
        sectionRef.current?.querySelectorAll<HTMLElement>(
          "[data-conversation-key]",
        ) ?? [],
      ).find((el) => el.dataset.conversationKey === key);
      (opener ?? titleRef.current)?.focus();
    });
    return () => {
      cancelAnimationFrame(frame);
    };
  }, [conversation]);
  const conversationRun =
    conversation === null
      ? null
      : (shownRuns?.find((r) => r.id === conversation.runId) ?? null);

  // Empezar desde la mesa (HU-049): solo sin intento activo (ninguno, o el último terminado).
  const [startMessage, setStartMessage] = useState("");
  // Intento recién empezado que la lista aún no trae: mientras, no se ofrece empezar otro.
  const [startedRunId, setStartedRunId] = useState<string | null>(null);
  // La intención de llegar desde el tablero solo vale una vez: si el formulario vuelve a
  // aparecer (p. ej. al terminar un intento), aparece plegado.
  const [startIntent, setStartIntent] = useState(startRequested);
  const consumeStartIntent = useCallback(() => {
    setStartIntent(false);
  }, []);
  const tableRun = shownRuns === null ? null : pickTableRun(shownRuns);
  const awaitingStarted =
    startedRunId !== null &&
    shownRuns !== null &&
    !shownRuns.some((r) => r.id === startedRunId);
  const canStart =
    shownRuns !== null &&
    closed === null &&
    !awaitingStarted &&
    (tableRun === null || !isActiveRun(tableRun.state));

  return (
    <section
      ref={sectionRef}
      className="mesa panel"
      aria-labelledby={`${id}-title`}
      inert={conversation !== null}
    >
      <h2
        id={`${id}-title`}
        className="panel__title"
        ref={titleRef}
        tabIndex={-1}
      >
        Mesa
      </h2>
      <p className="field__hint">
        Quién participa en el intento de esta historia y qué dice estar
        haciendo. Es lo que reporta el agente, sin comprobar.
      </p>
      {runs.state.status === "loading" && (
        <p className="panel__muted" role="status">
          Cargando la mesa…
        </p>
      )}
      {runs.state.status === "error" && (
        <div role="alert" className="panel__error">
          <p>
            No se pudieron leer los intentos: {runs.state.message}
            {lastRuns !== null &&
              " Se muestra lo último que se leyó; puede haber cambiado."}
          </p>
          <button
            type="button"
            className="button"
            onClick={() => {
              if (lastRuns === null) runRuns();
              else reloadRuns();
            }}
          >
            Reintentar
          </button>
        </div>
      )}
      {agents.state.status === "error" && (
        <div role="alert" className="panel__error">
          <p>
            No se pudo leer el Equipo: {agents.state.message} Los personajes se
            muestran sin avatar.
          </p>
          <button
            type="button"
            className="button"
            onClick={() => {
              runAgents();
            }}
          >
            Reintentar leer el Equipo
          </button>
        </div>
      )}
      <p role="status" className="relations__saved">
        {startMessage && `✓ ${startMessage}`}
      </p>
      {shownRuns !== null && (
        <TableContent
          projectId={projectId}
          run={tableRun}
          agents={team}
          claim={claim}
          visible={visible}
          refreshSignal={epoch}
          onPoll={reloadRuns}
          onOpenConversation={openConversation}
        />
      )}
      {canStart && (
        <StartFromTable
          projectId={projectId}
          storyId={storyId}
          agents={team}
          startRequested={startIntent}
          onStartRequestSeen={consumeStartIntent}
          onStarted={(run) => {
            setStartedRunId(run.id);
            setStartMessage(
              `Intento #${String(run.number)} creado con tu indicación: ${runStatusLabel(run).toLowerCase()}.`,
            );
            // El formulario desaparece: el foco va al título de la mesa.
            titleRef.current?.focus();
            reloadAll();
          }}
          onRunActive={reloadAll}
        />
      )}
      {shownRuns !== null && closed !== null && (
        <p className="mesa__note">
          {closed === "accepted"
            ? "La historia está aceptada: no se pueden empezar intentos. Reábrela para volver a trabajar en ella."
            : "La historia está archivada: no se pueden empezar intentos. Restáurala para volver a trabajar en ella."}
        </p>
      )}
      {startRequested &&
        !canStart &&
        closed === null &&
        tableRun !== null &&
        isActiveRun(tableRun.state) &&
        startedRunId === null && (
          <p className="mesa__note">
            Ya hay un intento activo en esta historia: no se puede empezar otro
            hasta que termine.
          </p>
        )}
      {claims.state.status === "error" && (
        <div role="alert" className="panel__error">
          <p>
            No se pudieron leer los reclamos por MCP: {claims.state.message}
          </p>
          <button
            type="button"
            className="button"
            onClick={() => {
              runClaims();
            }}
          >
            Reintentar leer los reclamos
          </button>
        </div>
      )}
      {conversation !== null && (
        // Fuera de la mesa (que queda inerte): el diálogo va a la capa de diálogos de la app.
        <ModalPortal>
          <RunConversationDialog
            key={seatKey(conversation.runId, conversation.participant)}
            projectId={projectId}
            runId={conversation.runId}
            runNumber={conversation.runNumber}
            participant={conversation.participant}
            name={conversation.name}
            seatLabel={conversation.seatLabel}
            live={
              conversationRun !== null &&
              WORKING_STATES.has(conversationRun.state)
            }
            outputRemovedAt={conversation.outputRemovedAt}
            onClose={closeConversation}
          />
        </ModalPortal>
      )}
    </section>
  );
}

interface ContentProps {
  projectId: string;
  agents: Agent[] | null;
  claim: StoryClaim | null;
  visible: boolean;
  refreshSignal: number;
  onPoll: () => void;
  onOpenConversation: (target: ConversationTarget) => void;
}

function TableContent({
  run,
  claim,
  agents,
  ...rest
}: ContentProps & { run: RunSummary | null }) {
  if (run === null) {
    return (
      <>
        <p className="mesa__empty">
          Esta historia todavía no tiene intentos: la mesa está vacía. Empieza
          uno aquí con tu indicación, o prepáralo en la pestaña «Historia».
        </p>
        {claim !== null && <OutsideTable claim={claim} agents={agents} />}
      </>
    );
  }
  return (
    <RunScene key={run.id} run={run} claim={claim} agents={agents} {...rest} />
  );
}

function RunScene({
  projectId,
  run,
  agents,
  claim,
  visible,
  refreshSignal,
  onPoll,
  onOpenConversation,
}: ContentProps & { run: RunSummary }) {
  const id = useId();
  const working = WORKING_STATES.has(run.state);
  const terminal = !isActiveRun(run.state);
  // Solo con sesión abierta o ya terminado hay participantes que sentar.
  const seatable = terminal || SESSION_STATES.has(run.state);

  const loadDetail = useCallback(
    () => getRun(projectId, run.id),
    [projectId, run.id],
  );
  const loadParticipants = useCallback(
    () => getRunParticipants(projectId, run.id),
    [projectId, run.id],
  );
  const detail = useIpcResource(loadDetail);
  const participants = useIpcResource(loadParticipants);
  const runDetail = detail.run;
  const runParticipants = participants.run;
  const reloadParticipants = useCallback(() => {
    runParticipants(loadParticipants, { keepData: true });
  }, [runParticipants, loadParticipants]);
  const reload = useCallback(() => {
    runDetail(loadDetail, { keepData: true });
    reloadParticipants();
  }, [runDetail, loadDetail, reloadParticipants]);
  // Tras enviar una indicación o terminar la sesión: lista de intentos, detalle y asientos.
  const reloadRun = useCallback(() => {
    onPoll();
    reload();
  }, [onPoll, reload]);

  useRefreshSignal(refreshSignal, reload);
  // El intento avanzó (nuevo evento o estado): el ejecutor y los participantes pueden cambiar.
  useRefreshSignal(run.lastSequence, reload);
  useRunActivity(run.id, () => {
    // Oculta no relee: al volver a la pestaña «Mesa» se relee todo.
    if (visible) reloadParticipants();
  });

  // Respaldo de los avisos: mientras el intento corre y la mesa se ve, se relee por intervalo.
  const poll = useRef(onPoll);
  useEffect(() => {
    poll.current = onPoll;
  }, [onPoll]);
  useEffect(() => {
    if (!working || !visible) return;
    const timer = setInterval(() => {
      reloadParticipants();
      poll.current();
    }, OUTPUT_POLL_MS);
    return () => {
      clearInterval(timer);
    };
  }, [working, visible, reloadParticipants]);

  const failed =
    detail.state.status === "error"
      ? detail.state.message
      : participants.state.status === "error"
        ? participants.state.message
        : null;
  // El detalle sirve si es de este intento y no es anterior a lo que dice la lista. Una
  // petición ya despachada no cambia (el intento no vuelve a la cola), así que su ejecutor
  // vale aunque después lleguen más eventos. Si no, no se afirma nada: se espera la relectura.
  const current =
    detail.state.status === "ready" &&
    detail.state.data.run.id === run.id &&
    (detail.state.data.run.lastSequence >= run.lastSequence ||
      (detail.state.data.startRequest !== null &&
        detail.state.data.startRequest.dispatchedAt !== null));
  const ready =
    detail.state.status === "ready" &&
    current &&
    participants.state.status === "ready"
      ? { detail: detail.state.data, view: participants.state.data }
      : null;

  const isTestProcess =
    ready?.detail.startRequest?.executor.kind === "testProcess";
  const seated =
    ready !== null && !isTestProcess && seatable ? ready.view.participants : [];
  const waiting = run.state === "waiting_instruction";
  // El cuadro de indicaciones (HU-048) acompaña a toda sesión de agente abierta: en espera
  // siempre (solo un agente llega a ese estado); con el turno en curso, cuando ya consta que
  // no es el proceso de prueba.
  const instructable =
    waiting ||
    (SESSION_STATES.has(run.state) && ready !== null && !isTestProcess);
  // Indicación enviada que el agente aún no recibió: el núcleo solo admite una a la vez.
  const pendingInstruction =
    waiting && ready !== null
      ? (ready.detail.instructions.find((i) => i.deliveredAt === null) ?? null)
      : null;
  // El turno solo tiene sentido con un agente que llegó a ejecutarse.
  const showTurn =
    ready !== null &&
    !isTestProcess &&
    (SESSION_STATES.has(run.state) || seated.length > 0);
  // El mismo agente ya está sentado como coordinador del intento en marcha: no se duplica.
  const claimShown =
    claim !== null &&
    !(working && seated.length > 0 && claim.owner.agentId === run.agentId)
      ? claim
      : null;

  return (
    <>
      <div className="mesa__header">
        <h3 id={`${id}-run`} className="mesa__run">
          Intento #{run.number} · {runStatusLabel(run)}
        </h3>
        {showTurn && <p className="mesa__turn">Turno {run.turn}</p>}
        {terminal && (
          <p className="mesa__note">
            Último intento, terminado: nadie trabaja ahora.
          </p>
        )}
        {/* Coste estimado que informa el agente (HU-038); lo no informado no es cero. */}
        <p className="mesa__cost">
          Coste estimado:{" "}
          {describeCost(run.usage.costUsdMicros, run.costLimitUsdMicros)}
        </p>
      </div>

      {failed !== null && (
        <div role="alert" className="panel__error">
          <p>No se pudo leer el intento: {failed}</p>
          <button type="button" className="button" onClick={reload}>
            Reintentar
          </button>
        </div>
      )}
      {failed === null && ready === null && (
        <p className="panel__muted" role="status">
          Cargando participantes…
        </p>
      )}

      {failed === null &&
        ready !== null &&
        (isTestProcess ? (
          <div className="mesa__empty">
            <p className="badge">{TEST_PROCESS_LABEL}</p>
            <p>
              Este intento {terminal ? "ejecutó" : "ejecuta"} un proceso de
              prueba: no hay agentes en la mesa.
            </p>
          </div>
        ) : run.state === "queued" ? (
          <p className="mesa__empty">
            El intento está en cola: nadie trabaja todavía.
          </p>
        ) : seated.length === 0 ? (
          <p className="mesa__empty">
            {terminal
              ? "Sin datos de participantes de este intento: el agente no empezó su turno, el intento es anterior a esta función o su salida se limpió."
              : "El agente todavía no ha empezado su turno."}
          </p>
        ) : (
          <>
            <WalkableRoom roomKey={run.storyId}>
              <ul
                role="list"
                className="mesa__seats"
                aria-label={`Participantes del intento #${String(run.number)}`}
              >
                {seated.map((participant) => (
                  <Seat
                    key={participant.index}
                    participant={participant}
                    run={run}
                    terminal={terminal}
                    onOpenConversation={(name, seatLabel) => {
                      onOpenConversation({
                        runId: run.id,
                        runNumber: run.number,
                        participant: participant.index,
                        name,
                        seatLabel,
                        outputRemovedAt: ready.detail.outputRemovedAt,
                      });
                    }}
                    teamLoaded={agents !== null}
                    agent={
                      agents?.find(
                        (a) =>
                          a.id ===
                          (participant.index === 0
                            ? run.agentId
                            : participant.agentId),
                      ) ?? null
                    }
                  />
                ))}
                {/* La mesa: mueble decorativo, al final para no alterar el orden de los asientos. */}
                <li className="mesa__table" aria-hidden="true" />
              </ul>
            </WalkableRoom>
            {ready.view.overflow && (
              <p className="field__hint">
                El agente lanzó más subagentes de los que se distinguen: la
                actividad del resto figura en el coordinador.
              </p>
            )}
          </>
        ))}

      {instructable && (
        <InstructionForm
          projectId={projectId}
          run={run}
          pending={pendingInstruction}
          onChanged={reloadRun}
        />
      )}

      {claimShown !== null && (
        <OutsideTable claim={claimShown} agents={agents} />
      )}
    </>
  );
}

function stateBadgeClass(state: RunParticipantState): string {
  // Ámbar: espera a la persona (un permiso o una indicación).
  if (state === "waiting_permission" || state === "waiting_instruction")
    return "badge badge--warn";
  if (state === "working") return "badge badge--ok";
  return "badge";
}

function Seat({
  participant,
  run,
  terminal,
  teamLoaded,
  agent,
  onOpenConversation,
}: {
  participant: RunParticipant;
  run: RunSummary;
  /** Abre la conversación de este personaje (HU-033), con el nombre que muestra la mesa. */
  onOpenConversation: (name: string, seatLabel: string | null) => void;
  /** El Equipo ya se leyó: solo entonces se puede decir que un agente no está en él. */
  teamLoaded: boolean;
  /** Intento terminado: todos figuran como «Terminado», diga lo que diga la última foto. */
  terminal: boolean;
  /** Agente del Equipo de este asiento; `null` = genérico o no encontrado. */
  agent: Agent | null;
}) {
  const head = participant.index === 0;
  const role = head ? "Coordinador" : `Subagente ${String(participant.index)}`;
  const name =
    agent !== null
      ? `${agent.name} (A-${String(agent.number)})`
      : head
        ? `${run.agentName} (A-${String(run.agentNumber)})`
        : role;
  // En espera de una indicación (HU-048) nadie trabaja, diga lo que diga la última foto: el
  // coordinador espera y los subagentes terminaron con el turno.
  const state: RunParticipantState = terminal
    ? "finished"
    : run.state === "waiting_instruction"
      ? head
        ? "waiting_instruction"
        : "finished"
      : participant.state;
  const item = useRef<HTMLLIElement>(null);

  return (
    <li
      ref={item}
      tabIndex={-1}
      className={`mesa__seat mesa__seat--${state}${head ? " mesa__seat--head" : ""}`}
    >
      <div className="mesa__bubble-slot">
        {/* Sin globo si terminó o si espera una indicación: no hay actividad que mostrar. */}
        {state !== "finished" && state !== "waiting_instruction" && (
          <ThoughtBubble
            who={name}
            state={state}
            activity={participant.activity}
            activityKind={participant.activityKind}
            onRemovedWithFocus={() => {
              // El globo desaparece (terminó): el foco se queda en su asiento.
              item.current?.focus();
            }}
          />
        )}
      </div>
      {/* El personaje es el botón que abre su conversación; el globo es otro control. */}
      <button
        type="button"
        className="mesa__open"
        aria-label={`Ver conversación de ${name}`}
        data-conversation-key={seatKey(run.id, participant.index)}
        onClick={() => {
          onOpenConversation(name, !head && name !== role ? role : null);
        }}
      >
        <CharacterSprite spec={agent?.avatar ?? null} pose="sitting" />
        <strong className="mesa__name">{name}</strong>
        <span className="mesa__open-hint">Ver conversación</span>
      </button>
      {name !== role && <span className="mesa__role">{role}</span>}
      {!head && agent === null && (
        <span className="mesa__role">
          {participant.agentId !== null
            ? teamLoaded
              ? "Agente del Equipo no disponible"
              : "Agente del Equipo"
            : participant.declaredType === null
              ? "Genérico"
              : `Genérico · tipo declarado: ${participant.declaredType}`}
        </span>
      )}
      <span className={stateBadgeClass(state)}>
        {PARTICIPANT_STATE_LABEL[state]}
      </span>
    </li>
  );
}

/**
 * Globo de pensamiento sobre un personaje que trabaja o espera permiso. Cerrado muestra «…»
 * (o «!»); con el ratón encima, el foco o un clic despliega la actividad actual, que además
 * es siempre la descripción accesible del botón. Escape lo cierra.
 */
function ThoughtBubble({
  who,
  state,
  activity,
  activityKind,
  onRemovedWithFocus,
}: {
  who: string;
  state: Exclude<RunParticipantState, "finished" | "waiting_instruction">;
  activity: string | null;
  activityKind: RunActivityKind | null;
  /** El globo se retira mientras tenía el foco: quien lo monta decide adónde va. */
  onRemovedWithFocus: () => void;
}) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const waiting = state === "waiting_permission";

  // Abierto con el ratón, el foco puede estar en otra parte: Escape se escucha en el documento.
  useEffect(() => {
    if (!open) return;
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("keydown", close);
    return () => {
      document.removeEventListener("keydown", close);
    };
  }, [open]);

  const removed = useRef(onRemovedWithFocus);
  useEffect(() => {
    removed.current = onRemovedWithFocus;
  }, [onRemovedWithFocus]);
  // La limpieza de un efecto de layout corre antes de quitar el botón del documento: aún se
  // puede saber si tenía el foco.
  useLayoutEffect(() => {
    const node = button.current;
    return () => {
      if (node !== null && document.activeElement === node) removed.current();
    };
  }, []);

  return (
    <div
      className="thought"
      onMouseEnter={() => {
        setOpen(true);
      }}
      onMouseLeave={() => {
        // Con el foco en el globo sigue abierto: lo cierran Escape o salir con Tab.
        if (document.activeElement !== button.current) setOpen(false);
      }}
    >
      <button
        ref={button}
        type="button"
        className={`thought__bubble${waiting ? " thought__bubble--alert" : ""}`}
        aria-label={`Pensamiento de ${who}: ${PARTICIPANT_STATE_LABEL[state].toLowerCase()}`}
        aria-describedby={`${id}-detail`}
        onFocus={() => {
          setOpen(true);
        }}
        onBlur={() => {
          setOpen(false);
        }}
        onClick={() => {
          setOpen(true);
        }}
      >
        {waiting ? (
          <span aria-hidden="true">!</span>
        ) : (
          <span className="thought__dots" aria-hidden="true">
            <span className="thought__dot" />
            <span className="thought__dot" />
            <span className="thought__dot" />
          </span>
        )}
      </button>
      <span className="thought__puff" aria-hidden="true" />
      <span className="thought__puff thought__puff--small" aria-hidden="true" />
      <div
        id={`${id}-detail`}
        role="tooltip"
        className="thought__detail"
        hidden={!open}
      >
        <p className="thought__line thought__who">
          {who} · {PARTICIPANT_STATE_LABEL[state]}
        </p>
        {activity !== null ? (
          <p className="thought__line">
            {activityKind !== null && (
              <span className="thought__kind">
                {ACTIVITY_KIND_LABEL[activityKind]}:{" "}
              </span>
            )}
            <span className="thought__text">{activity}</span>
          </p>
        ) : (
          !waiting && (
            <p className="thought__line">Sin actividad reportada ahora</p>
          )
        )}
      </div>
    </div>
  );
}

/**
 * Agente con un reclamo vigente por MCP sobre la historia. La app solo conoce el reclamo: no
 * observa lo que hace, así que no tiene globo ni estado de trabajo.
 */
function OutsideTable({
  claim,
  agents,
}: {
  claim: StoryClaim;
  agents: Agent[] | null;
}) {
  const id = useId();
  const agent = agents?.find((a) => a.id === claim.owner.agentId) ?? null;
  return (
    <section className="mesa__outside" aria-labelledby={`${id}-title`}>
      <h3 id={`${id}-title`} className="mesa__run">
        Fuera de la mesa
      </h3>
      <ul
        role="list"
        className="mesa__outside-list"
        aria-label="Agentes con reclamo"
      >
        <li className="mesa__seat mesa__seat--outside">
          {agent !== null ? (
            <PixelAvatar
              spec={agent.avatar}
              name={agent.name}
              size={64}
              decorative
            />
          ) : (
            <GenericFigure />
          )}
          <strong className="mesa__name">
            {agent?.name ?? claim.owner.agentName} (A-
            {agent?.number ?? claim.owner.agentNumber})
          </strong>
          <span className="badge">Reclamada por MCP (reportado)</span>
        </li>
      </ul>
      <p className="field__hint">
        La app no observa lo que hace un agente externo: solo consta su reclamo.
      </p>
    </section>
  );
}
