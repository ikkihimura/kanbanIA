import { useId, useState, type ReactNode } from "react";
import type { AcpAdapterCheck } from "../../contracts/generated/AcpAdapterCheck";
import type { AcpAgent } from "../../contracts/generated/AcpAgent";
import type { LocalModelCheck } from "../../contracts/generated/LocalModelCheck";
import type { NodeCandidate } from "../../contracts/generated/NodeCandidate";
import type { RunSettings } from "../../contracts/generated/RunSettings";
import {
  checkAcpAdapter,
  checkLocalModel,
  findNodeCandidates,
  getCodexHomeStatus,
  getRunSettings,
  updateRunSettings,
  type UiError,
} from "../../shared/ipc/commands";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { useMutation } from "../../shared/ipc/useMutation";
import { FieldError } from "../../shared/ui/FieldError";
import { ApiKeyPanel } from "./ApiKeyPanel";
import { useUnsavedChangesGuard } from "../../shared/ui/useUnsavedChangesGuard";
import {
  COST_LIMIT_ERROR,
  COST_LIMIT_HINT,
  costLimitText,
  parseCostLimit,
} from "./costLimit";
import {
  ACP_AGENT_NAME,
  describeAgentIdentity,
  describeCapabilities,
  formatCost,
} from "./runFormat";

/** Iguales que los límites del núcleo (`run_settings`); el núcleo vuelve a validarlos. */
export const CONCURRENCY_LIMITS = { min: 1, max: 8 } as const;
export const TIMEOUT_LIMITS = { min: 1, max: 240 } as const;
export const RETENTION_LIMITS = { min: 1, max: 3650 } as const;
/** Minutos sin indicaciones antes de cerrar una sesión (HU-048). */
export const IDLE_LIMITS = { min: 1, max: 120 } as const;

type Field =
  | "maxConcurrency"
  | "timeoutMinutes"
  | "idleMinutes"
  | "retentionDays"
  | "defaultCostLimitUsdMicros"
  | "localModelBaseUrl"
  | "localModelName"
  | "claudeAcpPath"
  | "codexAcpPath"
  | "nodePath";

/**
 * Comprobación por agente; función de módulo para que `useMutation` la reciba estable. Usa
 * las rutas escritas (sin guardar): la del adaptador y la de node (vacía = sin ruta de node).
 */
function checkAdapter({
  agent,
  path,
  nodePath,
}: {
  agent: AcpAgent;
  path: string;
  nodePath: string;
}): Promise<AcpAdapterCheck> {
  return checkAcpAdapter(agent, path, nodePath);
}

/** «Buscar node» con la forma que espera `useMutation` (sin argumentos). */
function searchNode(): Promise<NodeCandidate[]> {
  return findNodeCandidates();
}

/** Una sugerencia de node en una línea: origen y versión (según su carpeta). */
export function describeNodeCandidate(candidate: NodeCandidate): string {
  if (candidate.version === null) return candidate.source;
  const major = /^v?(\d+)\./i.exec(candidate.version);
  const old = major !== null && Number(major[1]) < 22;
  return `${candidate.source} · ${candidate.version}${old ? " · anterior a 22: los adaptadores no la admiten" : ""}`;
}

/**
 * Comando para iniciar sesión en la carpeta de Codex de la app desde una shell POSIX (zsh,
 * bash). Comillas simples: nada se interpreta dentro; una `'` se escribe `'\''`.
 */
export function codexLoginCommand(path: string): string {
  return `CODEX_HOME='${path.replaceAll("'", "'\\''")}' codex login`;
}

/**
 * El mismo comando para PowerShell (Windows). En comillas simples nada se interpreta y una
 * `'` se escribe `''`.
 */
export function codexLoginCommandPowerShell(path: string): string {
  return `$env:CODEX_HOME='${path.replaceAll("'", "''")}'; codex login`;
}

/** Resultado de «Comprobar adaptador» en una línea (lo que declaró el adaptador). */
export function describeAdapterCheck(check: AcpAdapterCheck): string {
  return `Responde: ${describeAgentIdentity(check)} · ACP v${String(check.protocolVersion)} · capacidades: ${describeCapabilities(check.capabilities)}`;
}

function parseInRange(
  text: string,
  limits: { min: number; max: number },
): number | null {
  if (!/^\d+$/.test(text.trim())) return null;
  const value = Number(text.trim());
  return value >= limits.min && value <= limits.max ? value : null;
}

function isRunSettings(value: unknown): value is RunSettings {
  if (typeof value !== "object" || value === null) return false;
  const v = value as Record<string, unknown>;
  return (
    typeof v.maxConcurrency === "number" &&
    typeof v.timeoutMinutes === "number" &&
    typeof v.idleMinutes === "number" &&
    (typeof v.claudeAcpPath === "string" || v.claudeAcpPath === null) &&
    (typeof v.codexAcpPath === "string" || v.codexAcpPath === null) &&
    (typeof v.nodePath === "string" || v.nodePath === null) &&
    typeof v.approvalNotifications === "boolean" &&
    typeof v.retentionDays === "number" &&
    (typeof v.defaultCostLimitUsdMicros === "number" ||
      v.defaultCostLimitUsdMicros === null) &&
    (typeof v.localModelBaseUrl === "string" || v.localModelBaseUrl === null) &&
    (typeof v.localModelName === "string" || v.localModelName === null) &&
    typeof v.revision === "number"
  );
}

/**
 * Sección «Ejecuciones» de «Sistema» (HU-018/019/021): concurrencia, tiempo máximo,
 * adaptadores ACP de Claude Code y Codex, y la carpeta de Codex propia de la app.
 */
