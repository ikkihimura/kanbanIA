//! Clave de API de Anthropic (HU-039). Siempre la persona (`Actor::Human`); sin `requestId`
//! (un recibo de idempotencia la guardaría en claro). Nunca devuelve la clave: solo si hay una.
//! No necesita la base de datos: la clave vive en el llavero del sistema.

use kanbania_core::error::ErrorPayload;
use kanbania_core::features::api_keys::{self, ApiKeyStatus, SetAnthropicApiKeyInput};
use kanbania_core::platform::actor::Actor;
use tauri::State;

use crate::secrets::SecretStoreState;
use crate::storage::StorageSlot;

/// Crea o sustituye la clave (errores: `validation` en `key`, `secret_store_unavailable`).
#[tauri::command]
pub async fn set_anthropic_api_key(
    slot: State<'_, StorageSlot>,
    secrets: State<'_, SecretStoreState>,
    input: SetAnthropicApiKeyInput,
) -> Result<ApiKeyStatus, ErrorPayload> {
    api_keys::set_anthropic_api_key(&secrets.0, &Actor::Human, slot.data_dir(), &input)
        .await
        .map_err(|e| e.to_payload(None))
}

/// Borra la clave (borrar una que no existe no es un error).
#[tauri::command]
pub async fn delete_anthropic_api_key(
    slot: State<'_, StorageSlot>,
    secrets: State<'_, SecretStoreState>,
) -> Result<ApiKeyStatus, ErrorPayload> {
    api_keys::delete_anthropic_api_key(&secrets.0, &Actor::Human, slot.data_dir())
        .await
        .map_err(|e| e.to_payload(None))
}

/// `{ configured }` y nada más.
#[tauri::command]
pub async fn get_api_key_status(
    slot: State<'_, StorageSlot>,
    secrets: State<'_, SecretStoreState>,
) -> Result<ApiKeyStatus, ErrorPayload> {
    api_keys::get_api_key_status(&secrets.0, &Actor::Human, slot.data_dir())
        .await
        .map_err(|e| e.to_payload(None))
}
