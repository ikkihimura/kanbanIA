import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { Agent } from "../../contracts/generated/Agent";
import type { RepositoryLink } from "../../contracts/generated/RepositoryLink";
import type { RunExecutor } from "../../contracts/generated/RunExecutor";
import type { RunSummary } from "../../contracts/generated/RunSummary";
import type { StartNewRunInput } from "../../contracts/generated/StartNewRunInput";
import type { TestScenario } from "../../contracts/generated/TestScenario";
import {
  getStoryRelations,
  listRepositories,
  newRequestId,
  startNewRun,
  type UiError,
} from "../../shared/ipc/commands";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { useMutation } from "../../shared/ipc/useMutation";
import { FieldError } from "../../shared/ui/FieldError";
import { useUnsavedChangesGuard } from "../../shared/ui/useUnsavedChangesGuard";
import { AgentComparison } from "./AgentComparison";
import { ConnectionOffer } from "./ConnectionAssistant";
import { COST_LIMIT_ERROR, costLimitText, parseCostLimit } from "./costLimit";
import {
  ExecutorDetails,
  ExecutorFieldset,
  executorAvailability,
  useExecutorResources,
  type ExecutorKind,
} from "./ExecutorPicker";
import {
  AgentSelect,
  CostLimitField,
  SubagentPicker,
  charCount,
  countChars,
  visibleSubagents,
} from "./runFormFields";
import { ACP_AGENT_NAME, acpAgentOf, executorLabel } from "./runFormat";

/** Igual que el límite de la indicación del núcleo (cuenta caracteres, no unidades UTF-16). */
export const MAX_START_INSTRUCTION_CHARS = 4000;

interface Props {
  projectId: string;
  storyId: string;
  /** Agentes del Equipo (los lee la mesa); `null` mientras cargan o si fallaron. */
  agents: Agent[] | null;
  /**
   * Se llegó con la intención de empezar (atajo «Iniciar» del tablero): el formulario aparece
   * desplegado y con el foco en la indicación. Nunca envía nada por sí solo.
   */
  startRequested?: boolean;
  /** Se llama una vez al montarse: la intención de empezar ya se atendió. */
  onStartRequestSeen?: () => void;
  /** El intento se creó y se pidió su inicio. */
  onStarted: (run: RunSummary) => void;
  /** El núcleo dijo que ya hay un intento activo: hay que volver a leer la mesa. */
  onRunActive: () => void;
}

/**
 * «Empezar a trabajar» desde la Mesa (HU-049): agente, subagentes, tope, ejecutor, repositorio
 * y la indicación de la persona para el coordinador; el núcleo crea el intento y pide su inicio
 * en un paso (`startNewRun`). Plegado por defecto: nada empieza sin pulsar «Empezar».
 */
export function StartFromTable({
  projectId,
  storyId,
  agents,
  startRequested = false,
  onStartRequestSeen,
  onStarted,
  onRunActive,
}: Props) {
  const id = useId();
  useEffect(() => {
    onStartRequestSeen?.();
  }, [onStartRequestSeen]);
  const [expanded, setExpanded] = useState(startRequested);
  // Se monta al desplegarse por primera vez y después solo se oculta: plegar no pierde el
  // borrador.
  const [mounted, setMounted] = useState(startRequested);
  const [focusNonce, setFocusNonce] = useState(startRequested ? 1 : 0);
  const toggleRef = useRef<HTMLButtonElement>(null);

  return (
    <section className="mesa-start" aria-labelledby={`${id}-title`}>
      <h3 id={`${id}-title`} className="mesa-start__title">
        Empezar a trabajar
      </h3>
      <p className="field__hint">
        El agente arranca con tu indicación junto a la historia. Nada empieza
        hasta que pulses «Empezar».
      </p>
      <div className="mesa-start__toggle">
        <button
          ref={toggleRef}
          type="button"
          className={expanded ? "button button--secondary" : "button"}
          aria-expanded={expanded}
          aria-controls={mounted ? `${id}-form` : undefined}
          onClick={() => {
            if (expanded) {
              setExpanded(false);
              return;
            }
            setExpanded(true);
            setMounted(true);
            setFocusNonce((n) => n + 1);
          }}
        >
          Empezar a trabajar…
        </button>
      </div>
      {/* Sin ningún adaptador configurado, ofrece el asistente (HU-046); desplegado, ya lo
          ofrece el campo «Ejecutor». */}
      {!expanded && <ConnectionOffer onlyWhenDisconnected />}
      {mounted && (
        <div id={`${id}-form`} hidden={!expanded}>
          <StartFromTableForm
            projectId={projectId}
            storyId={storyId}
            agents={agents}
            focusNonce={focusNonce}
            onStarted={(run) => {
              setExpanded(false);
              onStarted(run);
            }}
            onRunActive={onRunActive}
          />
        </div>
      )}
    </section>
  );
}

