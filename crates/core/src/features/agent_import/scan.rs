use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::candidate::{AgentCandidate, Built, CandidateStatus, build_candidates};
use super::disk::scan_disk;
use crate::error::CoreError;
use crate::features::repositories::linked_repository_path;
use crate::features::team::find_agent_id_by_name_key;
use crate::platform::actor::Actor;
use crate::platform::storage::Store;

/// Tiempo total para leer el repositorio: al agotarse se devuelve lo leído, como incompleto.
const SCAN_TIMEOUT: Duration = Duration::from_secs(3);
/// Margen sobre el límite para una lectura que no vuelve (disco que no responde): entonces no
/// se devuelve nada, pero la llamada nunca se queda colgada.
const SCAN_GRACE: Duration = Duration::from_secs(1);

pub(super) const HUMAN_ACTION: &str = "importar agentes de un repositorio";

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ScanRepositoryAgentsInput {
    pub project_id: String,
    pub repository_id: String,
}

/// Agentes definidos en `.claude/agents` de un repositorio vinculado, como propuesta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RepositoryAgentScan {
    pub repository_id: String,
    /// Ordenados por nombre de archivo.
    pub candidates: Vec<AgentCandidate>,
    /// Había más archivos de los que se proponen (o más entradas de las que se examinan).
    pub truncated: bool,
    /// Archivos `.md` omitidos: nombre no aceptable, enlaces u otros que no son archivos normales.
    pub skipped_files: u32,
    /// `false` si se agotó el tiempo de lectura: puede faltar algún agente.
    pub complete: bool,
    /// El repositorio tiene configuración de Codex (`.codex`). Solo se informa: nunca se lee ni
    /// se importa (y hoy impide lanzar Codex en ese repositorio).
    pub codex_config: bool,
}

/// Lo leído del repositorio, con los campos validados de cada candidato importable.
pub(super) struct RepositoryRead {
    pub built: Vec<Built>,
    pub truncated: bool,
    pub skipped_files: u32,
    pub complete: bool,
    pub codex_config: bool,
}

/// Lee y valida los archivos de agente del repositorio vinculado (la ruta sale de
/// `repository_links`). Disco y análisis van fuera del runtime, con límite de tiempo. Es la
/// única lectura: el escaneo y la importación aplican las mismas reglas.
pub(super) async fn read_repository(
    store: &Store,
    project_id: &str,
    repository_id: &str,
) -> Result<RepositoryRead, CoreError> {
    let path = {
        let mut conn = store.reader().acquire().await?;
        linked_repository_path(&mut conn, project_id, repository_id).await?
    };
    let deadline = Instant::now() + SCAN_TIMEOUT;
    let task = tokio::task::spawn_blocking(move || {
        scan_disk(&PathBuf::from(path), deadline).map(|disk| RepositoryRead {
            truncated: disk.truncated,
            skipped_files: disk.skipped_files,
            complete: disk.complete,
            codex_config: disk.codex_config,
            built: build_candidates(disk.files),
        })
    });
    match tokio::time::timeout(SCAN_TIMEOUT + SCAN_GRACE, task).await {
        Ok(Ok(Some(read))) => Ok(read),
        Ok(Ok(None)) => Err(CoreError::Validation {
            field: "repositoryId",
            reason: "No se pudo leer la carpeta del repositorio. Comprueba que sigue en su \
                     sitio."
                .into(),
        }),
        // Sin respuesta a tiempo (o la tarea falló): nada leído, y se dice.
        _ => Ok(RepositoryRead {
            built: Vec::new(),
            truncated: false,
            skipped_files: 0,
            complete: false,
            codex_config: false,
        }),
    }
}

/// Lista los agentes definidos en el repositorio y qué pasaría al importarlos. No cambia nada
/// ni ejecuta nada del repositorio. Exige persona.
pub async fn scan_repository_agents(
    store: &Store,
    actor: &Actor,
    input: &ScanRepositoryAgentsInput,
) -> Result<RepositoryAgentScan, CoreError> {
    actor.require_human(HUMAN_ACTION)?;
    let read = read_repository(store, &input.project_id, &input.repository_id).await?;

    let mut conn = store.reader().acquire().await?;
    let mut candidates = Vec::with_capacity(read.built.len());
    for built in read.built {
        let mut candidate = built.candidate;
        if let Some(valid) = &built.valid
            && let Some(agent_id) = find_agent_id_by_name_key(&mut conn, valid.name_key()).await?
        {
            candidate.status = CandidateStatus::Exists { agent_id };
        }
        candidates.push(candidate);
    }
    Ok(RepositoryAgentScan {
        repository_id: input.repository_id.clone(),
        candidates,
        truncated: read.truncated,
        skipped_files: read.skipped_files,
        complete: read.complete,
        codex_config: read.codex_config,
    })
}
