//! Slice `agent_connection` (HU-046): el estado de conexión de cada vía de agente para el
//! asistente de conexión, y el resultado de iniciar sesión desde la app.
//!
//! - El núcleo no lanza adaptadores ni consulta la red: recibe lo que **observó** el runner
//!   ([`AdapterFinding`], [`SessionFinding`], [`ApiKeyFinding`], [`LocalModelFinding`]) y decide
//!   los pasos, su estado y sus mensajes. Los mensajes son fijos y en español: nunca llevan
//!   rutas, texto del adaptador ni datos de la cuenta (correo, organización, plan).
//! - Estados comprobados, nunca supuestos: lo que no se pudo comprobar es `unknown`, no `ok`.
//! - `ready` = ningún paso `missing` ni `failed` (`unknown` se tolera: se sabrá al ejecutar).
//! - Iniciar sesión desde la app solo existe para las vías con suscripción
//!   ([`can_sign_in`]); todo exige `Actor::Human` ([`require_person`]).
//! - Nada de esto se expone a agentes (servicio local o MCP).

use serde::Serialize;
use ts_rs::TS;

use super::runs::{AcpAgent, LocalModelStatus};
use crate::error::CoreError;
use crate::platform::actor::Actor;

/// Qué comprueba un paso.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ConnectionStepKind {
    /// Ruta del adaptador ACP configurada, válida en disco y respondiendo a `initialize`.
    Adapter,
    /// `node` para un adaptador que es un script de Node (HU-026).
    Node,
    /// Sesión iniciada con la suscripción (Claude Code, Codex).
    Session,
    /// Clave de API de Anthropic en el llavero (HU-039).
    ApiKey,
    /// Servicio del modelo local y su modelo (HU-037).
    LocalModel,
}

/// Estado comprobado de un paso.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ConnectionStepState {
    /// Comprobado y listo.
    Ok,
    /// Falta algo que la persona debe aportar (ruta, sesión, clave, modelo).
    Missing,
    /// Está configurado, pero la comprobación falló.
    Failed,
    /// No se pudo comprobar (no es un fallo: se sabrá al ejecutar un intento).
    Unknown,
}

/// Un paso del asistente. `message` lo genera el núcleo (texto fijo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConnectionStep {
    pub kind: ConnectionStepKind,
    pub state: ConnectionStepState,
    pub message: String,
}

/// Estado de conexión de una vía de agente (HU-046). Solo para la persona.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgentConnection {
    pub agent: AcpAgent,
    /// Siempre adaptador y node, y después lo propio de la vía (sesión, clave o modelo local).
    pub steps: Vec<ConnectionStep>,
    /// Ningún paso `missing` ni `failed`.
    pub ready: bool,
    /// La app puede lanzar el inicio de sesión de esta vía (`start_agent_sign_in`).
    pub can_sign_in: bool,
}

/// Cómo terminó un inicio de sesión lanzado desde la app. Sin motivo libre: la salida del
/// proceso puede llevar URL con códigos y correos, y nunca sale del runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SignInOutcome {
    /// El agente dio el inicio de sesión por terminado (vuelve a comprobar la conexión).
    Completed,
    /// Lo canceló la persona (o la app al salir).
    Cancelled,
    /// No terminó en el tiempo máximo.
    TimedOut,
    /// No se pudo lanzar, el agente no ofrece ese inicio de sesión o terminó con error.
    Failed,
}

/// Lo que se observó del adaptador (y de `node`, que solo se nota al lanzarlo).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterFinding {
    /// No hay ruta de adaptador en la configuración.
    NotConfigured,
    /// La ruta guardada ya no pasa la validación (no existe, no es ejecutable…).
    PathInvalid,
    /// La ruta de `node` guardada ya no pasa la validación (el adaptador no se lanzó).
    NodePathInvalid,
    /// El adaptador es un script de Node y no hay `node` en su `PATH` (no se lanzó).
    NodeMissing,
    /// No se pudo preparar la carpeta propia del agente (Codex).
    HomeUnavailable,
    /// No se pudo ejecutar el adaptador.
    LaunchFailed,
    /// Se ejecutó, pero no respondió con ACP válido a `initialize`.
    NoResponse,
    /// Respondió con otra versión de ACP.
    VersionUnsupported,
    /// Respondió a `initialize` con ACP v1.
    Responding,
}

