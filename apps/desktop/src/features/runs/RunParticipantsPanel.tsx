import { useCallback, useEffect, useId } from "react";
import type { Agent } from "../../contracts/generated/Agent";
import type { RunParticipant } from "../../contracts/generated/RunParticipant";
import { getRunParticipants } from "../../shared/ipc/commands";
import { useRefreshSignal } from "../../shared/ipc/useAgentChanges";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { PixelAvatar } from "../team/PixelAvatar";
import { OUTPUT_POLL_MS } from "./RunOutputPanel";
import {
  ACTIVITY_KIND_LABEL,
  PARTICIPANT_STATE_LABEL,
  participantName,
} from "./runFormat";
import { useRunActivity } from "./useRunActivity";

interface Props {
  projectId: string;
  runId: string;
  /** El proceso está en marcha: se relee con cada aviso `run-activity` y por intervalo. */
  live: boolean;
  /** Cambia con cada aviso `run-change` del intento o recarga del detalle. */
  refreshSignal: number;
  /**
   * Agentes del Equipo (HU-031), para el avatar y el nombre de un subagente que el núcleo
   * asoció a uno; `null` mientras cargan o si fallaron (se muestran como genéricos).
   */
  agents: Agent[] | null;
}

/**
 * Participantes de un intento (HU-030): el coordinador y los subagentes que lanzó, con su
 * estado y lo que hace cada uno ahora. Es lo que el agente reporta, sin comprobar: el tipo, el
 * encargo y la actividad son datos no confiables y se muestran como texto plano.
 *
 * La identidad de un subagente (HU-031) solo sale de `participant.agentId`, que decide el
 * núcleo: nunca se deduce aquí comparando el tipo declarado con nombres del Equipo.
 */
export function RunParticipantsPanel({
  projectId,
  runId,
  live,
  refreshSignal,
  agents,
}: Props) {
  const id = useId();
  const load = useCallback(
    () => getRunParticipants(projectId, runId),
    [projectId, runId],
  );
  const { state, run } = useIpcResource(load);
  const reload = useCallback(() => {
    run(load, { keepData: true });
  }, [run, load]);
  useRefreshSignal(refreshSignal, reload);
  useRunActivity(runId, reload);

  // Respaldo de los avisos: mientras corre, también se relee por intervalo.
  useEffect(() => {
    if (!live) return;
    const timer = setInterval(reload, OUTPUT_POLL_MS);
    return () => {
      clearInterval(timer);
    };
  }, [live, reload]);

  return (
    <section className="run-participants" aria-labelledby={`${id}-title`}>
      <h4 id={`${id}-title`} className="relations__title">
        Participantes
      </h4>
      <p className="field__hint">
        El coordinador y los subagentes que lanzó, con lo que cada uno dice
        estar haciendo. Es lo que reporta el agente, sin comprobar.
      </p>
      {state.status === "loading" && (
        <p className="panel__muted" role="status">
          Cargando participantes…
        </p>
      )}
      {state.status === "error" && (
        <p className="panel__error" role="alert">
          No se pudieron leer los participantes: {state.message}
        </p>
      )}
      {state.status === "ready" &&
        (state.data.participants.length === 0 ? (
          <p className="panel__muted">
            {live
              ? "Todavía sin participantes: el agente no ha empezado su turno."
              : "Sin datos de participantes: el agente no empezó su turno o el intento es anterior a esta función."}
          </p>
        ) : (
          <>
            <ul className="run-participants__list">
              {state.data.participants.map((participant) => (
                <ParticipantItem
                  key={participant.index}
                  participant={participant}
                  agent={
                    participant.index === 0 || participant.agentId === null
                      ? null
                      : (agents?.find((a) => a.id === participant.agentId) ??
                        null)
                  }
                />
              ))}
            </ul>
            {state.data.overflow && (
              <p className="field__hint">
                El agente lanzó más subagentes de los que se distinguen: la
                actividad del resto figura en el coordinador.
              </p>
            )}
          </>
        ))}
    </section>
  );
}

function ParticipantItem({
  participant,
  agent,
}: {
  participant: RunParticipant;
  /** Agente del Equipo asociado por el núcleo; `null` = coordinador o subagente genérico. */
  agent: Agent | null;
}) {
  return (
    <li className="run-participants__item">
      <div className="run-participants__head">
        {agent !== null && (
          <PixelAvatar
            spec={agent.avatar}
            name={agent.name}
            size={32}
            decorative
          />
        )}
        <strong>
          {agent === null
            ? participantName(participant.index, participant.declaredType)
            : `Subagente ${String(participant.index)} · ${agent.name} (A-${String(agent.number)})`}
        </strong>
        {agent === null &&
          participant.index !== 0 &&
          participant.declaredType !== null && (
            <span className="field__hint">no es un agente del Equipo</span>
          )}
        <span
          className={`badge ${
            participant.state === "waiting_permission"
              ? "badge--warn"
              : participant.state === "working"
                ? "badge--ok"
                : ""
          }`}
        >
          {PARTICIPANT_STATE_LABEL[participant.state]}
        </span>
      </div>
      {participant.description !== null && (
        <p className="run-participants__line">
          <span className="run-participants__label">Encargo: </span>
          <span className="run-output__text">{participant.description}</span>
        </p>
      )}
      {participant.activity !== null && participant.activityKind !== null && (
        <p className="run-participants__line">
          <span className="run-participants__label">
            Ahora ({ACTIVITY_KIND_LABEL[participant.activityKind]}):{" "}
          </span>
          <span className="run-output__text">{participant.activity}</span>
        </p>
      )}
      {participant.activity === null && participant.state === "working" && (
        <p className="run-participants__line panel__muted">
          Sin actividad reportada ahora.
        </p>
      )}
    </li>
  );
}
