//! Conexión ACP v1 con un agente lanzado en modo protocolo. Un solo hilo lógico: cada fase
//! envía su petición y lee mensajes hasta su respuesta, atendiendo por el camino las peticiones
//! y notificaciones del agente. Ver la documentación del módulo `acp`.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::sync::watch;
use tokio::time::{Instant, sleep_until, timeout_at};

use super::framing::{LineReader, ReadLine, write_message};
use super::jsonrpc::{
    self, AUTH_REQUIRED, Incoming, METHOD_NOT_FOUND, REQUEST_CANCELLED, RpcError,
};
use super::normalize::{Effect, Normalizer, Out, agent_line, ascii_name, single_line};
use super::participants::Publish;
use super::permission::{
    MAX_PENDING_PERMISSIONS, MAX_SCOPE_CHARS, PermissionAnswer, PermissionAsk, PermissionBridge,
    PermissionEvent, PermissionPolicy, PermissionReply,
};
use super::usage::{CostReading, ReportedUsage, cost_of_update, tokens_of_prompt_result};
use super::{
    AcpFailure, AcpLimits, AcpProfile, AcpStop, ISOLATION_NOTE, PROTOCOL_VERSION, SessionIsolation,
    SubagentDefinition, claude_code_session_meta,
};
use crate::output::AgentKind;
use crate::process::{CancelToken, OutputSink, ProtocolIo};

/// Longitud máxima que se acepta de un texto de identidad del agente antes de validarlo (el
/// núcleo aplica después sus propios límites).
const MAX_IDENTITY_BYTES: usize = 512;
/// Longitud máxima de un `sessionId`.
const MAX_SESSION_ID_BYTES: usize = 512;
/// Caracteres del mensaje de error del agente que se copian a `sys`.
const MAX_ERROR_CHARS: usize = 200;

/// Lo que el agente declaró en `initialize`. Datos reportados, no verificados; sin `_meta`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentDeclaration {
    pub protocol_version: u16,
    pub name: Option<String>,
    pub title: Option<String>,
    pub version: Option<String>,
    /// Claves conocidas (`loadSession`, `image`, `audio`, `embeddedContext`, `mcpHttp`,
    /// `mcpSse`) que el agente declaró como `true`.
    pub capabilities: Vec<&'static str>,
    /// Métodos de autenticación anunciados (cuántos).
    pub auth_methods: usize,
    /// Identificadores de esos métodos (HU-046): solo los que son ASCII corto, como mucho
    /// [`MAX_AUTH_METHODS`]. Nunca nombres, descripciones ni `_meta`.
    pub auth_method_ids: Vec<String>,
    /// El agente anuncia `agentCapabilities.auth.status` (HU-046): admite la petición
    /// `auth/status`.
    pub auth_status: bool,
}

/// Identificadores de métodos de autenticación que se conservan de `initialize`.
pub const MAX_AUTH_METHODS: usize = 16;
/// Longitud máxima de un identificador de método de autenticación.
const MAX_AUTH_METHOD_ID_BYTES: usize = 64;

/// Lo que respondió el agente a `auth/status` (HU-046). Solo el estado: las cuentas (etiqueta,
/// correo, organización, plan) nunca se leen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthState {
    Authenticated,
    Unauthenticated,
    /// El agente no lo sabe, respondió otra cosa o devolvió un error.
    Unknown,
}

/// Sesión abierta con el modo del perfil ya fijado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedSession {
    pub session_id: String,
    /// Modo fijado (el del perfil).
    pub mode: String,
    /// Las de `initialize` más `modes`.
    pub capabilities: Vec<&'static str>,
    /// Modelo actual que declaró el agente en `session/new` (`models.currentModelId`), sin
    /// validar (el núcleo lo valida al registrarlo). Dato reportado.
    pub model: Option<String>,
    /// Nombres de los subagentes del Equipo que la app envió en `session/new` (HU-031).
    pub subagents: Vec<String>,
}

/// Cómo terminó un turno que no falló.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnd {
    /// `stopReason: end_turn`.
    EndTurn,
    /// `stopReason: cancelled` sin que la app cancelara, justo después de que la app
    /// respondiera un permiso con una opción que termina el turno (perfil:
    /// `turn_ending_reject_options`, p. ej. `cancel` de Codex; nunca tras responder
    /// `cancelled`, que sigue siendo error de protocolo). Codex no
    /// tiene «rechazar y seguir» para las ediciones: el turno termina ahí.
    StoppedAfterRejection,
}

/// Petición de permiso que espera la decisión de una persona.
struct PendingPermission {
    key: u64,
    /// Id JSON-RPC de la petición del agente (se devuelve tal cual).
    rpc_id: Value,
    /// Participante que la pidió (HU-030): 0 = coordinador.
    who: u32,
    title: String,
    allow_once: Option<String>,
    reject_once: String,
    /// `reject_once` termina además el turno (perfil).
    reject_ends_turn: bool,
}

/// Lo que despertó la espera de un mensaje.
enum Woke {
    Line(ReadLine),
    /// Respuesta de quien decide; `None` = el puente se cerró.
    Answer(Option<PermissionAnswer>),
    /// Toca publicar una foto de participantes aplazada (HU-030).
    Roster,
}

/// Qué terminó la espera entre dos turnos ([`AcpClient::idle`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleEnd {
    /// Quien llama pidió volver a mirar (un aviso o su sondeo).
    Woken,
    /// Se cumplió el plazo de inactividad.
    Elapsed,
}

/// Qué hacer tras atender una línea del agente.
enum Handled {
    /// Seguir leyendo.
    Continue,
    /// Llegó la respuesta a la petición que se esperaba.
    Response(Result<Value, RpcError>),
}

/// Por qué terminó una espera.
enum Wait {
    Cancel,
    Deadline,
    PhaseTimeout,
    /// El coste informado alcanzó el tope de gasto (HU-038).
    CostLimit,
    Failed(AcpFailure),
}

/// Cliente ACP sobre las tuberías de un proceso.
pub struct AcpClient {
    stdin: Option<ChildStdin>,
    reader: LineReader<ChildStdout>,
    sink: OutputSink,
    limits: AcpLimits,
    /// Si está a `true` al cancelar (la app se cierra), se espera menos al agente.
    fast_cancel: Option<Arc<AtomicBool>>,
    next_id: u64,
    session_id: Option<String>,
    /// Modo que el agente no puede abandonar (tras fijarlo).
    required_mode: Option<String>,
    /// Se envió `session/cancel`: los permisos se responden `cancelled`.
    cancelling: bool,
    /// Entre dos turnos (HU-048): no hay turno en curso, así que un permiso que llegue se
    /// responde `cancelled`.
    between_turns: bool,
    normalizer: Normalizer,
    /// Cancelación y plazo de la fase en curso: una escritura bloqueada compite con ellos.
    write_cancel: Option<CancelToken>,
    write_deadline: Option<Instant>,
    /// Con `Some`, las peticiones de permiso se preguntan (HU-020); con `None`, se rechazan.
    permissions: Option<PermissionBridge>,
    pending: Vec<PendingPermission>,
    next_key: u64,
    /// Perfil de la sesión (reglas de elección de opciones de permiso), fijado al abrirla.
    profile: Option<AcpProfile>,
    /// La app envió una opción de `turn_ending_reject_options` del perfil (nunca `cancelled`).
    turn_ending_reply: bool,
    /// Hay una foto de participantes aplazada (HU-030): publicarla a partir de este momento.
    roster_due: Option<Instant>,
    /// Subagentes que la app define para la sesión (HU-031; solo con el perfil de Claude Code).
    subagents: Vec<SubagentDefinition>,
    /// Tope de gasto del intento en millonésimas de dólar (HU-038).
    cost_limit: Option<i64>,
    /// El coste informado alcanzó el tope: el turno se detiene una sola vez.
    cost_limit_hit: bool,
    /// El agente informó un coste fuera de rango (no se registra, pero supera cualquier tope).
    cost_excessive: bool,
    /// Últimos totales de uso que informó el agente (HU-038), para quien los registra.
    usage: watch::Sender<ReportedUsage>,
}

impl std::fmt::Debug for AcpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AcpClient")
    }
}

