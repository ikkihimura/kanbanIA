use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use ts_rs::TS;

use super::ensure_runnable;
use super::event::RunEvent;
use super::git_head::read_heads;
use super::run::{RunState, RunSummary, active_run_number, insert_event, require_run, validate_id};
use super::settings::validate_cost_limit;
use super::snapshot::{MAX_RUN_SUBAGENTS, SnapshotSources, build_snapshot};
use crate::error::CoreError;
use crate::features::projects::ensure_project_exists;
use crate::features::stories::{load_detail, load_story};
use crate::features::team::{Agent, load_agent};
use crate::platform::actor::Actor;
use crate::platform::idempotency::MutationKey;
use crate::platform::storage::Store;
use crate::platform::text::{contains_secret_like, has_invisible_formatting};

const OPERATION: &str = "runs.create";
/// Longitud máxima de la nota de la persona, en caracteres.
pub const MAX_NOTE_CHARS: usize = 4_000;

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CreateRunInput {
    /// Repítelo al reintentar el mismo envío.
    pub request_id: String,
    pub project_id: String,
    pub story_id: String,
    /// Agente del intento; por defecto, el asignado a la historia.
    #[ts(optional)]
    pub agent_id: Option<String>,
    /// Nota opcional para el agente (Markdown, hasta 4 000 caracteres), añadida a las
    /// instrucciones generadas.
    #[ts(optional)]
    pub note: Option<String>,
    /// Agentes del Equipo que el coordinador podrá usar como subagentes (HU-031): como mucho
    /// `MAX_RUN_SUBAGENTS`, sin repetir y distintos del agente del intento. Cada uno necesita
    /// rol o especialidad. Ausente = ninguno.
    #[serde(default)]
    #[ts(as = "Option<Vec<String>>", optional)]
    pub subagent_ids: Vec<String>,
    /// Tope de gasto del intento en millonésimas de dólar (HU-038): 0,01–1 000 USD
    /// (`MIN_COST_LIMIT_USD_MICROS`..=`MAX_COST_LIMIT_USD_MICROS`). Ausente o `null` = sin tope
    /// (la UI propone el de la configuración). Se fija al crear y no se puede cambiar después.
    #[serde(default)]
    #[ts(type = "number | null", optional)]
    pub cost_limit_usd_micros: Option<i64>,
}

/// Lo que identifica la operación para la idempotencia (sin el `requestId`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Payload<'a> {
    project_id: &'a str,
    story_id: &'a str,
    agent_id: Option<&'a str>,
    note: Option<&'a str>,
    // Vacía no se serializa: el hash de las peticiones anteriores a HU-031 no cambia.
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    subagent_ids: &'a [String],
    // Igual: sin tope no se serializa (el hash de las peticiones anteriores a HU-038 no cambia).
    #[serde(skip_serializing_if = "Option::is_none")]
    cost_limit_usd_micros: Option<i64>,
}

fn invalid_subagents(reason: String) -> CoreError {
    CoreError::Validation {
        field: "subagentIds",
        reason,
    }
}

/// Forma de la selección (sin leer la base): tope, ids con forma válida y sin repetidos.
fn validate_subagent_ids(ids: &[String]) -> Result<(), CoreError> {
    if ids.len() > MAX_RUN_SUBAGENTS {
        return Err(invalid_subagents(format!(
            "Elige como mucho {MAX_RUN_SUBAGENTS} subagentes para un intento."
        )));
    }
    for (i, id) in ids.iter().enumerate() {
        if validate_id("subagentIds", id).is_err() {
            return Err(invalid_subagents(
                "Uno de los subagentes elegidos no es válido.".into(),
            ));
        }
        if ids[..i].contains(id) {
            return Err(invalid_subagents(
                "Hay un subagente repetido: elige cada agente una sola vez.".into(),
            ));
        }
    }
    Ok(())
}

