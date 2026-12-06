//! Supervisor de ejecuciones (HU-018): orquesta el núcleo (`runs::supervisor`, protegido por
//! `SupervisorToken`) y los procesos de este crate.
//!
//! - Arranque ([`Supervisor::start`]): marca `interrupted` los intentos activos de una sesión
//!   anterior y anula las peticiones de inicio pendientes. Nada se relanza solo.
//! - Bucle: se despierta con [`SupervisorWaker::wake`] o cada `poll_interval`. En cada vuelta
//!   aplica las peticiones de cancelación y despacha (FIFO) mientras haya hueco según
//!   `max_concurrency`, leído en cada vuelta (bajarlo no detiene los que corren).
//! - Por intento: `begin_dispatch` → `record_worktree` (antes de tocar el disco: si la app muere
//!   en medio, el worktree nunca queda sin registrar) → `create_worktree` → lanzar el ejecutor →
//!   `mark_running` → esperar → `finish_run`.
//! - Ejecutores: el proceso de prueba (sin IA, HU-018) y un agente vía ACP (HU-019: Claude
//!   Code; HU-021: Codex), con el perfil del agente ([`acp_profile`]) y su entorno
//!   ([`adapter_env`]): el adaptador configurado se lanza en modo protocolo (sin argumentos,
//!   `cwd` = worktree) y, ya en `running`, se negocia (`initialize`, `session/new`, modo del
//!   perfil), se registra la sesión (`record_acp_session`), se envían las instrucciones de la
//!   instantánea y se espera el fin del turno. Desde HU-048 la sesión tiene varios turnos: al
//!   terminar uno, `await_instruction` deja el intento «esperando tu indicación» con el
//!   adaptador vivo; el supervisor entrega la siguiente indicación de la persona
//!   (`begin_turn` → otro `session/prompt`, con plazo propio) o cierra la sesión (la persona la
//!   termina, pasan los minutos de inactividad o se alcanza el máximo de turnos). No se lanza si el worktree trae configuración
//!   del agente (perfil: Codex, `.codex` → `AgentConfigInRepository`) ni, en Codex, si su
//!   carpeta propia trae configuración (`codex_home_config` → `AgentConfigInCodexHome`). Con
//!   modelo local (HU-037), antes de registrar el worktree se comprueba que el servicio
//!   responde y tiene el modelo (`LocalModelNotResponding`/`LocalModelMissing`/
//!   `LocalModelInvalidResponse`). Fallo al lanzar → `AdapterMissing` (no existe) o
//!   `AdapterSpawnFailed` (otro motivo). Cancelar, el tiempo máximo y el
//!   apagado envían `session/cancel` y terminan el árbol tras una espera acotada.
//! - Ante un error del núcleo no se reintenta a ciegas: se registra y la siguiente vuelta relee
//!   el estado. Un error no detiene el bucle.
//! - Apagado ([`Supervisor::shutdown`]): cancela todos los árboles, espera, marca `interrupted`
//!   los intentos activos («Se cerró la app.») y suelta el token.
//!
//! Los motivos que ve la persona los genera el núcleo; los detalles (rutas, salida de Git) van
//! solo al registro JSONL del intento (`sys`). En stderr nunca hay rutas ni salida de procesos.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kanbania_core::error::CoreError;
use kanbania_core::features::api_keys::{self, AnthropicApiKey};
use kanbania_core::features::runs::{
    self, AcpAgent, AcpSessionInfo, ApprovalAsk, ApprovalDecision, ApprovalResolution, Dispatch,
    DispatchExecutor, DispatchOutcome, IdleClose, InterruptCause, LocalModelEndpoint,
    LocalModelProbe, LocalModelTarget, RUN_OUTPUT_DIR, RecordRunEventInput, RunActivityChange,
    RunActivityKind, RunChange, RunConversationEntry, RunConversationPage, RunEvent, RunFailure,
    RunOutcome, RunOutputKind, RunOutputLine, RunOutputStream, RunOutputView, RunParticipant,
    RunParticipantState, RunParticipantsView, RunSummary, RunUsage, SessionStep, SupervisorToken,
    TestScenario, TurnBoundary, TurnEndKind, TurnStart, WORKTREES_DIR,
};
use kanbania_core::platform::secrets::SecretStore;
use kanbania_core::platform::storage::Store;
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;

use crate::acp::{
    AcpClient, AcpFailure, AcpLimits, AcpProfile, AcpStop, AgentDeclaration, CLAUDE_CODE_PROFILE,
    CLAUDE_SANDBOX_AVAILABLE, CLAUDE_SANDBOX_NOTE, CLAUDE_UNCONFINED_NOTE, CODEX_CONFINEMENT_NOTE,
    CODEX_HOME_NOTE, CODEX_LOCAL_HOME_NOTE, CODEX_PROFILE, DataConfinement, LocalModelConfig,
    OpenedSession, PermissionAnswer, PermissionEvent, PermissionPolicy, PermissionReply,
    ReportedUsage, SubagentDefinition, TurnEnd, clear_codex_plugin_cache, codex_config, codex_env,
    codex_home_config, codex_local_env, codex_local_home_config, codex_local_home_lock,
    configured_node_unusable, effective_path, ensure_codex_home, has_repository_config,
    missing_node, node_path_env, permission_bridge, write_codex_local_config,
};
use crate::guard::{EXIT_GUARD_ERROR, EXIT_NOT_EXECUTABLE, GuardLauncher};
use crate::local_model::{ModelsProbe, probe_models};
use crate::output::{
    AgentKind, MAX_TAIL_LINES, OutputLog, OutputPosition, ParticipantsHook, Stream,
    read_conversation, read_tail,
};
use crate::process::{
    CLAUDE_SUBPROCESS_ENV_SCRUB, CancelHandle, CancelToken, DEFAULT_GRACE, OutputSink,
    ProcessOutcome, ProcessSpec, RunningProcess, SecretEnv, SpawnErrorKind, cancel_pair,
};
use crate::roster::{self, ActivityKind, ParticipantState};
use crate::test_process::RESERVED_FLAG;
use crate::worktree::{
    CreateWorktree, DEFAULT_GIT_TIMEOUT, GitConfig, WorktreeError, WorktreeErrorKind,
    create_worktree_cancellable,
};

/// Carpeta vacía que se pasa a Git como `core.hooksPath` (un nivel bajo la raíz de worktrees:
/// nunca coincide con `<raíz>/<proyecto>/<intento>`).
pub const NO_HOOKS_DIR: &str = ".no-hooks";
/// Sondeo por defecto cuando nadie despierta al supervisor.
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Margen sobre la gracia para esperar a los árboles al apagar; después se abortan (y soltar el
/// proceso mata su grupo).
const SHUTDOWN_MARGIN: Duration = Duration::from_secs(10);

/// Aviso de cambios para la app (el host emite `run-change`).
pub type ChangeSink = Arc<dyn Fn(RunChange) + Send + Sync>;

/// Aviso de una petición de permiso nueva (HU-020) para la notificación del sistema. Recibe solo
/// el número de la historia: nunca el comando, la ruta ni el título de la acción. El supervisor
/// solo lo llama si `run_settings.approval_notifications` está activado.
#[derive(Clone)]
pub struct ApprovalNotifier(pub Arc<dyn Fn(ApprovalNotice) + Send + Sync>);

impl std::fmt::Debug for ApprovalNotifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApprovalNotifier")
    }
}

/// Aviso de que cambió la actividad de los participantes de un intento (HU-030; el host emite
/// `run-activity`). Lo llama el hilo que escribe la salida: debe ser breve y no bloquear.
#[derive(Clone)]
pub struct ActivitySink(pub Arc<dyn Fn(RunActivityChange) + Send + Sync>);

impl std::fmt::Debug for ActivitySink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ActivitySink")
    }
}

/// **Solo pruebas** (HU-038): se espera entre que el núcleo marca una decisión como entregada y
/// su envío al cliente ACP, para reproducir la carrera con la cancelación del turno. El host
/// nunca lo pone.
#[derive(Clone)]
pub struct DeliveryHook(
    pub  Arc<
        dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync,
    >,
);

impl std::fmt::Debug for DeliveryHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DeliveryHook")
    }
}

/// Datos de la notificación (sin detalles de la acción).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApprovalNotice {
    pub story_number: i64,
}

/// Configuración del supervisor.
#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    /// Directorio de datos del perfil (el mismo con el que se abrió el `Store`).
    pub data_dir: PathBuf,
    /// Ejecutable del proceso de prueba: el de la app (`current_exe`) o, en pruebas, el bin
    /// `kanbania-test-process`.
    pub program: PathBuf,
    /// Argumentos antes del escenario (por defecto, `--kanbania-test-process`).
    pub program_args: Vec<OsString>,
    /// Guardián de cada proceso (HU-024, Unix): por defecto el mismo ejecutable con
    /// `--kanbania-guard`. `None` solo en pruebas que lo necesiten.
    pub guard: Option<GuardLauncher>,
    /// **Solo pruebas**: argumentos tras el escenario (p. ej. `--heartbeat <carpeta>`). El host
    /// nunca los usa.
    pub scenario_args: Vec<OsString>,
    pub poll_interval: Duration,
    /// Gracia entre SIGTERM y SIGKILL (Unix).
    pub grace: Duration,
    pub git_timeout: Duration,
    /// Programa de Git (`git` del `PATH` por defecto). Las pruebas lo sustituyen por uno lento.
    pub git_program: PathBuf,
    /// **Solo pruebas**: sustituye el tiempo máximo de la configuración (mínimo 1 min) por uno
    /// más corto. El host nunca lo usa. El motivo registrado sigue diciendo los minutos de la
    /// configuración. Con un agente es el plazo de cada turno (HU-048).
    pub timeout_override: Option<Duration>,
    /// **Solo pruebas**: argumentos para el adaptador ACP (p. ej. el escenario del agente
    /// falso). El host nunca los usa: el adaptador se lanza sin argumentos.
    pub acp_args: Vec<OsString>,
    /// Límites del cliente ACP (las pruebas los acortan).
    pub acp_limits: AcpLimits,
    /// Notificación del sistema al pedir permiso (el host la pone; las pruebas, una propia).
    pub approval_notifier: Option<ApprovalNotifier>,
    /// Aviso de actividad de los participantes (el host lo pone; sin él no se avisa).
    pub activity_sink: Option<ActivitySink>,
    /// **Solo pruebas**: ver [`DeliveryHook`].
    pub delivery_hook: Option<DeliveryHook>,
    /// Almacén de secretos (HU-039): de él sale la clave de API de Anthropic justo antes de
    /// lanzar «Claude Code con clave de API». El host pone el llavero del sistema; las pruebas,
    /// uno en memoria. Sin él, ese agente falla con `ApiKeyUnavailable`.
    pub secret_store: Option<SecretStoreHandle>,
}

/// Almacén de secretos compartido (HU-039); `Debug` no muestra nada de él.
#[derive(Clone)]
pub struct SecretStoreHandle(pub Arc<dyn SecretStore>);

impl std::fmt::Debug for SecretStoreHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretStoreHandle")
    }
}

/// Opción del adaptador `claude-agent-acp` (0.107.0, `dist/hide-claude-auth.js`) que se pasa
/// **solo** a «Claude Code con clave de API» (HU-039): no ofrece el inicio de sesión de
/// claude.ai y rechaza con `authRequired` toda sesión o turno que pagaría una suscripción, así
/// que una clave rechazada nunca cae en la suscripción del usuario.
pub const HIDE_CLAUDE_AUTH_FLAG: &str = "--hide-claude-auth";

impl SupervisorConfig {
    pub fn new(data_dir: PathBuf, program: PathBuf) -> Self {
        Self {
            data_dir,
            guard: Some(GuardLauncher::new(program.clone())),
            program,
            program_args: vec![RESERVED_FLAG.into()],
            scenario_args: Vec::new(),
            poll_interval: DEFAULT_POLL_INTERVAL,
            grace: DEFAULT_GRACE,
            git_timeout: DEFAULT_GIT_TIMEOUT,
            git_program: PathBuf::from("git"),
            timeout_override: None,
            acp_args: Vec::new(),
            acp_limits: AcpLimits::default(),
            approval_notifier: None,
            activity_sink: None,
            delivery_hook: None,
            secret_store: None,
        }
    }
}