impl AcpClient {
    pub fn new(io: ProtocolIo, limits: AcpLimits, fast_cancel: Option<Arc<AtomicBool>>) -> Self {
        Self {
            stdin: Some(io.stdin),
            reader: LineReader::new(io.stdout),
            sink: io.sink,
            limits,
            fast_cancel,
            next_id: 1,
            session_id: None,
            required_mode: None,
            cancelling: false,
            between_turns: false,
            normalizer: Normalizer::default(),
            write_cancel: None,
            write_deadline: None,
            permissions: None,
            pending: Vec::new(),
            next_key: 1,
            profile: None,
            turn_ending_reply: false,
            roster_due: None,
            subagents: Vec::new(),
            cost_limit: None,
            cost_limit_hit: false,
            cost_excessive: false,
            usage: watch::channel(ReportedUsage::default()).0,
        }
    }

    /// Tope de gasto del intento en millonésimas de dólar (HU-038). Si el coste estimado que
    /// informa el agente lo alcanza, el turno se cancela ([`AcpStop::CostLimitReached`]). Con
    /// Claude Code se pide además al SDK (`maxBudgetUsd`).
    #[must_use]
    pub fn with_cost_limit(mut self, cost_limit_usd_micros: Option<i64>) -> Self {
        self.cost_limit = cost_limit_usd_micros.filter(|micros| *micros > 0);
        self
    }

    /// Totales de uso que va informando el agente (HU-038): el coste en cada `usage_update` que
    /// lo cambie y los tokens al terminar el turno. Datos reportados, no verificados.
    pub fn usage_reports(&self) -> watch::Receiver<ReportedUsage> {
        self.usage.subscribe()
    }

    /// El coste informado alcanzó el tope de gasto del intento (HU-038). El coste es un total
    /// acumulado de la sesión, así que vale para la suma de los turnos (HU-048): quien llama lo
    /// consulta antes de entregar otra indicación.
    pub fn over_cost_limit(&self) -> bool {
        match self.cost_limit {
            None => false,
            Some(_) if self.cost_excessive => true,
            Some(limit) => self
                .usage
                .borrow()
                .cost_usd_micros
                .is_some_and(|cost| cost >= limit),
        }
    }

    /// Suma los tokens de una respuesta a `session/prompt` a los totales de la sesión (lo que no
    /// venga no cambia). El `usage` de la respuesta es **del turno** (así lo informan
    /// `claude-agent-acp` 0.107.0, que reinicia su acumulador al activar cada turno, y
    /// `codex-acp` 2.5.0, que resta el total del hilo al empezar el prompt): con varios turnos
    /// (HU-048) el total del intento es la suma. Cada respuesta se cuenta una vez (hay una por
    /// `session/prompt`). El total nunca baja.
    fn note_tokens(&self, result: &Value) {
        let tokens = tokens_of_prompt_result(result);
        let add = |total: Option<i64>, turn: Option<i64>| match (total, turn) {
            (total, None) => total,
            (None, Some(turn)) => Some(turn),
            (Some(total), Some(turn)) => Some(total.saturating_add(turn)),
        };
        self.usage.send_if_modified(|usage| {
            let before = *usage;
            usage.input_tokens = add(usage.input_tokens, tokens.input_tokens);
            usage.output_tokens = add(usage.output_tokens, tokens.output_tokens);
            usage.cached_input_tokens = add(usage.cached_input_tokens, tokens.cached_input_tokens);
            *usage != before
        });
    }

    /// Política de permisos (por defecto, rechazar sin preguntar).
    #[must_use]
    pub fn with_permissions(mut self, policy: PermissionPolicy) -> Self {
        self.permissions = match policy {
            PermissionPolicy::RejectAll => None,
            PermissionPolicy::Ask(bridge) => Some(bridge),
        };
        self
    }

    /// Subagentes que la app define para la sesión (HU-031). Solo se envían con un perfil que
    /// aísla la configuración de Claude Code; con otro agente se ignoran (y se anota).
    #[must_use]
    pub fn with_subagents(mut self, subagents: Vec<SubagentDefinition>) -> Self {
        self.subagents = subagents;
        self
    }

    /// Escritura en el registro del intento (líneas `sys`).
    pub fn sink(&self) -> OutputSink {
        self.sink.clone()
    }

    /// Cierra el stdin del agente (fin del protocolo). Después, quien llama cierra el proceso.
    pub fn close_input(&mut self) {
        self.stdin = None;
    }

