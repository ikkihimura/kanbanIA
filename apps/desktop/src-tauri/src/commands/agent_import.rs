//! Importar al Equipo los agentes definidos en un repositorio vinculado (HU-047). La ruta sale
//! del vínculo guardado, nunca de la ventana; el actor es siempre la persona. No se expone por
//! el servicio local ni MCP.

use kanbania_core::error::ErrorPayload;
use kanbania_core::features::agent_import::{
    self, ImportAgentsResult, ImportRepositoryAgentsInput, RepositoryAgentScan,
    ScanRepositoryAgentsInput,
};
use kanbania_core::platform::actor::Actor;
use tauri::State;

use crate::storage::StorageSlot;

#[tauri::command]
pub async fn scan_repository_agents(
    slot: State<'_, StorageSlot>,
    input: ScanRepositoryAgentsInput,
) -> Result<RepositoryAgentScan, ErrorPayload> {
    let store = slot.store().await?;
    agent_import::scan_repository_agents(&store, &Actor::Human, &input)
        .await
        .map_err(|e| e.to_payload(None))
}

#[tauri::command]
pub async fn import_repository_agents(
    slot: State<'_, StorageSlot>,
    input: ImportRepositoryAgentsInput,
) -> Result<ImportAgentsResult, ErrorPayload> {
    let store = slot.store().await?;
    agent_import::import_repository_agents(&store, &Actor::Human, &input)
        .await
        .map_err(|e| e.to_payload(Some(&input.request_id)))
}