/// Configuración de Git del perfil (hooks desactivados con la carpeta vacía propia).
pub fn git_config(data_dir: &Path, timeout: Duration) -> GitConfig {
    let mut git = GitConfig::new(data_dir.join(WORKTREES_DIR).join(NO_HOOKS_DIR));
    git.timeout = timeout;
    git
}

/// Perfil ACP de un agente del núcleo (el cliente ACP no enlaza el núcleo).
pub fn acp_profile(agent: AcpAgent) -> &'static AcpProfile {
    match agent {
        // HU-039: con clave, el mismo perfil (modo, aislamiento, subagentes y coste).
        AcpAgent::ClaudeCode | AcpAgent::ClaudeCodeApiKey => &CLAUDE_CODE_PROFILE,
        // HU-037: mismo adaptador, mismo modo, mismas opciones de permiso y mismas
        // comprobaciones que Codex con cuenta.
        AcpAgent::Codex | AcpAgent::CodexLocal => &CODEX_PROFILE,
    }
}

/// Carpeta propia (`CODEX_HOME`) de un agente de Codex: `codex-home` (con cuenta) o
/// `codex-local-home` (modelo local, HU-037). Claude Code no tiene.
fn agent_codex_home(agent: AcpAgent, data_dir: &Path) -> Option<PathBuf> {
    match agent {
        AcpAgent::ClaudeCode | AcpAgent::ClaudeCodeApiKey => None,
        AcpAgent::Codex => Some(runs::codex_home(data_dir)),
        AcpAgent::CodexLocal => Some(runs::codex_local_home(data_dir)),
    }
}

/// Comprueba el servicio del modelo local (HU-037): `GET <url>/models` por loopback, ≤ 5 s,
/// sin proxy ni redirecciones. Lo usan el supervisor antes de despachar y «Comprobar servicio
/// local» del host. El resultado lo valida el núcleo (`LocalModelCheck::from_probe`).
pub async fn probe_local_model(endpoint: &LocalModelEndpoint) -> LocalModelProbe {
    match probe_models(
        &endpoint.socket_addrs(),
        &endpoint.host_header(),
        &endpoint.models_path(),
    )
    .await
    {
        ModelsProbe::Listed(ids) => LocalModelProbe::Listed(ids),
        ModelsProbe::NotResponding => LocalModelProbe::NotResponding,
        ModelsProbe::InvalidResponse => LocalModelProbe::InvalidResponse,
    }
}

/// Variables propias del adaptador de `agent`, además de la lista común de adaptadores (las
/// mismas al ejecutar y al comprobar el adaptador). Codex: su carpeta propia
/// (`runs::codex_home`, o `runs::codex_local_home` con modelo local; se crea 0700 si falta) y
/// [`codex_env`]; con modelo local, además las variables de proxy de [`codex_local_env`]
/// (loopback directo, el resto a un agujero negro). E/S bloqueante y breve.
pub fn adapter_env(agent: AcpAgent, data_dir: &Path) -> std::io::Result<Vec<(OsString, OsString)>> {
    match agent_codex_home(agent, data_dir) {
        None => Ok(Vec::new()),
        Some(home) => {
            ensure_codex_home(&home)?;
            let mut env = codex_env(&home);
            if agent == AcpAgent::CodexLocal {
                env.extend(codex_local_env());
            }
            Ok(env)
        }
    }
}

/// Carpeta de salida de un intento. El id debe venir del núcleo (ya validado); aun así se
/// rechaza todo lo que no sea un componente simple.
pub fn run_output_dir(data_dir: &Path, run_id: &str) -> Option<PathBuf> {
    let simple = !run_id.is_empty()
        && run_id.len() <= 64
        && run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    simple.then(|| data_dir.join(RUN_OUTPUT_DIR).join(run_id))
}

/// Últimas líneas de salida de un intento (≤ 500) en el formato del contrato.
///
/// `delivered_instructions` = números de las indicaciones **entregadas** de ese intento según
/// la base (HU-048). Una línea `user` cuyo número no esté ahí se descarta: la salida es un
/// archivo en disco y nunca se devuelve como de la persona algo que la base no respalda (el
/// mismo filtro que la conversación, `RunConversationPage::restore_instruction_texts`).
pub fn read_run_output(
    data_dir: &Path,
    run_id: &str,
    delivered_instructions: &[i64],
) -> std::io::Result<RunOutputView> {
    let dir = run_output_dir(data_dir, run_id)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "id no válido"))?;
    let tail = read_tail(&dir, MAX_TAIL_LINES)?;
    Ok(RunOutputView {
        lines: tail
            .lines
            .into_iter()
            .filter(|line| {
                line.stream != Stream::User
                    || line
                        .instruction
                        .is_some_and(|number| delivered_instructions.contains(&number))
            })
            .map(|line| RunOutputLine {
                at_ms: line.time_ms,
                stream: match line.stream {
                    Stream::Stdout => RunOutputStream::Stdout,
                    Stream::Stderr => RunOutputStream::Stderr,
                    Stream::System => RunOutputStream::System,
                    Stream::Agent => RunOutputStream::Agent,
                    Stream::User => RunOutputStream::User,
                },
                text: line.text,
                cut: line.cut,
                kind: line.kind.map(output_kind),
                // Solo índices que la foto de participantes puede tener (el archivo es dato).
                participant: line
                    .participant
                    .filter(|index| (1..=roster::MAX_SUBAGENTS).contains(&(*index as usize))),
            })
            .collect(),
        skipped_corrupt: tail.skipped_corrupt,
        earlier_dropped: tail.earlier_dropped,
    })
}

fn output_kind(kind: AgentKind) -> RunOutputKind {
    match kind {
        AgentKind::Message => RunOutputKind::Message,
        AgentKind::Thought => RunOutputKind::Thought,
        AgentKind::Tool => RunOutputKind::Tool,
        AgentKind::Plan => RunOutputKind::Plan,
        AgentKind::Usage => RunOutputKind::Usage,
        AgentKind::Permission => RunOutputKind::Permission,
    }
}

/// Cursor de una posición de la salida: `<archivo>-<línea>` en decimal.
fn conversation_cursor(position: OutputPosition) -> String {
    format!("{}-{}", position.file, position.line)
}

fn parse_conversation_cursor(cursor: &str) -> Option<OutputPosition> {
    let (file, line) = cursor.split_once('-')?;
    let number = |text: &str| {
        (!text.is_empty() && text.len() <= 12 && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse::<u64>().ok())
            .flatten()
    };
    Some(OutputPosition {
        file: number(file)?,
        line: number(line)?,
    })
}

/// Conversación de un participante de un intento (HU-033) en el formato del contrato:
/// `participant` 0 = coordinador, 1..=[`roster::MAX_SUBAGENTS`] = subagentes. `before` es el
/// `olderCursor` de una página anterior (o `None` para las últimas líneas). Un id de intento,
/// un participante o un cursor con otra forma → `InvalidInput` (nunca llega al disco).
pub fn read_run_conversation(
    data_dir: &Path,
    run_id: &str,
    participant: u32,
    before: Option<&str>,
    limit: usize,
) -> std::io::Result<RunConversationPage> {
    let invalid = |what: &'static str| std::io::Error::new(std::io::ErrorKind::InvalidInput, what);
    let dir = run_output_dir(data_dir, run_id).ok_or_else(|| invalid("id no válido"))?;
    if participant as usize > roster::MAX_SUBAGENTS {
        return Err(invalid("participante no válido"));
    }
    let before = match before {
        None => None,
        Some(cursor) => {
            Some(parse_conversation_cursor(cursor).ok_or_else(|| invalid("cursor no válido"))?)
        }
    };
    let page = read_conversation(&dir, participant, before, limit)?;
    let older_cursor = page
        .has_older
        .then(|| {
            page.entries
                .first()
                .map(|e| conversation_cursor(e.position))
        })
        .flatten();
    Ok(RunConversationPage {
        entries: page
            .entries
            .into_iter()
            .filter_map(|entry| {
                // Una indicación de la persona (HU-048): el texto de la línea puede estar
                // recortado; el host lo sustituye por el completo de la base, por su número.
                let (kind, instruction) = match (entry.line.stream, entry.line.instruction) {
                    (Stream::User, Some(number)) => (RunOutputKind::Instruction, Some(number)),
                    (Stream::User, None) => return None,
                    _ => (output_kind(entry.line.kind?), None),
                };
                Some(RunConversationEntry {
                    cursor: conversation_cursor(entry.position),
                    at_ms: entry.line.time_ms,
                    kind,
                    instruction,
                    // El archivo es dato: se vuelve a imponer el tope por línea.
                    cut: entry.line.cut || entry.line.text.len() > crate::output::MAX_LINE_BYTES,
                    text: crate::output::truncate_at_char(
                        &entry.line.text,
                        crate::output::MAX_LINE_BYTES,
                    )
                    .0
                    .to_owned(),
                })
            })
            .collect(),
        older_cursor,
        earlier_dropped: page.earlier_dropped,
    })
}

/// En qué punto está el intento según el núcleo, para leer su foto de participantes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticipantsPhase {
    /// `running` o `waiting_approval`: la foto dice quién trabaja.
    Active,
    /// `waiting_instruction` (HU-048): el turno terminó y la sesión sigue abierta. Nadie
    /// trabaja: el coordinador figura «esperando tu indicación» y los subagentes, terminados.
    WaitingInstruction,
    /// Cualquier otro estado: nadie trabaja ya (la foto pudo quedar a medias si la app se cerró
    /// de golpe) y todos figuran como terminados y sin actividad.
    Ended,
}

/// Participantes de un intento (HU-030) en el formato del contrato, leídos de la foto que
/// guarda el cliente ACP junto a la salida, según el punto en que esté el intento
/// ([`ParticipantsPhase`]).
pub fn read_run_participants(
    data_dir: &Path,
    run_id: &str,
    phase: ParticipantsPhase,
) -> std::io::Result<RunParticipantsView> {
    let dir = run_output_dir(data_dir, run_id)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "id no válido"))?;
    let Some(found) = roster::read(&dir)? else {
        return Ok(RunParticipantsView::default());
    };
    Ok(RunParticipantsView {
        participants: found
            .participants
            .into_iter()
            .map(|p| {
                let active = phase == ParticipantsPhase::Active;
                // Entre dos turnos el coordinador (índice 0) sigue ahí, sin trabajar.
                let awaiting = phase == ParticipantsPhase::WaitingInstruction && p.index == 0;
                let finished = !active || p.state == ParticipantState::Finished;
                let activity = p.activity.filter(|_| !finished);
                RunParticipant {
                    index: p.index,
                    declared_type: p.declared_type,
                    description: p.description,
                    state: if awaiting {
                        RunParticipantState::WaitingInstruction
                    } else if finished {
                        RunParticipantState::Finished
                    } else if p.state == ParticipantState::WaitingPermission {
                        RunParticipantState::WaitingPermission
                    } else {
                        RunParticipantState::Working
                    },
                    // Lo asocia el host con la instantánea del intento (HU-031).
                    agent_id: None,
                    activity_kind: activity.as_ref().map(|a| match a.kind {
                        ActivityKind::Tool => RunActivityKind::Tool,
                        ActivityKind::Message => RunActivityKind::Message,
                        ActivityKind::Thought => RunActivityKind::Thought,
                    }),
                    activity: activity.map(|a| a.line),
                    started_at_ms: p.started_ms,
                    // Esperando una indicación no ha terminado: la hora de la foto es la del fin
                    // de su último turno.
                    ended_at_ms: p.ended_ms.filter(|_| !awaiting),
                }
            })
            .collect(),
        overflow: found.overflow,
    })
}

/// Recuperación al abrir el almacén, **antes** de despachar nada y aunque el supervisor no
/// llegue a arrancar: marca `interrupted` los intentos que quedaron activos de una sesión
/// anterior y anula las peticiones de inicio pendientes (avisando de ambos). Nada se relanza.
/// Exige el token del almacén: el host lo reclama, recupera y después arranca el supervisor o
/// lo suelta. [`Supervisor::start`] la llama siempre.
pub async fn recover_previous_session(
    store: &Store,
    token: &SupervisorToken,
    sink: &ChangeSink,
) -> Result<(), CoreError> {
    let notify = |runs: &[RunSummary]| {
        if !runs.is_empty() {
            sink(RunChange {
                run_ids: runs.iter().map(|r| r.id.clone()).collect(),
                story_ids: runs.iter().map(|r| r.story_id.clone()).collect(),
            });
        }
    };
    let interrupted =
        runs::interrupt_unverifiable_runs(store, token, InterruptCause::AppRestarted).await?;
    notify(&interrupted);
    let voided = runs::void_start_requests(store, token).await?;
    notify(&voided);
    Ok(())
}