interface FormProps {
  projectId: string;
  storyId: string;
  agents: Agent[] | null;
  /** Cambia cada vez que el formulario se despliega: el foco va a la indicación. */
  focusNonce: number;
  onStarted: (run: RunSummary) => void;
  onRunActive: () => void;
}

function StartFromTableForm({
  projectId,
  storyId,
  agents,
  focusNonce,
  onStarted,
  onRunActive,
}: FormProps) {
  const id = useId();
  const loadRelations = useCallback(
    () => getStoryRelations(projectId, storyId),
    [projectId, storyId],
  );
  const relations = useIpcResource(loadRelations);
  const loadRepositories = useCallback(
    () => listRepositories(projectId),
    [projectId],
  );
  const repositories = useIpcResource(loadRepositories);
  const assigned =
    relations.state.status === "ready" ? relations.state.data.agent : undefined;

  const [instruction, setInstruction] = useState("");
  const [agentId, setAgentId] = useState("");
  // Subagentes marcados, en el orden en que se eligieron.
  const [picked, setPicked] = useState<string[]>([]);
  // Tope de gasto escrito; `null` = sin tocar: se muestra (y se envía) el de la configuración.
  const [limitText, setLimitText] = useState<string | null>(null);
  // Por defecto, el proceso de prueba: no lanza IA ni consume saldo sin elegirlo.
  const [kind, setKind] = useState<ExecutorKind>("testProcess");
  const [scenario, setScenario] = useState<TestScenario>("success");
  const [repositoryId, setRepositoryId] = useState("");
  const [localError, setLocalError] = useState<UiError | null>(null);
  // Se conserva al reintentar el mismo envío; cambia al editar o tras empezar.
  const requestId = useRef(newRequestId());
  const start = useMutation(startNewRun);
  const touch = () => {
    requestId.current = newRequestId();
    start.reset();
    setLocalError(null);
  };

  const resources = useExecutorResources();
  const settings = resources.settings.state;
  const defaultLimit =
    settings.status === "ready"
      ? settings.data.defaultCostLimitUsdMicros
      : undefined;
  const defaultLimitText = costLimitText(defaultLimit ?? null);
  const shownLimit = limitText ?? defaultLimitText;
  const parsedLimit = parseCostLimit(shownLimit);
  const limitMicros = parsedLimit.ok ? parsedLimit.micros : null;
  // La disponibilidad de la clave de API depende del tope que se ve en el campo.
  const availability = executorAvailability(resources, limitMicros);
  // Mientras no se sabe el tope por defecto no se empieza: se crearía sin el tope esperado.
  const limitLoading = settings.status === "loading";
  const limitFailed = settings.status === "error";

  // Agente del intento: el elegido o, por defecto, el asignado a la historia (si se conoce).
  const runAgentId = agentId !== "" ? agentId : (assigned?.id ?? null);
  const subagentIds = visibleSubagents(picked, agents, runAgentId);

  const linked =
    repositories.state.status === "ready" ? repositories.state.data : null;
  const usable: RepositoryLink[] =
    linked?.filter((r) => r.status === "available") ?? [];
  const single = usable.length === 1 ? usable[0] : undefined;
  const choose = usable.length > 1;
  const noRepository = linked !== null && usable.length === 0;

  const executor: RunExecutor =
    kind === "testProcess" ? { kind, scenario } : { kind };
  // La opción marcada puede dejar de estar disponible después de elegirla (al cambiar el
  // tope, al volver a comprobar la sesión de Codex o al releer la configuración): nunca se
  // envía.
  const selectedAgent = acpAgentOf(executor);
  const selectedUnavailable =
    selectedAgent !== null && !availability.available[selectedAgent];

  const dirty =
    instruction.trim() !== "" ||
    agentId !== "" ||
    subagentIds.length > 0 ||
    (limitText !== null && limitText.trim() !== defaultLimitText);
  useUnsavedChangesGuard(dirty);

  // Al desplegarse, el foco va a la indicación (también al llegar desde el tablero).
  const instructionRef = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    if (focusNonce > 0) instructionRef.current?.focus();
  }, [focusNonce]);

  const chars = countChars(instruction);
  const tooLong = chars > MAX_START_INSTRUCTION_CHARS;
  const error = localError ?? start.error;
  const instructionError = error?.field === "instruction" ? error : null;
  const agentError = error?.field === "agentId" ? error : null;
  const subagentsError = error?.field === "subagentIds" ? error : null;
  const limitError = error?.field === "costLimitUsdMicros" ? error : null;
  const executorError =
    error?.field === "executor" || error?.field === "scenario" ? error : null;
  const repositoryError = error?.field === "repositoryId" ? error : null;
  const generalError =
    error &&
    !instructionError &&
    !agentError &&
    !subagentsError &&
    !limitError &&
    !executorError &&
    !repositoryError
      ? error
      : null;

  async function handleSubmit() {
    if (limitLoading || linked === null || noRepository) return;
    if (instruction.trim() === "") {
      setLocalError({
        code: "validation",
        field: "instruction",
        message: "Escribe tu indicación para el coordinador.",
      });
      instructionRef.current?.focus();
      return;
    }
    if (tooLong) {
      setLocalError({
        code: "validation",
        field: "instruction",
        message: `La indicación tiene ${charCount.format(chars)} caracteres; como mucho ${charCount.format(MAX_START_INSTRUCTION_CHARS)}.`,
      });
      instructionRef.current?.focus();
      return;
    }
    if (!parsedLimit.ok) {
      setLocalError({
        code: "validation",
        field: "costLimitUsdMicros",
        message: COST_LIMIT_ERROR,
      });
      return;
    }
    if (selectedAgent !== null && selectedUnavailable) {
      setLocalError({
        code: "validation",
        field: "executor",
        message: `${ACP_AGENT_NAME[selectedAgent]} no está disponible (el motivo está junto a su opción): elige otro ejecutor.`,
      });
      return;
    }
    if (choose && repositoryId === "") {
      setLocalError({
        code: "validation",
        field: "repositoryId",
        message: "Elige el repositorio donde crear el worktree.",
      });
      return;
    }
    const input: StartNewRunInput = {
      requestId: requestId.current,
      projectId,
      storyId,
      // Tal cual: el núcleo la recorta y la valida.
      instruction,
      // Lo que se ve en el campo: `null` = sin tope.
      costLimitUsdMicros: parsedLimit.micros,
      executor,
    };
    if (agentId !== "") input.agentId = agentId;
    if (subagentIds.length > 0) input.subagentIds = subagentIds;
    if (choose) input.repositoryId = repositoryId;
    const result = await start.mutate(input);
    if (result.ok) {
      requestId.current = newRequestId();
      setInstruction("");
      setAgentId("");
      setPicked([]);
      setLimitText(null);
      setRepositoryId("");
      onStarted(result.value);
    } else if (result.error.code === "run_active") {
      onRunActive();
    }
  }

  const instructionDescribedBy = [
    `${id}-instruction-hint`,
    `${id}-instruction-count`,
    instructionError ? `${id}-instruction-error` : null,
  ]
    .filter(Boolean)
    .join(" ");
  const repoErrorId = `${id}-repo-error`;
  const submitBlocked = limitLoading || linked === null || noRepository;
  const submitDescribedBy = [
    `${id}-executor`,
    noRepository ? `${id}-no-repo` : null,
    !choose && repositoryError ? repoErrorId : null,
    generalError ? `${id}-general-error` : null,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <form
      className="team-form run-start mesa-start__form"
      aria-label="Empezar a trabajar"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        void handleSubmit();
      }}
    >
      <div className="field">
        <label htmlFor={`${id}-instruction`}>
          Tu indicación para el coordinador
        </label>
        <textarea
          id={`${id}-instruction`}
          ref={instructionRef}
          rows={5}
          value={instruction}
          required
          aria-invalid={instructionError || tooLong ? true : undefined}
          aria-describedby={instructionDescribedBy}
          onChange={(event) => {
            setInstruction(event.target.value);
            touch();
          }}
        />
        <span id={`${id}-instruction-hint`} className="field__hint">
          Obligatoria. Markdown. Se congela en la instantánea junto a las
          instrucciones de la historia. No incluyas credenciales.
        </span>
        <span
          id={`${id}-instruction-count`}
          className={tooLong ? "field__error" : "field__hint"}
        >
          {charCount.format(chars)} /{" "}
          {charCount.format(MAX_START_INSTRUCTION_CHARS)} caracteres
          {tooLong &&
            `: sobran ${charCount.format(chars - MAX_START_INSTRUCTION_CHARS)}. Acórtala para empezar.`}
        </span>
        <FieldError id={`${id}-instruction-error`} error={instructionError} />
      </div>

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
        failed={limitFailed}
        error={limitError}
        fixedWhen="al empezar el intento"
        onChange={(text) => {
          setLimitText(text);
          touch();
        }}
      />

      <ExecutorFieldset
        id={id}
        availability={availability}
        kind={kind}
        onKindChange={(next) => {
          setKind(next);
          touch();
        }}
        costLimitUsdMicros={limitMicros}
        error={executorError}
        noLimitHint="No disponible: este agente exige un tope de gasto. Escríbelo en «Tope de gasto (USD)»."
      />

      <ExecutorDetails
        id={id}
        kind={kind}
        scenario={scenario}
        onScenarioChange={(next) => {
          setScenario(next);
          touch();
        }}
        ready={availability.ready}
        costLimitUsdMicros={limitMicros}
      />

      <p className="field__hint">
        Con Claude Code o Codex (con modelo local o clave de API), el intento se
        atribuye al agente del intento que elijas arriba: su nombre y su avatar
        no cambian según el ejecutor.
      </p>
      <details>
        <summary>Comparar los agentes</summary>
        <AgentComparison />
      </details>

      <RepositoryField
        id={id}
        state={repositories.state}
        usable={usable}
        single={single}
        choose={choose}
        value={repositoryId}
        error={repositoryError}
        errorId={repoErrorId}
        noRepositoryId={`${id}-no-repo`}
        onRetry={() => {
          repositories.run();
        }}
        onChange={(next) => {
          setRepositoryId(next);
          touch();
        }}
      />

      {generalError && (
        <div className="run-form__alert" role="alert">
          <p id={`${id}-general-error`}>
            No se pudo empezar: {generalError.message}
          </p>
        </div>
      )}

      <div className="run-start__actions">
        <button
          type="submit"
          className="button"
          aria-busy={start.pending}
          disabled={start.pending || submitBlocked}
          aria-describedby={submitDescribedBy}
        >
          Empezar
        </button>
        <span id={`${id}-executor`} className="badge run-start__executor">
          {executorLabel(executor)}
        </span>
      </div>
    </form>
  );
}

