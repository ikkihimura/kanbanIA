use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use ts_rs::TS;

use crate::error::CoreError;
use crate::features::agent_work::pending_delivery;
use crate::features::runs::{RunState, RunUsage, waiting_approval};
use crate::platform::clock::iso_from_ms;
use crate::platform::storage::Store;

/// Intentos en marcha que se devuelven por planta; si hay más, `runsTruncated`.
pub const MAX_FLOOR_RUNS: usize = 12;

/// El edificio: una planta por proyecto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BuildingOverview {
    /// Primero las plantas con intentos en marcha, después por actividad más reciente (las
    /// que no tienen, al final) y por nombre.
    pub floors: Vec<BuildingFloor>,
}

/// Una planta: un proyecto y lo que ocurre en él ahora.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BuildingFloor {
    pub project_id: String,
    pub project_name: String,
    /// Intentos en marcha (`preparing`, `running`, `waiting_approval`, `waiting_instruction`) de historias sin
    /// archivar ni aceptar, del más reciente al más antiguo; como mucho [`MAX_FLOOR_RUNS`].
    pub runs: Vec<FloorRun>,
    /// Hay más intentos en marcha que los devueltos en `runs`.
    pub runs_truncated: bool,
    /// Intentos que esperan una decisión de una persona (misma regla que
    /// `runs::list_waiting_approvals`). Cuenta todos, también los que no caben en `runs`.
    #[ts(type = "number")]
    pub waiting_approvals: i64,
    /// Historias sin archivar ni aceptar con una entrega pendiente de revisar.
    #[ts(type = "number")]
    pub pending_deliveries: i64,
    /// Último cambio de un intento del proyecto (de historias sin archivar); `null` si no
    /// tiene intentos. Solo sirve para ordenar plantas: no dice que alguien trabaje ahora.
    pub last_activity_at: Option<String>,
}

/// Un intento en marcha de la planta.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FloorRun {
    pub run_id: String,
    #[ts(type = "number")]
    pub run_number: i64,
    pub state: RunState,
    pub story_id: String,
    #[ts(type = "number")]
    pub story_number: i64,
    pub story_title: String,
    /// Agente del intento (el coordinador), con su número y nombre actuales.
    pub agent_id: String,
    #[ts(type = "number")]
    pub agent_number: i64,
    pub agent_name: String,
    /// Este intento tiene una petición de permiso pendiente sin caducar.
    pub waiting_approval: bool,
    /// Una persona pidió cancelarlo (o se archivó o aceptó su historia) y el supervisor aún no
    /// ha detenido el proceso: sigue en marcha, pero «cancelando».
    pub cancel_requested: bool,
    /// El agente terminó su turno y la sesión espera una indicación de la persona (HU-048;
    /// `state` es entonces `waiting_instruction`). Sigue ocupando un hueco de concurrencia.
    #[serde(default)]
    pub waiting_instruction: bool,
    /// Uso y coste informados hasta ahora (HU-038): totales acumulados del intento, `null` lo
    /// que el agente no ha informado (nunca 0). El coste es la estimación del agente.
    #[serde(default)]
    pub usage: RunUsage,
    /// Tope de gasto del intento en millonésimas de dólar (HU-038); `null` = sin tope.
    #[serde(default)]
    #[ts(type = "number | null")]
    pub cost_limit_usd_micros: Option<i64>,
    /// Agentes del Equipo que figuran trabajando ahora como subagentes de este intento, según
    /// lo que reporta el agente (HU-030/031). El núcleo lo deja vacío: lo rellena el host con
    /// la foto de participantes del intento. Nunca incluye identidades no asociadas.
    #[serde(default)]
    pub working_subagent_ids: Vec<String>,
    /// Subagentes genéricos (no asociados a un agente del Equipo) que figuran trabajando
    /// ahora. Lo rellena el host; el núcleo lo deja en 0.
    #[serde(default)]
    pub working_generic_subagents: u32,
}