/// Despierta al supervisor (tras iniciar, cancelar, aceptar, archivar, cambiar la
/// configuración, decidir un permiso, enviar una indicación o terminar una sesión). Clonable y
/// barato. También avisa a las sesiones ACP (`session_wake`) de que puede haber algo que
/// atender: decisiones de permiso que entregar (HU-020), una indicación de la persona o una
/// petición de fin (HU-048).
#[derive(Debug, Clone)]
pub struct SupervisorWaker {
    notify: Arc<Notify>,
    session_wake: Arc<watch::Sender<u64>>,
}

impl SupervisorWaker {
    pub fn wake(&self) {
        self.session_wake
            .send_modify(|epoch| *epoch = epoch.wrapping_add(1));
        self.notify.notify_one();
    }
}

/// Supervisor en marcha.
pub struct Supervisor {
    waker: SupervisorWaker,
    /// `Some(motivo)` = apagar e interrumpir con ese motivo.
    stop: watch::Sender<Option<InterruptCause>>,
    task: tokio::task::JoinHandle<()>,
}

impl std::fmt::Debug for Supervisor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Supervisor")
    }
}

struct Shared {
    store: Store,
    token: SupervisorToken,
    config: SupervisorConfig,
    git: GitConfig,
    sink: ChangeSink,
    /// También lo lee el cliente ACP para esperar menos al cancelar durante el apagado.
    shutting_down: Arc<AtomicBool>,
    /// Sube con cada `wake`: las sesiones ACP vuelven a mirar sus peticiones de permiso y, si
    /// esperan una indicación, si ya llegó (HU-048).
    session_wake: Arc<watch::Sender<u64>>,
}

impl Shared {
    fn notify(&self, run_id: &str, story_id: &str) {
        (self.sink)(RunChange {
            run_ids: vec![run_id.to_owned()],
            story_ids: vec![story_id.to_owned()],
        });
    }

    fn notify_many(&self, runs: &[RunSummary]) {
        if runs.is_empty() {
            return;
        }
        (self.sink)(RunChange {
            run_ids: runs.iter().map(|r| r.id.clone()).collect(),
            story_ids: runs.iter().map(|r| r.story_id.clone()).collect(),
        });
    }
}

impl Supervisor {
    /// Arranca el supervisor. Antes del primer despacho marca `interrupted` los intentos que
    /// quedaron activos y anula las peticiones de inicio pendientes (avisando de ambos). Debe
    /// llamarse dentro de un runtime de tokio.
    pub async fn start(
        store: Store,
        token: SupervisorToken,
        config: SupervisorConfig,
        sink: ChangeSink,
    ) -> Result<Self, CoreError> {
        recover_previous_session(&store, &token, &sink).await?;
        let mut git = git_config(&config.data_dir, config.git_timeout);
        git.program = config.git_program.clone();
        let session_wake = Arc::new(watch::channel(0_u64).0);
        let shared = Arc::new(Shared {
            store,
            token,
            config,
            git,
            sink,
            shutting_down: Arc::new(AtomicBool::new(false)),
            session_wake: session_wake.clone(),
        });
        let waker = SupervisorWaker {
            notify: Arc::new(Notify::new()),
            session_wake,
        };
        let (stop, stopped) = watch::channel(None);
        let task = tokio::spawn(run_loop(shared, waker.notify.clone(), stopped));
        Ok(Self { waker, stop, task })
    }

    pub fn waker(&self) -> SupervisorWaker {
        self.waker.clone()
    }

    pub fn wake(&self) {
        self.waker.wake();
    }

    /// Apagado ordenado al salir: cancela todos los árboles de procesos, espera (gracia +
    /// margen), marca `interrupted` («Se cerró la app.») los intentos que quedaran activos y
    /// suelta el token y el almacén.
    pub async fn shutdown(self) {
        self.shutdown_for(InterruptCause::AppExiting).await;
    }

    /// Igual que [`Supervisor::shutdown`], con el motivo indicado (p. ej. `Restoring` antes de
    /// restaurar una copia).
    pub async fn shutdown_for(self, cause: InterruptCause) {
        self.stop.send_replace(Some(cause));
        self.waker.wake();
        if self.task.await.is_err() {
            eprintln!("[runner] el supervisor terminó de forma inesperada");
        }
    }
}

struct Active {
    cancel: CancelHandle,
}

async fn run_loop(
    shared: Arc<Shared>,
    wake: Arc<Notify>,
    mut stop: watch::Receiver<Option<InterruptCause>>,
) {
    let mut tasks: JoinSet<()> = JoinSet::new();
    let mut task_runs: HashMap<tokio::task::Id, String> = HashMap::new();
    let mut active: HashMap<String, Active> = HashMap::new();
    loop {
        while let Some(result) = tasks.try_join_next_with_id() {
            reap(result, &mut task_runs, &mut active);
        }
        if stop.borrow().is_some() {
            break;
        }
        apply_cancellations(&shared, &active).await;
        dispatch(&shared, &mut tasks, &mut task_runs, &mut active).await;
        tokio::select! {
            () = wake.notified() => {}
            () = tokio::time::sleep(shared.config.poll_interval) => {}
            _ = stop.changed() => {}
            Some(result) = tasks.join_next_with_id(), if !tasks.is_empty() => {
                reap(result, &mut task_runs, &mut active);
            }
        }
    }

    // Apagado.
    shared.shutting_down.store(true, Ordering::SeqCst);
    for entry in active.values() {
        entry.cancel.cancel();
    }
    let limit = shared.config.grace + SHUTDOWN_MARGIN;
    let drained = tokio::time::timeout(limit, async {
        while let Some(result) = tasks.join_next_with_id().await {
            reap(result, &mut task_runs, &mut active);
        }
    })
    .await;
    if drained.is_err() {
        // Soltar `RunningProcess` mata su grupo (Unix) o cierra su Job (Windows).
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
        eprintln!("[runner] apagado: algunos procesos no terminaron a tiempo y se abortaron");
    }
    let cause = (*stop.borrow()).unwrap_or(InterruptCause::AppExiting);
    match runs::interrupt_unverifiable_runs(&shared.store, &shared.token, cause).await {
        Ok(changed) => shared.notify_many(&changed),
        Err(error) => log_core("interrumpir al salir", &error),
    }
}

fn reap(
    result: Result<(tokio::task::Id, ()), tokio::task::JoinError>,
    task_runs: &mut HashMap<tokio::task::Id, String>,
    active: &mut HashMap<String, Active>,
) {
    let id = match result {
        Ok((id, ())) => id,
        Err(error) => {
            eprintln!("[runner] una tarea de ejecución terminó de forma inesperada");
            error.id()
        }
    };
    if let Some(run_id) = task_runs.remove(&id) {
        active.remove(&run_id);
    }
}

/// Peticiones de cancelación: mata el árbol de los intentos propios; uno sin tarea viva (ya
/// terminó su proceso pero no se pudo cerrar) se cierra como cancelado directamente.
async fn apply_cancellations(shared: &Shared, active: &HashMap<String, Active>) {
    let pending = match runs::pending_cancellations(&shared.store, &shared.token).await {
        Ok(pending) => pending,
        Err(error) => {
            log_core("leer cancelaciones", &error);
            return;
        }
    };
    for request in pending {
        if let Some(entry) = active.get(&request.run_id) {
            entry.cancel.cancel();
            continue;
        }
        match runs::finish_run(
            &shared.store,
            &shared.token,
            &request.run_id,
            RunOutcome::Cancelled,
        )
        .await
        {
            Ok(run) => shared.notify(&run.id, &run.story_id),
            Err(error) => log_core("cerrar un intento cancelado", &error),
        }
    }
}

/// Despacha en orden FIFO mientras haya hueco.
async fn dispatch(
    shared: &Arc<Shared>,
    tasks: &mut JoinSet<()>,
    task_runs: &mut HashMap<tokio::task::Id, String>,
    active: &mut HashMap<String, Active>,
) {
    let limit = match runs::get_run_settings(&shared.store).await {
        Ok(settings) => usize::try_from(settings.max_concurrency.clamp(1, 8)).unwrap_or(1),
        Err(error) => {
            log_core("leer la configuración", &error);
            return;
        }
    };
    while active.len() < limit {
        let next = match runs::next_dispatchable(&shared.store, &shared.token).await {
            Ok(Some(next)) => next,
            Ok(None) => return,
            Err(error) => {
                log_core("buscar peticiones", &error);
                return;
            }
        };
        match runs::begin_dispatch(&shared.store, &shared.token, &next.run_id).await {
            Ok(DispatchOutcome::Ready(dispatch)) => {
                shared.notify(&dispatch.run_id, &dispatch.story_id);
                let (cancel, token) = cancel_pair();
                let run_id = dispatch.run_id.clone();
                let handle = tasks.spawn(execute(shared.clone(), dispatch, cancel.clone(), token));
                task_runs.insert(handle.id(), run_id.clone());
                active.insert(run_id, Active { cancel });
            }
            Ok(DispatchOutcome::Rejected(run)) => shared.notify(&run.id, &run.story_id),
            // Otro cambio se adelantó: la siguiente vuelta relee.
            Ok(DispatchOutcome::Stale) => return,
            Err(error) => {
                log_core("despachar", &error);
                return;
            }
        }
    }
}

/// Prepara, lanza y espera un intento despachado (`preparing`).
async fn execute(
    shared: Arc<Shared>,
    dispatch: Dispatch,
    cancel: CancelHandle,
    token: CancelToken,
) {
    let run_id = dispatch.run_id.clone();
    let Some(output_dir) = run_output_dir(&shared.config.data_dir, &run_id) else {
        finish(&shared, &dispatch, RunOutcome::Failed(RunFailure::Internal)).await;
        return;
    };
    let mut log = match OutputLog::create(&output_dir) {
        Ok(log) => log,
        Err(_) => {
            eprintln!("[runner] no se pudo crear el registro de salida de un intento");
            finish(&shared, &dispatch, RunOutcome::Failed(RunFailure::Internal)).await;
            return;
        }
    };
    match &dispatch.executor {
        DispatchExecutor::TestProcess(scenario) => log.write_system(&format!(
            "Proceso de prueba (sin IA), escenario «{}». No es trabajo de un agente.",
            scenario.as_str()
        )),
        DispatchExecutor::Acp { agent, .. } => log.write_system(&format!(
            "{} vía ACP. Lo que el agente informa se guarda como «agente (reportado)»: la app no \
             lo comprueba. Permisos: cada petición espera la decisión de una persona (permitir \
             una vez o rechazar; caduca a los 10 min).",
            agent.label()
        )),
    }

    // 0. HU-037 (CA-2): con modelo local, antes de tocar el disco, el servicio debe responder y
    // tener el modelo.
    if let DispatchExecutor::Acp {
        local_model: Some(local),
        ..
    } = &dispatch.executor
        && let Err(failure) = check_local_model(local, &mut log, &token).await
    {
        let _ = log.finish();
        let outcome = if token.is_cancelled() {
            RunOutcome::Cancelled
        } else {
            RunOutcome::Failed(failure)
        };
        finish(&shared, &dispatch, outcome).await;
        return;
    }

    // 1. Registrar el worktree antes de crearlo.
    if let Err(error) = runs::record_worktree(&shared.store, &shared.token, &run_id).await {
        log.write_system(&format!("No se pudo registrar el worktree: {error}"));
        let _ = log.flush();
        let outcome = if token.is_cancelled() {
            RunOutcome::Cancelled
        } else {
            RunOutcome::Failed(RunFailure::Internal)
        };
        finish(&shared, &dispatch, outcome).await;
        return;
    }
    if token.is_cancelled() {
        log.write_system("Cancelado antes de crear el worktree.");
        let _ = log.flush();
        finish(&shared, &dispatch, RunOutcome::Cancelled).await;
        return;
    }

    // 2. Crear el worktree desde el commit de la instantánea.
    let Some(created) = prepare_worktree(&shared, &dispatch, &mut log, &token).await else {
        return;
    };
    if token.is_cancelled() {
        log.write_system("Cancelado antes de lanzar el proceso.");
        let _ = log.flush();
        finish(&shared, &dispatch, RunOutcome::Cancelled).await;
        return;
    }

    // 3. Lanzar el ejecutor en el worktree.
    let timeout = shared.config.timeout_override.unwrap_or_else(|| {
        Duration::from_secs(u64::try_from(dispatch.timeout_minutes.max(1)).unwrap_or(1) * 60)
    });
    match dispatch.executor.clone() {
        DispatchExecutor::TestProcess(scenario) => {
            run_test_process(
                &shared, &dispatch, log, created, timeout, scenario, &cancel, token,
            )
            .await;
        }
        DispatchExecutor::Acp {
            agent,
            adapter_path,
            node_path,
            instructions,
            subagents,
            local_model,
        } => {
            let launch = AcpLaunch {
                agent,
                adapter_path,
                node_path,
                local_model: local_model.map(|local| LocalModelConfig {
                    base_url: local.endpoint.base_url,
                    model: local.name,
                }),
                instructions,
                // HU-031: definiciones de la instantánea (el núcleo solo las da con Claude Code).
                subagents: subagents
                    .into_iter()
                    .map(|s| SubagentDefinition {
                        handle: s.handle,
                        description: s.description,
                        prompt: s.prompt,
                    })
                    .collect(),
                worktree: created,
                timeout,
            };
            run_acp(&shared, &dispatch, log, launch, &cancel, token).await;
        }
    }
}