/// Carga los agentes elegidos como subagentes, en la transacción del intento: existen, ninguno
/// es el coordinador y cada uno tiene con qué describirlo.
async fn load_subagents(
    conn: &mut SqliteConnection,
    ids: &[String],
    coordinator: &Agent,
) -> Result<Vec<Agent>, CoreError> {
    let mut subagents = Vec::with_capacity(ids.len());
    for id in ids {
        if *id == coordinator.id {
            return Err(invalid_subagents(format!(
                "«{}» es el agente del intento (el coordinador): no puede ser también su \
                 subagente.",
                coordinator.name
            )));
        }
        let agent = load_agent(conn, id).await?.ok_or_else(|| {
            invalid_subagents("Uno de los subagentes elegidos ya no existe en el Equipo.".into())
        })?;
        // Sobre la descripción ya compuesta: un rol hecho solo de puntos también la deja vacía.
        if super::snapshot::subagent_description(&agent.role, &agent.specialty).is_empty() {
            return Err(invalid_subagents(format!(
                "«{}» necesita rol o especialidad para describirlo al coordinador.",
                agent.name
            )));
        }
        // El nombre y el rol no pasan por esta comprobación al guardarlos (HU-008) y aquí se
        // copian a la descripción que lee el coordinador.
        if has_invisible_formatting(&agent.name) || has_invisible_formatting(&agent.role) {
            return Err(invalid_subagents(format!(
                "El nombre o el rol del agente A-{} contiene caracteres de formato invisibles. \
                 Corrígelo en el Equipo.",
                agent.number
            )));
        }
        subagents.push(agent);
    }
    Ok(subagents)
}