    /// `initialize`: versión 1, sin capacidades de cliente. Otra versión →
    /// [`AcpFailure::VersionUnsupported`].
    pub async fn initialize(
        &mut self,
        cancel: &mut CancelToken,
        deadline: Instant,
    ) -> Result<AgentDeclaration, AcpStop> {
        let params = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "clientCapabilities": {},
            "clientInfo": {
                "name": "kanbania",
                "title": "Kanban IA",
                "version": env!("CARGO_PKG_VERSION"),
            },
        });
        let result = match self
            .negotiate("initialize", params, cancel, deadline)
            .await?
        {
            Ok(result) => result,
            Err(error) => {
                self.note_rpc_error("initialize", &error).await;
                return Err(AcpStop::Failed(AcpFailure::RequestFailed));
            }
        };
        let Some(version) = result.get("protocolVersion").and_then(Value::as_u64) else {
            self.system("La respuesta a «initialize» no trae una versión de protocolo válida.")
                .await;
            return Err(AcpStop::Failed(AcpFailure::Protocol));
        };
        if version != u64::from(PROTOCOL_VERSION) {
            self.system(&format!(
                "El agente respondió con la versión {version} de ACP; la app solo habla la {PROTOCOL_VERSION}."
            ))
            .await;
            return Err(AcpStop::Failed(AcpFailure::VersionUnsupported));
        }
        let info = result.get("agentInfo");
        let text = |key: &str| {
            info.and_then(|i| i.get(key))
                .and_then(Value::as_str)
                .filter(|t| t.len() <= MAX_IDENTITY_BYTES)
                .map(str::to_owned)
        };
        let declaration = AgentDeclaration {
            protocol_version: PROTOCOL_VERSION,
            name: text("name"),
            title: text("title"),
            version: text("version"),
            capabilities: declared_capabilities(result.get("agentCapabilities")),
            auth_methods: result
                .get("authMethods")
                .and_then(Value::as_array)
                .map_or(0, Vec::len),
            auth_method_ids: declared_auth_method_ids(result.get("authMethods")),
            auth_status: result
                .get("agentCapabilities")
                .and_then(|capabilities| capabilities.get("auth"))
                .and_then(|auth| auth.get("status"))
                .is_some_and(|status| status.is_object() || status.as_bool() == Some(true)),
        };
        Ok(declaration)
    }

    /// `auth/status` (HU-046; solo si el agente anunció [`AgentDeclaration::auth_status`]): si
    /// el propio agente tiene una sesión iniciada. No crea sesión ni llama al modelo. De la
    /// respuesta solo se lee `state`; un error JSON-RPC, otro valor o no responder en `limit`
    /// → [`AuthState::Unknown`]. `Err` solo si se canceló, venció `deadline` o se perdió el
    /// canal.
    pub async fn auth_status(
        &mut self,
        limit: Duration,
        cancel: &mut CancelToken,
        deadline: Instant,
    ) -> Result<AuthState, AcpStop> {
        match self
            .request("auth/status", json!({}), Some(limit), cancel, deadline)
            .await
        {
            Ok(Ok(result)) => Ok(match result.get("state").and_then(Value::as_str) {
                Some("authenticated") => AuthState::Authenticated,
                Some("unauthenticated") => AuthState::Unauthenticated,
                _ => AuthState::Unknown,
            }),
            Ok(Err(_)) | Err(Wait::PhaseTimeout) => Ok(AuthState::Unknown),
            Err(Wait::Cancel) => Err(AcpStop::Cancelled),
            Err(Wait::Deadline) => Err(AcpStop::TimedOut),
            Err(Wait::CostLimit) => Err(AcpStop::CostLimitReached),
            Err(Wait::Failed(failure)) => Err(AcpStop::Failed(failure)),
        }
    }

    /// `authenticate {methodId}` (HU-046): pide al agente que inicie sesión con uno de los
    /// métodos que anunció (p. ej. `chat-gpt` en Codex: abre el navegador él mismo y espera).
    /// Sin límite propio: espera hasta la respuesta, la cancelación o `deadline`. La respuesta
    /// no se lee (solo si fue un error); mientras tanto, las peticiones del agente se rechazan
    /// (`-32601`) y de sus notificaciones solo se anota el nombre. Error JSON-RPC →
    /// [`AcpFailure::AuthRequired`].
    pub async fn authenticate(
        &mut self,
        method_id: &str,
        cancel: &mut CancelToken,
        deadline: Instant,
    ) -> Result<(), AcpStop> {
        match self
            .request(
                "authenticate",
                json!({ "methodId": method_id }),
                None,
                cancel,
                deadline,
            )
            .await
        {
            Ok(Ok(_)) => Ok(()),
            // El mensaje del agente no se copia: puede llevar datos de la cuenta.
            Ok(Err(_)) => Err(AcpStop::Failed(AcpFailure::AuthRequired)),
            Err(Wait::Cancel) => Err(AcpStop::Cancelled),
            Err(Wait::Deadline) => Err(AcpStop::TimedOut),
            Err(Wait::CostLimit) => Err(AcpStop::CostLimitReached),
            Err(Wait::PhaseTimeout) => Err(AcpStop::Failed(AcpFailure::RequestFailed)),
            Err(Wait::Failed(failure)) => Err(AcpStop::Failed(failure)),
        }
    }

    /// Envía una petición y espera su respuesta como mucho `phase` (sin él, hasta `deadline`).
    async fn request(
        &mut self,
        method: &str,
        params: Value,
        phase: Option<Duration>,
        cancel: &mut CancelToken,
        deadline: Instant,
    ) -> Result<Result<Value, RpcError>, Wait> {
        if cancel.is_cancelled() {
            return Err(Wait::Cancel);
        }
        let id = self.take_id();
        self.write_cancel = Some(cancel.clone());
        self.write_deadline = Some(deadline);
        if let Err(failure) = self.send(&jsonrpc::request(id, method, params)).await {
            return Err(match interrupted_write(cancel, deadline, failure) {
                AcpStop::Cancelled => Wait::Cancel,
                AcpStop::TimedOut => Wait::Deadline,
                _ => Wait::Failed(failure),
            });
        }
        let phase = phase.map(|limit| Instant::now() + limit);
        self.await_response(id, phase, deadline, Some(cancel)).await
    }

    /// `session/new` (cwd = worktree, sin servidores MCP) y `session/set_mode` al modo del
    /// perfil. Sin modos o sin el del perfil, o si fijarlo falla →
    /// [`AcpFailure::ModeUnavailable`]. Error al crear la sesión con métodos de autenticación
    /// anunciados (o con el código `-32000`) → [`AcpFailure::AuthRequired`].
    pub async fn open_session(
        &mut self,
        cwd: &Path,
        declared: &AgentDeclaration,
        profile: &AcpProfile,
        cancel: &mut CancelToken,
        deadline: Instant,
    ) -> Result<OpenedSession, AcpStop> {
        let Some(cwd) = cwd.to_str() else {
            self.system("La carpeta de trabajo no es texto Unicode: no se puede enviar por ACP.")
                .await;
            return Err(AcpStop::Failed(AcpFailure::RequestFailed));
        };
        let mut params = json!({ "cwd": cwd, "mcpServers": [] });
        match profile.isolation {
            SessionIsolation::None => {
                if !self.subagents.is_empty() {
                    self.system(
                        "Este agente no admite subagentes definidos por la app: los elegidos \
                         para el intento no se envían.",
                    )
                    .await;
                    self.subagents.clear();
                }
            }
            SessionIsolation::ClaudeCodeSettings => {
                let Some(meta) = claude_code_session_meta(&self.subagents, self.cost_limit) else {
                    self.system(
                        "Las definiciones de subagentes del intento no son válidas: no se abre \
                         la sesión.",
                    )
                    .await;
                    return Err(AcpStop::Failed(AcpFailure::RequestFailed));
                };
                params["_meta"] = meta;
                self.system(ISOLATION_NOTE).await;
                if self.cost_limit.is_some() {
                    self.system(
                        "La app pidió al agente que no supere el tope de gasto del intento \
                         (maxBudgetUsd).",
                    )
                    .await;
                }
                if !self.subagents.is_empty() {
                    // Los nombres los genera el núcleo (ASCII corto); nada del texto del Equipo.
                    let handles: Vec<&str> =
                        self.subagents.iter().map(|s| s.handle.as_str()).collect();
                    self.system(&format!(
                        "La app definió {} subagentes del Equipo para esta sesión: {}.",
                        handles.len(),
                        handles.join(", ")
                    ))
                    .await;
                }
            }
        }
        self.profile = Some(*profile);
        self.normalizer
            .attribute_subagents(profile.subagent_attribution);
        let result = match self
            .negotiate("session/new", params, cancel, deadline)
            .await?
        {
            Ok(result) => result,
            Err(error) => {
                self.note_rpc_error("session/new", &error).await;
                // Solo el código `-32000` (auth_required, schema v1) significa «inicia sesión»;
                // anunciar `authMethods` no basta.
                if error.code == AUTH_REQUIRED {
                    return Err(AcpStop::Failed(AcpFailure::AuthRequired));
                }
                if declared.auth_methods > 0 {
                    self.system(
                        "El agente anuncia métodos de autenticación, pero el error no es «autenticación requerida» (-32000).",
                    )
                    .await;
                }
                return Err(AcpStop::Failed(AcpFailure::RequestFailed));
            }
        };
        let Some(session_id) = result
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.len() <= MAX_SESSION_ID_BYTES)
            .map(str::to_owned)
        else {
            self.system("La respuesta a «session/new» no trae un sessionId válido.")
                .await;
            return Err(AcpStop::Failed(AcpFailure::Protocol));
        };
        self.session_id = Some(session_id.clone());

        let required = profile.required_mode;
        match result.get("modes") {
            None | Some(Value::Null) => {
                self.system(&format!(
                    "El agente no ofrece modos de sesión: no se puede fijar «{required}»."
                ))
                .await;
                return Err(AcpStop::Failed(AcpFailure::ModeUnavailable));
            }
            Some(modes) => {
                let Some(available) = modes.get("availableModes").and_then(Value::as_array) else {
                    self.system("Los modos de sesión del agente no tienen la forma de ACP v1.")
                        .await;
                    return Err(AcpStop::Failed(AcpFailure::Protocol));
                };
                let offered = available
                    .iter()
                    .any(|mode| mode.get("id").and_then(Value::as_str) == Some(required));
                if !offered {
                    self.system(&format!(
                        "El agente no ofrece el modo «{required}», que pide permiso antes de actuar."
                    ))
                    .await;
                    return Err(AcpStop::Failed(AcpFailure::ModeUnavailable));
                }
                if let Some(current) = modes.get("currentModeId").and_then(Value::as_str) {
                    self.system(&format!(
                        "Modo inicial que informa el agente: «{}». Se fija «{required}».",
                        ascii_name(current)
                    ))
                    .await;
                }
            }
        }
        let params = json!({ "sessionId": session_id, "modeId": required });
        match self
            .negotiate("session/set_mode", params, cancel, deadline)
            .await?
        {
            Ok(Value::Object(_) | Value::Null) => {}
            Ok(_) => {
                self.system("La respuesta a «session/set_mode» no tiene la forma de ACP v1.")
                    .await;
                return Err(AcpStop::Failed(AcpFailure::Protocol));
            }
            Err(error) => {
                self.note_rpc_error("session/set_mode", &error).await;
                return Err(AcpStop::Failed(AcpFailure::ModeUnavailable));
            }
        }
        self.required_mode = Some(required.to_owned());
        let mut capabilities = declared.capabilities.clone();
        capabilities.push("modes");
        let model = result
            .get("models")
            .and_then(|m| m.get("currentModelId"))
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty() && m.len() <= MAX_IDENTITY_BYTES)
            .map(str::to_owned);
        Ok(OpenedSession {
            session_id,
            mode: required.to_owned(),
            capabilities,
            model,
            subagents: self.subagents.iter().map(|s| s.handle.clone()).collect(),
        })
    }

    /// `session/prompt` con un único bloque `text`. Se puede llamar varias veces en la misma
    /// sesión (HU-048: un turno por llamada; `deadline` es el plazo de **este** turno). `Ok` =
    /// `stopReason: end_turn` o el agente se
    /// detuvo tras un rechazo que termina el turno ([`TurnEnd`]). La
    /// cancelación y el tiempo máximo envían `session/cancel` y esperan la respuesta un tiempo
    /// acotado; después devuelven [`AcpStop::Cancelled`] o [`AcpStop::TimedOut`] (quien llama
    /// mata el árbol).
    pub async fn prompt(
        &mut self,
        text: &str,
        cancel: &mut CancelToken,
        deadline: Instant,
    ) -> Result<TurnEnd, AcpStop> {
        let Some(session_id) = self.session_id.clone() else {
            return Err(AcpStop::Failed(AcpFailure::Protocol));
        };
        let id = self.take_id();
        let params = json!({
            "sessionId": session_id,
            "prompt": [{ "type": "text", "text": text }],
        });
        self.write_cancel = Some(cancel.clone());
        self.write_deadline = Some(deadline);
        // Cada turno empieza limpio: un rechazo que terminó un turno anterior no explica un
        // `cancelled` de este.
        self.turn_ending_reply = false;
        self.between_turns = false;
        if let Err(failure) = self
            .send(&jsonrpc::request(id, "session/prompt", params))
            .await
        {
            return Err(interrupted_write(cancel, deadline, failure));
        }
        // Desde aquí hay participantes (HU-030): al menos el coordinador.
        self.normalizer.begin_turn();
        self.sync_participants().await;
        let waited = self.await_response(id, None, deadline, Some(cancel)).await;
        let result = match waited {
            Ok(Ok(result)) => {
                self.note_tokens(&result);
                self.stop_reason(&result).await
            }
            Ok(Err(error)) => {
                self.note_rpc_error("session/prompt", &error).await;
                Err(AcpStop::Failed(if error.code == AUTH_REQUIRED {
                    AcpFailure::AuthRequired
                } else {
                    AcpFailure::TurnFailed
                }))
            }
            Err(Wait::Cancel) => Err(self.cancel_turn(id, &session_id, AcpStop::Cancelled).await),
            Err(Wait::Deadline) => Err(self.cancel_turn(id, &session_id, AcpStop::TimedOut).await),
            Err(Wait::CostLimit) => {
                self.system(
                    "El coste estimado que informa el agente alcanzó el tope de gasto del \
                     intento: se cancela el turno.",
                )
                .await;
                Err(self
                    .cancel_turn(id, &session_id, AcpStop::CostLimitReached)
                    .await)
            }
            Err(Wait::PhaseTimeout) => Err(AcpStop::Failed(AcpFailure::RequestFailed)),
            Err(Wait::Failed(failure)) => Err(AcpStop::Failed(failure)),
        };
        // El agente cortó el turno (error o `max_turn_requests`, como hace el SDK de Claude
        // Code al superar `maxBudgetUsd`) con el coste ya por encima del tope (HU-038).
        let result = match result {
            Err(AcpStop::Failed(AcpFailure::TurnFailed | AcpFailure::LimitReached))
                if self.over_cost_limit() =>
            {
                self.system(
                    "El agente terminó el turno con el coste estimado por encima del tope de \
                     gasto del intento.",
                )
                .await;
                Err(AcpStop::CostLimitReached)
            }
            other => other,
        };
        let mut out = Vec::new();
        self.normalizer.flush(&mut out);
        self.emit(out).await;
        // El turno terminó: ninguna petición pendiente puede aplicarse ya.
        self.answer_all_cancelled("el turno terminó").await;
        self.normalizer.end_turn();
        self.sync_participants().await;
        result
    }

    /// Aplica las decisiones que ya estén en `answers`.
    async fn apply_delivered(&mut self) {
        let mut delivered = Vec::new();
        if let Some(bridge) = self.permissions.as_mut() {
            while let Ok(answer) = bridge.answers.try_recv() {
                delivered.push(answer);
            }
        }
        for answer in delivered {
            self.on_answer(answer).await;
        }
    }

    /// Pide a quien decide que cierre las peticiones del intento y espera su confirmación
    /// (como mucho `AcpLimits::stop_ack_wait`, o la espera de apagado si es menor y la app se
    /// cierra);
    /// después aplica lo que quedó entregado. Sin puente (rechazar sin preguntar), nada.
    async fn stop_permissions(&mut self) {
        if self.permissions.is_none() {
            return;
        }
        self.apply_delivered().await;
        let Some(events) = self.permissions.as_ref().map(|b| b.events.clone()) else {
            return;
        };
        let (ack, confirmed) = tokio::sync::oneshot::channel();
        if events
            .try_send(PermissionEvent::TurnStopping { ack })
            .is_err()
        {
            self.system(
                "No se pudo pedir a la app que cerrara las peticiones de permiso antes de \
                 cancelar el turno: se cerrarán al terminar el intento.",
            )
            .await;
            return;
        }
        self.system("Se cierran las peticiones de permiso antes de cancelar el turno.")
            .await;
        let fast = self
            .fast_cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst));
        let wait = if fast {
            self.limits
                .stop_ack_wait
                .min(self.limits.shutdown_cancel_wait)
        } else {
            self.limits.stop_ack_wait
        };
        match tokio::time::timeout(wait, confirmed).await {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) => {
                self.system(
                    "La app no pudo cerrar las peticiones de permiso: se cerrarán al terminar el \
                     intento.",
                )
                .await;
            }
            Ok(Err(_)) | Err(_) => {
                self.system(
                    "La app no confirmó a tiempo el cierre de las peticiones de permiso: se \
                     cancela el turno igualmente y se cerrarán al terminar el intento.",
                )
                .await;
            }
        }
        self.apply_delivered().await;
    }

    /// `session/cancel` y espera acotada de la respuesta a `session/prompt`. Devuelve `cause`.
    async fn cancel_turn(&mut self, id: u64, session_id: &str, cause: AcpStop) -> AcpStop {
        self.cancelling = true;
        // `session/cancel` se escribe aunque la cancelación ya esté pedida.
        self.write_cancel = None;
        self.write_deadline = None;
        let mut out = Vec::new();
        self.normalizer.flush(&mut out);
        self.emit(out).await;
        // HU-038: antes de `session/cancel`, quien decide deja de entregar, cierra en el núcleo
        // las peticiones abiertas (también las decididas sin entregar) y lo confirma. Como
        // confirma después de terminar la entrega en curso, toda decisión que el núcleo haya
        // marcado como entregada ya está en `answers` al confirmar: se aplica aquí, así que lo
        // que consta como entregado es lo que recibe el agente (una decisión entregada precede
        // a la cancelación). Si la confirmación no llega a tiempo, se sigue igual y `finish_run`
        // cierra el resto (deuda documentada).
        self.stop_permissions().await;
        let notification =
            jsonrpc::notification("session/cancel", json!({ "sessionId": session_id }));
        if self.send(&notification).await.is_err() {
            self.system("No se pudo pedir la cancelación al agente: se termina el proceso.")
                .await;
            return cause;
        }
        // Después de `session/cancel` (orden de ACP): las pendientes se responden `cancelled`.
        self.answer_all_cancelled("se canceló el turno").await;
        let fast = self
            .fast_cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst));
        let wait = if fast {
            self.limits.shutdown_cancel_wait
        } else {
            self.limits.cancel_wait
        };
        self.system(&format!(
            "Se pidió al agente cancelar el turno (session/cancel); se espera su respuesta como mucho {} s.",
            wait.as_secs()
        ))
        .await;
        match self
            .await_response(id, None, Instant::now() + wait, None)
            .await
        {
            Ok(Ok(result)) => {
                self.note_tokens(&result);
                let reason = result
                    .get("stopReason")
                    .and_then(Value::as_str)
                    .map_or_else(|| "(sin motivo)".to_owned(), ascii_name);
                self.system(&format!(
                    "El agente respondió a la cancelación (stopReason: {reason})."
                ))
                .await;
            }
            Ok(Err(error)) => {
                if error.code != REQUEST_CANCELLED {
                    self.note_rpc_error("session/prompt", &error).await;
                } else {
                    self.system("El agente confirmó la cancelación.").await;
                }
            }
            Err(Wait::Deadline | Wait::PhaseTimeout | Wait::Cancel | Wait::CostLimit) => {
                self.system(
                    "El agente no respondió a la cancelación a tiempo: se termina el proceso.",
                )
                .await;
            }
            Err(Wait::Failed(_)) => {
                self.system("La conexión con el agente terminó durante la cancelación.")
                    .await;
            }
        }
        cause
    }

    async fn stop_reason(&mut self, result: &Value) -> Result<TurnEnd, AcpStop> {
        let reason = result.get("stopReason").and_then(Value::as_str);
        let failure = match reason {
            Some("end_turn") => return Ok(TurnEnd::EndTurn),
            Some("cancelled") if self.turn_ending_reply => {
                self.system(
                    "El agente detuvo su turno (stopReason: cancelled) después de que la app \
                     rechazara un permiso con una respuesta que termina el turno.",
                )
                .await;
                return Ok(TurnEnd::StoppedAfterRejection);
            }
            Some("refusal") => AcpFailure::Refused,
            Some("max_tokens" | "max_turn_requests") => AcpFailure::LimitReached,
            _ => AcpFailure::Protocol,
        };
        let reason = reason.map_or_else(|| "(ausente)".to_owned(), ascii_name);
        self.system(&format!(
            "El agente terminó el turno con stopReason: {reason}."
        ))
        .await;
        Err(AcpStop::Failed(failure))
    }

    /// Envía una petición de negociación y espera su respuesta (≤ `request_timeout`).
    async fn negotiate(
        &mut self,
        method: &str,
        params: Value,
        cancel: &mut CancelToken,
        deadline: Instant,
    ) -> Result<Result<Value, RpcError>, AcpStop> {
        if cancel.is_cancelled() {
            return Err(AcpStop::Cancelled);
        }
        let id = self.take_id();
        self.write_cancel = Some(cancel.clone());
        self.write_deadline = Some(deadline);
        self.send(&jsonrpc::request(id, method, params))
            .await
            .map_err(|failure| interrupted_write(cancel, deadline, failure))?;
        let phase = Instant::now() + self.limits.request_timeout;
        match self
            .await_response(id, Some(phase), deadline, Some(cancel))
            .await
        {
            Ok(result) => Ok(result),
            Err(Wait::Cancel) => Err(AcpStop::Cancelled),
            Err(Wait::Deadline) => Err(AcpStop::TimedOut),
            Err(Wait::CostLimit) => Err(AcpStop::CostLimitReached),
            Err(Wait::PhaseTimeout) => {
                self.system(&format!(
                    "El agente no respondió a «{method}» en {} s.",
                    self.limits.request_timeout.as_secs()
                ))
                .await;
                Err(AcpStop::Failed(AcpFailure::RequestFailed))
            }
            Err(Wait::Failed(failure)) => Err(AcpStop::Failed(failure)),
        }
    }

    /// Lee mensajes hasta la respuesta a `id`, atendiendo peticiones y notificaciones.
    async fn await_response(
        &mut self,
        id: u64,
        phase: Option<Instant>,
        deadline: Instant,
        mut cancel: Option<&mut CancelToken>,
    ) -> Result<Result<Value, RpcError>, Wait> {
        loop {
            let line = {
                let cancelled = async {
                    match cancel.as_deref_mut() {
                        Some(token) => token.cancelled().await,
                        None => std::future::pending().await,
                    }
                };
                let phase_over = async {
                    match phase {
                        Some(at) => sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                };
                let due = self.roster_due;
                let roster_due = async {
                    match due {
                        Some(at) => sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                };
                let answer = async {
                    match self.permissions.as_mut() {
                        Some(bridge) => bridge.answers.recv().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    biased;
                    () = cancelled => return Err(Wait::Cancel),
                    () = sleep_until(deadline) => return Err(Wait::Deadline),
                    () = phase_over => return Err(Wait::PhaseTimeout),
                    answer = answer => Woke::Answer(answer),
                    () = roster_due => Woke::Roster,
                    line = self.reader.next_line() => Woke::Line(line),
                }
            };
            match self.on_woke(line, Some(id), cancel.is_some()).await? {
                Handled::Continue => {}
                Handled::Response(result) => return Ok(result),
            }
        }
    }

    /// Atiende lo que despertó una espera: una foto aplazada, una respuesta de quien decide o
    /// una línea del agente. `expected` = id de la petición cuya respuesta se espera (`None`
    /// entre dos turnos: cualquier respuesta es entonces un error de protocolo). Con
    /// `watch_cost`, un coste por encima del tope detiene la espera ([`Wait::CostLimit`]).
    async fn on_woke(
        &mut self,
        woke: Woke,
        expected: Option<u64>,
        watch_cost: bool,
    ) -> Result<Handled, Wait> {
        let line = match woke {
            Woke::Roster => {
                self.sync_participants().await;
                return Ok(Handled::Continue);
            }
            Woke::Answer(Some(answer)) => {
                self.on_answer(answer).await;
                return Ok(Handled::Continue);
            }
            Woke::Answer(None) => {
                // Quien decidía ya no está: nada pendiente se puede aplicar.
                self.permissions = None;
                self.answer_all_cancelled("no hay quien decida").await;
                return Ok(Handled::Continue);
            }
            Woke::Line(line) => line,
        };
        let line = match line {
            ReadLine::Line(line) => line,
            ReadLine::Eof => {
                self.system(if expected.is_some() {
                    "El agente cerró su salida (o terminó) antes de responder."
                } else {
                    "El agente cerró su salida (o terminó) mientras la sesión esperaba una \
                     indicación."
                })
                .await;
                return Err(Wait::Failed(AcpFailure::Disconnected));
            }
            ReadLine::TooLong => {
                self.system("El agente envió una línea de más de 1 MiB: no es ACP válido.")
                    .await;
                return Err(Wait::Failed(AcpFailure::Protocol));
            }
        };
        if line.iter().all(u8::is_ascii_whitespace) {
            return Ok(Handled::Continue);
        }
        let Some(message) = jsonrpc::parse(&line) else {
            self.system("El agente envió una línea que no es un mensaje JSON-RPC 2.0 válido.")
                .await;
            return Err(Wait::Failed(AcpFailure::Protocol));
        };
        match message {
            Incoming::Response { id: got, result } if Some(got) == expected => {
                return Ok(Handled::Response(result));
            }
            Incoming::Response { .. } => {
                self.system("El agente respondió a una petición que la app no hizo.")
                    .await;
                return Err(Wait::Failed(AcpFailure::Protocol));
            }
            Incoming::Request { id, method, params } => {
                self.on_request(&id, &method, &params).await;
            }
            Incoming::Notification { method, params } => {
                if let Some(failure) = self.on_notification(&method, &params).await {
                    return Err(Wait::Failed(failure));
                }
                // HU-038: una sola vez, y nunca mientras ya se cancela el turno.
                if watch_cost && !self.cancelling && !self.cost_limit_hit && self.over_cost_limit()
                {
                    self.cost_limit_hit = true;
                    return Err(Wait::CostLimit);
                }
            }
        }
        Ok(Handled::Continue)
    }

    /// Espera entre dos turnos de la misma sesión (HU-048), con el agente vivo: sigue leyendo lo
    /// que envíe (sus notificaciones se registran como siempre; una petición de permiso se
    /// responde `cancelled`, porque no hay turno en curso; una respuesta que nadie espera es un
    /// error de protocolo) hasta que `wake` termina ([`IdleEnd::Woken`]: quien llama vuelve a
    /// mirar si hay una indicación) o llega `until` ([`IdleEnd::Elapsed`]: inactividad). No tiene
    /// plazo de turno: el proceso no muere por esperar.
    ///
    /// `Err`: cancelación ([`AcpStop::Cancelled`]), el agente cerró su salida o envió algo no
    /// válido ([`AcpStop::Failed`]), o informó un coste que alcanza el tope de gasto
    /// ([`AcpStop::CostLimitReached`]). En todos, quien llama cierra el proceso.
    pub async fn idle<F>(
        &mut self,
        wake: F,
        until: Instant,
        cancel: &mut CancelToken,
    ) -> Result<IdleEnd, AcpStop>
    where
        F: std::future::Future<Output = ()>,
    {
        if cancel.is_cancelled() {
            return Err(AcpStop::Cancelled);
        }
        self.between_turns = true;
        // Las respuestas a peticiones del agente se escriben aunque no haya turno.
        self.write_cancel = Some(cancel.clone());
        self.write_deadline = None;
        tokio::pin!(wake);
        loop {
            let woke = {
                let due = self.roster_due;
                let roster_due = async {
                    match due {
                        Some(at) => sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                };
                let answer = async {
                    match self.permissions.as_mut() {
                        Some(bridge) => bridge.answers.recv().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(AcpStop::Cancelled),
                    () = &mut wake => return Ok(IdleEnd::Woken),
                    () = sleep_until(until) => return Ok(IdleEnd::Elapsed),
                    answer = answer => Woke::Answer(answer),
                    () = roster_due => Woke::Roster,
                    line = self.reader.next_line() => Woke::Line(line),
                }
            };
            // También entre turnos se vigila el tope de gasto (M-2): si el agente informa un
            // coste que lo alcanza con la sesión esperando, la sesión se cierra como durante un
            // turno (no hay turno que cancelar: quien llama mata el árbol).
            match self.on_woke(woke, None, true).await {
                Ok(_) => {}
                Err(Wait::Cancel) => return Err(AcpStop::Cancelled),
                Err(Wait::CostLimit) => {
                    self.system(
                        "El coste estimado que informa el agente alcanzó el tope de gasto del \
                         intento con la sesión esperando una indicación: se cierra.",
                    )
                    .await;
                    return Err(AcpStop::CostLimitReached);
                }
                Err(Wait::Deadline | Wait::PhaseTimeout) => return Err(AcpStop::TimedOut),
                Err(Wait::Failed(failure)) => return Err(AcpStop::Failed(failure)),
            }
        }
    }

    async fn on_request(&mut self, id: &Value, method: &str, params: &Value) {
        if method == "session/request_permission" {
            self.on_permission(id, params).await;
            return;
        }
        let name = ascii_name(method);
        let mut out = Vec::new();
        self.normalizer.note(
            format!("request:{name}"),
            format!(
                "El agente pidió «{name}», que la app no ofrece: se responde «método no disponible»."
            ),
            &mut out,
        );
        self.emit(out).await;
        let _ = self
            .send(&jsonrpc::error(id, METHOD_NOT_FOUND, "Method not found"))
            .await;
    }

    /// Petición de permiso del agente. Con el turno cancelándose → `cancelled`. Sin
    /// `reject_once` → `cancelled` (no se podría responder un rechazo). Sin puente
    /// ([`PermissionPolicy::RejectAll`]) → `reject_once` en el acto. Con puente → queda
    /// pendiente hasta la respuesta de quien decide (como mucho [`MAX_PENDING_PERMISSIONS`] a la
    /// vez; más → `reject_once`). Nunca `allow_always` ni `reject_always`.
    async fn on_permission(&mut self, id: &Value, params: &Value) {
        let mut out = Vec::new();
        let tool = params.get("toolCall");
        // Quién lo pide (HU-030): el coordinador o el subagente de la herramienta. Solo se
        // vuelca su mensaje a medias, no el de los demás.
        let who = self.normalizer.permission_owner(tool, &mut out);
        self.normalizer.flush_one(who, &mut out);
        // El título de Bash suele ser el comando entero: se redacta como el alcance.
        let title = tool
            .and_then(|t| t.get("title"))
            .and_then(Value::as_str)
            .map_or_else(
                || "(sin título)".to_owned(),
                |t| {
                    let redacted = crate::redact::redact_line(t.as_bytes());
                    single_line(&String::from_utf8_lossy(&redacted), 300)
                },
            );
        let duplicate = self.pending.iter().any(|p| &p.rpc_id == id);
        let choice = choose_options(params.get("options"), self.profile.as_ref());
        let reject_ends_turn = choice.reject_ends_turn;
        let allow_once = choice.allow_once;
        let reject_once = choice.reject_once;
        let cancelled = json!({ "outcome": { "outcome": "cancelled" } });
        let ends = if reject_ends_turn {
            " (con esa respuesta el agente termina su turno)"
        } else {
            ""
        };
        let immediate = match (
            self.cancelling || self.between_turns,
            &reject_once,
            &self.permissions,
        ) {
            (true, _, _) => Some((
                cancelled,
                false,
                if self.between_turns && !self.cancelling {
                    format!(
                        "Permiso pedido para «{title}»: respondido como cancelado (no hay un turno en curso)."
                    )
                } else {
                    format!(
                        "Permiso pedido para «{title}»: respondido como cancelado (se estaba cancelando el turno)."
                    )
                },
            )),
            (false, None, _) => {
                out.push(Out::System(
                    "El agente pidió un permiso sin la opción «rechazar una vez»: se responde como cancelado."
                        .into(),
                ));
                Some((
                    cancelled,
                    false,
                    format!(
                        "Permiso pedido para «{title}»: sin opción «rechazar una vez», respondido como cancelado."
                    ),
                ))
            }
            (false, Some(option), None) => Some((
                selected(option),
                reject_ends_turn,
                format!(
                    "Permiso pedido para «{title}»: rechazado una vez por la política de la app (nadie puede decidir en esta sesión){ends}."
                ),
            )),
            (false, Some(option), Some(_)) if duplicate => Some((
                selected(option),
                reject_ends_turn,
                format!(
                    "Permiso pedido para «{title}»: rechazado sin preguntar (el agente repitió el id de otra petición pendiente){ends}."
                ),
            )),
            (false, Some(option), Some(_)) if self.pending.len() >= MAX_PENDING_PERMISSIONS => {
                Some((
                    selected(option),
                    reject_ends_turn,
                    format!(
                        "Permiso pedido para «{title}»: rechazado sin preguntar (hay ya {MAX_PENDING_PERMISSIONS} peticiones sin responder){ends}."
                    ),
                ))
            }
            (false, Some(_), Some(_)) => None,
        };
        if let Some((response, ends_turn, line)) = immediate {
            out.push(agent_line(who, AgentKind::Permission, line));
            self.emit(out).await;
            self.turn_ending_reply |= ends_turn;
            let _ = self.send(&jsonrpc::result(id, response)).await;
            return;
        }
        let (Some(reject_once), Some(bridge)) = (reject_once, self.permissions.as_ref()) else {
            return;
        };
        let key = self.next_key;
        self.next_key += 1;
        let ask = PermissionAsk {
            key,
            title: title.clone(),
            kind: tool
                .and_then(|t| t.get("kind"))
                .and_then(Value::as_str)
                .filter(|k| {
                    !k.is_empty()
                        && k.len() <= 32
                        && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                })
                .map(str::to_owned),
            scope: scope_of(tool),
            can_allow: allow_once.is_some(),
        };
        if bridge.events.try_send(PermissionEvent::Asked(ask)).is_err() {
            out.push(agent_line(
                who,
                AgentKind::Permission,
                format!(
                    "Permiso pedido para «{title}»: rechazado una vez (no se pudo pasar la petición a la app){ends}."
                ),
            ));
            self.emit(out).await;
            self.turn_ending_reply |= reject_ends_turn;
            let _ = self
                .send(&jsonrpc::result(id, selected(&reject_once)))
                .await;
            return;
        }
        let mut line =
            format!("Permiso pedido para «{title}»: espera la decisión de una persona en la app.");
        if choice.allow_excluded {
            line.push_str(
                " El agente solo ofrece permitirlo para más que esta acción (todo el turno o la \
                 sesión): la app solo puede rechazarlo.",
            );
        }
        if reject_ends_turn {
            line.push_str(" Si se rechaza (o caduca), el agente termina su turno.");
        }
        out.push(agent_line(who, AgentKind::Permission, line));
        self.emit(out).await;
        self.pending.push(PendingPermission {
            key,
            rpc_id: id.clone(),
            who,
            title,
            allow_once,
            reject_once,
            reject_ends_turn,
        });
        self.sync_participants().await;
    }

    /// Respuesta de quien decide a una petición pendiente (si ya no lo está, se ignora).
    async fn on_answer(&mut self, answer: PermissionAnswer) {
        let Some(index) = self.pending.iter().position(|p| p.key == answer.key) else {
            return;
        };
        let pending = self.pending.remove(index);
        let title = &pending.title;
        let rejects_and_ends = pending.reject_ends_turn;
        let (response, ends_turn, line) = match (answer.reply, &pending.allow_once) {
            (PermissionReply::AllowOnce, Some(option)) => (
                selected(option),
                false,
                format!("Permiso para «{title}»: permitido una vez por una persona."),
            ),
            (PermissionReply::AllowOnce, None) | (PermissionReply::Reject, _) => (
                selected(&pending.reject_once),
                rejects_and_ends,
                format!("Permiso para «{title}»: rechazado por una persona."),
            ),
            (PermissionReply::Expired, _) => (
                selected(&pending.reject_once),
                rejects_and_ends,
                format!("Permiso para «{title}»: caducó sin respuesta; se respondió rechazar."),
            ),
            (PermissionReply::Unrecorded, _) => (
                selected(&pending.reject_once),
                rejects_and_ends,
                format!(
                    "Permiso para «{title}»: rechazado sin preguntar (la app no pudo registrar la petición)."
                ),
            ),
            (PermissionReply::Cancelled, _) => (
                json!({ "outcome": { "outcome": "cancelled" } }),
                false,
                format!(
                    "Permiso para «{title}»: respondido como cancelado (el intento terminó o se canceló)."
                ),
            ),
        };
        self.turn_ending_reply |= ends_turn;
        let mut out = Vec::new();
        self.normalizer.flush_one(pending.who, &mut out);
        out.push(agent_line(pending.who, AgentKind::Permission, line));
        self.emit(out).await;
        let _ = self.send(&jsonrpc::result(&pending.rpc_id, response)).await;
    }

    /// `$/cancel_request {requestId}`: el agente retira una petición pendiente. Se avisa a
    /// quien decide y se responde con el error «petición cancelada» (-32800).
    async fn on_cancel_request(&mut self, params: &Value) {
        let request_id = params.get("requestId");
        let Some(index) =
            request_id.and_then(|rid| self.pending.iter().position(|p| &p.rpc_id == rid))
        else {
            let mut out = Vec::new();
            self.normalizer.note(
                "notification:$/cancel_request".into(),
                "El agente retiró una petición que no estaba pendiente: se ignora.".into(),
                &mut out,
            );
            self.emit(out).await;
            return;
        };
        let pending = self.pending.remove(index);
        if let Some(bridge) = self.permissions.as_ref() {
            let _ = bridge
                .events
                .try_send(PermissionEvent::Withdrawn { key: pending.key });
        }
        let mut out = Vec::new();
        self.normalizer.flush_one(pending.who, &mut out);
        out.push(agent_line(
            pending.who,
            AgentKind::Permission,
            format!(
                "Permiso para «{}»: el agente retiró la petición.",
                pending.title
            ),
        ));
        self.emit(out).await;
        let _ = self
            .send(&jsonrpc::error(
                &pending.rpc_id,
                REQUEST_CANCELLED,
                "Request cancelled",
            ))
            .await;
    }

    /// Responde `cancelled` a todas las pendientes (cancelación, fin del turno, puente cerrado).
    async fn answer_all_cancelled(&mut self, why: &str) {
        let pending = std::mem::take(&mut self.pending);
        if pending.is_empty() {
            return;
        }
        if let Some(bridge) = self.permissions.as_ref() {
            for item in &pending {
                let _ = bridge
                    .events
                    .try_send(PermissionEvent::Closed { key: item.key });
            }
        }
        let mut out = Vec::new();
        self.normalizer.flush(&mut out);
        for item in &pending {
            out.push(agent_line(
                item.who,
                AgentKind::Permission,
                format!(
                    "Permiso para «{}»: respondido como cancelado ({why}).",
                    item.title
                ),
            ));
        }
        self.emit(out).await;
        for item in pending {
            let _ = self
                .send(&jsonrpc::result(
                    &item.rpc_id,
                    json!({ "outcome": { "outcome": "cancelled" } }),
                ))
                .await;
        }
    }

    /// Devuelve un fallo si la notificación obliga a detener el turno.
    async fn on_notification(&mut self, method: &str, params: &Value) -> Option<AcpFailure> {
        if method == "$/cancel_request" {
            self.on_cancel_request(params).await;
            return None;
        }
        let mut out = Vec::new();
        let mut failure = None;
        if method == "session/update" {
            let session = params.get("sessionId").and_then(Value::as_str);
            let ours = match (&self.session_id, session) {
                (Some(current), Some(got)) => current == got,
                (None, _) => true,
                (Some(_), None) => false,
            };
            let mode_related = params
                .get("update")
                .and_then(|u| u.get("sessionUpdate"))
                .and_then(Value::as_str)
                .is_some_and(|kind| matches!(kind, "current_mode_update" | "config_option_update"));
            if self.session_id.is_some() && session.is_none() && mode_related {
                // `sessionId` es obligatorio: un cambio de modo sin él no se puede atribuir a
                // otra sesión. Falla cerrado.
                out.push(Out::System(
                    "El agente envió un cambio de modo sin sessionId: no es ACP válido.".into(),
                ));
                failure = Some(AcpFailure::Protocol);
            } else if !ours {
                self.normalizer.note(
                    "update:other-session".into(),
                    "Se ignoran actualizaciones de una sesión que no es la del intento.".into(),
                    &mut out,
                );
            } else if let Some(update) = params.get("update") {
                self.note_cost(update, &mut out);
                if let Effect::ModeChanged(mode) = self.normalizer.update(update, &mut out)
                    && let Some(required) = &self.required_mode
                    && &mode != required
                {
                    out.push(Out::System(format!(
                        "El agente cambió por su cuenta al modo «{mode}»: se detiene el turno (la política exige «{required}»)."
                    )));
                    failure = Some(AcpFailure::ModeUnavailable);
                }
            }
        } else {
            let name = ascii_name(method);
            self.normalizer.note(
                format!("notification:{name}"),
                format!(
                    "Notificación del agente ignorada: «{name}» (no se registra su contenido)."
                ),
                &mut out,
            );
        }
        self.emit(out).await;
        failure
    }

    /// Coste de un `usage_update` de la sesión (HU-038): en dólares, se guarda; en otra moneda
    /// se ignora y se anota una vez.
    fn note_cost(&mut self, update: &Value, out: &mut Vec<Out>) {
        if update.get("sessionUpdate").and_then(Value::as_str) != Some("usage_update") {
            return;
        }
        match cost_of_update(update) {
            CostReading::Absent => {}
            CostReading::Usd(micros) => {
                // M-1: el coste vigilado es el máximo visto en la sesión (nunca baja).
                self.usage
                    .send_if_modified(|usage| usage.raise_cost(micros));
            }
            CostReading::Excessive => {
                self.cost_excessive = true;
                self.normalizer.note(
                    "usage:excessive".into(),
                    "El agente informó un coste fuera de rango: no se registra en el intento y \
                     cuenta como por encima de cualquier tope de gasto."
                        .into(),
                    out,
                );
            }
            CostReading::OtherCurrency => self.normalizer.note(
                "usage:currency".into(),
                "El agente informó el coste en otra moneda (o sin moneda): no se registra en el \
                 intento ni cuenta para el tope de gasto."
                    .into(),
                out,
            ),
        }
    }

    async fn note_rpc_error(&mut self, method: &str, error: &RpcError) {
        let message = single_line(&error.message, MAX_ERROR_CHARS);
        self.system(&format!(
            "El agente respondió con un error a «{method}» (código {}): {message}",
            error.code
        ))
        .await;
    }

    fn take_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    async fn send(&mut self, message: &Value) -> Result<(), AcpFailure> {
        let mut limit = Instant::now() + self.limits.write_timeout;
        if let Some(deadline) = self.write_deadline {
            limit = limit.min(deadline);
        }
        let mut cancel = self.write_cancel.clone();
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(AcpFailure::Disconnected);
        };
        let cancelled = async {
            match cancel.as_mut() {
                Some(token) => token.cancelled().await,
                None => std::future::pending().await,
            }
        };
        let written = tokio::select! {
            biased;
            () = cancelled => false,
            result = timeout_at(limit, write_message(stdin, message)) => matches!(result, Ok(Ok(()))),
        };
        if written {
            Ok(())
        } else {
            // Una escritura a medias deja el canal inservible.
            self.stdin = None;
            Err(AcpFailure::Disconnected)
        }
    }

    /// Línea `sys`, después de volcar el mensaje pendiente (orden de la salida).
    async fn system(&mut self, text: &str) {
        let mut out = Vec::new();
        self.normalizer.flush(&mut out);
        out.push(Out::System(text.to_owned()));
        self.emit(out).await;
    }

    async fn emit(&mut self, out: Vec<Out>) {
        for item in out {
            match item {
                Out::Agent(kind, text) => self.sink.agent(kind, &text).await,
                Out::Sub(who, kind, text) => self.sink.subagent(who, kind, &text).await,
                Out::System(text) => self.sink.system(&text).await,
            }
        }
        self.sync_participants().await;
    }

    /// Publica la foto de los participantes si cambió (HU-030): siempre después de las líneas
    /// que la explican. Los cambios que solo son de actividad se espacian
    /// (`participants::MIN_PUBLISH_INTERVAL`); el fin del turno es un cambio de estado y sale siempre. «Esperando permiso» sale de las peticiones pendientes de cada uno.
    async fn sync_participants(&mut self) {
        let waiting: Vec<u32> = self.pending.iter().map(|p| p.who).collect();
        self.normalizer.set_waiting(&waiting);
        match self.normalizer.roster_snapshot(Instant::now()) {
            Publish::Now(roster) => {
                self.roster_due = None;
                self.sink.participants(roster).await;
            }
            // Solo cambió la actividad y la última foto es muy reciente: se publica al
            // cumplirse la pausa aunque el agente no envíe nada más (ver `await_response`).
            Publish::Later(at) => self.roster_due = Some(at),
            Publish::Unchanged => self.roster_due = None,
        }
    }
}

/// Opciones elegidas de una petición de permiso según el perfil.
struct OptionChoice {
    /// Primer `allow_once` admitido por el perfil.
    allow_once: Option<String>,
    /// Había `allow_once`, pero ninguno en la lista de permitidos del perfil.
    allow_excluded: bool,
    /// `reject_once` preferido: el primero que no termina el turno; si no hay, el primero.
    reject_once: Option<String>,
    reject_ends_turn: bool,
}

fn choose_options(options: Option<&Value>, profile: Option<&AcpProfile>) -> OptionChoice {
    let valid: Vec<(&str, &str)> = options
        .and_then(Value::as_array)
        .map(|options| {
            options
                .iter()
                .filter_map(|option| {
                    let id = option.get("optionId").and_then(Value::as_str)?;
                    let kind = option.get("kind").and_then(Value::as_str)?;
                    (!id.is_empty() && id.len() <= 256).then_some((id, kind))
                })
                .collect()
        })
        .unwrap_or_default();
    let allowed_allow = profile.and_then(|p| p.allowed_allow_options);
    let ending_reject = profile.map_or(&[][..], |p| p.turn_ending_reject_options);
    let allows: Vec<&str> = valid
        .iter()
        .filter(|(_, kind)| *kind == "allow_once")
        .map(|(id, _)| *id)
        .collect();
    let allow_once = allows
        .iter()
        .find(|id| allowed_allow.is_none_or(|allowed| allowed.contains(id)))
        .map(|id| (*id).to_owned());
    // `min_by_key` devuelve el primero de los mínimos: conserva el orden del agente.
    let reject = valid
        .iter()
        .filter(|(_, kind)| *kind == "reject_once")
        .min_by_key(|(id, _)| ending_reject.contains(id));
    OptionChoice {
        allow_excluded: allow_once.is_none() && !allows.is_empty(),
        allow_once,
        reject_once: reject.map(|(id, _)| (*id).to_owned()),
        reject_ends_turn: reject.is_some_and(|(id, _)| ending_reject.contains(id)),
    }
}

fn selected(option: &str) -> Value {
    json!({ "outcome": { "outcome": "selected", "optionId": option } })
}

/// Alcance de la herramienta: el comando, una ruta o las rutas de `locations` (una línea,
/// recortada, con correos y prefijos de secreto ocultos). `None` si no hay.
fn scope_of(tool: Option<&Value>) -> Option<String> {
    let tool = tool?;
    let raw = tool.get("rawInput");
    let text_of = |key: &str| raw.and_then(|r| r.get(key)).and_then(Value::as_str);
    let scope = text_of("command")
        .or_else(|| text_of("file_path"))
        .or_else(|| text_of("path"))
        .or_else(|| text_of("notebook_path"))
        .or_else(|| text_of("url"))
        .map(str::to_owned)
        .or_else(|| {
            let paths: Vec<&str> = tool
                .get("locations")
                .and_then(Value::as_array)?
                .iter()
                .filter_map(|l| l.get("path").and_then(Value::as_str))
                .take(20)
                .collect();
            (!paths.is_empty()).then(|| paths.join(", "))
        })?;
    // Una clave PEM ocupa varias líneas: la redacción por palabras solo vería la cabecera.
    if scope.contains("-----BEGIN") {
        return Some(crate::redact::REDACTED.to_owned());
    }
    let redacted = crate::redact::redact_line(scope.as_bytes());
    let line = single_line(&String::from_utf8_lossy(&redacted), MAX_SCOPE_CHARS);
    (!line.is_empty()).then_some(line)
}

/// Una escritura interrumpida: por cancelación o plazo si ya se cumplieron; si no, el fallo.
fn interrupted_write(cancel: &CancelToken, deadline: Instant, failure: AcpFailure) -> AcpStop {
    if cancel.is_cancelled() {
        AcpStop::Cancelled
    } else if Instant::now() >= deadline {
        AcpStop::TimedOut
    } else {
        AcpStop::Failed(failure)
    }
}

/// Identificadores de los métodos de autenticación anunciados: texto ASCII imprimible corto,
/// sin repetir y como mucho [`MAX_AUTH_METHODS`] (dato no confiable).
fn declared_auth_method_ids(methods: Option<&Value>) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for method in methods.and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = method.get("id").and_then(Value::as_str) else {
            continue;
        };
        let valid = !id.is_empty()
            && id.len() <= MAX_AUTH_METHOD_ID_BYTES
            && id.bytes().all(|b| b.is_ascii_graphic());
        if valid && !ids.iter().any(|known| known == id) {
            ids.push(id.to_owned());
        }
        if ids.len() == MAX_AUTH_METHODS {
            break;
        }
    }
    ids
}

/// Capacidades conocidas declaradas como `true` (sin `_meta` ni extensiones).
pub(crate) fn declared_capabilities(capabilities: Option<&Value>) -> Vec<&'static str> {
    let Some(capabilities) = capabilities else {
        return Vec::new();
    };
    let flag = |value: Option<&Value>| value.and_then(Value::as_bool).unwrap_or(false);
    let prompt = capabilities.get("promptCapabilities");
    let mcp = capabilities.get("mcpCapabilities");
    [
        ("loadSession", flag(capabilities.get("loadSession"))),
        ("image", flag(prompt.and_then(|p| p.get("image")))),
        ("audio", flag(prompt.and_then(|p| p.get("audio")))),
        (
            "embeddedContext",
            flag(prompt.and_then(|p| p.get("embeddedContext"))),
        ),
        ("mcpHttp", flag(mcp.and_then(|m| m.get("http")))),
        ("mcpSse", flag(mcp.and_then(|m| m.get("sse")))),
    ]
    .into_iter()
    .filter_map(|(name, on)| on.then_some(name))
    .collect()
}