/// Comprobación previa del modelo local (HU-037). Escribe en el registro lo que comprobó (la URL
/// y el modelo los escribió la persona; nunca el cuerpo de la respuesta). Una cancelación
/// durante la comprobación la interrumpe.
async fn check_local_model(
    local: &LocalModelTarget,
    log: &mut OutputLog,
    token: &CancelToken,
) -> Result<(), RunFailure> {
    let endpoint = &local.endpoint;
    log.write_system(&format!(
        "Comprobando el servicio del modelo local en {} (GET {}): modelo «{}».",
        endpoint.base_url,
        endpoint.models_path(),
        local.name
    ));
    let mut waiter = token.clone();
    let probe = tokio::select! {
        probe = probe_local_model(endpoint) => probe,
        () = waiter.cancelled() => {
            log.write_system("Cancelado durante la comprobación del modelo local.");
            return Err(RunFailure::Internal);
        }
    };
    let check = runs::LocalModelCheck::from_probe(endpoint, Some(&local.name), probe);
    let (failure, line) = match check.status {
        runs::LocalModelStatus::Ready => {
            log.write_system("El servicio local responde y tiene el modelo.");
            return Ok(());
        }
        runs::LocalModelStatus::NotResponding => (
            RunFailure::LocalModelNotResponding,
            "El servicio local no responde (no se pudo conectar o no contestó en 5 s). No se \
             crea el worktree.",
        ),
        runs::LocalModelStatus::ModelMissing => (
            RunFailure::LocalModelMissing,
            "El servicio local responde, pero su lista de modelos no incluye el configurado. No \
             se crea el worktree.",
        ),
        runs::LocalModelStatus::InvalidResponse => (
            RunFailure::LocalModelInvalidResponse,
            "El servicio local no respondió con una lista de modelos compatible. No se crea el \
             worktree.",
        ),
    };
    log.write_system(line);
    Err(failure)
}

/// `preparing → running` tras lanzar. Si ya había una petición de cancelación, cancela en
/// seguida. Devuelve `false` si no se pudo marcar (entonces se cancela y el intento falla).
async fn enter_running(shared: &Shared, run_id: &str, cancel: &CancelHandle) -> bool {
    match runs::mark_running(&shared.store, &shared.token, run_id).await {
        Ok(run) => {
            shared.notify(&run.id, &run.story_id);
            if run.cancel_requested_at.is_some() {
                cancel.cancel();
            }
            true
        }
        Err(error) => {
            log_core("marcar en ejecución", &error);
            // Sin `running` no hay salida válida: se mata el árbol y el intento falla.
            cancel.cancel();
            false
        }
    }
}

/// Proceso de prueba (sin IA, HU-018): sin cambios de comportamiento.
#[allow(clippy::too_many_arguments)]
async fn run_test_process(
    shared: &Shared,
    dispatch: &Dispatch,
    log: OutputLog,
    worktree: PathBuf,
    timeout: Duration,
    scenario: TestScenario,
    cancel: &CancelHandle,
    token: CancelToken,
) {
    let mut args = shared.config.program_args.clone();
    args.push(scenario.as_str().into());
    args.extend(shared.config.scenario_args.iter().cloned());
    let spec = ProcessSpec {
        program: shared.config.program.clone(),
        args,
        cwd: worktree,
        extra_env: Vec::new(),
        timeout,
        grace: shared.config.grace,
        guard: shared.config.guard.clone(),
        secret_env: None,
    };
    let mut log = log;
    let _ = log.flush();
    let process = match RunningProcess::spawn(spec, log) {
        Ok(process) => process,
        Err(failure) => {
            let mut log = failure.log;
            log.write_system(&format!("{} ({})", failure.error, failure.error.detail));
            let _ = log.flush();
            finish(
                shared,
                dispatch,
                RunOutcome::Failed(RunFailure::SpawnFailed),
            )
            .await;
            return;
        }
    };

    // 4. `running`. Si ya había una petición de cancelación, se mata en seguida.
    let running = enter_running(shared, &dispatch.run_id, cancel).await;

    // 5. Esperar y cerrar.
    let (report, log) = process.wait(token).await;
    let outcome = match report.outcome {
        ProcessOutcome::Exited { code } => RunOutcome::Exited { code },
        ProcessOutcome::Signaled { signal } => RunOutcome::Signaled {
            signal: Some(signal),
        },
        ProcessOutcome::TimedOut => RunOutcome::TimedOut {
            minutes: dispatch.timeout_minutes,
        },
        ProcessOutcome::Cancelled => RunOutcome::Cancelled,
        ProcessOutcome::Stopped | ProcessOutcome::WaitFailed => {
            RunOutcome::Failed(RunFailure::Internal)
        }
    };
    let outcome = if running {
        outcome
    } else {
        RunOutcome::Failed(RunFailure::Internal)
    };
    if let Some(mut log) = log {
        let stats = report.output;
        log.write_system(&format!(
            "Fin del proceso de prueba: {:?}. Líneas: {}; cortadas: {}; archivos descartados \
             por rotación: {} ({} bytes).",
            report.outcome, stats.lines, stats.cut_lines, stats.dropped_files, stats.dropped_bytes
        ));
        let _ = log.finish();
    }
    finish(shared, dispatch, outcome).await;
}

/// Límite de las comprobaciones de `node` antes de lanzar el adaptador (HU-026).
const NODE_CHECK_TIMEOUT: Duration = Duration::from_secs(2);

/// Lo que necesita el ejecutor ACP.
struct AcpLaunch {
    agent: AcpAgent,
    adapter_path: PathBuf,
    /// Ruta de `node` configurada (HU-026): su carpeta va delante del `PATH` del adaptador.
    node_path: Option<PathBuf>,
    /// Modelo local (HU-037), solo con `AcpAgent::CodexLocal`.
    local_model: Option<LocalModelConfig>,
    instructions: String,
    /// Subagentes del Equipo que se definen en la sesión (HU-031).
    subagents: Vec<SubagentDefinition>,
    worktree: PathBuf,
    /// Plazo de cada turno (HU-048).
    timeout: Duration,
}

/// Cómo se cerró una sesión que no falló (HU-048).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionClose {
    /// Una persona pidió terminarla mientras esperaba una indicación.
    EndedByPerson,
    /// Pasaron los minutos de inactividad según el reloj del núcleo, que ya registró
    /// `completed` (en la misma transacción que comprobó que no había nada pendiente).
    Idle,
    /// Terminó el último turno admitido.
    TurnLimit,
}

/// Cómo terminó la sesión ACP.
enum SessionEnd {
    Stop(AcpStop),
    /// No se pudo registrar la sesión en el núcleo.
    Internal,
    /// El adaptador no llegó a ejecutarse (p. ej. le falta su intérprete).
    Missing,
    /// El guardián no pudo ejecutar el adaptador (sin permiso, formato no ejecutable…).
    Unlaunchable,
}

/// Lo que queda listo para lanzar el adaptador.
struct PreparedAcp {
    env: Vec<(OsString, OsString)>,
    /// Lanzar el adaptador dentro del sandbox de macOS (HU-023: Claude Code).
    sandbox: Option<DataConfinement>,
}

/// Antes de lanzar el adaptador: comprobaciones del agente sobre el worktree y su entorno, y el
/// aislamiento de los datos de la app (HU-023). `Err` = motivo para cerrar el intento sin
/// lanzar nada.
async fn prepare_acp(
    shared: &Shared,
    agent: AcpAgent,
    local_model: Option<&LocalModelConfig>,
    worktree: &Path,
    log: &mut OutputLog,
) -> Result<PreparedAcp, RunFailure> {
    if (agent == AcpAgent::CodexLocal) != local_model.is_some() {
        log.write_system("El intento no trae el modelo local que necesita su agente.");
        return Err(RunFailure::Internal);
    }
    let data_dir = shared.config.data_dir.clone();
    let worktree = worktree.to_path_buf();
    let local = local_model.cloned();
    let checked = tokio::task::spawn_blocking(move || {
        // Configuración del repositorio que el agente cargaría al abrir la sesión (perfil).
        let repository = has_repository_config(acp_profile(agent), &worktree);
        let env = adapter_env(agent, &data_dir);
        // Después de `adapter_env`, que crea la carpeta propia si falta.
        let home = agent_home_config(agent, &data_dir, local.as_ref());
        let confinement = DataConfinement::new(&data_dir, &worktree);
        (repository, env, home, confinement)
    })
    .await;
    let Ok((repository, env, home, confinement)) = checked else {
        log.write_system("No se pudo preparar el lanzamiento del adaptador.");
        return Err(RunFailure::Internal);
    };
    match repository {
        Ok(None) => {}
        Ok(Some(name)) => {
            log.write_system(&format!(
                "El worktree contiene configuración del agente ({name}): {} la cargaría al abrir \
                 la sesión (servidores MCP, reglas, ajustes). No se lanza el adaptador.",
                agent.label()
            ));
            return Err(RunFailure::AgentConfigInRepository(agent));
        }
        Err(error) => {
            log.write_system(&format!(
                "No se pudo comprobar si el worktree trae configuración del agente: {error}. No se \
                 lanza el adaptador."
            ));
            return Err(RunFailure::AgentConfigInRepository(agent));
        }
    }
    let env = match env {
        Ok(env) => env,
        Err(error) => {
            log.write_system(&format!(
                "No se pudo preparar la carpeta propia del agente: {}.",
                error.kind()
            ));
            return Err(RunFailure::AdapterSpawnFailed(agent));
        }
    };
    match home {
        Ok(None) => {}
        Ok(Some(name)) => {
            log.write_system(&format!(
                "La carpeta de Codex de la app contiene «{name}» (configuración, credenciales, \
                 reglas, instrucciones o skills propias): Codex lo cargaría y podría saltarse los \
                 permisos. No se lanza el adaptador."
            ));
            return Err(RunFailure::AgentConfigInCodexHome(agent));
        }
        Err(error) => {
            log.write_system(&format!(
                "No se pudo comprobar o preparar la carpeta de Codex de la app: {}. No se lanza el \
                 adaptador.",
                error.kind()
            ));
            return Err(RunFailure::AgentConfigInCodexHome(agent));
        }
    }
    // HU-023: sin rutas canónicas no hay aislamiento posible → no se lanza (falla cerrado).
    let confinement = match confinement {
        Ok(confinement) => confinement,
        Err(error) => {
            log.write_system(&format!(
                "No se pudo preparar el aislamiento de los datos de la app: {}. No se lanza el \
                 adaptador.",
                error.kind()
            ));
            return Err(RunFailure::AdapterSpawnFailed(agent));
        }
    };
    let mut env = env;
    let sandbox = match agent {
        AcpAgent::Codex | AcpAgent::CodexLocal => {
            log.write_system(if local_model.is_some() {
                CODEX_LOCAL_HOME_NOTE
            } else {
                CODEX_HOME_NOTE
            });
            log.write_system(CODEX_CONFINEMENT_NOTE);
            let config = codex_config(&confinement, local_model);
            for (name, value) in &mut env {
                if name == "CODEX_CONFIG" {
                    *value = config.clone().into();
                }
            }
            None
        }
        AcpAgent::ClaudeCode | AcpAgent::ClaudeCodeApiKey if CLAUDE_SANDBOX_AVAILABLE => {
            log.write_system(CLAUDE_SANDBOX_NOTE);
            Some(confinement)
        }
        AcpAgent::ClaudeCode | AcpAgent::ClaudeCodeApiKey => {
            log.write_system(CLAUDE_UNCONFINED_NOTE);
            None
        }
    };
    Ok(PreparedAcp { env, sandbox })
}