export function RunSettingsPanel() {
  const id = useId();
  const { state, run } = useIpcResource(getRunSettings);

  return (
    <section className="panel" aria-labelledby={`${id}-title`}>
      <h2 id={`${id}-title`} className="panel__title">
        Ejecuciones
      </h2>
      <p className="field__hint">
        Límites de las ejecuciones, adaptadores de Claude Code y Codex y clave
        de API de Anthropic para todo el perfil de datos.
      </p>
      {state.status === "loading" && (
        <p className="panel__muted" role="status">
          Cargando configuración…
        </p>
      )}
      {state.status === "error" && (
        <div>
          <p className="panel__error" role="alert">
            No se pudo cargar la configuración: {state.message}
          </p>
          <button
            type="button"
            className="button"
            onClick={() => {
              run(getRunSettings);
            }}
          >
            Reintentar
          </button>
        </div>
      )}
      {state.status === "ready" && <SettingsForm initial={state.data} />}
      {/* Formulario propio (no anidado): la clave no se guarda con el resto ni en su estado. */}
      <ApiKeyPanel />
    </section>
  );
}

function SettingsForm({ initial }: { initial: RunSettings }) {
  const id = useId();
  // Configuración que el formulario conoce (revisión para `expectedRevision`).
  const [base, setBase] = useState(initial);
  const [concurrency, setConcurrency] = useState(
    String(initial.maxConcurrency),
  );
  const [timeout, setTimeoutText] = useState(String(initial.timeoutMinutes));
  const [idle, setIdle] = useState(String(initial.idleMinutes));
  const [acpPath, setAcpPath] = useState(initial.claudeAcpPath ?? "");
  const [codexPath, setCodexPath] = useState(initial.codexAcpPath ?? "");
  const [nodePath, setNodePath] = useState(initial.nodePath ?? "");
  const [notify, setNotify] = useState(initial.approvalNotifications);
  const [retention, setRetention] = useState(String(initial.retentionDays));
  // Tope de gasto por defecto en dólares, como texto (coma o punto); vacío = sin tope.
  const [costLimit, setCostLimit] = useState(
    costLimitText(initial.defaultCostLimitUsdMicros),
  );
  // Modelo local (HU-037): dirección del servicio y nombre del modelo; vacío = no configurado.
  const [localUrl, setLocalUrl] = useState(initial.localModelBaseUrl ?? "");
  const [localModel, setLocalModel] = useState(initial.localModelName ?? "");
  const [localErrors, setLocalErrors] = useState<
    Partial<Record<Field, UiError>>
  >({});
  const [message, setMessage] = useState("");
  const [conflict, setConflict] = useState<RunSettings | null>(null);
  const save = useMutation(updateRunSettings);
  // Valores escritos sin guardar: cerrar la ventana pide confirmación.
  const dirty =
    concurrency !== String(base.maxConcurrency) ||
    timeout !== String(base.timeoutMinutes) ||
    idle !== String(base.idleMinutes) ||
    acpPath !== (base.claudeAcpPath ?? "") ||
    codexPath !== (base.codexAcpPath ?? "") ||
    nodePath !== (base.nodePath ?? "") ||
    notify !== base.approvalNotifications ||
    retention !== String(base.retentionDays) ||
    costLimit.trim() !== costLimitText(base.defaultCostLimitUsdMicros) ||
    localUrl.trim() !== (base.localModelBaseUrl ?? "") ||
    localModel.trim() !== (base.localModelName ?? "");
  useUnsavedChangesGuard(dirty);

  const touch = () => {
    save.reset();
    setMessage("");
    setLocalErrors({});
  };

  async function handleSubmit() {
    const maxConcurrency = parseInRange(concurrency, CONCURRENCY_LIMITS);
    const timeoutMinutes = parseInRange(timeout, TIMEOUT_LIMITS);
    const idleMinutes = parseInRange(idle, IDLE_LIMITS);
    const retentionDays = parseInRange(retention, RETENTION_LIMITS);
    const defaultCostLimit = parseCostLimit(costLimit);
    const errors: Partial<Record<Field, UiError>> = {};
    if (maxConcurrency === null)
      errors.maxConcurrency = {
        code: "validation",
        field: "maxConcurrency",
        message: `Escribe un número entero entre ${String(CONCURRENCY_LIMITS.min)} y ${String(CONCURRENCY_LIMITS.max)}.`,
      };
    if (timeoutMinutes === null)
      errors.timeoutMinutes = {
        code: "validation",
        field: "timeoutMinutes",
        message: `Escribe un número entero de minutos entre ${String(TIMEOUT_LIMITS.min)} y ${String(TIMEOUT_LIMITS.max)}.`,
      };
    if (idleMinutes === null)
      errors.idleMinutes = {
        code: "validation",
        field: "idleMinutes",
        message: `Escribe un número entero de minutos entre ${String(IDLE_LIMITS.min)} y ${String(IDLE_LIMITS.max)}.`,
      };
    if (retentionDays === null)
      errors.retentionDays = {
        code: "validation",
        field: "retentionDays",
        message: `Escribe un número entero de días entre ${String(RETENTION_LIMITS.min)} y ${String(RETENTION_LIMITS.max)}.`,
      };
    if (!defaultCostLimit.ok)
      errors.defaultCostLimitUsdMicros = {
        code: "validation",
        field: "defaultCostLimitUsdMicros",
        message: COST_LIMIT_ERROR,
      };
    setLocalErrors(errors);
    setMessage("");
    if (
      maxConcurrency === null ||
      timeoutMinutes === null ||
      idleMinutes === null ||
      retentionDays === null ||
      !defaultCostLimit.ok
    )
      return;

    const trimmedPath = acpPath.trim();
    const trimmedCodex = codexPath.trim();
    const trimmedNode = nodePath.trim();
    const result = await save.mutate({
      expectedRevision: base.revision,
      maxConcurrency,
      timeoutMinutes,
      // Siempre se envía: si faltara, el núcleo lo borraría. Vacío = no configurado.
      claudeAcpPath: trimmedPath === "" ? null : trimmedPath,
      codexAcpPath: trimmedCodex === "" ? null : trimmedCodex,
      nodePath: trimmedNode === "" ? null : trimmedNode,
      // También obligatorio: sin él, el núcleo rechaza la petición.
      approvalNotifications: notify,
      // Se envía siempre (ausente = no cambia, pero así guarda lo que se ve).
      retentionDays,
      // Igual: ausente lo conservaría, pero se guarda lo que se ve.
      idleMinutes,
      // Siempre se envía: `null` quita el tope (ausente lo conservaría).
      defaultCostLimitUsdMicros: defaultCostLimit.micros,
      // Igual: se envían siempre; `null` los quita (ausentes se conservarían).
      localModelBaseUrl: localUrl.trim() === "" ? null : localUrl.trim(),
      localModelName: localModel.trim() === "" ? null : localModel.trim(),
    });
    if (result.ok) {
      setBase(result.value);
      setConflict(null);
      setConcurrency(String(result.value.maxConcurrency));
      setTimeoutText(String(result.value.timeoutMinutes));
      setIdle(String(result.value.idleMinutes));
      setAcpPath(result.value.claudeAcpPath ?? "");
      setCodexPath(result.value.codexAcpPath ?? "");
      setNodePath(result.value.nodePath ?? "");
      setNotify(result.value.approvalNotifications);
      setRetention(String(result.value.retentionDays));
      setCostLimit(costLimitText(result.value.defaultCostLimitUsdMicros));
      // La dirección vuelve normalizada por el núcleo (p. ej. sin barra final).
      setLocalUrl(result.value.localModelBaseUrl ?? "");
      setLocalModel(result.value.localModelName ?? "");
      setMessage("Configuración guardada.");
    } else if (
      result.error.code === "conflict" &&
      isRunSettings(result.error.current)
    ) {
      // Se adopta la revisión vigente y se conservan los valores escritos: guardar de nuevo
      // los aplicará sobre la configuración actual (que se muestra para decidir).
      setBase(result.error.current);
      setConflict(result.error.current);
    }
  }

  const serverError = save.error;
  const fieldError = (field: Field): UiError | null =>
    localErrors[field] ?? (serverError?.field === field ? serverError : null);
  const concurrencyError = fieldError("maxConcurrency");
  const timeoutError = fieldError("timeoutMinutes");
  const idleError = fieldError("idleMinutes");
  const retentionError = fieldError("retentionDays");
  const costLimitError = fieldError("defaultCostLimitUsdMicros");
  const generalError =
    serverError &&
    serverError.code !== "conflict" &&
    serverError.field !== "maxConcurrency" &&
    serverError.field !== "timeoutMinutes" &&
    serverError.field !== "idleMinutes" &&
    serverError.field !== "retentionDays" &&
    serverError.field !== "defaultCostLimitUsdMicros" &&
    serverError.field !== "localModelBaseUrl" &&
    serverError.field !== "localModelName" &&
    serverError.field !== "claudeAcpPath" &&
    serverError.field !== "codexAcpPath" &&
    serverError.field !== "nodePath"
      ? serverError
      : null;

  const describe = (hint: string, error: UiError | null, errorId: string) =>
    [hint, error ? errorId : null].filter(Boolean).join(" ");

  return (
    <form
      className="team-form"
      aria-label="Configuración de ejecuciones"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        void handleSubmit();
      }}
    >
      <div className="field">
        <label htmlFor={`${id}-concurrency`}>Ejecuciones a la vez</label>
        <input
          id={`${id}-concurrency`}
          type="number"
          inputMode="numeric"
          min={CONCURRENCY_LIMITS.min}
          max={CONCURRENCY_LIMITS.max}
          step={1}
          value={concurrency}
          aria-invalid={concurrencyError ? true : undefined}
          aria-describedby={describe(
            `${id}-concurrency-hint`,
            concurrencyError,
            `${id}-concurrency-error`,
          )}
          onChange={(event) => {
            setConcurrency(event.target.value);
            touch();
          }}
        />
        <span id={`${id}-concurrency-hint`} className="field__hint">
          Entre {CONCURRENCY_LIMITS.min} y {CONCURRENCY_LIMITS.max}. Los demás
          esperan en cola. Bajar el límite no detiene los que ya corren.
        </span>
        <FieldError id={`${id}-concurrency-error`} error={concurrencyError} />
      </div>

      <div className="field">
        <label htmlFor={`${id}-timeout`}>
          Tiempo máximo por turno (minutos)
        </label>
        <input
          id={`${id}-timeout`}
          type="number"
          inputMode="numeric"
          min={TIMEOUT_LIMITS.min}
          max={TIMEOUT_LIMITS.max}
          step={1}
          value={timeout}
          aria-invalid={timeoutError ? true : undefined}
          aria-describedby={describe(
            `${id}-timeout-hint`,
            timeoutError,
            `${id}-timeout-error`,
          )}
          onChange={(event) => {
            setTimeoutText(event.target.value);
            touch();
          }}
        />
        <span id={`${id}-timeout-hint`} className="field__hint">
          Entre {TIMEOUT_LIMITS.min} y {TIMEOUT_LIMITS.max}. Con un agente es el
          plazo de cada turno de la sesión (cada turno estrena plazo); con el
          proceso de prueba, el del proceso. Al superarlo se detienen el proceso
          y sus hijos, y el intento queda «Fallido». Cada ejecución usa el valor
          vigente al salir de la cola.
        </span>
        <FieldError id={`${id}-timeout-error`} error={timeoutError} />
      </div>

      <div className="field">
        <label htmlFor={`${id}-idle`}>
          Minutos sin indicaciones antes de cerrar la sesión
        </label>
        <input
          id={`${id}-idle`}
          type="number"
          inputMode="numeric"
          min={IDLE_LIMITS.min}
          max={IDLE_LIMITS.max}
          step={1}
          value={idle}
          aria-invalid={idleError ? true : undefined}
          aria-describedby={describe(
            `${id}-idle-hint`,
            idleError,
            `${id}-idle-error`,
          )}
          onChange={(event) => {
            setIdle(event.target.value);
            touch();
          }}
        />
        <span id={`${id}-idle-hint`} className="field__hint">
          Entre {IDLE_LIMITS.min} y {IDLE_LIMITS.max}. Cuando un agente termina
          su turno, la sesión queda abierta esperando tu indicación; pasado este
          tiempo sin ninguna se cierra sola y el intento queda «Completado». Una
          sesión en espera ocupa un hueco de ejecución.
        </span>
        <FieldError id={`${id}-idle-error`} error={idleError} />
      </div>

      <div className="field">
        <label htmlFor={`${id}-cost-limit`}>
          Tope de gasto por defecto (USD)
        </label>
        <input
          id={`${id}-cost-limit`}
          type="text"
          inputMode="decimal"
          autoComplete="off"
          value={costLimit}
          aria-invalid={costLimitError ? true : undefined}
          aria-describedby={describe(
            `${id}-cost-limit-hint`,
            costLimitError,
            `${id}-cost-limit-error`,
          )}
          onChange={(event) => {
            setCostLimit(event.target.value);
            touch();
          }}
        />
        <span id={`${id}-cost-limit-hint`} className="field__hint">
          {COST_LIMIT_HINT} Es el valor que se propone al preparar un intento;
          no cambia los intentos ya preparados. Al alcanzarlo, el intento se
          cancela y queda «Fallido».
        </span>
        <FieldError id={`${id}-cost-limit-error`} error={costLimitError} />
      </div>

      <div className="field">
        <label htmlFor={`${id}-retention`}>
          Antigüedad para proponer limpieza (días)
        </label>
        <input
          id={`${id}-retention`}
          type="number"
          inputMode="numeric"
          min={RETENTION_LIMITS.min}
          max={RETENTION_LIMITS.max}
          step={1}
          value={retention}
          aria-invalid={retentionError ? true : undefined}
          aria-describedby={describe(
            `${id}-retention-hint`,
            retentionError,
            `${id}-retention-error`,
          )}
          onChange={(event) => {
            setRetention(event.target.value);
            touch();
          }}
        />
        <span id={`${id}-retention-hint`} className="field__hint">
          Entre {RETENTION_LIMITS.min} y {RETENTION_LIMITS.max}. Al limpiar se
          proponen los intentos terminados hace más días que esto. Nada se borra
          solo.
        </span>
        <FieldError id={`${id}-retention-error`} error={retentionError} />
      </div>

      <NodeField
        value={nodePath}
        error={fieldError("nodePath")}
        onChange={(value) => {
          setNodePath(value);
          touch();
        }}
      />

      <AdapterField
        agent="claudeCode"
        executable="claude-agent-acp"
        nodePath={nodePath}
        value={acpPath}
        error={fieldError("claudeAcpPath")}
        onChange={(value) => {
          setAcpPath(value);
          touch();
        }}
      >
        <p>
          Ruta absoluta del ejecutable <code>claude-agent-acp</code>, el
          adaptador que conecta Claude Code con la app mediante ACP (Agent
          Client Protocol). Vacío = no configurado: no se podrá elegir Claude
          Code al iniciar. La app no lo incluye ni lo instala.
        </p>
        <p>
          Si lo instalaste con npm necesita <code>node</code>: si la app no lo
          encuentra, indica arriba la ruta de node.
        </p>
        <p>
          Usa la sesión ya iniciada de Claude Code: puede consumir tu
          suscripción o tu saldo. La app fija el modo «Always ask» (pedir
          permiso): cada petición de permiso del agente aparece en el detalle
          del intento para que la permitas una vez o la rechaces; sin respuesta
          en 10 minutos, se rechaza. Para que nada se permita sin preguntar, la
          app pide al adaptador que no cargue tu configuración de Claude Code ni
          la del repositorio (reglas «allow», hooks, servidores MCP); tu sesión
          iniciada sí se usa. En macOS, la app lo ejecuta en un sandbox del
          sistema que le impide leer o modificar directamente los datos de
          Kanban IA (base, copias, descriptor del servicio), salvo el worktree
          del intento; un comando que apruebes podría lanzar procesos fuera del
          sandbox. En Windows no hay ese sandbox y podría leerlos.
        </p>
      </AdapterField>

      <AdapterField
        agent="codex"
        executable="codex-acp"
        nodePath={nodePath}
        value={codexPath}
        error={fieldError("codexAcpPath")}
        onChange={(value) => {
          setCodexPath(value);
          touch();
        }}
      >
        <p>
          Ruta absoluta del ejecutable <code>codex-acp</code>, el adaptador que
          conecta Codex (OpenAI) con la app mediante ACP. Vacío = no
          configurado: no se podrá elegir Codex al iniciar. La app no lo incluye
          ni lo instala.
        </p>
        <p>
          Puede consumir tu suscripción o tu saldo de OpenAI. Cada petición de
          permiso para editar o ejecutar comandos con efectos aparece en el
          detalle del intento para que la permitas una vez o la rechaces.
          Comprobado con Codex real: lee archivos sin preguntar, también fuera
          del worktree, y rechazar una escritura detiene su turno. La app le da
          un perfil de permisos que niega a sus comandos los datos de Kanban IA
          (base, copias, descriptor del servicio, su carpeta de Codex), salvo el
          worktree del intento. Comprobado con «codex sandbox»; Windows sin
          comprobar. Un comando que apruebes para salir del sandbox ya no queda
          limitado.
        </p>
      </AdapterField>

      <CodexHomeSection />

      <LocalModelSection
        baseUrl={localUrl}
        model={localModel}
        baseUrlError={fieldError("localModelBaseUrl")}
        modelError={fieldError("localModelName")}
        onBaseUrlChange={(value) => {
          setLocalUrl(value);
          touch();
        }}
        onModelChange={(value) => {
          setLocalModel(value);
          touch();
        }}
      />

      <div className="field">
        <label className="checkbox run-settings__checkbox">
          <input
            type="checkbox"
            checked={notify}
            aria-describedby={`${id}-notify-hint`}
            onChange={(event) => {
              setNotify(event.target.checked);
              touch();
            }}
          />
          Avisarme con una notificación del sistema cuando un agente pida
          permiso
        </label>
        <span id={`${id}-notify-hint`} className="field__hint">
          El aviso solo dice el número de la historia, nunca el comando ni la
          ruta. Puede requerir permitir notificaciones de Kanban IA en el
          sistema.
        </span>
      </div>

      {conflict && (
        <div className="run-form__alert" role="alert">
          <p>
            La configuración cambió mientras la editabas. Ahora es:{" "}
            {conflict.maxConcurrency} a la vez, {conflict.timeoutMinutes} min
            por turno, {conflict.idleMinutes} min sin indicaciones, limpieza a
            partir de {conflict.retentionDays} días,{" "}
            {conflict.defaultCostLimitUsdMicros === null
              ? "sin tope de gasto por defecto"
              : `tope de gasto por defecto de ${formatCost(conflict.defaultCostLimitUsdMicros)}`}
            ,{" "}
            {conflict.claudeAcpPath === null
              ? "sin adaptador de Claude Code"
              : `adaptador de Claude Code ${conflict.claudeAcpPath}`}
            ,{" "}
            {conflict.codexAcpPath === null
              ? "sin adaptador de Codex"
              : `adaptador de Codex ${conflict.codexAcpPath}`}
            ,{" "}
            {conflict.nodePath === null
              ? "sin ruta de node"
              : `node ${conflict.nodePath}`}
            ,{" "}
            {conflict.localModelBaseUrl === null &&
            conflict.localModelName === null
              ? "sin modelo local"
              : `modelo local ${conflict.localModelName ?? "sin nombre"} en ${conflict.localModelBaseUrl ?? "una dirección sin configurar"}`}{" "}
            y{" "}
            {conflict.approvalNotifications
              ? "con notificaciones de permisos"
              : "sin notificaciones de permisos"}
            . Revisa tus valores y guarda de nuevo para aplicarlos.
          </p>
        </div>
      )}
      {generalError && (
        <p className="panel__error" role="alert">
          No se pudo guardar: {generalError.message}
        </p>
      )}

      {/* El aviso va junto al botón: el formulario es largo y arriba no se veía. */}
      <div className="run-start__actions">
        <button
          type="submit"
          className="button"
          aria-busy={save.pending}
          disabled={save.pending}
        >
          Guardar
        </button>
        <p role="status" className="relations__saved">
          {message && `✓ ${message}`}
        </p>
      </div>
    </form>
  );
}

