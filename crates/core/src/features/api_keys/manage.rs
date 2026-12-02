use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ts_rs::TS;

use super::key::AnthropicApiKey;
use crate::error::CoreError;
use crate::platform::actor::Actor;
use crate::platform::secrets::{SecretStore, SecretStoreError, SecretValue};

/// Servicio de la entrada del llavero (el identificador de la app).
pub const KEYRING_SERVICE: &str = "dev.ikkidev.kanbania";
/// Prefijo de la cuenta de la clave de Anthropic en el llavero.
pub const ANTHROPIC_ACCOUNT_PREFIX: &str = "anthropic-api-key/";
/// Límite de cada operación del llavero: puede pedir desbloqueo o permiso a la persona.
pub const SECRET_STORE_TIMEOUT: Duration = Duration::from_secs(60);

/// Cuenta del llavero para la clave de Anthropic de este perfil de datos:
/// `anthropic-api-key/<16 hex del SHA-256 de la ruta canónica de data_dir>`. Cada perfil
/// (`KANBANIA_DATA_DIR`) tiene la suya. Si la ruta no se puede resolver, se usa tal cual.
pub fn anthropic_account(data_dir: &Path) -> String {
    let path = dunce::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let digest = Sha256::digest(path.to_string_lossy().as_bytes());
    let hex: String = digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{ANTHROPIC_ACCOUNT_PREFIX}{hex}")
}

/// Crear o sustituir la clave de API de Anthropic. Sin `requestId` a propósito (un recibo de
/// idempotencia la guardaría en claro). `Debug` no la muestra.
#[derive(Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct SetAnthropicApiKeyInput {
    /// La clave tal como la pegó la persona (se recortan los espacios de los extremos).
    #[ts(type = "string")]
    pub key: SecretValue,
}

impl std::fmt::Debug for SetAnthropicApiKeyInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SetAnthropicApiKeyInput { key: … }")
    }
}

/// Estado de la clave para «Sistema → Ejecuciones». Nunca la clave, ni parte de ella, ni datos
/// leídos del llavero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ApiKeyStatus {
    pub configured: bool,
}

/// Fallo de una operación del llavero hecha con [`blocking`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockingError {
    Store(SecretStoreError),
    /// No terminó en [`SECRET_STORE_TIMEOUT`]: la operación puede seguir y aplicarse después.
    TimedOut,
}

/// Ejecuta una operación del llavero fuera del runtime y con límite de tiempo.
async fn blocking<T: Send + 'static>(
    secrets: &Arc<dyn SecretStore>,
    timeout: Duration,
    operation: impl FnOnce(&dyn SecretStore) -> Result<T, SecretStoreError> + Send + 'static,
) -> Result<T, BlockingError> {
    let secrets = secrets.clone();
    let task = tokio::task::spawn_blocking(move || operation(secrets.as_ref()));
    match tokio::time::timeout(timeout, task).await {
        Ok(Ok(result)) => result.map_err(BlockingError::Store),
        Ok(Err(_)) => Err(BlockingError::Store(SecretStoreError::Failed)),
        Err(_) => Err(BlockingError::TimedOut),
    }
}

/// Error de una lectura: el tiempo agotado no cambia nada, es «no disponible».
fn read_error(_: BlockingError) -> CoreError {
    CoreError::SecretStoreUnavailable
}

/// Error de un cambio (guardar o borrar): con el tiempo agotado no se sabe si se aplicó.
fn write_error(error: BlockingError) -> CoreError {
    match error {
        BlockingError::TimedOut => CoreError::SecretStoreTimeout,
        BlockingError::Store(_) => CoreError::SecretStoreUnavailable,
    }
}

/// Crea o sustituye la clave de API de Anthropic del perfil (persona). La valida antes de
/// tocar el llavero. Errores: agente → `forbidden`; clave no válida → `validation` en `key`
/// (sin la clave en el mensaje); llavero → `secret_store_unavailable`; sin respuesta en
/// [`SECRET_STORE_TIMEOUT`] → `secret_store_timeout` (no se sabe si se guardó: relee el estado).
pub async fn set_anthropic_api_key(
    secrets: &Arc<dyn SecretStore>,
    actor: &Actor,
    data_dir: &Path,
    input: &SetAnthropicApiKeyInput,
) -> Result<ApiKeyStatus, CoreError> {
    set_anthropic_api_key_within(secrets, actor, data_dir, input, SECRET_STORE_TIMEOUT).await
}

