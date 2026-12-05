//! Asistente de conexión de agentes (HU-046): comprobar de verdad el estado de cada vía
//! (adaptador, node, sesión, clave o modelo local) e iniciar sesión con la suscripción desde la
//! app. Solo orquesta: los pasos, sus estados y sus mensajes los decide el núcleo
//! (`agent_connection`) con lo que aquí se observa.
//!
//! - Comprobar ([`check_agent_connection`]): lee la configuración, valida las rutas como al
//!   guardarlas, lanza el adaptador con el mismo entorno que una ejecución y hace solo
//!   `initialize` (y `auth/status` con Claude Code, si lo anuncia). No abre sesión ni gasta.
//!   Codex: solo mira si existe `auth.json` en la carpeta de la app (nunca lo lee). Clave de
//!   API: solo si hay una. Modelo local: la comprobación de HU-037.
//! - Iniciar sesión ([`start_agent_sign_in`]): solo Claude Code y Codex con suscripción, uno a
//!   la vez ([`SignInGate`]), cancelable, ≤ 5 min, con el guardián de HU-024 y **sin** el
//!   sandbox de HU-023 (necesita escribir credenciales). Nunca devuelve ni registra lo que
//!   escribe el proceso.
//! - Todo exige `Actor::Human`. Nada de esto se expone por el servicio local ni por MCP.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kanbania_core::error::CoreError;
use kanbania_core::features::agent_connection::{
    self, AdapterFinding, AgentConnection, ApiKeyFinding, LocalModelFinding, SessionFinding,
    SignInOutcome,
};
use kanbania_core::features::api_keys;
use kanbania_core::features::runs::{self, AcpAgent, LocalModelCheck, RunSettings};
use kanbania_core::platform::actor::Actor;
use kanbania_core::platform::storage::Store;

use crate::acp::{
    AdapterProbe, AuthState, CLAUDE_LOGIN_ARGS, CODEX_CHATGPT_METHOD, ProbeError, SIGN_IN_GRACE,
    SIGN_IN_LIMIT, SignInEnd, SignInGate, SignInSpec, SignInWorkdir, clear_codex_plugin_cache,
    codex_home_config, codex_sign_in_env, effective_path, ensure_codex_home, missing_node,
    node_path_env, probe_adapter, probe_adapter_session, sign_in_with_acp, sign_in_with_process,
};
use crate::guard::GuardLauncher;
use crate::supervisor::{SecretStoreHandle, adapter_env, probe_local_model};

/// Límite de `initialize` al comprobar la conexión (el mismo que «Comprobar adaptador»).
pub const CONNECTION_PROBE_LIMIT: Duration = Duration::from_secs(30);
/// Límite de las comprobaciones de disco previas al lanzamiento.
const DISK_CHECK_LIMIT: Duration = Duration::from_secs(2);

/// Lo que necesita el asistente de conexión del host.
#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    /// Directorio de datos del perfil.
    pub data_dir: PathBuf,
    /// Llavero (HU-039). Sin él, el paso de la clave de API es «no disponible».
    pub secret_store: Option<SecretStoreHandle>,
    /// Guardián de HU-024 para el proceso de inicio de sesión (Unix): el ejecutable de la app.
    pub guard: Option<GuardLauncher>,
    pub probe_limit: Duration,
    /// Tiempo máximo de un inicio de sesión (las pruebas lo acortan).
    pub sign_in_limit: Duration,
    pub sign_in_grace: Duration,
    /// **Solo pruebas**: argumentos para el adaptador (el escenario del agente falso). El host
    /// nunca los usa.
    pub adapter_args: Vec<OsString>,
}

impl ConnectionConfig {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            secret_store: None,
            guard: None,
            probe_limit: CONNECTION_PROBE_LIMIT,
            sign_in_limit: SIGN_IN_LIMIT,
            sign_in_grace: SIGN_IN_GRACE,
            adapter_args: Vec::new(),
        }
    }
}

/// Estado de conexión de `agent`, comprobado ahora. Errores: agente → `forbidden`; almacén.
/// Lo que falle al comprobar no es un error: es el estado de un paso.
pub async fn check_agent_connection(
    store: &Store,
    actor: &Actor,
    config: &ConnectionConfig,
    agent: AcpAgent,
) -> Result<AgentConnection, CoreError> {
    agent_connection::require_person(actor)?;
    let settings = runs::get_run_settings(store).await?;
    let (adapter, session) = check_adapter(config, &settings, agent).await;
    Ok(match agent {
        AcpAgent::ClaudeCode => AgentConnection::claude_code(adapter, session),
        AcpAgent::Codex => {
            let data_dir = config.data_dir.clone();
            // Solo si existe `auth.json`: nunca se lee.
            let saved =
                tokio::task::spawn_blocking(move || runs::codex_home_status(&data_dir).signed_in)
                    .await
                    .unwrap_or(false);
            AgentConnection::codex(adapter, saved)
        }
        AcpAgent::ClaudeCodeApiKey => {
            let key = match &config.secret_store {
                None => ApiKeyFinding::Unavailable,
                Some(secrets) => {
                    match api_keys::get_api_key_status(&secrets.0, actor, &config.data_dir).await {
                        Ok(status) if status.configured => ApiKeyFinding::Configured,
                        Ok(_) => ApiKeyFinding::Missing,
                        Err(_) => ApiKeyFinding::Unavailable,
                    }
                }
            };
            AgentConnection::claude_code_api_key(adapter, key)
        }
        AcpAgent::CodexLocal => {
            let model = match settings.local_model() {
                None => LocalModelFinding::NotConfigured,
                Some(target) => {
                    let probe = probe_local_model(&target.endpoint).await;
                    let check =
                        LocalModelCheck::from_probe(&target.endpoint, Some(&target.name), probe);
                    LocalModelFinding::Checked(check.status)
                }
            };
            AgentConnection::codex_local(adapter, model)
        }
    })
}

