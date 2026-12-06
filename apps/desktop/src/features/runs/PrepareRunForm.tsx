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
import { COST_LIMIT_ERROR, costLimitText, parseCostLimit } from "./costLimit";
import {
  AgentSelect,
  CostLimitField,
  SubagentPicker,
  charCount as count,
  countChars,
  visibleSubagents,
} from "./runFormFields";

/** Igual que `MAX_NOTE_CHARS` del núcleo (cuenta caracteres, no unidades UTF-16). */
export const MAX_NOTE_CHARS = 4000;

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
  const subagentIds = visibleSubagents(picked, agents, runAgentId);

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
      <AgentSelect
        id={id}
        assigned={assigned}
        agents={agents}
        value={agentId}
        error={agentError}
        onChange={(next) => {
          setAgentId(next);
          touch();
        }}
      />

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

      <SubagentPicker
        id={id}
        agents={agents}
        runAgentId={runAgentId}
        selected={subagentIds}
        error={subagentsError}
        onChange={(next) => {
          setPicked(next);
          touch();
        }}
      />

      <CostLimitField
        id={id}
        value={shownLimit}
        loading={limitLoading}
        failed={defaultCostLimitFailed}
        error={limitError}
        fixedWhen="al preparar el intento"
        onChange={(text) => {
          setLimitText(text);
          touch();
        }}
      />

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