/// Configuración no admitida en la carpeta propia del agente (Codex: [`codex_home_config`]; con
/// modelo local, [`codex_local_home_config`] y después la app escribe su `config.toml`): el
/// nombre de la entrada o `None`. E/S bloqueante y breve.
fn agent_home_config(
    agent: AcpAgent,
    data_dir: &Path,
    local: Option<&LocalModelConfig>,
) -> std::io::Result<Option<&'static str>> {
    let Some(home) = agent_codex_home(agent, data_dir) else {
        return Ok(None);
    };
    clear_codex_plugin_cache(&home)?;
    match (agent, local) {
        (AcpAgent::CodexLocal, Some(local)) => {
            // Dos intentos a la vez: comprobar y escribir de uno en uno.
            let _guard = codex_local_home_lock();
            if let Some(name) = codex_local_home_config(&home)? {
                return Ok(Some(name));
            }
            write_codex_local_config(&home, local)?;
            Ok(None)
        }
        (AcpAgent::CodexLocal, None) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "sin modelo local",
        )),
        _ => codex_home_config(&home),
    }
}

/// La clave de API de Anthropic del perfil (HU-039): sin almacén o con el llavero fallando →
/// `ApiKeyUnavailable`; sin clave (o no válida) → `ApiKeyMissing`.
async fn read_api_key(shared: &Shared) -> Result<AnthropicApiKey, RunFailure> {
    let Some(store) = &shared.config.secret_store else {
        return Err(RunFailure::ApiKeyUnavailable);
    };
    match api_keys::read_anthropic_api_key(&store.0, &shared.config.data_dir).await {
        Ok(Some(key)) => Ok(key),
        Ok(None) => Err(RunFailure::ApiKeyMissing),
        Err(_) => Err(RunFailure::ApiKeyUnavailable),
    }
}

/// Motivo por el que no se podría lanzar el adaptador (solo se usa con el sandbox, ver
/// `run_acp`): no existe → `AdapterMissing`; no es un archivo ejecutable → `AdapterSpawnFailed`.
fn adapter_unlaunchable(path: &Path, agent: AcpAgent) -> Option<RunFailure> {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Some(RunFailure::AdapterMissing(agent));
        }
        Err(_) => return Some(RunFailure::AdapterSpawnFailed(agent)),
    };
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    };
    #[cfg(not(unix))]
    let executable = true;
    (!metadata.is_file() || !executable).then_some(RunFailure::AdapterSpawnFailed(agent))
}

/// Un agente vía ACP (HU-019, HU-021).
async fn run_acp(
    shared: &Shared,
    dispatch: &Dispatch,
    log: OutputLog,
    launch: AcpLaunch,
    cancel: &CancelHandle,
    mut token: CancelToken,
) {
    let agent = launch.agent;
    let mut log = log;
    let mut prepared = match prepare_acp(
        shared,
        agent,
        launch.local_model.as_ref(),
        &launch.worktree,
        &mut log,
    )
    .await
    {
        Ok(prepared) => prepared,
        Err(failure) => {
            let _ = log.finish();
            finish(shared, dispatch, RunOutcome::Failed(failure)).await;
            return;
        }
    };
    // Con el sandbox o el guardián, el programa que se lanza es `sandbox-exec` o la propia app:
    // un adaptador que no existe o no es ejecutable ya no fallaría al lanzar (fallaría después),
    // así que se comprueba antes, con los mismos motivos que sin ellos.
    if (prepared.sandbox.is_some() || shared.config.guard.is_some())
        && let Some(failure) = adapter_unlaunchable(&launch.adapter_path, agent)
    {
        log.write_system(match failure {
            RunFailure::AdapterMissing(_) => "No se pudo lanzar el adaptador: no existe.",
            _ => "No se pudo lanzar el adaptador: no es un archivo ejecutable.",
        });
        let _ = log.finish();
        finish(shared, dispatch, RunOutcome::Failed(failure)).await;
        return;
    }
    // HU-026: la carpeta de la ruta de node configurada va delante del `PATH` (la única variable
    // que cambia) y, si el adaptador es un script `#!/usr/bin/env node` sin `node` en ese
    // `PATH`, no se lanza: saldría con 127 sin hablar ACP. E/S breve con límite de tiempo: si
    // el disco no responde, lo decide el lanzamiento.
    let node_path = launch.node_path.clone();
    let adapter = launch.adapter_path.clone();
    let node_env = node_path_env(node_path.as_deref());
    let mut path_env = prepared.env.clone();
    path_env.extend(node_env.clone());
    let path_var = effective_path(&path_env);
    let checked = tokio::time::timeout(
        NODE_CHECK_TIMEOUT,
        tokio::task::spawn_blocking(move || {
            let unusable = node_path.as_deref().is_some_and(configured_node_unusable);
            (
                unusable,
                !unusable && missing_node(&adapter, path_var.as_deref()),
            )
        }),
    )
    .await;
    let (node_unusable, node_missing) = match checked {
        Ok(Ok(checked)) => checked,
        _ => (false, false),
    };
    let node_failure = if node_unusable {
        log.write_system(
            "La ruta de node configurada ya no es un archivo ejecutable (o no se puede poner en el \
             PATH). No se lanza el adaptador.",
        );
        Some(RunFailure::NodePathUnusable)
    } else if node_missing {
        log.write_system(
            "El adaptador es un script `#!/usr/bin/env node` y no hay `node` en su PATH: indica la \
             ruta de node en Sistema → Ejecuciones. No se lanza el adaptador.",
        );
        Some(RunFailure::NodeMissing)
    } else {
        None
    };
    if let Some(failure) = node_failure {
        let _ = log.finish();
        finish(shared, dispatch, RunOutcome::Failed(failure)).await;
        return;
    }
    if let Some(path) = node_env {
        log.write_system(
            "Se antepone la carpeta de la ruta de node configurada al PATH del adaptador.",
        );
        prepared.env.push(path);
    }

    // HU-038: el tope se compara con el coste que informa el agente; si no lo informa, no se
    // puede aplicar (decisión provisional: se avisa y el intento sigue).
    if dispatch.cost_limit_usd_micros.is_some() && !acp_profile(agent).reports_cost {
        log.write_system("Este agente no informa coste: el tope de gasto no se aplica.");
    }

    // HU-039: la clave sale del llavero justo antes de lanzar y solo llega a este proceso; el
    // registro sustituye su valor si el agente la escribiera.
    let mut acp_args = shared.config.acp_args.clone();
    let mut secret_env = None;
    if agent == AcpAgent::ClaudeCodeApiKey {
        match read_api_key(shared).await {
            Ok(key) => {
                log.scrub_secret(key.expose());
                secret_env = Some(SecretEnv::anthropic_api_key(key.expose()));
                acp_args.push(HIDE_CLAUDE_AUTH_FLAG.into());
                // Los comandos que ejecute el agente no heredan la clave (ni otras credenciales).
                prepared.env.push((
                    CLAUDE_SUBPROCESS_ENV_SCRUB.0.into(),
                    CLAUDE_SUBPROCESS_ENV_SCRUB.1.into(),
                ));
                log.write_system(
                    "La app pasa la clave de API de Anthropic del llavero solo a este proceso \
                     (nunca se registra) y pide al adaptador no usar ninguna suscripción.",
                );
            }
            Err(failure) => {
                log.write_system(match failure {
                    RunFailure::ApiKeyMissing => {
                        "No hay una clave de API de Anthropic válida en el llavero. No se lanza \
                         el adaptador."
                    }
                    _ => "No se pudo leer el llavero del sistema. No se lanza el adaptador.",
                });
                let _ = log.finish();
                finish(shared, dispatch, RunOutcome::Failed(failure)).await;
                return;
            }
        }
    }
    let (program, args) = match &prepared.sandbox {
        // Con clave de API se niega también la CLI del llavero; con suscripción, no (Claude
        // Code lee ahí su propia sesión).
        Some(confinement) => confinement.sandboxed(
            &launch.adapter_path,
            &acp_args,
            agent == AcpAgent::ClaudeCodeApiKey,
        ),
        None => (launch.adapter_path, acp_args),
    };
    let spec = ProcessSpec {
        program,
        args,
        cwd: launch.worktree.clone(),
        extra_env: prepared.env,
        // En modo protocolo nadie vigila este plazo: solo da la hora límite del primer turno
        // (`RunningProcess::deadline`, negociación incluida). Cada turno posterior estrena el
        // suyo y la espera entre turnos la limita la inactividad (HU-048).
        timeout: launch.timeout,
        grace: shared.config.grace,
        guard: shared.config.guard.clone(),
        secret_env,
    };
    let _ = log.flush();
    if let Some(sink) = shared.config.activity_sink.clone() {
        let change = RunActivityChange {
            run_id: dispatch.run_id.clone(),
            story_id: dispatch.story_id.clone(),
        };
        log.on_participants(ParticipantsHook(Arc::new(move || (sink.0)(change.clone()))));
    }
    let (process, io) = match RunningProcess::spawn_protocol(spec, log) {
        Ok(started) => started,
        Err(failure) => {
            let mut log = failure.log;
            log.write_system(&format!(
                "No se pudo lanzar el adaptador: {} ({})",
                failure.error, failure.error.detail
            ));
            let _ = log.flush();
            // No existe → «no se encontró»; cualquier otro fallo (permiso, ruta no válida…) →
            // «no se pudo lanzar».
            let failure = if failure.error.kind == SpawnErrorKind::NotFound {
                RunFailure::AdapterMissing(agent)
            } else {
                RunFailure::AdapterSpawnFailed(agent)
            };
            finish(shared, dispatch, RunOutcome::Failed(failure)).await;
            return;
        }
    };

    // 4. `running` en cuanto el proceso existe; la sesión se negocia ya en ejecución.
    let running = enter_running(shared, &dispatch.run_id, cancel).await;

    // 5. Negociar, registrar la sesión, enviar las instrucciones y esperar el turno.
    let limits = shared.config.acp_limits;
    let turns = SessionTurns {
        first_deadline: process.deadline(),
        timeout: launch.timeout,
    };
    let (bridge, events, answers) = permission_bridge();
    let mut client = AcpClient::new(io, limits, Some(shared.shutting_down.clone()))
        .with_permissions(PermissionPolicy::Ask(bridge))
        .with_subagents(launch.subagents)
        .with_cost_limit(dispatch.cost_limit_usd_micros);
    // HU-038: el uso que informa el agente se registra en el intento mientras dure la sesión.
    let usage_reports = client.usage_reports();
    let usage_sink = client.sink();
    // El broker de permisos vive mientras dure la sesión. Al terminar esta, acaba lo que tenga
    // en curso (nunca se suelta a medias una escritura del núcleo), registra las retiradas que
    // queden en la cola y sale; lo que quede abierto lo cierra `finish_run`.
    let (done, session_done) = tokio::sync::oneshot::channel::<()>();
    let (usage_done, usage_session_done) = tokio::sync::oneshot::channel::<()>();
    let session = async {
        let ended = acp_session(
            shared,
            dispatch,
            &mut client,
            acp_profile(agent),
            &launch.worktree,
            &launch.instructions,
            &mut token,
            turns,
        )
        .await;
        let _ = done.send(());
        let _ = usage_done.send(());
        ended
    };
    let mut events = events;
    let mut open = Vec::new();
    let (ended, (), ()) = tokio::join!(
        session,
        approval_broker(
            shared,
            dispatch,
            &mut events,
            &answers,
            &mut open,
            session_done
        ),
        usage_recorder(
            shared,
            dispatch,
            usage_reports,
            &usage_sink,
            usage_session_done
        )
    );
    while let Ok(event) = events.try_recv() {
        // Lo que quedó en la cola se registra igual (sin notificar), para que el historial
        // de peticiones sea completo; `Closed`/`Withdrawn` las cierran en seguida.
        match event {
            PermissionEvent::Asked(ask) => {
                if let Some(item) = register_ask(shared, dispatch, ask, None).await {
                    open.push(item);
                }
            }
            PermissionEvent::Withdrawn { key } => {
                withdraw_open(shared, dispatch, &mut open, key, false).await;
            }
            PermissionEvent::Closed { key } => {
                withdraw_open(shared, dispatch, &mut open, key, true).await;
            }
            PermissionEvent::TurnStopping { ack } => {
                let closed = close_all_open(shared, dispatch, &mut open).await;
                let _ = ack.send(closed);
            }
        }
    }
    client.close_input();
    drop(client);
    // Tras un fin normal, el adaptador puede terminar solo al cerrar su stdin (y tras una
    // desconexión, ya está terminando: así se conoce su código); en cualquier otro caso se
    // termina el árbol en seguida (aviso, gracia, fuerza).
    let wait_exit = if matches!(
        ended,
        Ok(_) | Err(SessionEnd::Stop(AcpStop::Failed(AcpFailure::Disconnected)))
    ) {
        limits.close_wait
    } else {
        Duration::ZERO
    };
    let (report, mut log) = process.close(wait_exit).await;

    // Un script `#!/usr/bin/env node` sin `node` en el PATH sale con 127 sin hablar ACP: es un
    // adaptador que no se puede ejecutar, no una desconexión del agente.
    let ended = match ended {
        Err(SessionEnd::Stop(AcpStop::Failed(AcpFailure::Disconnected)))
            if report.outcome == (ProcessOutcome::Exited { code: 127 }) =>
        {
            if let Some(log) = log.as_mut() {
                log.write_system(
                    "El adaptador terminó con el código 127 sin responder: suele indicar que no \
                     encuentra su intérprete (p. ej. `node` en el PATH con el que se abrió la app).",
                );
            }
            Err(SessionEnd::Missing)
        }
        // Con guardián (HU-024), un adaptador que no se puede ejecutar ya no falla al lanzar:
        // el guardián sale con 126 (sin permiso) o 125 (otro error del sistema).
        Err(SessionEnd::Stop(AcpStop::Failed(AcpFailure::Disconnected)))
            if shared.config.guard.is_some()
                && matches!(
                    report.outcome,
                    ProcessOutcome::Exited {
                        code: EXIT_NOT_EXECUTABLE | EXIT_GUARD_ERROR
                    }
                ) =>
        {
            if let Some(log) = log.as_mut() {
                log.write_system("No se pudo ejecutar el adaptador (código del guardián).");
            }
            Err(SessionEnd::Unlaunchable)
        }
        other => other,
    };
    let (outcome, summary) = match ended {
        Ok(SessionClose::EndedByPerson) => (
            Some(RunOutcome::SessionEndedByPerson),
            "la persona terminó la sesión",
        ),
        // El núcleo ya lo cerró al comprobar que no había nada pendiente.
        Ok(SessionClose::Idle) => (None, "cerrada por inactividad"),
        Ok(SessionClose::TurnLimit) => (
            Some(RunOutcome::TurnLimitReached),
            "se alcanzó el máximo de turnos",
        ),
        Err(end) => {
            let (outcome, summary) = failed_session(end, agent, dispatch);
            (Some(outcome), summary)
        }
    };
    let outcome = if running {
        outcome
    } else {
        Some(RunOutcome::Failed(RunFailure::Internal))
    };
    if let Some(mut log) = log {
        let stats = report.output;
        log.write_system(&format!(
            "Fin de la sesión ACP: {summary}. Proceso del adaptador: {:?}. Líneas: {}; \
             cortadas: {}; archivos descartados por rotación: {} ({} bytes).",
            report.outcome, stats.lines, stats.cut_lines, stats.dropped_files, stats.dropped_bytes
        ));
        let _ = log.finish();
    }
    if let Some(outcome) = outcome {
        finish(shared, dispatch, outcome).await;
    }
}

