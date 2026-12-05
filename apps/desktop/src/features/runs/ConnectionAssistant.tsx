import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { AcpAgent } from "../../contracts/generated/AcpAgent";
import type { AgentConnection } from "../../contracts/generated/AgentConnection";
import type { ConnectionStep } from "../../contracts/generated/ConnectionStep";
import type { RunSettings } from "../../contracts/generated/RunSettings";
import type { SignInOutcome } from "../../contracts/generated/SignInOutcome";
import {
  cancelAgentSignIn,
  checkAgentConnection,
  getCodexHomeStatus,
  getRunSettings,
  startAgentSignIn,
  updateRunSettings,
  type UiError,
} from "../../shared/ipc/commands";
import { useIpcResource } from "../../shared/ipc/useIpcResource";
import { useMutation } from "../../shared/ipc/useMutation";
import { ModalPortal } from "../../shared/ui/ModalLayer";
import { useUnsavedChangesGuard } from "../../shared/ui/useUnsavedChangesGuard";
import { ApiKeyPanel } from "./ApiKeyPanel";
import { keepFocusInside } from "./RunConversationDialog";
import {
  AdapterField,
  NodeField,
  RunSettingsPanel,
  codexLoginCommand,
} from "./RunSettingsPanel";

/** Las cuatro vías para conectar un agente, en el orden en que se ofrecen. */
const ROUTES: readonly { agent: AcpAgent; title: string; note: string }[] = [
  {
    agent: "claudeCode",
    title: "Claude Code con suscripción",
    note: "Usa la sesión de Claude Code de este equipo: puede consumir tu suscripción.",
  },
  {
    agent: "codex",
    title: "Codex con suscripción",
    note: "Usa una carpeta de Codex propia de la app: la sesión se inicia una vez ahí.",
  },
  {
    agent: "claudeCodeApiKey",
    title: "Claude Code con clave de API",
    note: "Gasta saldo de tu cuenta de Anthropic: cada intento exige un tope de gasto.",
  },
  {
    agent: "codexLocal",
    title: "Codex con modelo local",
    note: "Usa un modelo servido en este equipo: no necesita cuenta.",
  },
];

const STEP_LABEL: Record<ConnectionStep["kind"], string> = {
  adapter: "Adaptador",
  node: "Node",
  session: "Sesión",
  apiKey: "Clave de API",
  localModel: "Modelo local",
};

/** El estado siempre con palabras, no solo con un signo. */
const STATE_LABEL: Record<ConnectionStep["state"], string> = {
  ok: "✓ Listo",
  missing: "✗ Falta",
  failed: "✗ Fallo",
  unknown: "? Sin comprobar",
};

const OUTCOME_TEXT: Record<SignInOutcome, string> = {
  completed: "Inicio de sesión completado.",
  cancelled: "Inicio de sesión cancelado.",
  timedOut:
    "El inicio de sesión no terminó a tiempo (5 minutos). Puedes repetirlo o hacerlo en una terminal.",
  failed:
    "No se pudo iniciar sesión desde la app. Puedes repetirlo o hacerlo en una terminal.",
};

interface Props {
  onClose: () => void;
}

/**
 * Asistente de conexión de agentes (HU-046): por cada vía dice qué está listo y qué falta
 * (estados que comprueba el núcleo, nunca supuestos), deja indicar las rutas de los
 * adaptadores y de node, guardar la clave de API e iniciar sesión con suscripción desde la
 * app. Solo para la persona.
 */