interface AdapterFieldProps {
  agent: AcpAgent;
  /** Nombre del ejecutable, para el ejemplo de ruta. */
  executable: string;
  /** Ruta de node escrita (sin guardar), con la que se comprueba el adaptador. */
  nodePath: string;
  value: string;
  error: UiError | null;
  onChange: (value: string) => void;
  /** Ayuda del campo (forma parte de su descripción accesible). */
  children: ReactNode;
}

/**
 * Ruta del adaptador ACP de un agente con su «Comprobar adaptador». Cada agente tiene su
 * propia comprobación, resultado y error: comprobar uno no toca el otro.
 */
/** Estado de «Comprobar servicio local», siempre en texto. */
export function describeLocalModelCheck(check: LocalModelCheck): string {
  switch (check.status) {
    case "ready":
      return check.model === null
        ? `El servicio responde en ${check.baseUrl}. Elige un modelo de la lista.`
        : `Listo: el servicio responde en ${check.baseUrl} y tiene el modelo ${check.model}.`;
    case "notResponding":
      return `El servicio no responde en ${check.baseUrl}. Comprueba que está en marcha (con Docker: docker start kanbania-ollama) y que la dirección y el puerto son los suyos.`;
    case "modelMissing":
      return `El servicio responde en ${check.baseUrl}, pero no tiene el modelo ${check.model ?? ""}. Elige uno de la lista o descárgalo en el servicio.`;
    case "invalidResponse":
      return `Algo responde en ${check.baseUrl}, pero no es la lista de modelos que se esperaba. Revisa la dirección: suele terminar en /v1.`;
  }
}