/// Resultado y resumen (para el registro) de una sesión que no se cerró de forma ordenada.
fn failed_session(
    end: SessionEnd,
    agent: AcpAgent,
    dispatch: &Dispatch,
) -> (RunOutcome, &'static str) {
    match end {
        SessionEnd::Stop(AcpStop::Cancelled) => (RunOutcome::Cancelled, "cancelado"),
        SessionEnd::Stop(AcpStop::CostLimitReached) => {
            (RunOutcome::CostLimitReached, "tope de gasto alcanzado")
        }
        SessionEnd::Stop(AcpStop::TimedOut) => (
            RunOutcome::TimedOut {
                minutes: dispatch.timeout_minutes,
            },
            "tiempo máximo del turno agotado",
        ),
        SessionEnd::Stop(AcpStop::Failed(failure)) => (
            RunOutcome::Failed(acp_failure(failure, agent)),
            "fallo de la sesión ACP",
        ),
        SessionEnd::Internal => (
            RunOutcome::Failed(RunFailure::Internal),
            "error interno al registrar la sesión o su espera",
        ),
        SessionEnd::Missing => (
            RunOutcome::Failed(RunFailure::AdapterMissing(agent)),
            "el adaptador no se pudo ejecutar",
        ),
        SessionEnd::Unlaunchable => (
            RunOutcome::Failed(RunFailure::AdapterSpawnFailed(agent)),
            "el adaptador no se pudo ejecutar",
        ),
    }
}

/// Plazos de los turnos de una sesión (HU-048).
#[derive(Debug, Clone, Copy)]
struct SessionTurns {
    /// Hora límite del primer turno, negociación incluida (lanzamiento + plazo).
    first_deadline: tokio::time::Instant,
    /// Plazo de cada turno posterior, desde que se entrega su indicación.
    timeout: Duration,
}

/// Sesión ACP completa (HU-048): negocia, envía las instrucciones de la instantánea y, al
/// terminar cada turno, deja el intento esperando una indicación de la persona hasta que llega
/// (otro turno en la misma sesión), se pide terminar, pasan los minutos de inactividad o se
/// alcanza el máximo de turnos.
#[allow(clippy::too_many_arguments)]
async fn acp_session(
    shared: &Shared,
    dispatch: &Dispatch,
    client: &mut AcpClient,
    profile: &AcpProfile,
    worktree: &Path,
    instructions: &str,
    token: &mut CancelToken,
    turns: SessionTurns,
) -> Result<SessionClose, SessionEnd> {
    let deadline = turns.first_deadline;
    let declared = client
        .initialize(token, deadline)
        .await
        .map_err(SessionEnd::Stop)?;
    let session = client
        .open_session(worktree, &declared, profile, token, deadline)
        .await
        .map_err(SessionEnd::Stop)?;
    // La huella es la del texto exacto que va en `session/prompt` (`instructions`, sin cambios).
    record_session(
        shared,
        dispatch,
        &client.sink(),
        &declared,
        &session,
        instructions,
    )
    .await?;
    let sink = client.sink();
    let mut text = instructions.to_owned();
    let mut deadline = deadline;
    loop {
        let ended = client
            .prompt(&text, token, deadline)
            .await
            .map_err(SessionEnd::Stop)?;
        let kind = match ended {
            TurnEnd::EndTurn => TurnEndKind::EndTurn,
            TurnEnd::StoppedAfterRejection => TurnEndKind::StoppedAfterRejection,
        };
        // El núcleo lleva la cuenta de los turnos y decide si la sesión espera o se cierra.
        let waiting =
            match runs::await_instruction(&shared.store, &shared.token, &dispatch.run_id, kind)
                .await
            {
                Ok(TurnBoundary::Awaiting(waiting)) => waiting,
                Ok(TurnBoundary::TurnLimit { run, turn }) => {
                    shared.notify(&run.id, &run.story_id);
                    sink.system(&format!(
                        "El agente terminó el turno {turn}, el último que admite una sesión: se \
                         cierra."
                    ))
                    .await;
                    return Ok(SessionClose::TurnLimit);
                }
                Err(error) => {
                    log_core("dejar la sesión esperando una indicación", &error);
                    return Err(SessionEnd::Internal);
                }
            };
        shared.notify(&waiting.run.id, &waiting.run.story_id);
        sink.system(&format!(
            "El agente terminó el turno {}. La sesión sigue abierta esperando una indicación de \
             la persona; se cierra sola tras {} min sin indicaciones.",
            waiting.turn, waiting.idle_minutes
        ))
        .await;
        match wait_for_instruction(shared, dispatch, client, token, waiting.idle_minutes).await? {
            Waited::Close(close) => return Ok(close),
            Waited::Instruction {
                number,
                turn,
                text: next,
            } => {
                sink.system(&format!(
                    "Se entrega al agente la indicación #{number} de la persona: empieza el \
                     turno {turn} de la misma sesión."
                ))
                .await;
                sink.user(number, &next).await;
                text = next;
                // Cada turno estrena su plazo.
                deadline = tokio::time::Instant::now() + turns.timeout;
            }
        }
    }
}

/// Qué pasó mientras la sesión esperaba.
enum Waited {
    /// Indicación ya marcada como entregada en el núcleo (el intento vuelve a `running`).
    Instruction {
        number: i64,
        /// Turno que empieza con ella, según el núcleo.
        turn: i64,
        text: String,
    },
    Close(SessionClose),
}

/// Fallos seguidos del núcleo que una sesión en espera tolera antes de cerrarse (B-2): no puede
/// quedar abierta sin saber si hay algo que atender.
const MAX_WAIT_FAILURES: u32 = 5;
/// Margen sobre el tiempo de inactividad para el tope de la espera medido con el reloj del
/// supervisor (el cierre normal lo decide el reloj del núcleo).
const IDLE_HARD_MARGIN: Duration = Duration::from_secs(60);

