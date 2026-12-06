import { useId, useRef, useState, type Ref } from "react";
import type { RunExecutor } from "../../contracts/generated/RunExecutor";
import type { RunSummary } from "../../contracts/generated/RunSummary";
import type { SnapshotRepository } from "../../contracts/generated/SnapshotRepository";
import type { StartRunInput } from "../../contracts/generated/StartRunInput";
import type { TestScenario } from "../../contracts/generated/TestScenario";
import {
  newRequestId,
  startRun,
  type UiError,
} from "../../shared/ipc/commands";
import { useMutation } from "../../shared/ipc/useMutation";
import { FieldError } from "../../shared/ui/FieldError";
import { AgentComparison } from "./AgentComparison";
import {
  ExecutorDetails,
  ExecutorFieldset,
  useExecutorAvailability,
  type ExecutorKind,
} from "./ExecutorPicker";
import { ACP_AGENT_NAME, acpAgentOf, executorLabel } from "./runFormat";

const NO_REPOSITORY_HINT =
  "Ningún repositorio de la instantánea tiene commit: vincula al proyecto un repositorio con commits y prepara otro intento.";

interface Props {
  projectId: string;
  runId: string;
  runNumber: number;
  /** Repositorios congelados en la instantánea (solo los que tienen commit sirven). */
  repositories: SnapshotRepository[];
  /** Tope de gasto fijado al preparar el intento (HU-038); `null` = sin tope. */
  costLimitUsdMicros: number | null;
  /** Referencia a la opción de ejecutor elegida, para llevar el foco desde la lista. */
  focusRef?: Ref<HTMLInputElement>;
  onStarted: (run: RunSummary, executor: RunExecutor) => void;
  /** El núcleo rechazó el inicio porque el intento ya cambió: hay que volver a leer. */
  onStale: () => void;
}

/**
 * Pedir el inicio de un intento en cola (HU-018/019/021) con el ejecutor elegido: el proceso
 * de prueba incluido (sin IA), Claude Code o Codex vía ACP. El núcleo es la autoridad: valida
 * el ejecutor (ACP exige un adaptador configurado), el repositorio y que la historia siga
 * ejecutable. La configuración y la sesión de Codex solo sirven para deshabilitar lo que no
 * se puede usar y explicar por qué.
 */