/// Sesión de la suscripción.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionFinding {
    /// Hay sesión (Claude Code: lo dijo el adaptador; Codex: hay credenciales guardadas).
    SignedIn,
    /// No hay sesión.
    SignedOut,
    /// El adaptador no informa de la sesión, o no supo decirlo.
    Unknown,
    /// No se preguntó: el adaptador no llegó a responder.
    NotChecked,
}

/// Clave de API de Anthropic en el llavero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiKeyFinding {
    Configured,
    Missing,
    /// El llavero del sistema no está disponible o falló.
    Unavailable,
}

/// Modelo local.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalModelFinding {
    /// Falta la URL o el nombre del modelo en la configuración.
    NotConfigured,
    /// Resultado de «Comprobar servicio local» con lo configurado.
    Checked(LocalModelStatus),
}

/// La app puede lanzar el inicio de sesión de este agente: solo las vías con suscripción.
pub fn can_sign_in(agent: AcpAgent) -> bool {
    matches!(agent, AcpAgent::ClaudeCode | AcpAgent::Codex)
}

/// Todo lo del asistente de conexión es de la persona; un agente → `forbidden`.
pub fn require_person(actor: &Actor) -> Result<(), CoreError> {
    actor.require_human("comprobar o iniciar la conexión de un agente")
}

/// `validation` en `agent` si la app no puede iniciar la sesión de esa vía.
pub fn ensure_can_sign_in(agent: AcpAgent) -> Result<(), CoreError> {
    if can_sign_in(agent) {
        return Ok(());
    }
    Err(CoreError::Validation {
        field: "agent",
        reason: format!(
            "«{}» no se conecta iniciando sesión: {}.",
            agent.label(),
            match agent {
                AcpAgent::ClaudeCodeApiKey => "usa la clave de API",
                _ => "usa el servicio del modelo local",
            }
        ),
    })
}

/// Error de un segundo inicio de sesión mientras hay uno en curso (uno a la vez en la app).
pub fn sign_in_in_progress() -> CoreError {
    CoreError::Validation {
        field: "agent",
        reason: "Ya hay un inicio de sesión en curso: termínalo o cancélalo antes de empezar otro."
            .into(),
    }
}

/// Error de inicio de sesión que no se pudo preparar (mensaje fijo de quien llama, sin rutas).
pub fn sign_in_unavailable(reason: &str) -> CoreError {
    CoreError::Validation {
        field: "agent",
        reason: reason.to_owned(),
    }
}

impl AgentConnection {
    /// Claude Code con suscripción: adaptador, node y sesión (la que informa el adaptador).
    pub fn claude_code(adapter: AdapterFinding, session: SessionFinding) -> Self {
        let step = match session {
            SessionFinding::SignedIn => step(
                ConnectionStepKind::Session,
                ConnectionStepState::Ok,
                "Claude Code tiene una sesión iniciada.",
            ),
            SessionFinding::SignedOut => step(
                ConnectionStepKind::Session,
                ConnectionStepState::Missing,
                "Claude Code no tiene sesión iniciada: inicia sesión con tu suscripción.",
            ),
            SessionFinding::Unknown => step(
                ConnectionStepKind::Session,
                ConnectionStepState::Unknown,
                "El adaptador no informó del estado de la sesión: se sabrá al ejecutar un intento.",
            ),
            SessionFinding::NotChecked => session_not_checked(),
        };
        Self::build(AcpAgent::ClaudeCode, adapter, step)
    }

