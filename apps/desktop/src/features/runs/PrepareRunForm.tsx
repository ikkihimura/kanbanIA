import { useEffect, useId, useRef, useState } from "react";
import type { Agent } from "../../contracts/generated/Agent";
import type { AgentRef } from "../../contracts/generated/AgentRef";
import type { CreateRunInput } from "../../contracts/generated/CreateRunInput";
import type { RunSummary } from "../../contracts/generated/RunSummary";
import {
  createRun,
  newRequestId,
  type UiError,
} from "../../shared/ipc/commands";
import { useMutation } from "../../shared/ipc/useMutation";
import { FieldError } from "../../shared/ui/FieldError";
import { PixelAvatar } from "../team/PixelAvatar";
import {
  COST_LIMIT_ERROR,
  COST_LIMIT_HINT,
  costLimitText,
  parseCostLimit,
} from "./costLimit";

/** Igual que `MAX_NOTE_CHARS` del núcleo (cuenta caracteres, no unidades UTF-16). */
export const MAX_NOTE_CHARS = 4000;

/** Igual que `MAX_RUN_SUBAGENTS` del núcleo (HU-031). */
export const MAX_RUN_SUBAGENTS = 8;

const count = new Intl.NumberFormat("es");

/** Puntos de código, como `chars().count()` en el núcleo (no unidades UTF-16 ni grafemas). */
function countChars(text: string): number {
  let n = 0;
  for (let i = 0; i < text.length; i += 1) {
    const code = text.charCodeAt(i);
    // Un par sustituto (alto + bajo) es un solo punto de código.
    if (code >= 0xdc00 && code <= 0xdfff && i > 0) {
      const prev = text.charCodeAt(i - 1);
      if (prev >= 0xd800 && prev <= 0xdbff) continue;
    }
    n += 1;
  }
  return n;
}

interface Props {
  projectId: string;
  storyId: string;
  /**
   * Agente asignado a la historia (opción por defecto); `null` si no hay y `undefined` si aún no
   * se sabe (cargando o error).
   */
  assigned: AgentRef | null | undefined;
  /** Agentes del equipo; `null` mientras cargan o si fallaron. */
  agents: Agent[] | null;
  /**
   * Tope de gasto por defecto de la configuración (HU-038), con el que se rellena el campo:
   * `null` = no hay y `undefined` = aún no se sabe (cargando).
   */
  defaultCostLimitUsdMicros: number | null | undefined;
  /** No se pudo leer la configuración: el campo empieza vacío y se avisa. */
  defaultCostLimitFailed?: boolean;
  onCreated: (run: RunSummary) => void;
  /** Intento activo de la historia según la última lista cargada. */
  activeRun: RunSummary | null;
  /** Abrir el detalle de un intento (acción de la alerta `run_active`). */
  onShowRun: (runId: string) => void;
  /** El núcleo dijo que ya hay un intento activo: hay que recargar la lista. */
  onRunActive: () => void;
  /** Hay texto o agente elegidos sin enviar (para avisar antes de salir). */
  onDirtyChange: (dirty: boolean) => void;
}

/**
 * Preparar un intento (HU-017): agente y nota opcional; el núcleo genera las instrucciones.
 * Desde HU-031 también se eligen los agentes del Equipo disponibles como subagentes.
 */