export function ConnectionAssistantDialog({ onClose }: Props) {
  const id = useId();
  const titleRef = useRef<HTMLHeadingElement>(null);
  // Cambia al guardar las rutas: las vías se vuelven a comprobar.
  const [generation, setGeneration] = useState(0);
  const [conflicted, setConflicted] = useState(false);
  const settings = useIpcResource(getRunSettings);

  useEffect(() => {
    titleRef.current?.focus();
  }, []);

  useEffect(() => {
    function onKeyDown(event: globalThis.KeyboardEvent) {
      if (event.key !== "Escape") return;
      // Una confirmación abierta gestiona su Escape: este diálogo no se cierra por debajo.
      if (document.querySelector('[role="alertdialog"]') !== null) return;
      onClose();
    }
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [onClose]);

  return (
    <ModalPortal>
      <div className="modal-backdrop">
        <div
          className="modal modal--wide modal--assistant panel"
          role="dialog"
          aria-modal="true"
          aria-labelledby={`${id}-title`}
          aria-describedby={`${id}-note`}
          onKeyDown={(event) => {
            if (event.key === "Tab") keepFocusInside(event);
          }}
        >
          <header className="modal__header">
            <h2
              id={`${id}-title`}
              className="panel__title"
              ref={titleRef}
              tabIndex={-1}
            >
              Conectar un agente
            </h2>
            <button
              type="button"
              className="button button--secondary"
              onClick={onClose}
            >
              Cerrar
            </button>
          </header>
          <p id={`${id}-note`} className="field__hint">
            Basta con una vía lista para ejecutar intentos. La app no instala
            los adaptadores: indica aquí dónde están. Comprobar una vía lanza su
            adaptador unos segundos, sin abrir sesión de trabajo ni gastar.
          </p>

          {settings.state.status === "loading" && (
            <p className="panel__muted" role="status">
              Cargando configuración…
            </p>
          )}
          {settings.state.status === "error" && (
            <p className="panel__error" role="alert">
              No se pudo cargar la configuración: {settings.state.message}
            </p>
          )}
          {settings.state.status === "ready" && (
            <PathsForm
              key={settings.state.data.revision}
              initial={settings.state.data}
              onSaved={() => {
                setConflicted(false);
                setGeneration((n) => n + 1);
              }}
              onConflict={() => {
                setConflicted(true);
                settings.run(getRunSettings, { keepData: true });
              }}
            />
          )}
          {conflicted && (
            <p className="panel__error" role="alert">
              La configuración cambió en otro sitio y se ha vuelto a cargar:
              revisa las rutas y guarda otra vez.
            </p>
          )}

          <ul role="list" className="assistant__routes">
            {ROUTES.map((route) => (
              <RouteCard
                key={`${route.agent}-${String(generation)}`}
                {...route}
              />
            ))}
          </ul>
        </div>
      </div>
    </ModalPortal>
  );
}

/** Rutas de los adaptadores y de node: los mismos campos y validaciones que en Sistema. */
function PathsForm({
  initial,
  onSaved,
  onConflict,
}: {
  initial: RunSettings;
  onSaved: () => void;
  onConflict: () => void;
}) {
  const id = useId();
  const [base, setBase] = useState(initial);
  const [claudePath, setClaudePath] = useState(initial.claudeAcpPath ?? "");
  const [codexPath, setCodexPath] = useState(initial.codexAcpPath ?? "");
  const [nodePath, setNodePath] = useState(initial.nodePath ?? "");
  const [saved, setSaved] = useState(false);
  const save = useMutation(updateRunSettings);
  const dirty =
    claudePath.trim() !== (base.claudeAcpPath ?? "") ||
    codexPath.trim() !== (base.codexAcpPath ?? "") ||
    nodePath.trim() !== (base.nodePath ?? "");
  useUnsavedChangesGuard(dirty);

  const touch = () => {
    save.reset();
    setSaved(false);
  };
  const fieldError = (field: string): UiError | null =>
    save.error?.field === field ? save.error : null;

  async function handleSave() {
    setSaved(false);
    // Solo cambian las rutas: el resto de la configuración se envía tal como está guardada
    // (los campos opcionales, ausentes, se conservan).
    const result = await save.mutate({
      expectedRevision: base.revision,
      maxConcurrency: base.maxConcurrency,
      timeoutMinutes: base.timeoutMinutes,
      approvalNotifications: base.approvalNotifications,
      claudeAcpPath: claudePath.trim() || null,
      codexAcpPath: codexPath.trim() || null,
      nodePath: nodePath.trim() || null,
    });
    if (result.ok) {
      setBase(result.value);
      setSaved(true);
      onSaved();
    } else if (result.error.code === "conflict") onConflict();
  }

  const otherError =
    save.error !== null &&
    !["claudeAcpPath", "codexAcpPath", "nodePath"].includes(
      save.error.field ?? "",
    )
      ? save.error
      : null;

  return (
    <form
      className="assistant__paths"
      aria-labelledby={`${id}-title`}
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        void handleSave();
      }}
    >
      <h3 id={`${id}-title`} className="run-start__label">
        Dónde están los adaptadores
      </h3>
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
        value={claudePath}
        error={fieldError("claudeAcpPath")}
        onChange={(value) => {
          setClaudePath(value);
          touch();
        }}
      >
        <p>
          Para Claude Code (suscripción o clave de API). Se instala con{" "}
          <code>
            npm install -g @agentclientprotocol/claude-agent-acp@0.107.0
          </code>
          ; la ruta es la de su <code>dist/index.js</code> dentro de la carpeta
          que muestra <code>npm root -g</code>.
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
          Para Codex (suscripción o modelo local). Se instala con{" "}
          <code>npm install -g @agentclientprotocol/codex-acp@2.5.0</code>; la
          ruta es la de su <code>dist/index.js</code> dentro de la carpeta que
          muestra <code>npm root -g</code>.
        </p>
      </AdapterField>
      <div className="run-start__actions">
        <button
          type="submit"
          className="button"
          aria-busy={save.pending}
          disabled={save.pending || !dirty}
        >
          Guardar rutas
        </button>
      </div>
      <div role="status">
        {saved && (
          <p className="relations__saved">
            ✓ Rutas guardadas: se vuelven a comprobar las vías.
          </p>
        )}
      </div>
      {otherError !== null && otherError.code !== "conflict" && (
        <p className="panel__error" role="alert">
          No se pudieron guardar las rutas: {otherError.message}
        </p>
      )}
    </form>
  );
}