interface RepositoryFieldProps {
  id: string;
  state: ReturnType<typeof useIpcResource<RepositoryLink[]>>["state"];
  usable: RepositoryLink[];
  single: RepositoryLink | undefined;
  choose: boolean;
  value: string;
  error: UiError | null;
  errorId: string;
  noRepositoryId: string;
  onRetry: () => void;
  onChange: (repositoryId: string) => void;
}

/**
 * Repositorio del worktree entre los vinculados al proyecto que están disponibles: selector
 * solo si hay más de uno. El núcleo vuelve a comprobar que tenga commit y siga vinculado.
 */
function RepositoryField({
  id,
  state,
  usable,
  single,
  choose,
  value,
  error,
  errorId,
  noRepositoryId,
  onRetry,
  onChange,
}: RepositoryFieldProps) {
  if (choose)
    return (
      <div className="field">
        <label htmlFor={`${id}-repo`}>Repositorio del worktree</label>
        <select
          id={`${id}-repo`}
          value={value}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? errorId : undefined}
          onChange={(event) => {
            onChange(event.target.value);
          }}
        >
          <option value="">Elige un repositorio…</option>
          {usable.map((r) => (
            <option key={r.id} value={r.id}>
              {r.name} ({r.path})
            </option>
          ))}
        </select>
        <FieldError id={errorId} error={error} />
      </div>
    );
  return (
    <div className="field">
      <span className="run-start__label">Repositorio del worktree</span>
      {state.status === "loading" ? (
        <span className="field__hint" role="status">
          Leyendo los repositorios del proyecto…
        </span>
      ) : state.status === "error" ? (
        <div role="alert" className="panel__error">
          <p>No se pudieron leer los repositorios: {state.message}</p>
          <button
            type="button"
            className="button button--secondary"
            onClick={onRetry}
          >
            Volver a leer los repositorios
          </button>
        </div>
      ) : single ? (
        <span className="repo__path">
          {single.name} ({single.path})
        </span>
      ) : (
        <span id={noRepositoryId} className="field__hint">
          No se puede empezar: el proyecto no tiene ningún repositorio vinculado
          disponible. Vincula uno con commits en Configuración → Repositorios
          del proyecto.
        </span>
      )}
      <FieldError id={errorId} error={error} />
    </div>
  );
}