/// Espera, con el adaptador vivo, la siguiente indicación de la persona o el cierre de la
/// sesión (HU-048). Mira el núcleo con cada aviso (`wake`) y, como respaldo, cada
/// `poll_interval`; mientras tanto el cliente sigue leyendo al agente (y vigila el tope de
/// gasto). La inactividad la mide y la decide el núcleo con su reloj (`next_instruction`,
/// `close_idle_session`). La espera nunca queda abierta sin control: tras
/// [`MAX_WAIT_FAILURES`] fallos seguidos del núcleo, o pasado el tiempo de inactividad más
/// [`IDLE_HARD_MARGIN`] según el reloj del supervisor (como mucho el máximo configurable),
/// termina con un error interno y quien llama mata el árbol.
async fn wait_for_instruction(
    shared: &Shared,
    dispatch: &Dispatch,
    client: &mut AcpClient,
    token: &mut CancelToken,
    idle_minutes: i64,
) -> Result<Waited, SessionEnd> {
    let sink = client.sink();
    let mut epoch = shared.session_wake.subscribe();
    let minutes =
        |minutes: i64| Duration::from_secs(u64::try_from(minutes.max(1)).unwrap_or(1) * 60);
    let started = tokio::time::Instant::now();
    // Por mucho que cambien la configuración o el reloj del núcleo, nunca más que esto.
    let absolute = started + minutes(runs::MAX_IDLE_MINUTES) + IDLE_HARD_MARGIN;
    let mut hard_until = (started + minutes(idle_minutes) + IDLE_HARD_MARGIN).min(absolute);
    let mut failures: u32 = 0;
    loop {
        // Se marca como visto antes de mirar: un aviso que llegue después despierta la espera.
        epoch.borrow_and_update();
        let mut nap = shared.config.poll_interval;
        match runs::next_instruction(&shared.store, &shared.token, &dispatch.run_id).await {
            Ok(SessionStep::Instruction { instruction_id }) => {
                // El tope vale para la suma de los turnos: con el coste ya en el tope no se
                // entrega nada más.
                if client.over_cost_limit() {
                    sink.system(
                        "El coste estimado que informa el agente ya alcanzó el tope de gasto \
                         del intento: la indicación no se entrega y la sesión se cierra.",
                    )
                    .await;
                    return Err(SessionEnd::Stop(AcpStop::CostLimitReached));
                }
                match runs::begin_turn(
                    &shared.store,
                    &shared.token,
                    &dispatch.run_id,
                    &instruction_id,
                )
                .await
                {
                    Ok(TurnStart::Deliver(delivered)) => {
                        shared.notify(&delivered.run.id, &delivered.run.story_id);
                        return Ok(Waited::Instruction {
                            number: delivered.number,
                            turn: delivered.turn,
                            text: delivered.text,
                        });
                    }
                    Ok(TurnStart::CostLimitReached) => {
                        sink.system(
                            "El coste registrado del intento ya alcanzó su tope de gasto: la \
                             indicación no se entrega y la sesión se cierra.",
                        )
                        .await;
                        return Err(SessionEnd::Stop(AcpStop::CostLimitReached));
                    }
                    // Otra petición se adelantó (cancelar, terminar): la siguiente vuelta la ve.
                    Ok(TurnStart::Closed) => failures = 0,
                    Err(error) => {
                        log_core("entregar una indicación", &error);
                        failures += 1;
                    }
                }
            }
            Ok(SessionStep::EndRequested) => {
                sink.system("La persona pidió terminar la sesión: se cierra el adaptador.")
                    .await;
                return Ok(Waited::Close(SessionClose::EndedByPerson));
            }
            Ok(SessionStep::Waiting { idle_remaining_ms }) if idle_remaining_ms > 0 => {
                failures = 0;
                let remaining =
                    Duration::from_millis(u64::try_from(idle_remaining_ms).unwrap_or(0));
                nap = nap.min(remaining);
                hard_until =
                    (tokio::time::Instant::now() + remaining + IDLE_HARD_MARGIN).min(absolute);
            }
            // Venció según el reloj del núcleo: él decide, en una transacción, si se cierra.
            Ok(SessionStep::Waiting { .. }) => {
                match runs::close_idle_session(&shared.store, &shared.token, &dispatch.run_id).await
                {
                    Ok(IdleClose::Closed(run)) => {
                        shared.notify(&run.id, &run.story_id);
                        sink.system(
                            "La sesión se cierra por inactividad: no llegó ninguna indicación.",
                        )
                        .await;
                        return Ok(Waited::Close(SessionClose::Idle));
                    }
                    // Algo llegó justo antes (o aún no venció): la siguiente vuelta lo atiende.
                    Ok(IdleClose::NotYet { .. } | IdleClose::Pending) => failures = 0,
                    Err(error) => {
                        log_core("cerrar una sesión inactiva", &error);
                        failures += 1;
                    }
                }
            }
            // Con una petición de cancelación, la cancelación del intento llega por `token` en
            // la siguiente vuelta del supervisor. Si el intento ya no espera por otra vía (no
            // debería pasar con el supervisor en marcha), no hay sesión que mantener.
            Ok(SessionStep::Closed) => match pending_cancel(shared, dispatch).await {
                Ok(true) => failures = 0,
                Ok(false) => {
                    sink.system(
                        "El intento ya no espera una indicación según la app: se cierra la \
                         sesión.",
                    )
                    .await;
                    return Err(SessionEnd::Internal);
                }
                Err(error) => {
                    log_core("releer un intento que espera", &error);
                    failures += 1;
                }
            },
            Err(error) => {
                log_core("mirar la siguiente indicación", &error);
                failures += 1;
            }
        }
        if failures >= MAX_WAIT_FAILURES {
            sink.system(
                "La app no pudo consultar el estado del intento varias veces seguidas: se cierra \
                 la sesión en vez de dejarla abierta sin control.",
            )
            .await;
            return Err(SessionEnd::Internal);
        }
        if tokio::time::Instant::now() >= hard_until {
            sink.system(
                "La sesión superó el tiempo de inactividad sin que la app pudiera cerrarla de \
                 forma ordenada: se cierra.",
            )
            .await;
            return Err(SessionEnd::Internal);
        }
        let wake = async {
            tokio::select! {
                changed = epoch.changed() => {
                    if changed.is_err() {
                        // El supervisor se apaga: la cancelación cerrará la sesión.
                        std::future::pending::<()>().await;
                    }
                }
                () = tokio::time::sleep(nap) => {}
            }
        };
        // `Woken` y `Elapsed` vuelven a mirar (el tope se comprueba arriba).
        client
            .idle(wake, hard_until, token)
            .await
            .map_err(SessionEnd::Stop)?;
    }
}

/// El intento tiene una petición de cancelación sin confirmar (la atiende el bucle del
/// supervisor cancelando esta tarea).
async fn pending_cancel(shared: &Shared, dispatch: &Dispatch) -> Result<bool, CoreError> {
    let run = runs::supervised_run(&shared.store, &shared.token, &dispatch.run_id).await?;
    Ok(run.cancel_requested_at.is_some() && !run.state.is_terminal())
}

/// Registra una vez lo que el agente declaró (CA-1) con la huella del texto exacto que se
/// enviará en `session/prompt`. El núcleo omite lo que no cumpla sus límites
/// (`AcpSessionInfo::from_reported`); si omite algo, se anota en `sys` (sin el dato).
async fn record_session(
    shared: &Shared,
    dispatch: &Dispatch,
    sink: &OutputSink,
    declared: &AgentDeclaration,
    session: &OpenedSession,
    prompt: &str,
) -> Result<(), SessionEnd> {
    let reported = AcpSessionInfo::from_reported(
        declared.protocol_version,
        declared.name.clone(),
        declared.title.clone(),
        declared.version.clone(),
        session
            .capabilities
            .iter()
            .map(|c| (*c).to_owned())
            .collect(),
        Some(session.mode.clone()),
    );
    if reported.identity_dropped || reported.mode_dropped || reported.dropped_capabilities > 0 {
        sink.system(
            "Parte de lo que declaró el agente no cumple los límites de la app y no se registra \
             (identidad, modo o capacidades desconocidas).",
        )
        .await;
    }
    let info = reported
        .info
        .with_model(session.model.as_deref())
        .with_subagents(&session.subagents)
        .with_prompt(prompt);
    if session.model.is_some() && info.model.is_none() {
        sink.system(
            "El modelo que declaró el agente no cumple los límites de la app y no se registra.",
        )
        .await;
    }
    match runs::record_acp_session(&shared.store, &shared.token, &dispatch.run_id, &info).await {
        Ok(run) => {
            shared.notify(&run.id, &run.story_id);
            Ok(())
        }
        Err(error) => {
            log_core("registrar la sesión del agente", &error);
            Err(SessionEnd::Internal)
        }
    }
}

// Los límites del cliente ACP (que no enlaza el núcleo) deben coincidir con los del núcleo.
const _: () = assert!(
    crate::acp::MAX_PENDING_PERMISSIONS as i64 == runs::MAX_PENDING_APPROVALS
        && crate::acp::MAX_SCOPE_CHARS == runs::MAX_APPROVAL_SCOPE_CHARS
);

/// Peticiones de permiso de una sesión ACP abiertas en el núcleo.
struct OpenApproval {
    key: u64,
    approval_id: String,
    expires_at_ms: i64,
}

/// Registra una petición del agente en el núcleo y avisa a la app (y, al empezar a esperar, la
/// notificación del sistema si está activada). Si no se puede registrar y hay a quién
/// responder (`answers`), se responde `cancelled` (intento que ya no admite decisiones) o
/// rechazo sin preguntar.
async fn register_ask(
    shared: &Shared,
    dispatch: &Dispatch,
    ask: crate::acp::PermissionAsk,
    answers: Option<&tokio::sync::mpsc::Sender<PermissionAnswer>>,
) -> Option<OpenApproval> {
    let core_ask = ApprovalAsk {
        tool_title: ask.title,
        tool_kind: ask.kind,
        scope: ask.scope,
        can_allow: ask.can_allow,
    };
    match runs::request_approval(&shared.store, &shared.token, &dispatch.run_id, &core_ask).await {
        Ok(requested) => {
            shared.notify(&dispatch.run_id, &requested.story_id);
            // Una notificación al empezar a esperar, no una por petición.
            if requested.started_waiting && answers.is_some() {
                notify_approval(shared, requested.story_number).await;
            }
            Some(OpenApproval {
                key: ask.key,
                approval_id: requested.approval.id,
                expires_at_ms: requested.expires_at_ms,
            })
        }
        Err(error) => {
            let reply = if matches!(error, CoreError::ApprovalClosed { .. }) {
                PermissionReply::Cancelled
            } else {
                log_core("registrar una petición de permiso", &error);
                PermissionReply::Unrecorded
            };
            if let Some(answers) = answers {
                let _ = answers.try_send(PermissionAnswer {
                    key: ask.key,
                    reply,
                });
            }
            None
        }
    }
}

/// Pasa las peticiones del cliente ACP al núcleo (`request_approval`) y entrega las decisiones
/// (`resolve_approval`) cuando el supervisor se despierta o vence la caducidad más próxima.
/// Termina cuando acaba la sesión (`session_done`), entre dos operaciones.
async fn approval_broker(
    shared: &Shared,
    dispatch: &Dispatch,
    events: &mut tokio::sync::mpsc::Receiver<PermissionEvent>,
    answers: &tokio::sync::mpsc::Sender<PermissionAnswer>,
    open: &mut Vec<OpenApproval>,
    mut session_done: tokio::sync::oneshot::Receiver<()>,
) {
    let mut epoch = shared.session_wake.subscribe();
    let mut next_expiry: Option<i64> = None;
    let mut events_closed = false;
    // La app está deteniendo el turno: ya no se entrega ninguna decisión (HU-038).
    let mut stopping = false;
    // El supervisor se apaga: ya no hay avisos, pero se siguen atendiendo los eventos de la
    // sesión (p. ej. `TurnStopping`, que el cliente espera) hasta que termine.
    let mut epoch_open = true;
    loop {
        // Hasta la caducidad más próxima, y como mucho `poll_interval` mientras haya alguna
        // abierta: así también caducan si el reloj salta (equipo suspendido) o si nadie despierta
        // al supervisor. Revisar una pendiente es solo una lectura.
        let wait_expiry = async {
            match next_expiry {
                Some(at_ms) => {
                    let wait = u64::try_from(at_ms - shared.store.now_ms()).unwrap_or(0);
                    // Un pequeño margen: el núcleo compara con su propio reloj.
                    let wait = Duration::from_millis(wait + 50).min(shared.config.poll_interval);
                    tokio::time::sleep(wait).await;
                }
                None => std::future::pending().await,
            }
        };
        let event = async {
            if events_closed {
                std::future::pending().await
            } else {
                events.recv().await
            }
        };
        tokio::select! {
            biased;
            _ = &mut session_done => return,
            event = event => match event {
                Some(PermissionEvent::Asked(ask)) => {
                    if let Some(item) = register_ask(shared, dispatch, ask, Some(answers)).await {
                        next_expiry = Some(
                            next_expiry.map_or(item.expires_at_ms, |at| at.min(item.expires_at_ms)),
                        );
                        open.push(item);
                    }
                }
                Some(PermissionEvent::Withdrawn { key }) => {
                    withdraw_open(shared, dispatch, open, key, false).await;
                }
                Some(PermissionEvent::Closed { key }) => {
                    withdraw_open(shared, dispatch, open, key, true).await;
                }
                // Secuencial: la entrega en curso ya terminó (sus respuestas están en `answers`);
                // desde aquí no se entrega nada más, y se confirma tras cerrar en el núcleo.
                Some(PermissionEvent::TurnStopping { ack }) => {
                    stopping = true;
                    next_expiry = None;
                    let closed = close_all_open(shared, dispatch, open).await;
                    let _ = ack.send(closed);
                }
                None => events_closed = true,
            },
            changed = epoch.changed(), if epoch_open => {
                if changed.is_err() {
                    // El supervisor se apaga: la cancelación cerrará la sesión.
                    epoch_open = false;
                } else if !stopping {
                    next_expiry = deliver_decisions(shared, dispatch, open, answers).await;
                }
            }
            () = wait_expiry => {
                if !stopping {
                    next_expiry = deliver_decisions(shared, dispatch, open, answers).await;
                }
            }
        }
    }
}

/// La app va a cancelar el turno por su cuenta (HU-038): cierra en el núcleo todas las peticiones
/// del intento, también las decididas sin entregar, antes de que el agente reciba `cancelled`.
/// Si falla (`false`), `finish_run` las cierra al terminar.
async fn close_all_open(
    shared: &Shared,
    dispatch: &Dispatch,
    open: &mut Vec<OpenApproval>,
) -> bool {
    match runs::close_run_approvals(&shared.store, &shared.token, &dispatch.run_id).await {
        Ok(run) => {
            open.clear();
            shared.notify(&run.id, &run.story_id);
            true
        }
        Err(error) => {
            log_core("cerrar las peticiones al detener el turno", &error);
            false
        }
    }
}