/** Todos los pasos comprobados y bien: «lista» nunca se dice con algo sin comprobar. */
function verified(connection: AgentConnection): boolean {
  return connection.steps.every((step) => step.state === "ok");
}

/** Una vía: sus pasos comprobados y lo que se puede hacer desde aquí. */
function RouteCard({
  agent,
  title,
  note,
}: {
  agent: AcpAgent;
  title: string;
  note: string;
}) {
  const id = useId();
  const load = useCallback(() => checkAgentConnection(agent), [agent]);
  const { state, run } = useIpcResource(load);
  const recheck = () => {
    run(load, { keepData: true });
  };
  const connection = state.status === "ready" ? state.data : null;

  return (
    <li className="assistant__route" aria-labelledby={`${id}-title`}>
      <h3 id={`${id}-title`} className="assistant__route-title">
        {title}
        {connection !== null && (
          <span
            className={`badge ${connection.ready && verified(connection) ? "badge--ok" : "badge--warn"}`}
          >
            {!connection.ready
              ? "Falta algo"
              : verified(connection)
                ? "Lista"
                : "Sin comprobar del todo"}
          </span>
        )}
      </h3>
      <p className="field__hint">{note}</p>
      <div role="status">
        {state.status === "loading" && (
          <p className="panel__muted">
            Comprobando (puede tardar unos segundos)…
          </p>
        )}
      </div>
      {state.status === "error" && (
        <p className="panel__error" role="alert">
          No se pudo comprobar esta vía: {state.message}
        </p>
      )}
      {connection !== null && (
        <ul role="list" className="assistant__steps">
          {connection.steps.map((step) => (
            <li key={step.kind} className="assistant__step">
              <span className="assistant__step-state">
                {STATE_LABEL[step.state]}
              </span>{" "}
              <strong>{STEP_LABEL[step.kind]}:</strong> {step.message}
            </li>
          ))}
        </ul>
      )}
      {connection !== null && connection.canSignIn && (
        <SignIn agent={agent} connection={connection} onDone={recheck} />
      )}
      {agent === "claudeCodeApiKey" && <ApiKeyPanel />}
      {agent === "codexLocal" && (
        <p className="field__hint">
          La dirección del servicio y el modelo se configuran en Sistema →
          Ejecuciones («Modelo local (Codex)»).
        </p>
      )}
      <div className="run-start__actions">
        <button
          type="button"
          className="button button--secondary"
          aria-busy={state.status === "loading"}
          disabled={state.status === "loading"}
          onClick={recheck}
        >
          Volver a comprobar <span className="visually-hidden">{title}</span>
        </button>
      </div>
    </li>
  );
}