/// Comprueba el adaptador de `agent` (ruta, node, `initialize`) y, con Claude Code con
/// suscripción, pregunta por su sesión.
async fn check_adapter(
    config: &ConnectionConfig,
    settings: &RunSettings,
    agent: AcpAgent,
) -> (AdapterFinding, SessionFinding) {
    let not_checked = |finding| (finding, SessionFinding::NotChecked);
    let Some(path) = settings.adapter_path(agent) else {
        return not_checked(AdapterFinding::NotConfigured);
    };
    let Ok(program) = runs::check_adapter_path(agent, path).await else {
        return not_checked(AdapterFinding::PathInvalid);
    };
    let node_text = settings.node_path.clone().unwrap_or_default();
    let Ok(node) = runs::check_node_path(&node_text, Some(&config.data_dir)).await else {
        return not_checked(AdapterFinding::NodePathInvalid);
    };
    let data_dir = config.data_dir.clone();
    // Entorno del agente y una carpeta de trabajo propia dentro de los datos (nunca la
    // carpeta temporal compartida: ver `SignInWorkdir`).
    let prepared = tokio::task::spawn_blocking(move || {
        let env = adapter_env(agent, &data_dir).ok()?;
        let workdir = SignInWorkdir::create(&data_dir).ok()?;
        Some((env, workdir))
    })
    .await;
    let Ok(Some((mut extra_env, workdir))) = prepared else {
        return not_checked(AdapterFinding::HomeUnavailable);
    };
    extra_env.extend(node_path_env(node.as_deref()));
    let args = config.adapter_args.clone();
    let cwd = workdir.path().to_path_buf();
    // Solo a Claude Code con suscripción se le pregunta por su sesión (`auth/status`): con
    // clave de API no es lo que usa esa vía, y Codex no lo ofrece.
    let probed = if agent == AcpAgent::ClaudeCode {
        probe_adapter_session(program, args, cwd, extra_env, config.probe_limit).await
    } else {
        probe_adapter(program, args, cwd, extra_env, config.probe_limit)
            .await
            .map(|declared| AdapterProbe {
                declared,
                session: None,
            })
    };
    // La carpeta de trabajo se borra fuera del runtime, con el adaptador ya terminado.
    let _ = tokio::task::spawn_blocking(move || drop(workdir)).await;
    match probed {
        Ok(probe) => {
            let session = match probe.session {
                Some(AuthState::Authenticated) => SessionFinding::SignedIn,
                Some(AuthState::Unauthenticated) => SessionFinding::SignedOut,
                Some(AuthState::Unknown) | None => SessionFinding::Unknown,
            };
            (AdapterFinding::Responding, session)
        }
        Err(error) => not_checked(match error {
            ProbeError::NodeNotFound => AdapterFinding::NodeMissing,
            ProbeError::InvalidSpec
            | ProbeError::NotFound
            | ProbeError::PermissionDenied
            | ProbeError::SpawnFailed => AdapterFinding::LaunchFailed,
            ProbeError::VersionUnsupported => AdapterFinding::VersionUnsupported,
            ProbeError::TimedOut
            | ProbeError::Disconnected
            | ProbeError::Protocol
            | ProbeError::RequestFailed => AdapterFinding::NoResponse,
        }),
    }
}

