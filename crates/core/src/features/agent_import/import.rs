use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::disk::MAX_IMPORT_FILES;
use super::scan::{HUMAN_ACTION, read_repository};
use crate::error::CoreError;
use crate::features::team::{Agent, ValidFields, find_agent_id_by_name_key, insert_agent};
use crate::platform::actor::Actor;
use crate::platform::idempotency::MutationKey;
use crate::platform::storage::Store;

const OPERATION: &str = "agents.import_repository";

/// Un candidato elegido en la vista previa: su archivo y el hash que se vio.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgentImportSelection {
    pub file: String,
    pub content_hash: String,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportRepositoryAgentsInput {
    pub request_id: String,
    pub project_id: String,
    pub repository_id: String,
    /// Entre 1 y 50, sin repetir archivo.
    pub selections: Vec<AgentImportSelection>,
}

/// Por qué no se importó un candidato elegido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ImportSkipReason {
    /// El archivo cambió desde la vista previa.
    Changed,
    /// El archivo ya no está (o ya no es un archivo normal que se pueda proponer).
    Missing,
    /// No pasa las validaciones.
    Invalid,
    /// Ya hay un agente con ese nombre.
    Exists,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SkippedAgentImport {
    pub file: String,
    pub reason: ImportSkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportAgentsResult {
    /// Agentes creados en el Equipo, en el orden de la selección.
    pub created: Vec<Agent>,
    pub skipped: Vec<SkippedAgentImport>,
}

#[derive(Serialize)]
struct Payload<'a> {
    project_id: &'a str,
    repository_id: &'a str,
    selections: &'a [AgentImportSelection],
}

enum Step {
    Skip(ImportSkipReason),
    Insert(Box<ValidFields>),
}

fn invalid_selection(reason: &str) -> CoreError {
    CoreError::Validation {
        field: "selections",
        reason: reason.to_owned(),
    }
}

fn validate_selections(selections: &[AgentImportSelection]) -> Result<(), CoreError> {
    if selections.is_empty() {
        return Err(invalid_selection("Elige al menos un agente."));
    }
    if selections.len() > MAX_IMPORT_FILES {
        return Err(invalid_selection(
            "Se pueden importar como máximo 50 agentes a la vez.",
        ));
    }
    // Lo que envía la ventana tiene la forma de lo que devolvió el escaneo (entra en el recibo).
    let well_formed = |s: &AgentImportSelection| {
        s.file.chars().count() <= 100
            && s.content_hash.len() == 64
            && s.content_hash.bytes().all(|b| b.is_ascii_hexdigit())
    };
    if !selections.iter().all(well_formed) {
        return Err(invalid_selection("La selección no es válida."));
    }
    let mut files = HashSet::new();
    if !selections.iter().all(|s| files.insert(s.file.as_str())) {
        return Err(invalid_selection("La selección repite un archivo."));
    }
    Ok(())
}

/// Crea en el Equipo los agentes elegidos, como copia de lo que hay ahora en el repositorio.
/// Vuelve a leer el disco con las reglas del escaneo: lo que ya no está, cambió desde la vista
/// previa (otro `contentHash`), no es válido o ya existe se omite con su motivo; el resto se
/// inserta en una sola transacción. Exige persona.
pub async fn import_repository_agents(
    store: &Store,
    actor: &Actor,
    input: &ImportRepositoryAgentsInput,
) -> Result<ImportAgentsResult, CoreError> {
    actor.require_human(HUMAN_ACTION)?;
    validate_selections(&input.selections)?;
    let key = MutationKey::new(actor.receipt_key(), OPERATION, &input.request_id)?;
    let payload = Payload {
        project_id: &input.project_id,
        repository_id: &input.repository_id,
        selections: &input.selections,
    };
    // Un reintento devuelve el resultado original aunque el repositorio haya cambiado después.
    if let Some(previous) = store.replay(&key, &payload).await? {
        return Ok(previous);
    }

    // Disco antes de la transacción de escritura.
    let read = read_repository(store, &input.project_id, &input.repository_id).await?;
    if !read.complete {
        return Err(invalid_selection(
            "No se pudo leer el repositorio a tiempo. Vuelve a revisar los agentes e inténtalo \
             de nuevo.",
        ));
    }
    let mut current: HashMap<String, _> = read
        .built
        .into_iter()
        .map(|built| (built.candidate.file.clone(), built))
        .collect();
    let steps: Vec<(String, Step)> = input
        .selections
        .iter()
        .map(|selection| {
            let step = match current.remove(&selection.file) {
                None => Step::Skip(ImportSkipReason::Missing),
                Some(built) if built.candidate.content_hash != selection.content_hash => {
                    Step::Skip(ImportSkipReason::Changed)
                }
                Some(built) => match built.valid {
                    Some(valid) => Step::Insert(Box::new(valid)),
                    None => Step::Skip(ImportSkipReason::Invalid),
                },
            };
            (selection.file.clone(), step)
        })
        .collect();

    store
        .write_idempotent(&key, &payload, move |conn| {
            Box::pin(async move {
                let mut result = ImportAgentsResult {
                    created: Vec::new(),
                    skipped: Vec::new(),
                };
                for (file, step) in steps {
                    let reason = match step {
                        Step::Skip(reason) => reason,
                        Step::Insert(valid) => {
                            if find_agent_id_by_name_key(conn, valid.name_key())
                                .await?
                                .is_none()
                            {
                                result.created.push(insert_agent(conn, &valid).await?);
                                continue;
                            }
                            ImportSkipReason::Exists
                        }
                    };
                    result.skipped.push(SkippedAgentImport { file, reason });
                }
                Ok(result)
            })
        })
        .await
}