/// Intento «en marcha» sobre los alias `r` (runs) y `s` (su historia): con proceso (ni en cola
/// ni terminado) y de una historia sin archivar ni aceptar. Archivar o aceptar solo registran
/// una petición de cancelación que el supervisor confirma después: hasta entonces el intento
/// sigue `running`, y aquí ya no se muestra.
///
/// La lista con `queued` seguida de `<> 'queued'` es deliberada: repite el predicado del
/// índice parcial `runs_one_active_per_story`, y así SQLite puede recorrer solo los intentos
/// activos en vez de toda la tabla (que no se purga nunca).
macro_rules! run_in_progress {
    () => {
        "(r.state IN ('queued', 'preparing', 'running', 'waiting_approval') \
          AND r.state <> 'queued' AND s.archived_at IS NULL AND s.accepted_at IS NULL)"
    };
}

#[derive(sqlx::FromRow)]
struct FloorRow {
    project_id: String,
    project_name: String,
    running: i64,
    waiting_approvals: i64,
    pending_deliveries: i64,
    last_activity_at: Option<String>,
}

#[derive(sqlx::FromRow)]
struct FloorRunRow {
    project_id: String,
    run_id: String,
    run_number: i64,
    state: String,
    story_id: String,
    story_number: i64,
    story_title: String,
    agent_id: String,
    agent_number: i64,
    agent_name: String,
    waiting_approval: bool,
    cancel_requested: bool,
    waiting_instruction: bool,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    cost_usd_micros: Option<i64>,
    cached_input_tokens: Option<i64>,
    cost_limit_usd_micros: Option<i64>,
}

/// El edificio completo: todos los proyectos, con sus intentos en marcha y lo que espera a
/// una persona. Solo lectura y solo para la app (cruza proyectos: nunca para agentes).
///
/// Dos sentencias en una transacción de lectura (las plantas y sus intentos son coherentes
/// entre sí), sea cual sea el número de proyectos: nunca una consulta por proyecto.
pub async fn get_building(store: &Store) -> Result<BuildingOverview, CoreError> {
    let now = store.now_ms();
    let mut tx = store.reader().begin().await?;
    let overview = load(&mut tx, now).await;
    tx.rollback().await.ok();
    overview
}