/// Prepara un intento: crea el Run en `queued` con su instantánea inmutable y su primer
/// evento, en una transacción. Solo personas. Sin ejecutor (HU-018), se queda en cola hasta
/// cancelarse.
///
/// Se rechaza si no hay agente (ni indicado ni asignado) o no existe, si la historia no cumple
/// `ensure_runnable` (archivada, aceptada, bloqueada, prerequisitos o entrega pendientes,
/// reclamo vigente de otro agente) o si ya tiene un intento activo (`run_active`).
pub async fn create_run(
    store: &Store,
    actor: &Actor,
    input: &CreateRunInput,
) -> Result<RunSummary, CoreError> {
    actor.require_human("preparar un intento")?;
    let key = MutationKey::new(actor.receipt_key(), OPERATION, &input.request_id)?;
    let note = normalize_note(input.note.as_deref())?;
    validate_subagent_ids(&input.subagent_ids)?;
    validate_cost_limit("costLimitUsdMicros", input.cost_limit_usd_micros)?;
    let payload = Payload {
        project_id: &input.project_id,
        story_id: &input.story_id,
        agent_id: input.agent_id.as_deref(),
        note: note.as_deref(),
        subagent_ids: &input.subagent_ids,
        cost_limit_usd_micros: input.cost_limit_usd_micros,
    };
    // Un reintento devuelve el resultado original sin volver a leer el disco.
    if let Some(previous) = store.replay(&key, &payload).await? {
        return Ok(previous);
    }

    // HEAD de los repositorios: disco, antes de la transacción y fuera del runtime.
    let links: Vec<(String, String)> = {
        let mut conn = store.reader().acquire().await?;
        ensure_project_exists(&mut conn, &input.project_id).await?;
        sqlx::query_as("SELECT id, path FROM repository_links WHERE project_id = ?")
            .bind(&input.project_id)
            .fetch_all(&mut *conn)
            .await?
    };
    let paths: HashMap<String, String> = links.iter().cloned().collect();
    let heads: HashMap<_, _> = read_heads(links)
        .await
        .into_iter()
        .filter_map(|(id, head)| paths.get(&id).map(|path| (id, (path.clone(), head))))
        .collect();

    let (input, clock, frozen_note) = (input.clone(), store.clone(), note.clone());
    store
        .write_idempotent(&key, &payload, move |conn| {
            Box::pin(async move {
                let now = clock.now_ms();
                let story = load_story(conn, &input.project_id, &input.story_id)
                    .await?
                    .ok_or(CoreError::NotFound { entity: "Historia" })?;
                let agent_id = input
                    .agent_id
                    .clone()
                    .or_else(|| story.agent_id.clone())
                    .ok_or_else(|| CoreError::Validation {
                        field: "agentId",
                        reason: "Asigna un agente a la historia o elige uno para el intento."
                            .into(),
                    })?;
                let agent = load_agent(conn, &agent_id)
                    .await?
                    .ok_or(CoreError::NotFound { entity: "Agente" })?;
                ensure_runnable(conn, &story, &agent.id, now).await?;
                if let Some(number) = active_run_number(conn, &story.id).await? {
                    return Err(CoreError::RunActive { number });
                }

                let subagents = load_subagents(conn, &input.subagent_ids, &agent).await?;
                let detail = load_detail(conn, &input.project_id, &story.id)
                    .await?
                    .ok_or(CoreError::NotFound { entity: "Historia" })?;
                let snapshot = build_snapshot(
                    conn,
                    &SnapshotSources {
                        project_id: &input.project_id,
                        story: &detail,
                        agent: &agent,
                        subagents: &subagents,
                        note: frozen_note.as_deref(),
                        heads: &heads,
                        now_ms: now,
                    },
                )
                .await?;
                let frozen = snapshot.freeze()?;

                let number: i64 = sqlx::query_scalar(
                    "SELECT COALESCE(MAX(number), 0) + 1 FROM runs WHERE story_id = ?",
                )
                .bind(&story.id)
                .fetch_one(&mut *conn)
                .await?;
                let id = uuid::Uuid::now_v7().to_string();
                sqlx::query(
                    "INSERT INTO runs (id, project_id, story_id, number, agent_id, state, \
                     snapshot, snapshot_sha256, last_sequence, created_at_ms, updated_at_ms, \
                     cost_limit_usd_micros) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)",
                )
                .bind(&id)
                .bind(&input.project_id)
                .bind(&story.id)
                .bind(number)
                .bind(&agent.id)
                .bind(RunState::Queued.as_str())
                .bind(&frozen.json)
                .bind(&frozen.sha256)
                .bind(now)
                .bind(now)
                .bind(input.cost_limit_usd_micros)
                .execute(&mut *conn)
                .await?;
                let first = RunEvent::StateChanged {
                    to: RunState::Queued,
                    reason: None,
                };
                insert_event(conn, &id, 1, first.kind(), &first.to_payload()?, now).await?;

                require_run(conn, &input.project_id, &id).await
            })
        })
        .await
}

/// Nota de la persona: recortada, finales de línea `\n`, sin controles salvo saltos y
/// tabuladores, sin formato invisible y sin nada con forma de secreto. Vacía → `None`.
fn normalize_note(raw: Option<&str>) -> Result<Option<String>, CoreError> {
    let Some(note) = raw.map(|n| n.replace("\r\n", "\n")) else {
        return Ok(None);
    };
    let note = note.trim();
    if note.is_empty() {
        return Ok(None);
    }
    let fail = |reason: &str| {
        Err(CoreError::Validation {
            field: "note",
            reason: reason.to_owned(),
        })
    };
    if note.chars().count() > MAX_NOTE_CHARS {
        return fail("La nota admite como máximo 4 000 caracteres.");
    }
    if note
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        || has_invisible_formatting(note)
    {
        return fail("La nota contiene caracteres de control o de formato invisibles.");
    }
    if contains_secret_like(note) {
        return fail(
            "La nota contiene algo con forma de secreto (token, clave de API o clave privada). \
             Quítalo antes de preparar el intento.",
        );
    }
    Ok(Some(note.to_owned()))
}