function runLocalModelCheck(input: {
  baseUrl: string;
  model: string;
}): Promise<LocalModelCheck> {
  return checkLocalModel(input);
}

interface LocalModelSectionProps {
  baseUrl: string;
  model: string;
  baseUrlError: UiError | null;
  modelError: UiError | null;
  onBaseUrlChange: (value: string) => void;
  onModelChange: (value: string) => void;
}

/**
 * «Modelo local (Codex)» (HU-037): dirección del servicio y modelo, con «Comprobar servicio
 * local», que usa lo escrito aunque no esté guardado. Los nombres de modelos que devuelve el
 * servicio son dato no confiable: texto plano.
 */
function LocalModelSection({
  baseUrl,
  model,
  baseUrlError,
  modelError,
  onBaseUrlChange,
  onModelChange,
}: LocalModelSectionProps) {
  const id = useId();
  const check = useMutation(runLocalModelCheck);
  const [checked, setChecked] = useState<LocalModelCheck | null>(null);
  const urlToCheck = baseUrl.trim();
  // Un rechazo de la comprobación por el formato de un campo se muestra en ese campo.
  const checkError = check.error;
  const urlError =
    baseUrlError ??
    (checkError?.field === "localModelBaseUrl" ? checkError : null);
  const nameError =
    modelError ?? (checkError?.field === "localModelName" ? checkError : null);
  const otherCheckError =
    checkError &&
    checkError.field !== "localModelBaseUrl" &&
    checkError.field !== "localModelName"
      ? checkError
      : null;

  async function handleCheck() {
    if (urlToCheck === "") return;
    setChecked(null);
    const result = await check.mutate({
      baseUrl: urlToCheck,
      model: model.trim(),
    });
    if (result.ok) setChecked(result.value);
  }

  const describe = (hint: string, error: UiError | null, errorId: string) =>
    [hint, error ? errorId : null].filter(Boolean).join(" ");

  return (
    <fieldset className="field run-settings__local">
      <legend className="run-start__label">Modelo local (Codex)</legend>
      <div id={`${id}-about`} className="field__hint run-settings__help">
        <p>
          Para ejecutar intentos con «Codex con modelo local»: Codex trabaja
          contra un modelo que corre en tu equipo. Usa el adaptador de Codex ya
          configurado arriba y no tu cuenta de Codex. Vacío = no configurado: no
          se podrá elegir al iniciar.
        </p>
        <p>
          Solo se admiten direcciones de tu propio equipo (127.0.0.1, localhost
          o [::1]) con puerto: la app nunca envía nada fuera. Codex, por su
          cuenta, se conecta a github.com y a chatgpt.com para sus plugins (lo
          hemos observado) y la app no puede impedirlo.
        </p>
        <p>
          Ejemplo con Docker: <code>docker start kanbania-ollama</code>
        </p>
      </div>

      <div className="field">
        <label htmlFor={`${id}-url`}>Dirección del servicio local</label>
        <input
          id={`${id}-url`}
          type="text"
          className="input--mono"
          spellCheck={false}
          autoComplete="off"
          autoCapitalize="off"
          placeholder="http://127.0.0.1:11434/v1"
          value={baseUrl}
          aria-invalid={urlError ? true : undefined}
          aria-describedby={describe(
            `${id}-url-hint ${id}-about`,
            urlError,
            `${id}-url-error`,
          )}
          onChange={(event) => {
            onBaseUrlChange(event.target.value);
            // El resultado era de otra dirección.
            check.reset();
            setChecked(null);
          }}
        />
        <span id={`${id}-url-hint`} className="field__hint">
          Por ejemplo <code>http://127.0.0.1:11434/v1</code>.
        </span>
        <FieldError id={`${id}-url-error`} error={urlError} />
      </div>

      <div className="field">
        <label htmlFor={`${id}-model`}>Modelo</label>
        <input
          id={`${id}-model`}
          type="text"
          className="input--mono"
          spellCheck={false}
          autoComplete="off"
          autoCapitalize="off"
          placeholder="qwen3:0.6b"
          value={model}
          aria-invalid={nameError ? true : undefined}
          aria-describedby={describe(
            `${id}-model-hint`,
            nameError,
            `${id}-model-error`,
          )}
          onChange={(event) => {
            onModelChange(event.target.value);
            check.reset();
          }}
        />
        <span id={`${id}-model-hint`} className="field__hint">
          El nombre con el que lo conoce el servicio, por ejemplo{" "}
          <code>qwen3:0.6b</code>. «Comprobar servicio local» lista los que
          tiene.
        </span>
        <FieldError id={`${id}-model-error`} error={nameError} />
      </div>

      <div className="run-start__actions">
        <button
          type="button"
          className="button button--secondary"
          aria-busy={check.pending}
          disabled={check.pending || urlToCheck === ""}
          aria-describedby={`${id}-check-result`}
          onClick={() => {
            void handleCheck();
          }}
        >
          Comprobar servicio local
        </button>
      </div>
      <div id={`${id}-check-result`} role="status">
        {urlToCheck === "" && (
          <p className="field__hint">Escribe la dirección para comprobarla.</p>
        )}
        {check.pending && (
          <p className="panel__muted">
            Comprobando el servicio local (como mucho unos segundos)…
          </p>
        )}
        {otherCheckError && (
          <p className="panel__error">
            No se pudo comprobar: {otherCheckError.message}
          </p>
        )}
        {checked && (
          <p
            className={
              checked.status === "ready" ? "relations__saved" : "panel__error"
            }
          >
            {checked.status === "ready" && "✓ "}
            {describeLocalModelCheck(checked)}
            {" Se comprobó lo escrito; no se ha guardado nada."}
          </p>
        )}
      </div>
      {checked && checked.models.length > 0 && (
        <div className="run-settings__models">
          <p className="field__hint" id={`${id}-models`}>
            Modelos que declara el servicio (elige uno para escribirlo en
            «Modelo»):
          </p>
          <ul
            role="list"
            className="run-settings__model-list"
            aria-labelledby={`${id}-models`}
          >
            {checked.models.map((name) => (
              <li key={name}>
                <button
                  type="button"
                  className="button button--secondary"
                  aria-pressed={name === model.trim()}
                  aria-label={`Usar el modelo ${name}`}
                  onClick={() => {
                    onModelChange(name);
                  }}
                >
                  {name}
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
    </fieldset>
  );
}

export function AdapterField({
  agent,
  executable,
  nodePath,
  value,
  error,
  onChange,
  children,
}: AdapterFieldProps) {
  const id = useId();
  const name = ACP_AGENT_NAME[agent];
  const check = useMutation(checkAdapter);
  const [checked, setChecked] = useState<AcpAdapterCheck | null>(null);
  // Ruta de node con la que se hizo la última comprobación: si cambia, el resultado ya no
  // vale y no se muestra.
  const [checkedNode, setCheckedNode] = useState<string | null>(null);
  const node = nodePath.trim();
  const stale = checkedNode !== node;
  // Se comprueba siempre la ruta escrita (sin guardarla): con el campo vacío no hay nada que
  // comprobar y el botón se deshabilita con la explicación al lado.
  const pathToCheck = value.trim();

  async function handleCheck() {
    if (pathToCheck === "") return;
    setChecked(null);
    setCheckedNode(node);
    const result = await check.mutate({
      agent,
      path: pathToCheck,
      nodePath: node,
    });
    if (result.ok) setChecked(result.value);
  }

  const describedBy = [`${id}-hint`, error ? `${id}-error` : null]
    .filter(Boolean)
    .join(" ");

  return (
    <div className="field">
      <label htmlFor={`${id}-path`}>Adaptador de {name} (ACP)</label>
      <input
        id={`${id}-path`}
        type="text"
        className="input--mono"
        spellCheck={false}
        autoComplete="off"
        autoCapitalize="off"
        placeholder={`/ruta/absoluta/a/${executable}`}
        value={value}
        aria-invalid={error ? true : undefined}
        aria-describedby={describedBy}
        onChange={(event) => {
          onChange(event.target.value);
          check.reset();
          setChecked(null);
        }}
      />
      <div id={`${id}-hint`} className="field__hint run-settings__help">
        {children}
      </div>
      <FieldError id={`${id}-error`} error={error} />
      <div className="run-start__actions">
        <button
          type="button"
          className="button button--secondary"
          aria-busy={check.pending}
          disabled={check.pending || pathToCheck === ""}
          aria-describedby={`${id}-check-result`}
          onClick={() => {
            void handleCheck();
          }}
        >
          Comprobar adaptador <span className="visually-hidden">de {name}</span>
        </button>
      </div>
      <div id={`${id}-check-result`} role="status">
        {pathToCheck === "" && (
          <p className="field__hint">Escribe la ruta para comprobarla.</p>
        )}
        {check.pending && (
          <p className="panel__muted">
            Comprobando el adaptador (puede tardar unos segundos)…
          </p>
        )}
        {checked && !stale && (
          <p className="relations__saved">✓ {describeAdapterCheck(checked)}</p>
        )}
        {check.error && !stale && (
          <p className="field__error">
            {check.error.field === "nodePath"
              ? "Revisa la ruta de node: "
              : "No se pudo comprobar el adaptador: "}
            {check.error.message}
          </p>
        )}
      </div>
    </div>
  );
}

interface NodeFieldProps {
  value: string;
  error: UiError | null;
  onChange: (value: string) => void;
}

/**
 * Ruta de node (HU-026) para los adaptadores npm, con «Buscar node»: propone las instalaciones
 * encontradas en las ubicaciones habituales (no ejecuta ni guarda nada); elegir una solo
 * rellena el campo, que se valida al guardar como cualquier otro.
 */
export function NodeField({ value, error, onChange }: NodeFieldProps) {
  const id = useId();
  const search = useMutation(searchNode);
  const [found, setFound] = useState<NodeCandidate[] | null>(null);
  // Aviso tras «Usar»: la elección solo rellena el campo.
  const [chosen, setChosen] = useState<string | null>(null);

  async function handleSearch() {
    setFound(null);
    setChosen(null);
    const result = await search.mutate(undefined);
    if (result.ok) setFound(result.value);
  }

  const describedBy = [`${id}-hint`, error ? `${id}-error` : null]
    .filter(Boolean)
    .join(" ");
  const current = value.trim();

  return (
    <div className="field">
      <label htmlFor={`${id}-path`}>Ruta de node (opcional)</label>
      <input
        id={`${id}-path`}
        type="text"
        className="input--mono"
        spellCheck={false}
        autoComplete="off"
        autoCapitalize="off"
        placeholder="/ruta/absoluta/a/node"
        value={value}
        aria-invalid={error ? true : undefined}
        aria-describedby={describedBy}
        onChange={(event) => {
          onChange(event.target.value);
          setChosen(null);
        }}
      />
      <div id={`${id}-hint`} className="field__hint run-settings__help">
        <p>
          Los adaptadores instalados con npm son programas de Node.js. Si abres
          la app desde Finder o el menú Inicio, no tiene el PATH de tu terminal
          y puede no encontrar <code>node</code> (pasa con nvm, fnm o asdf).
          Indica aquí el ejecutable <code>node</code>, Node 22 o posterior (la
          ruta que muestra <code>which node</code> en una terminal, o{" "}
          <code>where node</code> en Windows). Toda su carpeta se pone delante
          del PATH de los adaptadores y de los comandos del agente. Vacío = el
          PATH con el que se abrió la app.
        </p>
      </div>
      <FieldError id={`${id}-error`} error={error} />
      <div className="run-start__actions">
        <button
          type="button"
          className="button button--secondary"
          aria-busy={search.pending}
          disabled={search.pending}
          aria-describedby={`${id}-found`}
          onClick={() => {
            void handleSearch();
          }}
        >
          Buscar node
        </button>
      </div>
      {/* Solo el resumen es región viva; la lista (con botones) va fuera. */}
      <div id={`${id}-found`} role="status">
        {search.pending && (
          <p className="panel__muted">Buscando instalaciones de node…</p>
        )}
        {search.error && (
          <p className="field__error">
            No se pudo buscar node: {search.error.message}
          </p>
        )}
        {found !== null && found.length === 0 && (
          <p className="field__hint">
            No se encontró node en las ubicaciones habituales. Escribe la ruta
            que muestra <code>which node</code> en una terminal.
          </p>
        )}
        {found !== null && found.length > 0 && (
          <p className="field__hint">
            {found.length === 1
              ? "Se encontró 1 instalación"
              : `Se encontraron ${String(found.length)} instalaciones`}{" "}
            (no se ha ejecutado ninguna; la versión sale del nombre de su
            carpeta). Elige una y guarda.
          </p>
        )}
        {chosen !== null && (
          <p className="relations__saved">
            Ruta de node elegida (sin guardar): {chosen}
          </p>
        )}
      </div>
      {found !== null && found.length > 0 && (
        <ul className="node-candidates" aria-label="Instalaciones de node">
          {found.map((candidate) => (
            <li key={candidate.path} className="node-candidates__item">
              <span className="facts__path">{candidate.path}</span>{" "}
              <span className="panel__muted">
                ({describeNodeCandidate(candidate)})
              </span>{" "}
              {candidate.path === current ? (
                <span>en uso</span>
              ) : (
                <button
                  type="button"
                  className="button button--secondary"
                  onClick={() => {
                    onChange(candidate.path);
                    setChosen(candidate.path);
                  }}
                >
                  Usar <span className="visually-hidden">{candidate.path}</span>
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/**
 * Carpeta de Codex propia de la app (HU-021): la app lanza Codex con `CODEX_HOME` apuntando
 * aquí, no a `~/.codex`. Se muestra la ruta, si hay sesión iniciada (solo que exista el
 * archivo) y el comando para iniciarla, como texto seleccionable (sin portapapeles).
 */
function CodexHomeSection() {
  const id = useId();
  const { state, run } = useIpcResource(getCodexHomeStatus);
  const recheck = () => {
    run(getCodexHomeStatus, { keepData: true });
  };
  return (
    <section className="field" aria-labelledby={`${id}-title`}>
      <h3 id={`${id}-title`} className="run-start__label">
        Carpeta de Codex de la app
      </h3>
      <p className="field__hint">
        La app lanza Codex con su propia carpeta de Codex (
        <code>CODEX_HOME</code>), no con tu <code>~/.codex</code>: no carga tu
        configuración, tus servidores MCP, tus reglas ni tu historial de Codex.
        Por eso hay que iniciar sesión una vez en esa carpeta.
      </p>
      {state.status === "loading" && (
        <p className="panel__muted" role="status">
          Comprobando la carpeta de Codex…
        </p>
      )}
      {state.status === "error" && (
        <div>
          <p className="panel__error" role="alert">
            No se pudo comprobar la carpeta de Codex: {state.message}
          </p>
          <button
            type="button"
            className="button button--secondary"
            onClick={recheck}
          >
            Volver a comprobar
          </button>
        </div>
      )}
      {state.status === "ready" && (
        <>
          <dl className="facts facts--compact">
            <dt>Carpeta</dt>
            <dd className="facts__path">{state.data.path}</dd>
            <dt>Sesión</dt>
            <dd>
              {state.data.signedIn
                ? "Hay credenciales guardadas en la carpeta de Codex (no se comprueba si siguen siendo válidas)"
                : "No hay credenciales guardadas en la carpeta de Codex"}
            </dd>
          </dl>
          <p className="field__hint">
            Si las credenciales caducaron, Codex fallará al empezar y tendrás
            que volver a iniciar sesión. Necesitas la CLI de Codex (
            <code>codex</code>) instalada. Para iniciar sesión, ejecuta en una
            terminal:
          </p>
          <p id={`${id}-posix`} className="run-start__label">
            macOS / Linux (zsh, bash)
          </p>
          <code
            className="codex-home__command"
            aria-describedby={`${id}-posix`}
          >
            {codexLoginCommand(state.data.path)}
          </code>
          <p id={`${id}-pwsh`} className="run-start__label">
            Windows (PowerShell)
          </p>
          <code className="codex-home__command" aria-describedby={`${id}-pwsh`}>
            {codexLoginCommandPowerShell(state.data.path)}
          </code>
          <div className="run-start__actions">
            <button
              type="button"
              className="button button--secondary"
              onClick={recheck}
            >
              Volver a comprobar
            </button>
          </div>
        </>
      )}
    </section>
  );
}