async fn load(conn: &mut SqliteConnection, now: i64) -> Result<BuildingOverview, CoreError> {
    // 1) Una fila por proyecto, ya ordenada. El alias del proyecto es `pj` porque las reglas
    //    compartidas usan `p` (peticiones), `r` (intentos) y `s` (historias).
    let floors: Vec<FloorRow> = sqlx::query_as(concat!(
        "SELECT pj.id AS project_id, pj.name AS project_name, \
           (SELECT COUNT(*) FROM runs r JOIN stories s ON s.id = r.story_id \
            WHERE r.project_id = pj.id AND ",
        run_in_progress!(),
        ") AS running, \
           (SELECT COUNT(DISTINCT r.id) FROM run_approvals p JOIN runs r ON r.id = p.run_id \
            WHERE r.project_id = pj.id AND ",
        waiting_approval!(),
        ") AS waiting_approvals, \
           (SELECT COUNT(*) FROM stories s \
            WHERE s.project_id = pj.id AND s.archived_at IS NULL AND s.accepted_at IS NULL AND ",
        pending_delivery!(),
        ") AS pending_deliveries, ",
        // Solo con el índice `runs_by_project_activity` (migración 0019): sin tocar las filas.
        iso_from_ms!("(SELECT MAX(r.updated_at_ms) FROM runs r WHERE r.project_id = pj.id)"),
        " AS last_activity_at, \
           (SELECT MAX(r.created_at_ms) FROM runs r JOIN stories s ON s.id = r.story_id \
            WHERE r.project_id = pj.id AND ",
        run_in_progress!(),
        ") AS newest_running \
         FROM projects pj \
         ORDER BY running = 0, newest_running DESC, \
                  CASE WHEN running = 0 THEN last_activity_at IS NULL END, \
                  CASE WHEN running = 0 THEN last_activity_at END DESC, \
                  pj.name COLLATE NOCASE, pj.id"
    ))
    .bind(now)
    .fetch_all(&mut *conn)
    .await?;

    // 2) Los intentos en marcha de todos los proyectos, numerados dentro de cada uno y
    //    recortados al tope por planta. Por creación (no por último cambio): el orden de una
    //    planta no baila mientras sus intentos avanzan.
    let rows: Vec<FloorRunRow> = sqlx::query_as(concat!(
        "SELECT project_id, run_id, run_number, state, story_id, story_number, story_title, \
                agent_id, agent_number, agent_name, waiting_approval, cancel_requested, \
                waiting_instruction, input_tokens, output_tokens, cost_usd_micros, cached_input_tokens, \
                cost_limit_usd_micros \
         FROM (SELECT r.project_id, r.id AS run_id, r.number AS run_number, r.state, \
                      r.story_id, s.number AS story_number, s.title AS story_title, \
                      r.agent_id, a.number AS agent_number, a.name AS agent_name, \
                      EXISTS (SELECT 1 FROM run_approvals p WHERE p.run_id = r.id AND ",
        waiting_approval!(),
        ") AS waiting_approval, \
                      r.cancel_requested_at_ms IS NOT NULL AS cancel_requested, \
                      r.waiting_instruction_since_ms IS NOT NULL AS waiting_instruction, \
                      r.input_tokens, r.output_tokens, r.cost_usd_micros, \
                      r.cached_input_tokens, r.cost_limit_usd_micros, \
                      ROW_NUMBER() OVER (PARTITION BY r.project_id \
                                         ORDER BY r.created_at_ms DESC, r.id DESC) AS place \
               FROM runs r \
               JOIN stories s ON s.id = r.story_id \
               JOIN agents a ON a.id = r.agent_id \
               WHERE ",
        run_in_progress!(),
        ") WHERE place <= ? ORDER BY project_id, place"
    ))
    .bind(now)
    .bind(i64::try_from(MAX_FLOOR_RUNS).unwrap_or(i64::MAX))
    .fetch_all(&mut *conn)
    .await?;

    let mut runs_by_project: HashMap<String, Vec<FloorRun>> = HashMap::new();
    for row in rows {
        runs_by_project
            .entry(row.project_id)
            .or_default()
            .push(FloorRun {
                state: RunState::from_stored(&row.state, row.waiting_instruction)?,
                run_id: row.run_id,
                run_number: row.run_number,
                story_id: row.story_id,
                story_number: row.story_number,
                story_title: row.story_title,
                agent_id: row.agent_id,
                agent_number: row.agent_number,
                agent_name: row.agent_name,
                waiting_approval: row.waiting_approval,
                cancel_requested: row.cancel_requested,
                waiting_instruction: row.waiting_instruction,
                usage: RunUsage {
                    input_tokens: row.input_tokens,
                    output_tokens: row.output_tokens,
                    cost_usd_micros: row.cost_usd_micros,
                    cached_input_tokens: row.cached_input_tokens,
                },
                cost_limit_usd_micros: row.cost_limit_usd_micros,
                working_subagent_ids: Vec::new(),
                working_generic_subagents: 0,
            });
    }

    let floors = floors
        .into_iter()
        .map(|floor| {
            let runs = runs_by_project
                .remove(&floor.project_id)
                .unwrap_or_default();
            BuildingFloor {
                runs_truncated: usize::try_from(floor.running).unwrap_or(usize::MAX) > runs.len(),
                project_id: floor.project_id,
                project_name: floor.project_name,
                runs,
                waiting_approvals: floor.waiting_approvals,
                pending_deliveries: floor.pending_deliveries,
                last_activity_at: floor.last_activity_at,
            }
        })
        .collect();
    Ok(BuildingOverview { floors })
}