    /// Codex con suscripción: adaptador, node y credenciales guardadas en la carpeta de Codex de
    /// la app (solo si existen; nunca se leen).
    pub fn codex(adapter: AdapterFinding, credentials_saved: bool) -> Self {
        let step = if credentials_saved {
            step(
                ConnectionStepKind::Session,
                ConnectionStepState::Ok,
                "Hay credenciales de Codex guardadas en la carpeta de la app (no se comprueba que \
                 la sesión siga siendo válida).",
            )
        } else {
            step(
                ConnectionStepKind::Session,
                ConnectionStepState::Missing,
                "Codex no tiene sesión iniciada en la carpeta de la app: inicia sesión con tu \
                 cuenta de ChatGPT.",
            )
        };
        Self::build(AcpAgent::Codex, adapter, step)
    }

    /// Claude Code con clave de API: adaptador, node y clave en el llavero.
    pub fn claude_code_api_key(adapter: AdapterFinding, key: ApiKeyFinding) -> Self {
        let step = match key {
            ApiKeyFinding::Configured => step(
                ConnectionStepKind::ApiKey,
                ConnectionStepState::Ok,
                "Hay una clave de API de Anthropic guardada en el llavero del sistema.",
            ),
            ApiKeyFinding::Missing => step(
                ConnectionStepKind::ApiKey,
                ConnectionStepState::Missing,
                "No hay ninguna clave de API de Anthropic guardada: pégala para guardarla en el \
                 llavero del sistema.",
            ),
            ApiKeyFinding::Unavailable => step(
                ConnectionStepKind::ApiKey,
                ConnectionStepState::Failed,
                "No se pudo consultar el llavero del sistema.",
            ),
        };
        Self::build(AcpAgent::ClaudeCodeApiKey, adapter, step)
    }

    /// Codex con modelo local: adaptador, node y servicio del modelo.
    pub fn codex_local(adapter: AdapterFinding, model: LocalModelFinding) -> Self {
        let step = match model {
            LocalModelFinding::NotConfigured => step(
                ConnectionStepKind::LocalModel,
                ConnectionStepState::Missing,
                "Falta la URL del servicio o el nombre del modelo local.",
            ),
            LocalModelFinding::Checked(LocalModelStatus::Ready) => step(
                ConnectionStepKind::LocalModel,
                ConnectionStepState::Ok,
                "El servicio del modelo local responde y tiene el modelo configurado.",
            ),
            LocalModelFinding::Checked(LocalModelStatus::NotResponding) => step(
                ConnectionStepKind::LocalModel,
                ConnectionStepState::Failed,
                "El servicio del modelo local no responde: comprueba que esté en marcha.",
            ),
            LocalModelFinding::Checked(LocalModelStatus::ModelMissing) => step(
                ConnectionStepKind::LocalModel,
                ConnectionStepState::Missing,
                "El servicio del modelo local responde, pero no tiene el modelo configurado.",
            ),
            LocalModelFinding::Checked(LocalModelStatus::InvalidResponse) => step(
                ConnectionStepKind::LocalModel,
                ConnectionStepState::Failed,
                "El servicio local respondió, pero no con una lista de modelos compatible.",
            ),
        };
        Self::build(AcpAgent::CodexLocal, adapter, step)
    }

    fn build(agent: AcpAgent, adapter: AdapterFinding, own: ConnectionStep) -> Self {
        let (adapter_step, node_step) = adapter_steps(adapter);
        let steps = vec![adapter_step, node_step, own];
        let ready = steps.iter().all(|step| {
            !matches!(
                step.state,
                ConnectionStepState::Missing | ConnectionStepState::Failed
            )
        });
        Self {
            agent,
            steps,
            ready,
            can_sign_in: can_sign_in(agent),
        }
    }
}

fn step(kind: ConnectionStepKind, state: ConnectionStepState, message: &str) -> ConnectionStep {
    ConnectionStep {
        kind,
        state,
        message: message.to_owned(),
    }
}

fn session_not_checked() -> ConnectionStep {
    step(
        ConnectionStepKind::Session,
        ConnectionStepState::Unknown,
        "No se pudo comprobar la sesión: primero debe responder el adaptador.",
    )
}