export function PrepareRunForm({
  projectId,
  storyId,
  assigned,
  agents,
  defaultCostLimitUsdMicros,
  defaultCostLimitFailed = false,
  onCreated,
  activeRun,
  onShowRun,
  onRunActive,
  onDirtyChange,
}: Props) {
  const id = useId();
  const [agentId, setAgentId] = useState("");
  const [note, setNote] = useState("");
  // Subagentes marcados, en el orden en que se eligieron.
  const [picked, setPicked] = useState<string[]>([]);
  // Tope de gasto escrito; `null` = sin tocar: se muestra (y se envía) el de la configuración.
  const [limitText, setLimitText] = useState<string | null>(null);
  const [limitInvalid, setLimitInvalid] = useState(false);
  const defaultLimitText = costLimitText(defaultCostLimitUsdMicros ?? null);
  const shownLimit = limitText ?? defaultLimitText;
  // Mientras no se sabe el tope por defecto no se prepara: se crearía sin el tope esperado.
  const limitLoading =
    defaultCostLimitUsdMicros === undefined && !defaultCostLimitFailed;
  // Se conserva al reintentar el mismo envío; cambia al editar o tras crear.
  const requestId = useRef(newRequestId());
  const create = useMutation(createRun);
  const touch = () => {
    requestId.current = newRequestId();
    create.reset();
    setLimitInvalid(false);
  };

  // Agente del intento: el elegido o, por defecto, el asignado a la historia (si se conoce).
  const runAgentId = agentId !== "" ? agentId : (assigned?.id ?? null);
  // Lo que se envía es lo que se ve marcado: nunca el agente del intento, ni uno que ya no
  // cumpla las condiciones o no esté en el Equipo cargado.
  const subagentIds = picked.filter((pickedId) => {
    const agent = agents?.find((a) => a.id === pickedId);
    return (
      agent !== undefined && agent.id !== runAgentId && canBeSubagent(agent)
    );
  });
  const atLimit = subagentIds.length >= MAX_RUN_SUBAGENTS;
  const hasCandidates = (agents ?? []).some((a) => a.id !== runAgentId);

  const dirty =
    agentId !== "" ||
    note.trim() !== "" ||
    subagentIds.length > 0 ||
    (limitText !== null && limitText.trim() !== defaultLimitText);
  useEffect(() => {
    onDirtyChange(dirty);
  }, [dirty, onDirtyChange]);
  useEffect(
    () => () => {
      onDirtyChange(false);
    },
    [onDirtyChange],
  );

  const noteChars = countChars(note);
  const tooLong = noteChars > MAX_NOTE_CHARS;
  const error = create.error;
  const noteError = error?.field === "note" ? error : null;
  const agentError = error?.field === "agentId" ? error : null;
  const subagentsError = error?.field === "subagentIds" ? error : null;
  const limitError: UiError | null = limitInvalid
    ? {
        code: "validation",
        field: "costLimitUsdMicros",
        message: COST_LIMIT_ERROR,
      }
    : error?.field === "costLimitUsdMicros"
      ? error
      : null;
  const generalError: UiError | null =
    error && !noteError && !agentError && !subagentsError && !limitError
      ? error
      : null;

  // El agente asignado es la opción por defecto («»: el núcleo usa el asignado).
  // Lo elegido sigue en la lista aunque pase a ser el asignado: lo enviado es lo que se ve.
  const others = (agents ?? []).filter(
    (a) => a.id !== assigned?.id || a.id === agentId,
  );

  async function handleSubmit() {
    if (tooLong || limitLoading) return;
    const limit = parseCostLimit(shownLimit);
    if (!limit.ok) {
      setLimitInvalid(true);
      return;
    }
    const input: CreateRunInput = {
      requestId: requestId.current,
      projectId,
      storyId,
      // Lo que se ve en el campo: `null` = sin tope.
      costLimitUsdMicros: limit.micros,
    };
    if (agentId !== "") input.agentId = agentId;
    if (note.trim() !== "") input.note = note;
    if (subagentIds.length > 0) input.subagentIds = subagentIds;
    const result = await create.mutate(input);
    if (result.ok) {
      requestId.current = newRequestId();
      setAgentId("");
      setNote("");
      setPicked([]);
      setLimitText(null);
      onCreated(result.value);
    } else if (result.error.code === "run_active") {
      onRunActive();
    }
  }

  const noteDescribedBy = [
    `${id}-note-hint`,
    `${id}-note-count`,
    noteError ? `${id}-note-error` : null,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <form
      className="team-form"
      aria-label="Preparar intento"
      onSubmit={(event) => {
        event.preventDefault();
        void handleSubmit();
      }}
    >
      <div className="field">
        <label htmlFor={`${id}-agent`}>Agente del intento</label>
        <select
          id={`${id}-agent`}
          value={agentId}
          aria-invalid={agentError ? true : undefined}
          aria-describedby={agentError ? `${id}-agent-error` : undefined}
          onChange={(event) => {
            setAgentId(event.target.value);
            touch();
          }}
        >
          <option value="">
            {assigned === undefined
              ? "Asignado a la historia"
              : assigned === null
                ? "Asignado a la historia (no hay ninguno)"
                : `Asignado a la historia: A-${String(assigned.number)} ${assigned.name}`}
          </option>
          {others.map((a) => (
            <option key={a.id} value={a.id}>
              A-{a.number} {a.name}
            </option>
          ))}
        </select>
        <FieldError id={`${id}-agent-error`} error={agentError} />
      </div>

      <div className="field">
        <label htmlFor={`${id}-note`}>Nota para el agente (opcional)</label>
        <textarea
          id={`${id}-note`}
          rows={3}
          value={note}
          aria-invalid={noteError || tooLong ? true : undefined}
          aria-describedby={noteDescribedBy}
          onChange={(event) => {
            setNote(event.target.value);
            touch();
          }}
        />
        <span id={`${id}-note-hint`} className="field__hint">
          Markdown. Se añade a las instrucciones que genera la app. No incluyas
          credenciales.
        </span>
        <span
          id={`${id}-note-count`}
          className={tooLong ? "field__error" : "field__hint"}
        >
          {count.format(noteChars)} / {count.format(MAX_NOTE_CHARS)} caracteres
          {tooLong &&
            `: sobran ${count.format(noteChars - MAX_NOTE_CHARS)}. Acórtala para preparar el intento.`}
        </span>
        <FieldError id={`${id}-note-error`} error={noteError} />
      </div>

      <fieldset
        className="field subagent-picker"
        aria-describedby={
          subagentsError
            ? `${id}-subagents-hint ${id}-subagents-error`
            : `${id}-subagents-hint`
        }
      >
        <legend>Subagentes del Equipo (opcional)</legend>
        <span id={`${id}-subagents-hint`} className="field__hint">
          Agentes del Equipo que el coordinador podrá usar como subagentes, como
          mucho {MAX_RUN_SUBAGENTS}. Solo se usan con Claude Code; con Codex o
          el proceso de prueba se ignoran.
        </span>
        {agents === null ? (
          <p className="panel__muted">
            Los agentes del Equipo aún no están disponibles.
          </p>
        ) : !hasCandidates ? (
          <p className="panel__muted">
            No hay otros agentes en el Equipo: créalos en «Equipo» para usarlos
            como subagentes.
          </p>
        ) : (
          <>
            <ul className="subagent-picker__list">
              {agents.map((agent) => {
                const checked = subagentIds.includes(agent.id);
                const reason =
                  agent.id === runAgentId
                    ? "Es el agente del intento: no puede ser su propio subagente."
                    : !canBeSubagent(agent)
                      ? "No se puede elegir: necesita rol o especialidad (añádelos en «Equipo»)."
                      : atLimit && !checked
                        ? `No se puede elegir: ya hay ${String(MAX_RUN_SUBAGENTS)} subagentes, el máximo.`
                        : null;
                const optionId = `${id}-subagent-${agent.id}`;
                return (
                  <li key={agent.id} className="subagent-picker__item">
                    <PixelAvatar
                      spec={agent.avatar}
                      name={agent.name}
                      size={32}
                      decorative
                    />
                    <div className="subagent-picker__body">
                      <label className="checkbox subagent-picker__option">
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={reason !== null}
                          aria-describedby={`${optionId}-about`}
                          onChange={(event) => {
                            const on = event.target.checked;
                            // Se parte de lo visible: lo marcado que ya no se puede enviar se olvida.
                            setPicked(
                              on
                                ? [...subagentIds, agent.id]
                                : subagentIds.filter((s) => s !== agent.id),
                            );
                            touch();
                          }}
                        />
                        A-{agent.number} {agent.name}
                      </label>
                      <span id={`${optionId}-about`} className="field__hint">
                        {describeProfile(agent)}
                        {reason !== null && ` ${reason}`}
                      </span>
                    </div>
                  </li>
                );
              })}
            </ul>
            <p className="field__hint" role="status">
              {subagentIds.length === 0
                ? "Ningún subagente elegido."
                : `${String(subagentIds.length)} de ${String(MAX_RUN_SUBAGENTS)} subagentes elegidos.`}
            </p>
          </>
        )}
        <FieldError id={`${id}-subagents-error`} error={subagentsError} />
      </fieldset>

      <div className="field">
        <label htmlFor={`${id}-cost-limit`}>Tope de gasto (USD)</label>
        <input
          id={`${id}-cost-limit`}
          type="text"
          inputMode="decimal"
          autoComplete="off"
          value={shownLimit}
          disabled={limitLoading}
          aria-invalid={limitError ? true : undefined}
          aria-describedby={
            limitError
              ? `${id}-cost-limit-hint ${id}-cost-limit-error`
              : `${id}-cost-limit-hint`
          }
          onChange={(event) => {
            setLimitText(event.target.value);
            touch();
          }}
        />
        <span id={`${id}-cost-limit-hint`} className="field__hint">
          {COST_LIMIT_HINT} El proceso de prueba no gasta. Al alcanzarlo, el
          intento se cancela y queda «Fallido». Se fija al preparar el intento y
          no se puede cambiar después.
          {limitLoading && " Leyendo el tope por defecto…"}
          {defaultCostLimitFailed &&
            " No se pudo leer el tope por defecto de «Sistema»: escribe uno si lo quieres."}
        </span>
        <FieldError id={`${id}-cost-limit-error`} error={limitError} />
      </div>

      {generalError && (
        <div className="run-form__alert" role="alert">
          <p>No se pudo preparar el intento: {generalError.message}</p>
          {generalError.code === "run_active" && activeRun && (
            <button
              type="button"
              className="button button--secondary"
              onClick={() => {
                onShowRun(activeRun.id);
              }}
            >
              Ver el intento #{activeRun.number} activo
            </button>
          )}
        </div>
      )}

      <div>
        <button
          type="submit"
          className="button"
          aria-busy={create.pending}
          disabled={create.pending || tooLong || limitLoading}
        >
          Preparar intento
        </button>
      </div>
    </form>
  );
}

/** El núcleo rechaza como subagente a un agente sin rol ni especialidad. */
function canBeSubagent(agent: Agent): boolean {
  return agent.role.trim() !== "" || agent.specialty.trim() !== "";
}

/** Especialidad y rol en una línea (datos de la persona, texto plano). */
function describeProfile(agent: Agent): string {
  const parts = [
    agent.specialty.trim() === ""
      ? null
      : `Especialidad: ${agent.specialty.trim()}.`,
    agent.role.trim() === "" ? null : `Rol: ${agent.role.trim()}.`,
  ].filter((part) => part !== null);
  return parts.length === 0 ? "Sin rol ni especialidad." : parts.join(" ");
}
