//! Exportar e importar paquetes Markdown (HU-010). Las rutas llegan del selector de carpetas
//! de la propia app; el actor es siempre la persona.

use kanbania_core::error::ErrorPayload;
use kanbania_core::features::portability::{
    self, ApplyImportInput, ApplyRepositoryPlanInput, ExportProjectInput, ExportResult,
    ImportPreview, ImportResult, RepositoryPlan, RepositoryPlanInput,
};
use kanbania_core::platform::actor::Actor;
use tauri::{AppHandle, Runtime, State};

use crate::storage::StorageSlot;

#[tauri::command]
pub async fn export_project<R: Runtime>(
    app: AppHandle<R>,
    slot: State<'_, StorageSlot>,
    input: ExportProjectInput,
) -> Result<ExportResult, ErrorPayload> {
    let store = slot.store().await?;
    let version = app.package_info().version.to_string();
    portability::export_project(&store, &Actor::Human, &input, &version)
        .await
        .map_err(|e| e.to_payload(None))
}

#[tauri::command]
pub async fn preview_import(
    slot: State<'_, StorageSlot>,
    path: String,
) -> Result<ImportPreview, ErrorPayload> {
    let store = slot.store().await?;
    portability::preview_import(&store, &Actor::Human, &path)
        .await
        .map_err(|e| e.to_payload(None))
}

#[tauri::command]
pub async fn apply_import(
    slot: State<'_, StorageSlot>,
    input: ApplyImportInput,
) -> Result<ImportResult, ErrorPayload> {
    let store = slot.store().await?;
    portability::apply_import(&store, &Actor::Human, &input)
        .await
        .map_err(|e| e.to_payload(None))
}

// --- Planificación versionada en el repositorio (HU-050) ---
// La ruta sale del vínculo guardado (`repository_links`), nunca de la ventana; el disco se
// lee y escribe fuera del runtime dentro del núcleo. No se expone por el servicio local ni MCP.

#[tauri::command]
pub async fn preview_repository_plan(
    slot: State<'_, StorageSlot>,
    input: RepositoryPlanInput,
) -> Result<RepositoryPlan, ErrorPayload> {
    let store = slot.store().await?;
    portability::preview_repository_plan(&store, &Actor::Human, &input)
        .await
        .map_err(|e| e.to_payload(None))
}

#[tauri::command]
pub async fn apply_repository_plan(
    slot: State<'_, StorageSlot>,
    input: ApplyRepositoryPlanInput,
) -> Result<ImportResult, ErrorPayload> {
    let store = slot.store().await?;
    portability::apply_repository_plan(&store, &Actor::Human, &input)
        .await
        .map_err(|e| e.to_payload(None))
}

#[tauri::command]
pub async fn export_repository_plan<R: Runtime>(
    app: AppHandle<R>,
    slot: State<'_, StorageSlot>,
    input: RepositoryPlanInput,
) -> Result<ExportResult, ErrorPayload> {
    let store = slot.store().await?;
    let version = app.package_info().version.to_string();
    portability::export_repository_plan(&store, &Actor::Human, &input, &version)
        .await
        .map_err(|e| e.to_payload(None))
}