/// Inicia sesión con la suscripción de `agent` y espera a que termine (≤
/// [`ConnectionConfig::sign_in_limit`]). Errores (`validation`): agente sin inicio de sesión
/// (`agent`), otro en curso (`agent`), adaptador o node sin configurar o no válidos (su campo),
/// carpeta de Codex con configuración (`agent`). Un agente → `forbidden`. Lo que ocurra después
/// de lanzar es un [`SignInOutcome`], sin texto del proceso.
pub async fn start_agent_sign_in(
    store: &Store,
    actor: &Actor,
    config: &ConnectionConfig,
    gate: &SignInGate,
    agent: AcpAgent,
) -> Result<SignInOutcome, CoreError> {
    agent_connection::require_person(actor)?;
    agent_connection::ensure_can_sign_in(agent)?;
    // En Unix, sin guardián (HU-024) no se lanza: un inicio de sesión dura minutos, va sin
    // sandbox y no debe quedar vivo si la app muere. Windows usa el Job Object.
    if cfg!(unix) && config.guard.is_none() {
        return Err(agent_connection::sign_in_unavailable(
            "No se pudo preparar el inicio de sesión.",
        ));
    }
    let Some(permit) = gate.begin() else {
        return Err(agent_connection::sign_in_in_progress());
    };
    let settings = runs::get_run_settings(store).await?;
    let Some(path) = settings.adapter_path(agent) else {
        return Err(CoreError::Validation {
            field: agent.settings_field(),
            reason: "No hay ningún adaptador configurado: indica su ruta.".into(),
        });
    };
    let program = runs::check_adapter_path(agent, path).await?;
    let node_text = settings.node_path.clone().unwrap_or_default();
    let node = runs::check_node_path(&node_text, Some(&config.data_dir)).await?;

    let data_dir = config.data_dir.clone();
    let adapter = program.clone();
    let prepared = tokio::time::timeout(
        // Incluye crear carpetas: algo más que una lectura.
        DISK_CHECK_LIMIT * 5,
        tokio::task::spawn_blocking(move || prepare_sign_in(agent, &data_dir, &adapter, node)),
    )
    .await;
    let (workdir, extra_env) = match prepared {
        Ok(Ok(Ok(prepared))) => prepared,
        Ok(Ok(Err(error))) => return Err(error),
        _ => {
            return Err(agent_connection::sign_in_unavailable(
                "No se pudo preparar el inicio de sesión.",
            ));
        }
    };
    // Cancelado mientras se preparaba (o al salir la app): no se lanza nada.
    if permit.token().is_cancelled() {
        let _ = tokio::task::spawn_blocking(move || drop(workdir)).await;
        return Ok(SignInOutcome::Cancelled);
    }
    let spec = SignInSpec {
        program,
        args: config.adapter_args.clone(),
        cwd: workdir.path().to_path_buf(),
        extra_env,
        limit: config.sign_in_limit,
        grace: config.sign_in_grace,
        guard: config.guard.clone(),
    };
    let end = match agent {
        AcpAgent::Codex => sign_in_with_acp(spec, CODEX_CHATGPT_METHOD, permit.token()).await,
        _ => sign_in_with_process(spec, &CLAUDE_LOGIN_ARGS, permit.token()).await,
    };
    // La carpeta de trabajo se borra fuera del runtime, con el árbol ya terminado.
    let _ = tokio::task::spawn_blocking(move || drop(workdir)).await;
    drop(permit);
    Ok(match end {
        SignInEnd::Completed => SignInOutcome::Completed,
        SignInEnd::Cancelled => SignInOutcome::Cancelled,
        SignInEnd::TimedOut => SignInOutcome::TimedOut,
        SignInEnd::Failed(_) => SignInOutcome::Failed,
    })
}

/// Antes de lanzar (E/S bloqueante): entorno del agente, las mismas negativas que una ejecución
/// sobre la carpeta de Codex de la app, `node` y una carpeta de trabajo nueva.
fn prepare_sign_in(
    agent: AcpAgent,
    data_dir: &Path,
    adapter: &Path,
    node: Option<PathBuf>,
) -> Result<(SignInWorkdir, Vec<(OsString, OsString)>), CoreError> {
    let unavailable = agent_connection::sign_in_unavailable;
    let mut env = Vec::new();
    if agent == AcpAgent::Codex {
        let home = runs::codex_home(data_dir);
        ensure_codex_home(&home).map_err(|_| {
            unavailable("No se pudo preparar la carpeta de Codex en los datos de la app.")
        })?;
        // Como en una ejecución: la caché de plugins se borra y no se lanza Codex si su carpeta
        // trae configuración, reglas, hooks o skills propias (las cargaría).
        let config = clear_codex_plugin_cache(&home).and_then(|()| codex_home_config(&home));
        match config {
            Ok(None) => {}
            Ok(Some(name)) => {
                return Err(unavailable(&format!(
                    "La carpeta de Codex de la app contiene «{name}» (configuración, reglas, \
                     instrucciones o skills propias): quítalo antes de iniciar sesión."
                )));
            }
            Err(_) => {
                return Err(unavailable(
                    "No se pudo comprobar la carpeta de Codex de la app.",
                ));
            }
        }
        // El entorno de una ejecución de Codex, sin `NO_BROWSER` solo para iniciar sesión.
        env = codex_sign_in_env(&home);
    }
    env.extend(node_path_env(node.as_deref()));
    if missing_node(adapter, effective_path(&env).as_deref()) {
        return Err(CoreError::Validation {
            field: "nodePath",
            reason: ProbeError::NodeNotFound.to_string(),
        });
    }
    let workdir = SignInWorkdir::create(data_dir)
        .map_err(|_| unavailable("No se pudo preparar el inicio de sesión."))?;
    Ok((workdir, env))
}