/// El agente retiró una petición: se registra en el núcleo.
async fn withdraw_open(
    shared: &Shared,
    dispatch: &Dispatch,
    open: &mut Vec<OpenApproval>,
    key: u64,
    closed: bool,
) {
    if let Some(index) = open.iter().position(|o| o.key == key) {
        let item = open.remove(index);
        let result = if closed {
            runs::cancel_approval(&shared.store, &shared.token, &item.approval_id).await
        } else {
            runs::withdraw_approval(&shared.store, &shared.token, &item.approval_id).await
        };
        match result {
            Ok(_) => shared.notify(&dispatch.run_id, &dispatch.story_id),
            Err(error) => log_core("retirar una petición de permiso", &error),
        }
    }
}

/// Mira cada petición abierta en el núcleo y responde las que ya tienen respuesta. Devuelve la
/// caducidad más próxima de las que siguen pendientes.
async fn deliver_decisions(
    shared: &Shared,
    dispatch: &Dispatch,
    open: &mut Vec<OpenApproval>,
    answers: &tokio::sync::mpsc::Sender<PermissionAnswer>,
) -> Option<i64> {
    let mut next_expiry: Option<i64> = None;
    let mut changed = false;
    let mut still_open = Vec::with_capacity(open.len());
    for item in open.drain(..) {
        let resolution =
            match runs::resolve_approval(&shared.store, &shared.token, &item.approval_id).await {
                Ok(resolution) => resolution,
                Err(error) => {
                    // Error transitorio (p. ej. base ocupada): se reintenta en un segundo, no
                    // solo con el próximo `wake`.
                    log_core("entregar una decisión de permiso", &error);
                    let retry = shared.store.now_ms() + 1_000;
                    next_expiry = Some(next_expiry.map_or(retry, |at| at.min(retry)));
                    still_open.push(item);
                    continue;
                }
            };
        let reply = match resolution {
            ApprovalResolution::Pending { expires_at_ms } => {
                next_expiry = Some(next_expiry.map_or(expires_at_ms, |at| at.min(expires_at_ms)));
                still_open.push(item);
                continue;
            }
            ApprovalResolution::Deliver(ApprovalDecision::AllowOnce) => PermissionReply::AllowOnce,
            ApprovalResolution::Deliver(ApprovalDecision::Reject) => PermissionReply::Reject,
            ApprovalResolution::Expired => PermissionReply::Expired,
            // Cerrada por una cancelación o el fin del intento: no se responde aquí. La
            // cancelación del turno (`session/cancel`) responde `cancelled` a las pendientes en
            // el orden de ACP; si no llegara, el tiempo máximo termina la sesión.
            ApprovalResolution::Closed => {
                changed = true;
                continue;
            }
        };
        changed = true;
        if let Some(hook) = shared.config.delivery_hook.as_ref() {
            (hook.0)().await;
        }
        let _ = answers.try_send(PermissionAnswer {
            key: item.key,
            reply,
        });
    }
    *open = still_open;
    if changed {
        shared.notify(&dispatch.run_id, &dispatch.story_id);
    }
    next_expiry
}

/// Intentos de registrar un uso ante `conflict` (otro evento ocupó la secuencia): se relee el
/// intento y se vuelve a calcular; nunca se reintenta a ciegas.
const USAGE_RECORD_ATTEMPTS: usize = 4;
/// Espacio mínimo entre dos registros de uso de un intento (HU-038).
const USAGE_RECORD_INTERVAL: Duration = Duration::from_secs(2);

/// Registra en el intento el uso que va informando el agente (HU-038) hasta que acaba la
/// sesión, y lo último que quede después (los tokens del fin del turno). La UI se entera con
/// `run-change`, que hace releer el intento y el edificio.
async fn usage_recorder(
    shared: &Shared,
    dispatch: &Dispatch,
    mut reports: tokio::sync::watch::Receiver<ReportedUsage>,
    sink: &OutputSink,
    mut session_done: tokio::sync::oneshot::Receiver<()>,
) {
    let mut failure_noted = false;
    // Hay totales nuevos sin registrar.
    let mut pending = false;
    // Primera escritura permitida: como mucho una cada `USAGE_RECORD_INTERVAL` (cada una es un
    // `BEGIN IMMEDIATE`, un evento y un aviso `run-change`). El tope lo aplica el cliente al
    // instante; aquí solo se espacia el registro.
    let mut next_write = tokio::time::Instant::now();
    'session: loop {
        if !pending {
            tokio::select! {
                biased;
                changed = reports.changed() => {
                    if changed.is_err() {
                        break 'session;
                    }
                    pending = true;
                }
                _ = &mut session_done => break 'session,
            }
        }
        tokio::select! {
            biased;
            _ = &mut session_done => break 'session,
            () = tokio::time::sleep_until(next_write) => {}
        }
        // Lo último publicado (agrupa todo lo que llegó mientras se esperaba).
        let latest = *reports.borrow_and_update();
        pending = false;
        record_usage(shared, dispatch, latest, sink, &mut failure_noted).await;
        next_write = tokio::time::Instant::now() + USAGE_RECORD_INTERVAL;
    }
    // Escritura final antes de `finish_run`, sin espera: lo que quedara (p. ej. los tokens del
    // fin del turno).
    if pending || reports.has_changed().unwrap_or(false) {
        let latest = *reports.borrow_and_update();
        record_usage(shared, dispatch, latest, sink, &mut failure_noted).await;
    }
}

/// Registra los totales informados con `record_run_event` (siguiente secuencia del intento
/// releído). Solo envía lo que aumenta respecto a lo guardado (un total menor —p. ej. ceros en
/// un resultado de error— se omite en vez de provocar `validation`). Un fallo nunca detiene el
/// intento: se anota una vez en `sys`, sin detalles.
async fn record_usage(
    shared: &Shared,
    dispatch: &Dispatch,
    reported: ReportedUsage,
    sink: &OutputSink,
    failure_noted: &mut bool,
) {
    let reported = RunUsage {
        input_tokens: reported.input_tokens,
        output_tokens: reported.output_tokens,
        cost_usd_micros: reported.cost_usd_micros,
        cached_input_tokens: reported.cached_input_tokens,
    };
    let mut last_error = None;
    for _ in 0..USAGE_RECORD_ATTEMPTS {
        let run = match runs::supervised_run(&shared.store, &shared.token, &dispatch.run_id).await {
            Ok(run) => run,
            Err(error) => {
                last_error = Some(error);
                break;
            }
        };
        let usage = run.usage.increase_over(&reported);
        if usage.is_empty() {
            return;
        }
        let input = RecordRunEventInput {
            project_id: dispatch.project_id.clone(),
            run_id: dispatch.run_id.clone(),
            sequence: run.last_sequence + 1,
            event: RunEvent::UsageReported(usage),
        };
        match runs::record_run_event(&shared.store, &shared.token, &input).await {
            Ok(recorded) => {
                shared.notify(&recorded.run.id, &recorded.run.story_id);
                return;
            }
            // Otro evento ocupó la secuencia: se relee y se recalcula.
            Err(error @ CoreError::Conflict { .. }) => last_error = Some(error),
            Err(error) => {
                last_error = Some(error);
                break;
            }
        }
    }
    if let Some(error) = last_error {
        log_core("registrar el uso del agente", &error);
    }
    if !*failure_noted {
        *failure_noted = true;
        sink.system("No se pudo registrar en el intento el uso o el coste que informó el agente.")
            .await;
    }
}

/// Notificación del sistema si está activada en la configuración (solo el número de historia).
async fn notify_approval(shared: &Shared, story_number: i64) {
    let Some(notifier) = shared.config.approval_notifier.as_ref() else {
        return;
    };
    match runs::get_run_settings(&shared.store).await {
        Ok(settings) if settings.approval_notifications => {
            (notifier.0)(ApprovalNotice { story_number });
        }
        Ok(_) => {}
        Err(error) => log_core("leer la configuración de notificaciones", &error),
    }
}

fn acp_failure(failure: AcpFailure, agent: AcpAgent) -> RunFailure {
    match failure {
        AcpFailure::Disconnected => RunFailure::AgentDisconnected,
        AcpFailure::Protocol => RunFailure::AgentProtocolError,
        AcpFailure::VersionUnsupported => RunFailure::AgentVersionUnsupported,
        AcpFailure::AuthRequired => RunFailure::AgentAuthRequired(agent),
        AcpFailure::ModeUnavailable => RunFailure::AgentModeUnavailable,
        AcpFailure::Refused => RunFailure::AgentRefused,
        AcpFailure::LimitReached => RunFailure::AgentLimitReached,
        AcpFailure::RequestFailed => RunFailure::AgentRequestFailed,
        AcpFailure::TurnFailed => RunFailure::AgentTurnFailed,
    }
}

/// Crea el worktree; si falla, registra el detalle y cierra el intento como `failed`.
async fn prepare_worktree(
    shared: &Shared,
    dispatch: &Dispatch,
    log: &mut OutputLog,
    cancel: &CancelToken,
) -> Option<PathBuf> {
    let root = shared.config.data_dir.join(WORKTREES_DIR);
    let expected = root.join(&dispatch.project_id).join(&dispatch.run_id);
    if expected != dispatch.worktree_path {
        log.write_system("La ruta del worktree no coincide con la del núcleo.");
        let _ = log.flush();
        finish(shared, dispatch, RunOutcome::Failed(RunFailure::Internal)).await;
        return None;
    }
    let request = CreateWorktree {
        repository: dispatch.repository_path.clone(),
        root,
        project_segment: dispatch.project_id.clone(),
        run_segment: dispatch.run_id.clone(),
        branch: dispatch.branch.clone(),
        commit: dispatch.base_commit.clone(),
    };
    // Cancelable: una petición de cancelación mata la orden de Git en curso.
    match create_worktree_cancellable(&shared.git, &request, Some(cancel)).await {
        Ok(created) => {
            log.write_system(&format!(
                "Worktree creado en la rama {} desde el commit {}.",
                created.branch, created.base_commit
            ));
            Some(created.path)
        }
        Err(error) => {
            log.write_system(&format!("{error} Detalle: {}", error.detail));
            let _ = log.flush();
            // Si `git worktree add` no llegó a ejecutarse, nada es del intento (p. ej. la rama
            // ya existía): se borra el registro para no atribuírselo ni tocarlo al limpiar.
            if !error.add_attempted
                && let Err(core) =
                    runs::discard_unused_worktree(&shared.store, &shared.token, &dispatch.run_id)
                        .await
            {
                log_core("descartar el registro del worktree", &core);
            }
            let outcome = if error.kind == WorktreeErrorKind::Cancelled {
                RunOutcome::Cancelled
            } else {
                RunOutcome::Failed(failure_of(&error))
            };
            finish(shared, dispatch, outcome).await;
            None
        }
    }
}

fn failure_of(error: &WorktreeError) -> RunFailure {
    match error.kind {
        WorktreeErrorKind::BranchExists => RunFailure::BranchExists,
        WorktreeErrorKind::NotARepository | WorktreeErrorKind::CommitNotFound => {
            RunFailure::RepositoryUnavailable
        }
        WorktreeErrorKind::HooksDir => RunFailure::Internal,
        _ => RunFailure::WorktreeFailed,
    }
}

/// Cierra el intento. Durante el apagado, un intento cancelado lo marca después
/// `interrupt_unverifiable_runs` («Se cerró la app.»), que no exige petición de cancelación.
async fn finish(shared: &Shared, dispatch: &Dispatch, outcome: RunOutcome) {
    if shared.shutting_down.load(Ordering::SeqCst) && outcome == RunOutcome::Cancelled {
        return;
    }
    match runs::finish_run(&shared.store, &shared.token, &dispatch.run_id, outcome).await {
        Ok(run) => shared.notify(&run.id, &run.story_id),
        // El estado cambió por otra vía (p. ej. se restauró una copia): no se reintenta.
        Err(error) => log_core("cerrar un intento", &error),
    }
}

/// Diagnóstico en stderr: solo la operación y el código de error (sin rutas ni detalles).
fn log_core(operation: &str, error: &CoreError) {
    eprintln!("[runner] {operation}: {:?}", error.code());
}