/** Inicio de sesión con suscripción desde la app, con la alternativa en una terminal. */
function SignIn({
  agent,
  connection,
  onDone,
}: {
  agent: AcpAgent;
  connection: AgentConnection;
  onDone: () => void;
}) {
  const id = useId();
  const signIn = useMutation(startAgentSignIn);
  const [outcome, setOutcome] = useState<SignInOutcome | null>(null);
  // Con sesión ya iniciada, volver a iniciarla la sustituye: se pide confirmación.
  const [confirming, setConfirming] = useState(false);
  // Si el asistente se cierra con un inicio de sesión en curso, se cancela.
  const pending = useRef(false);
  useEffect(
    () => () => {
      if (pending.current) void cancelAgentSignIn().catch(() => undefined);
    },
    [],
  );

  const step = (kind: ConnectionStep["kind"]) =>
    connection.steps.find((s) => s.kind === kind)?.state;
  // Sin adaptador que arranque no hay con qué iniciar sesión.
  const launchable = step("adapter") === "ok";
  const signedIn = step("session") === "ok";

  async function handleSignIn() {
    setConfirming(false);
    setOutcome(null);
    pending.current = true;
    const result = await signIn.mutate(agent);
    pending.current = false;
    if (result.ok) {
      setOutcome(result.value);
      if (result.value === "completed") onDone();
    }
  }

  return (
    <div className="assistant__sign-in">
      <div className="run-start__actions">
        <button
          type="button"
          className="button"
          aria-busy={signIn.pending}
          disabled={signIn.pending || !launchable || confirming}
          aria-describedby={`${id}-status`}
          onClick={() => {
            if (signedIn) setConfirming(true);
            else void handleSignIn();
          }}
        >
          {signedIn ? "Volver a iniciar sesión…" : "Iniciar sesión"}
        </button>
        {signIn.pending && (
          <button
            type="button"
            className="button button--secondary"
            onClick={() => {
              void cancelAgentSignIn().catch(() => undefined);
            }}
          >
            Cancelar inicio de sesión
          </button>
        )}
      </div>
      {confirming && (
        <div className="assistant__confirm" role="group" aria-label="Confirmar">
          <p>
            Ya hay una sesión iniciada. Volver a iniciar sesión la sustituye
            {agent === "claudeCode"
              ? " para todo Claude Code en este equipo, también en tu terminal"
              : " en la carpeta de Codex de la app"}
            ; si lo cancelas a medias puedes quedarte sin sesión.
          </p>
          <div className="run-start__actions">
            <button
              type="button"
              className="button button--danger"
              onClick={() => {
                void handleSignIn();
              }}
            >
              Sustituir la sesión
            </button>
            <button
              type="button"
              className="button button--secondary"
              onClick={() => {
                setConfirming(false);
              }}
            >
              Conservar la sesión
            </button>
          </div>
        </div>
      )}
      <div id={`${id}-status`} role="status">
        {!launchable && (
          <p className="field__hint">
            Para iniciar sesión hace falta primero un adaptador que arranque.
          </p>
        )}
        {signIn.pending && (
          <p className="panel__muted">
            Iniciando sesión: debería abrirse el navegador; termina allí el
            inicio de sesión. La app espera hasta 5 minutos.
          </p>
        )}
        {outcome !== null && (
          <p
            className={
              outcome === "completed" ? "relations__saved" : "field__hint"
            }
          >
            {outcome === "completed" && "✓ "}
            {OUTCOME_TEXT[outcome]}
          </p>
        )}
      </div>
      {signIn.error !== null && (
        <p className="panel__error" role="alert">
          No se pudo iniciar sesión: {signIn.error.message}
        </p>
      )}
      {(outcome === "failed" || outcome === "timedOut") &&
        (agent === "codex" ? (
          <CodexManualSignIn />
        ) : (
          <p className="field__hint">
            En una terminal: abre <code>claude</code>, escribe{" "}
            <code>/login</code> y, al terminar, pulsa «Volver a comprobar».
          </p>
        ))}
    </div>
  );
}

/** La orden exacta para iniciar sesión de Codex en la carpeta propia de la app. */
function CodexManualSignIn() {
  const { state } = useIpcResource(getCodexHomeStatus);
  if (state.status !== "ready") return null;
  return (
    <>
      <p className="field__hint">
        En una terminal (necesitas la CLI <code>codex</code>) ejecuta esto y, al
        terminar, pulsa «Volver a comprobar»:
      </p>
      <code className="codex-home__command">
        {codexLoginCommand(state.data.path)}
      </code>
    </>
  );
}

/**
 * Ofrece el asistente. Con `onlyWhenDisconnected` (la mesa) solo aparece si no hay ningún
 * adaptador configurado: sin adaptador ningún agente puede ejecutarse. `onClose` avisa a quien
 * lo aloja para que vuelva a leer lo que el asistente pudo cambiar.
 */
export function ConnectionOffer({
  onlyWhenDisconnected = false,
  onClose,
}: {
  onlyWhenDisconnected?: boolean;
  onClose?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  const { state, run } = useIpcResource(getRunSettings);
  const disconnected =
    state.status === "ready" &&
    state.data.claudeAcpPath === null &&
    state.data.codexAcpPath === null;
  const close = useCallback(() => {
    setOpen(false);
    run(getRunSettings, { keepData: true });
    onClose?.();
    // El foco vuelve al botón que abrió el asistente.
    opener.current?.focus();
  }, [run, onClose]);
  if (onlyWhenDisconnected && !disconnected && !open) return null;
  return (
    <div className="assistant-offer">
      {disconnected && (
        <p className="assistant-offer__text">
          No hay ningún agente conectado: sin un adaptador configurado no se
          puede ejecutar ningún intento con IA.
        </p>
      )}
      <button
        ref={opener}
        type="button"
        className={disconnected ? "button" : "button button--secondary"}
        onClick={() => {
          setOpen(true);
        }}
      >
        Conectar un agente…
      </button>
      {open && <ConnectionAssistantDialog onClose={close} />}
    </div>
  );
}

/**
 * Sistema → Ejecuciones con el asistente a mano. El asistente puede guardar rutas y la clave:
 * al cerrarlo, el panel se monta de nuevo y lee la configuración vigente.
 */
export function RunSettingsWithAssistant() {
  const [generation, setGeneration] = useState(0);
  return (
    <>
      <ConnectionOffer
        onClose={() => {
          setGeneration((n) => n + 1);
        }}
      />
      <RunSettingsPanel key={generation} />
    </>
  );
}