export function StartRunForm({
  projectId,
  runId,
  runNumber,
  repositories,
  costLimitUsdMicros,
  focusRef,
  onStarted,
  onStale,
}: Props) {
  const id = useId();
  const availability = useExecutorAvailability(costLimitUsdMicros);
  const { available } = availability;
  // Por defecto, el proceso de prueba: no lanza IA ni consume saldo sin elegirlo.
  const [kind, setKind] = useState<ExecutorKind>("testProcess");
  const [scenario, setScenario] = useState<TestScenario>("success");
  const [repositoryId, setRepositoryId] = useState("");
  const [localError, setLocalError] = useState<UiError | null>(null);
  // Se conserva al reintentar el mismo envío; cambia al editar.
  const requestId = useRef(newRequestId());
  const start = useMutation(startRun);
  const touch = () => {
    requestId.current = newRequestId();
    start.reset();
    setLocalError(null);
  };

  const withCommit = repositories.filter((r) => r.head !== null);
  const single = withCommit.length === 1 ? withCommit[0] : undefined;
  const choose = withCommit.length > 1;

  const error = localError ?? start.error;
  const executorError =
    error?.field === "executor" || error?.field === "scenario" ? error : null;
  const repositoryError = error?.field === "repositoryId" ? error : null;
  const generalError =
    error && !executorError && !repositoryError ? error : null;
  const executor: RunExecutor =
    kind === "testProcess" ? { kind, scenario } : { kind };

  // La opción marcada puede dejar de estar disponible después de elegirla (al volver a
  // comprobar la sesión de Codex o al releer la configuración): nunca se envía.
  const selectedAgent = acpAgentOf(executor);
  const selectedUnavailable =
    selectedAgent !== null && !available[selectedAgent];

  async function handleSubmit() {
    if (selectedAgent !== null && selectedUnavailable) {
      setLocalError({
        code: "validation",
        field: "executor",
        message: `${ACP_AGENT_NAME[selectedAgent]} ya no está disponible (el motivo está junto a su opción): elige otro ejecutor.`,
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
    const input: StartRunInput = {
      requestId: requestId.current,
      projectId,
      runId,
      executor,
    };
    if (choose) input.repositoryId = repositoryId;
    const result = await start.mutate(input);
    if (result.ok) {
      // Se conserva el requestId: repetir el envío (doble pulsación) es la misma petición.
      onStarted(result.value, executor);
    } else if (
      result.error.code === "invalid_run_transition" ||
      result.error.code === "not_found" ||
      result.error.field === "runId"
    ) {
      onStale();
    }
  }

  const repoErrorId = `${id}-repo-error`;
  const submitDescribedBy = [
    `${id}-executor`,
    // Sin selector, el error del repositorio describe el botón.
    !choose && repositoryError ? repoErrorId : null,
    // Rechazos generales (historia bloqueada, ejecución no disponible…) también lo describen.
    generalError ? `${id}-general-error` : null,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <form
      className="team-form run-start"
      aria-label={`Iniciar el intento #${String(runNumber)}`}
      onSubmit={(event) => {
        event.preventDefault();
        void handleSubmit();
      }}
    >
      <p className="field__hint">
        Crea un worktree y una rama nuevos desde el commit congelado en la
        instantánea y lanza en él el ejecutor elegido. Tu repositorio original
        no se modifica.
      </p>

      <ExecutorFieldset
        id={id}
        availability={availability}
        kind={kind}
        onKindChange={(next) => {
          setKind(next);
          touch();
        }}
        costLimitUsdMicros={costLimitUsdMicros}
        error={executorError}
        focusRef={focusRef}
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
        costLimitUsdMicros={costLimitUsdMicros}
      />

      <p className="field__hint">
        Con Claude Code o Codex (con modelo local o clave de API), el intento se
        atribuye al agente del equipo asignado a la historia: su nombre y su
        avatar no cambian según el ejecutor que elijas.
      </p>
      <details>
        <summary>Comparar los agentes</summary>
        <AgentComparison />
      </details>

      {choose ? (
        <div className="field">
          <label htmlFor={`${id}-repo`}>Repositorio del worktree</label>
          <select
            id={`${id}-repo`}
            value={repositoryId}
            aria-invalid={repositoryError ? true : undefined}
            aria-describedby={repositoryError ? repoErrorId : undefined}
            onChange={(event) => {
              setRepositoryId(event.target.value);
              touch();
            }}
          >
            <option value="">Elige un repositorio…</option>
            {withCommit.map((r) => (
              <option key={r.id} value={r.id}>
                {r.path} ({(r.head ?? "").slice(0, 8)})
              </option>
            ))}
          </select>
          <FieldError id={repoErrorId} error={repositoryError} />
        </div>
      ) : (
        <div className="field">
          <span className="run-start__label">Repositorio del worktree</span>
          {single ? (
            <span className="repo__path">
              {single.path} (commit {(single.head ?? "").slice(0, 8)})
            </span>
          ) : (
            <span className="field__hint">{NO_REPOSITORY_HINT}</span>
          )}
          <FieldError id={repoErrorId} error={repositoryError} />
        </div>
      )}

      {generalError && (
        <div className="run-form__alert" role="alert">
          <p id={`${id}-general-error`}>
            No se pudo iniciar el intento: {generalError.message}
          </p>
        </div>
      )}

      <div className="run-start__actions">
        <button
          type="submit"
          className="button"
          aria-busy={start.pending}
          disabled={start.pending}
          aria-describedby={submitDescribedBy}
        >
          Iniciar
        </button>
        <span id={`${id}-executor`} className="badge run-start__executor">
          {executorLabel(executor)}
        </span>
      </div>
    </form>
  );
}