/// Pasos de adaptador y de node a partir de lo observado al comprobar el adaptador.
fn adapter_steps(finding: AdapterFinding) -> (ConnectionStep, ConnectionStep) {
    use ConnectionStepKind::{Adapter, Node};
    use ConnectionStepState::{Failed, Missing, Ok, Unknown};
    let node_pending = || {
        step(
            Node,
            Unknown,
            "node se comprueba al lanzar el adaptador: aún no se pudo lanzar.",
        )
    };
    let adapter_blocked = || {
        step(
            Adapter,
            Unknown,
            "No se pudo comprobar el adaptador: antes hay que resolver node.",
        )
    };
    match finding {
        AdapterFinding::NotConfigured => (
            step(
                Adapter,
                Missing,
                "No hay ningún adaptador configurado: indica su ruta.",
            ),
            node_pending(),
        ),
        AdapterFinding::PathInvalid => (
            step(
                Adapter,
                Failed,
                "La ruta del adaptador guardada ya no es válida: no existe o no es un archivo \
                 ejecutable.",
            ),
            node_pending(),
        ),
        AdapterFinding::NodePathInvalid => (
            adapter_blocked(),
            step(
                Node,
                Failed,
                "La ruta de node guardada ya no es válida: elige otra.",
            ),
        ),
        AdapterFinding::NodeMissing => (
            adapter_blocked(),
            step(
                Node,
                Missing,
                "El adaptador necesita node y la app no lo encuentra: indica la ruta de node.",
            ),
        ),
        AdapterFinding::HomeUnavailable => (
            step(
                Adapter,
                Failed,
                "No se pudo preparar la carpeta propia del agente en los datos de la app.",
            ),
            node_pending(),
        ),
        AdapterFinding::LaunchFailed => (
            step(Adapter, Failed, "No se pudo ejecutar el adaptador."),
            node_pending(),
        ),
        AdapterFinding::NoResponse => (
            step(
                Adapter,
                Failed,
                "El adaptador se ejecutó, pero no respondió con ACP válido a «initialize» (¿es \
                 un adaptador ACP?).",
            ),
            node_pending(),
        ),
        AdapterFinding::VersionUnsupported => (
            step(
                Adapter,
                Failed,
                "El adaptador no habla una versión de ACP compatible (se requiere la 1).",
            ),
            node_pending(),
        ),
        AdapterFinding::Responding => (
            step(Adapter, Ok, "El adaptador responde."),
            step(
                Node,
                Ok,
                "El adaptador arrancó: node está disponible (o este adaptador no lo necesita).",
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_ADAPTER: [AdapterFinding; 9] = [
        AdapterFinding::NotConfigured,
        AdapterFinding::PathInvalid,
        AdapterFinding::NodePathInvalid,
        AdapterFinding::NodeMissing,
        AdapterFinding::HomeUnavailable,
        AdapterFinding::LaunchFailed,
        AdapterFinding::NoResponse,
        AdapterFinding::VersionUnsupported,
        AdapterFinding::Responding,
    ];

    fn states(connection: &AgentConnection) -> Vec<(ConnectionStepKind, ConnectionStepState)> {
        connection
            .steps
            .iter()
            .map(|step| (step.kind, step.state))
            .collect()
    }

    #[test]
    fn a_fully_checked_agent_is_ready() {
        use ConnectionStepKind::{Adapter, ApiKey, LocalModel, Node, Session};
        use ConnectionStepState::Ok;
        let claude =
            AgentConnection::claude_code(AdapterFinding::Responding, SessionFinding::SignedIn);
        assert_eq!(claude.agent, AcpAgent::ClaudeCode);
        assert_eq!(states(&claude), [(Adapter, Ok), (Node, Ok), (Session, Ok)]);
        assert!(claude.ready && claude.can_sign_in);
        let codex = AgentConnection::codex(AdapterFinding::Responding, true);
        assert_eq!(states(&codex), [(Adapter, Ok), (Node, Ok), (Session, Ok)]);
        assert!(codex.ready && codex.can_sign_in);
        let key = AgentConnection::claude_code_api_key(
            AdapterFinding::Responding,
            ApiKeyFinding::Configured,
        );
        assert_eq!(states(&key), [(Adapter, Ok), (Node, Ok), (ApiKey, Ok)]);
        assert!(key.ready && !key.can_sign_in);
        let local = AgentConnection::codex_local(
            AdapterFinding::Responding,
            LocalModelFinding::Checked(LocalModelStatus::Ready),
        );
        assert_eq!(
            states(&local),
            [(Adapter, Ok), (Node, Ok), (LocalModel, Ok)]
        );
        assert!(local.ready && !local.can_sign_in);
    }

    #[test]
    fn unknown_is_tolerated_but_missing_and_failed_are_not() {
        use ConnectionStepState::{Failed, Missing, Unknown};
        // El adaptador no informa de la sesión: no es un fallo.
        let unknown =
            AgentConnection::claude_code(AdapterFinding::Responding, SessionFinding::Unknown);
        assert_eq!(unknown.steps[2].state, Unknown);
        assert!(unknown.ready);
        let signed_out =
            AgentConnection::claude_code(AdapterFinding::Responding, SessionFinding::SignedOut);
        assert_eq!(signed_out.steps[2].state, Missing);
        assert!(!signed_out.ready);
        assert!(!AgentConnection::codex(AdapterFinding::Responding, false).ready);
        let no_key = AgentConnection::claude_code_api_key(
            AdapterFinding::Responding,
            ApiKeyFinding::Missing,
        );
        assert_eq!(no_key.steps[2].state, Missing);
        assert!(!no_key.ready);
        let keychain = AgentConnection::claude_code_api_key(
            AdapterFinding::Responding,
            ApiKeyFinding::Unavailable,
        );
        assert_eq!(keychain.steps[2].state, Failed);
        assert!(!keychain.ready);
        for (finding, state) in [
            (LocalModelFinding::NotConfigured, Missing),
            (
                LocalModelFinding::Checked(LocalModelStatus::NotResponding),
                Failed,
            ),
            (
                LocalModelFinding::Checked(LocalModelStatus::ModelMissing),
                Missing,
            ),
            (
                LocalModelFinding::Checked(LocalModelStatus::InvalidResponse),
                Failed,
            ),
        ] {
            let local = AgentConnection::codex_local(AdapterFinding::Responding, finding);
            assert_eq!(local.steps[2].state, state, "{finding:?}");
            assert!(!local.ready, "{finding:?}");
        }
    }

    #[test]
    fn adapter_and_node_steps_follow_what_was_observed() {
        use ConnectionStepState::{Failed, Missing, Ok, Unknown};
        for (finding, adapter, node) in [
            (AdapterFinding::NotConfigured, Missing, Unknown),
            (AdapterFinding::PathInvalid, Failed, Unknown),
            (AdapterFinding::NodePathInvalid, Unknown, Failed),
            (AdapterFinding::NodeMissing, Unknown, Missing),
            (AdapterFinding::HomeUnavailable, Failed, Unknown),
            (AdapterFinding::LaunchFailed, Failed, Unknown),
            (AdapterFinding::NoResponse, Failed, Unknown),
            (AdapterFinding::VersionUnsupported, Failed, Unknown),
            (AdapterFinding::Responding, Ok, Ok),
        ] {
            // Lo propio de la vía está listo: solo decide el adaptador.
            let connection = AgentConnection::codex(finding, true);
            assert_eq!(connection.steps[0].kind, ConnectionStepKind::Adapter);
            assert_eq!(connection.steps[1].kind, ConnectionStepKind::Node);
            assert_eq!(
                (connection.steps[0].state, connection.steps[1].state),
                (adapter, node),
                "{finding:?}"
            );
            assert_eq!(
                connection.ready,
                finding == AdapterFinding::Responding,
                "{finding:?}"
            );
        }
        // Sin adaptador que responda, la sesión de Claude Code no se pudo preguntar.
        let blocked =
            AgentConnection::claude_code(AdapterFinding::NotConfigured, SessionFinding::NotChecked);
        assert_eq!(blocked.steps[2].state, Unknown);
        assert!(blocked.steps[2].message.contains("primero debe responder"));
        assert!(!blocked.ready);
    }

    /// Los mensajes son texto fijo: nunca rutas, correos ni marcas de formato.
    #[test]
    fn messages_are_fixed_text_without_paths_or_accounts() {
        let mut all = Vec::new();
        for adapter in ALL_ADAPTER {
            for session in [
                SessionFinding::SignedIn,
                SessionFinding::SignedOut,
                SessionFinding::Unknown,
                SessionFinding::NotChecked,
            ] {
                all.push(AgentConnection::claude_code(adapter, session));
            }
            all.push(AgentConnection::codex(adapter, true));
            all.push(AgentConnection::codex(adapter, false));
            for key in [
                ApiKeyFinding::Configured,
                ApiKeyFinding::Missing,
                ApiKeyFinding::Unavailable,
            ] {
                all.push(AgentConnection::claude_code_api_key(adapter, key));
            }
            for model in [
                LocalModelFinding::NotConfigured,
                LocalModelFinding::Checked(LocalModelStatus::Ready),
                LocalModelFinding::Checked(LocalModelStatus::NotResponding),
                LocalModelFinding::Checked(LocalModelStatus::ModelMissing),
                LocalModelFinding::Checked(LocalModelStatus::InvalidResponse),
            ] {
                all.push(AgentConnection::codex_local(adapter, model));
            }
        }
        for connection in all {
            assert_eq!(connection.steps.len(), 3);
            for step in &connection.steps {
                let message = &step.message;
                assert!(
                    !message.is_empty() && message.chars().count() <= 200,
                    "{message}"
                );
                assert!(!message.contains(['/', '\\', '@', '\n']), "{message}");
                assert!(!message.contains("sk-ant"), "{message}");
            }
        }
    }

    #[test]
    fn sign_in_is_only_for_subscriptions_and_people() {
        assert!(ensure_can_sign_in(AcpAgent::ClaudeCode).is_ok());
        assert!(ensure_can_sign_in(AcpAgent::Codex).is_ok());
        for agent in [AcpAgent::ClaudeCodeApiKey, AcpAgent::CodexLocal] {
            let error = ensure_can_sign_in(agent).unwrap_err();
            assert!(
                matches!(error, CoreError::Validation { field: "agent", .. }),
                "{error:?}"
            );
        }
        assert!(matches!(
            sign_in_in_progress(),
            CoreError::Validation { field: "agent", .. }
        ));
        assert!(require_person(&Actor::Human).is_ok());
        let agent = Actor::Agent {
            agent_id: "a1".into(),
        };
        assert!(matches!(
            require_person(&agent),
            Err(CoreError::Forbidden { .. })
        ));
    }

    #[test]
    fn the_contract_uses_camel_case() {
        let connection = AgentConnection::claude_code_api_key(
            AdapterFinding::Responding,
            ApiKeyFinding::Missing,
        );
        let json = serde_json::to_value(&connection).unwrap();
        assert_eq!(json["agent"], "claudeCodeApiKey");
        assert_eq!(json["canSignIn"], false);
        assert_eq!(json["ready"], false);
        assert_eq!(json["steps"][2]["kind"], "apiKey");
        assert_eq!(json["steps"][2]["state"], "missing");
        let local = AgentConnection::codex_local(
            AdapterFinding::Responding,
            LocalModelFinding::NotConfigured,
        );
        assert_eq!(
            serde_json::to_value(&local).unwrap()["steps"][2]["kind"],
            "localModel"
        );
        assert_eq!(
            serde_json::to_value(SignInOutcome::TimedOut).unwrap(),
            "timedOut"
        );
    }
}
