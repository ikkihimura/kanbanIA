use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::create::{
    NewRun, NoteText, insert_frozen_run, normalize_note, read_project_heads, validate_run_choices,
};
use super::run::{RunSummary, require_run, validate_id};
use super::start::{RunExecutor, insert_start_request};
use crate::error::CoreError;
use crate::platform::actor::Actor;
use crate::platform::idempotency::MutationKey;
use crate::platform::storage::Store;

const OPERATION: &str = "runs.start_new";

/// Crear e iniciar un intento en un paso con la indicación de la persona (HU-049): los campos
/// de `CreateRunInput` (con `instruction` obligatoria en lugar de `note`) más los de
/// `StartRunInput` (sin `runId`).
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StartNewRunInput {
    /// Repítelo al reintentar el mismo envío.
    pub request_id: String,
    pub project_id: String,
    pub story_id: String,
    /// Agente del intento; por defecto, el asignado a la historia.
    #[ts(optional)]
    pub agent_id: Option<String>,
    /// Indicación de la persona para el coordinador (Markdown, 1–4 000 caracteres). Se congela
    /// en la instantánea como «Nota de la persona», junto a las instrucciones de la historia.
    pub instruction: String,
    /// Agentes del Equipo que el coordinador podrá usar como subagentes (HU-031). Ausente =
    /// ninguno.
    #[serde(default)]
    #[ts(as = "Option<Vec<String>>", optional)]
    pub subagent_ids: Vec<String>,
    /// Tope de gasto del intento en millonésimas de dólar (HU-038). Ausente o `null` = sin tope
    /// (obligatorio con `claudeApiKey`).
    #[serde(default)]
    #[ts(type = "number | null", optional)]
    pub cost_limit_usd_micros: Option<i64>,
    /// Repositorio de la instantánea donde crear el worktree. Obligatorio si hay varios con
    /// commit; si solo hay uno, se usa ese.
    #[ts(optional)]
    pub repository_id: Option<String>,
    pub executor: RunExecutor,
}

/// Lo que identifica la operación para la idempotencia (sin el `requestId`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Payload<'a> {
    project_id: &'a str,
    story_id: &'a str,
    agent_id: Option<&'a str>,
    instruction: &'a str,
    subagent_ids: &'a [String],
    cost_limit_usd_micros: Option<i64>,
    repository_id: Option<&'a str>,
    executor: RunExecutor,
}

const INSTRUCTION_TEXT: NoteText = NoteText {
    field: "instruction",
    too_long: "La indicación admite como máximo 4 000 caracteres.",
    invisible: "La indicación contiene caracteres de control o de formato invisibles.",
    secret: "La indicación contiene algo con forma de secreto (token, clave de API o clave \
             privada). Quítalo antes de iniciar el intento.",
};

/// Crea un intento con la indicación de la persona y pide su inicio en una sola transacción
/// (HU-049): si algo del inicio falla, no queda ningún intento en cola. Solo personas, con
/// `requestId` (reintentar devuelve el resultado original sin volver a leer el disco).
///
/// Mismas precondiciones y errores que `create_run` seguido de `start_run`: agente, historia
/// ejecutable (`ensure_runnable`), `run_active`, subagentes (`subagentIds`), tope
/// (`costLimitUsdMicros`), adaptador, tope obligatorio con clave de API y modelo local
/// (`executor`), repositorio de la instantánea elegido y vinculado (`repositoryId`). La
/// indicación vacía o no válida → `validation` en `instruction`. El intento queda `queued` con
/// `startRequestedAt` hasta que el supervisor lo despache.
pub async fn start_new_run(
    store: &Store,
    actor: &Actor,
    input: &StartNewRunInput,
) -> Result<RunSummary, CoreError> {
    actor.require_human("iniciar un intento")?;
    let key = MutationKey::new(actor.receipt_key(), OPERATION, &input.request_id)?;
    let instruction =
        normalize_note(Some(&input.instruction), &INSTRUCTION_TEXT)?.ok_or_else(|| {
            CoreError::Validation {
                field: "instruction",
                reason: "Escribe la indicación para el agente.".into(),
            }
        })?;
    validate_run_choices(&input.subagent_ids, input.cost_limit_usd_micros)?;
    if let Some(repository_id) = &input.repository_id {
        validate_id("repositoryId", repository_id)?;
    }
    let payload = Payload {
        project_id: &input.project_id,
        story_id: &input.story_id,
        agent_id: input.agent_id.as_deref(),
        instruction: &instruction,
        subagent_ids: &input.subagent_ids,
        cost_limit_usd_micros: input.cost_limit_usd_micros,
        repository_id: input.repository_id.as_deref(),
        executor: input.executor,
    };
    // Un reintento devuelve el resultado original sin volver a leer el disco.
    if let Some(previous) = store.replay(&key, &payload).await? {
        return Ok(previous);
    }

    let heads = read_project_heads(store, &input.project_id).await?;
    let (input, clock, frozen) = (input.clone(), store.clone(), instruction.clone());
    store
        .write_idempotent(&key, &payload, move |conn| {
            Box::pin(async move {
                let now = clock.now_ms();
                let id = insert_frozen_run(
                    conn,
                    &NewRun {
                        project_id: &input.project_id,
                        story_id: &input.story_id,
                        agent_id: input.agent_id.as_deref(),
                        subagent_ids: &input.subagent_ids,
                        note: Some(&frozen),
                        cost_limit_usd_micros: input.cost_limit_usd_micros,
                        heads: &heads,
                    },
                    now,
                )
                .await?;
                let run = require_run(conn, &input.project_id, &id).await?;
                insert_start_request(
                    conn,
                    &run,
                    input.repository_id.as_deref(),
                    input.executor,
                    now,
                )
                .await?;
                require_run(conn, &input.project_id, &id).await
            })
        })
        .await
}