/// [`set_anthropic_api_key`] con otro límite de tiempo (pruebas).
pub async fn set_anthropic_api_key_within(
    secrets: &Arc<dyn SecretStore>,
    actor: &Actor,
    data_dir: &Path,
    input: &SetAnthropicApiKeyInput,
    timeout: Duration,
) -> Result<ApiKeyStatus, CoreError> {
    actor.require_human("guardar una clave de API")?;
    let key = AnthropicApiKey::parse(input.key.expose())?;
    let account = anthropic_account(data_dir);
    blocking(secrets, timeout, move |store| {
        store.set(&account, key.secret())
    })
    .await
    .map_err(write_error)?;
    Ok(ApiKeyStatus { configured: true })
}

/// Borra la clave de API de Anthropic del perfil (persona). Borrar una que no existe no es un
/// error. Los intentos ya despachados conservan la que recibieron al lanzarse. Mismos errores
/// que [`set_anthropic_api_key`] (`secret_store_timeout` = no se sabe si se borró).
pub async fn delete_anthropic_api_key(
    secrets: &Arc<dyn SecretStore>,
    actor: &Actor,
    data_dir: &Path,
) -> Result<ApiKeyStatus, CoreError> {
    actor.require_human("borrar una clave de API")?;
    let account = anthropic_account(data_dir);
    blocking(secrets, SECRET_STORE_TIMEOUT, move |store| {
        store.delete(&account)
    })
    .await
    .map_err(write_error)?;
    Ok(ApiKeyStatus { configured: false })
}

/// ¿Hay una clave guardada para este perfil? (persona; nunca la devuelve).
pub async fn get_api_key_status(
    secrets: &Arc<dyn SecretStore>,
    actor: &Actor,
    data_dir: &Path,
) -> Result<ApiKeyStatus, CoreError> {
    actor.require_human("consultar la clave de API")?;
    let account = anthropic_account(data_dir);
    let configured = blocking(secrets, SECRET_STORE_TIMEOUT, move |store| {
        store.exists(&account)
    })
    .await
    .map_err(read_error)?;
    Ok(ApiKeyStatus { configured })
}

/// La clave del perfil para lanzar el agente (supervisor, justo antes de lanzar). `Ok(None)`
/// si no hay ninguna; una guardada que ya no es válida cuenta como ausente. Nunca para agentes.
pub async fn read_anthropic_api_key(
    secrets: &Arc<dyn SecretStore>,
    data_dir: &Path,
) -> Result<Option<AnthropicApiKey>, SecretStoreError> {
    let account = anthropic_account(data_dir);
    let saved = blocking(secrets, SECRET_STORE_TIMEOUT, move |store| {
        store.get(&account)
    })
    .await
    .map_err(|error| match error {
        BlockingError::Store(error) => error,
        BlockingError::TimedOut => SecretStoreError::Failed,
    })?;
    Ok(saved.and_then(|value| AnthropicApiKey::parse(value.expose()).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_data_dir_has_its_own_account() {
        let a = tempfile_dir("a");
        let b = tempfile_dir("b");
        let account = anthropic_account(&a);
        assert!(account.starts_with("anthropic-api-key/"));
        assert_eq!(account.len(), "anthropic-api-key/".len() + 16);
        assert_ne!(account, anthropic_account(&b));
        // La misma carpeta por otra ruta (con `.`) es la misma cuenta.
        assert_eq!(account, anthropic_account(&a.join(".")));
        let _ = std::fs::remove_dir_all(a);
        let _ = std::fs::remove_dir_all(b);
    }

    fn tempfile_dir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kanbania-cuenta-{name}-{}", uuid::Uuid::now_v7()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }
}
