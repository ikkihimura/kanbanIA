//! Asistente de conexión de agentes (HU-046). Siempre la persona (`Actor::Human`); nada de esto
//! existe en el servicio local ni en MCP. La orquestación vive en
//! `kanbania_runner::connection`; los pasos y sus mensajes, en el núcleo.
//!
//! El inicio de sesión lanza el adaptador sin shell y nunca devuelve, registra ni imprime lo
//! que escribe ese proceso (URL con códigos, correos): solo cómo terminó.

use kanbania_core::error::ErrorPayload;
use kanbania_core::features::agent_connection::{AgentConnection, SignInOutcome};
use kanbania_core::features::runs::AcpAgent;
use kanbania_core::platform::actor::Actor;
use kanbania_runner::acp::SignInGate;
use kanbania_runner::connection::{self, ConnectionConfig};
use kanbania_runner::guard::GuardLauncher;
use kanbania_runner::supervisor::SecretStoreHandle;
use tauri::{AppHandle, Manager, Runtime, State};

use crate::run_supervisor::TestProcessProgram;
use crate::secrets::SecretStoreState;
use crate::storage::StorageSlot;

/// El único inicio de sesión en curso de la app. Al salir, [`SignInSlot::stop`] lo cancela y
/// espera a que su árbol de procesos termine.
#[derive(Debug, Default)]
pub struct SignInSlot(SignInGate);

impl SignInSlot {
    /// Lo que se espera al salir a que termine el árbol (gracia de 2 s + margen).
    const STOP_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

    /// Al salir la app: cancela el inicio de sesión en curso y espera a que termine.
    pub async fn stop(&self) {
        if !self.0.cancel_and_wait(Self::STOP_LIMIT).await {
            eprintln!("[conexión] el inicio de sesión no terminó a tiempo al salir");
        }
    }
}

/// Configuración del asistente: datos del perfil, llavero gestionado y guardián (HU-024: el
/// ejecutable de la app; las pruebas lo sustituyen con [`TestProcessProgram`]).
fn config<R: Runtime>(handle: &AppHandle<R>, slot: &StorageSlot) -> ConnectionConfig {
    let mut config = ConnectionConfig::new(slot.data_dir().to_path_buf());
    config.secret_store = handle
        .try_state::<SecretStoreState>()
        .map(|state| SecretStoreHandle(state.0.clone()));
    let program = match handle.try_state::<TestProcessProgram>() {
        Some(program) => program.0.clone(),
        None => std::env::current_exe().ok(),
    };
    config.guard = program.map(GuardLauncher::new);
    config
}

/// Estado de conexión de una vía de agente, comprobado ahora: adaptador y node (lanza el
/// adaptador y hace solo `initialize`), y sesión (Claude Code: lo que responde a `auth/status`,
/// solo el estado; Codex: si hay credenciales guardadas en su carpeta de la app, sin leerlas),
/// clave de API (solo si hay una) o modelo local. No abre sesión ni gasta. Mensajes fijos del
/// núcleo: sin rutas, texto del adaptador ni datos de la cuenta.
#[tauri::command]
pub async fn check_agent_connection<R: Runtime>(
    handle: AppHandle<R>,
    slot: State<'_, StorageSlot>,
    agent: AcpAgent,
) -> Result<AgentConnection, ErrorPayload> {
    let store = slot.store().await?;
    let config = config(&handle, &slot);
    connection::check_agent_connection(&store, &Actor::Human, &config, agent)
        .await
        .map_err(|e| e.to_payload(None))
}

/// Inicia sesión con la suscripción de `agent` (solo `claudeCode` y `codex`) y responde cuando
/// termina (≤ 5 min): `completed`, `cancelled`, `timedOut` o `failed`. Uno a la vez: otro
/// mientras tanto → `validation` en `agent`. Sin adaptador o node válidos → `validation` en su
/// campo. Al terminar, cancelar, vencer o salir la app se mata el árbol del proceso.
#[tauri::command]
pub async fn start_agent_sign_in<R: Runtime>(
    handle: AppHandle<R>,
    slot: State<'_, StorageSlot>,
    sign_in: State<'_, SignInSlot>,
    agent: AcpAgent,
) -> Result<SignInOutcome, ErrorPayload> {
    let store = slot.store().await?;
    let config = config(&handle, &slot);
    connection::start_agent_sign_in(&store, &Actor::Human, &config, &sign_in.0, agent)
        .await
        .map_err(|e| e.to_payload(None))
}

/// Cancela el inicio de sesión en curso (`start_agent_sign_in` responde `cancelled`). `false`
/// si no había ninguno.
#[tauri::command]
pub async fn cancel_agent_sign_in(sign_in: State<'_, SignInSlot>) -> Result<bool, ErrorPayload> {
    Ok(sign_in.0.cancel())
}
