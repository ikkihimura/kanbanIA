//! Indicaciones al coordinador durante un intento (HU-048, migración 0022).
//!
//! Un intento con agente (ACP) es una sesión de varios turnos. Al terminar un turno, el
//! supervisor llama a [`await_instruction`] y el intento queda en `waiting_instruction` con el
//! adaptador vivo. Entonces una persona:
//!
//! - envía una indicación ([`send_run_instruction`]), que el supervisor entrega al agente con
//!   [`begin_turn`] (otro `session/prompt` en la misma sesión; el intento vuelve a `running`), o
//! - termina la sesión ([`end_run_session`]): una petición que el supervisor confirma cerrando
//!   el adaptador (`finish_run` con `RunOutcome::SessionEndedByPerson` → `completed`).
//!
//! Reglas (decisiones del propietario): solo personas; indicaciones de 1 a
//! [`MAX_INSTRUCTION_CHARS`] caracteres, sin secretos ni formato invisible; como mucho una sin
//! entregar; una sesión sin indicaciones se cierra sola (`run_settings.idle_minutes`); como
//! mucho [`MAX_RUN_TURNS`] turnos. El texto se guarda en `run_instructions` (solo adición) y los
//! eventos del intento llevan su número, huella y longitud, nunca el texto. Terminar la sesión
//! no acepta la historia ni la mueve. Nada de esto se expone a agentes.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;
use ts_rs::TS;

use super::approval::{ApprovalCloseCause, close_open_approvals, resume_if_none_pending};
use super::event::RunEvent;
use super::run::{RunState, RunSummary, append_event, require_run, require_run_any, validate_id};
use super::settings::load_settings;
use super::supervisor::{SupervisorToken, ensure_token};
use crate::error::CoreError;
use crate::platform::actor::Actor;
use crate::platform::clock::iso_from_ms;
use crate::platform::idempotency::MutationKey;
use crate::platform::storage::Store;
use crate::platform::text::{TextProblem, multiline_text_problem};

/// Caracteres de una indicación (decisión del propietario; también lo impone la base).
pub const MAX_INSTRUCTION_CHARS: usize = 4000;
/// Turnos de una sesión (decisión del propietario): al terminar el último, la sesión se cierra
/// en vez de esperar otra indicación.
pub const MAX_RUN_TURNS: i64 = 20;

const SEND_OPERATION: &str = "runs.send_instruction";
const END_OPERATION: &str = "runs.end_session";

/// Indicación de una persona al coordinador de un intento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunInstruction {
    pub id: String,
    pub run_id: String,
    /// «Indicación #n» dentro del intento.
    #[ts(type = "number")]
    pub number: i64,
    /// Texto de la persona (validado al enviarlo). La UI lo muestra como «tú».
    pub text: String,
    pub created_at: String,
    /// Cuándo la recibió el agente; `null` = aún sin entregar (o el intento terminó antes: ya
    /// no se entregará).
    pub delivered_at: Option<String>,
}

#[derive(sqlx::FromRow)]
struct InstructionRow {
    id: String,
    run_id: String,
    number: i64,
    text: String,
    created_at: String,
    delivered_at: Option<String>,
}

impl From<InstructionRow> for RunInstruction {
    fn from(row: InstructionRow) -> Self {
        Self {
            id: row.id,
            run_id: row.run_id,
            number: row.number,
            text: row.text,
            created_at: row.created_at,
            delivered_at: row.delivered_at,
        }
    }
}

macro_rules! select_instruction {
    ($tail:literal) => {
        concat!(
            "SELECT id, run_id, number, text, ",
            iso_from_ms!("created_at_ms"),
            " AS created_at, ",
            iso_from_ms!("delivered_at_ms"),
            " AS delivered_at FROM run_instructions ",
            $tail
        )
    };
}

/// Indicaciones de un intento, de la primera a la última.
pub(super) async fn instructions_of_run(
    conn: &mut SqliteConnection,
    run_id: &str,
) -> Result<Vec<RunInstruction>, CoreError> {
    let rows: Vec<InstructionRow> =
        sqlx::query_as(select_instruction!("WHERE run_id = ? ORDER BY number"))
            .bind(run_id)
            .fetch_all(&mut *conn)
            .await?;
    Ok(rows.into_iter().map(RunInstruction::from).collect())
}

async fn load_instruction(
    conn: &mut SqliteConnection,
    id: &str,
) -> Result<RunInstruction, CoreError> {
    let row: Option<InstructionRow> = sqlx::query_as(select_instruction!("WHERE id = ?"))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    row.map(RunInstruction::from).ok_or(CoreError::NotFound {
        entity: "Indicación",
    })
}

/// La indicación sin entregar del intento, si la hay (como mucho una: índice único parcial).
async fn pending_instruction(
    conn: &mut SqliteConnection,
    run_id: &str,
) -> Result<Option<RunInstruction>, CoreError> {
    let row: Option<InstructionRow> = sqlx::query_as(select_instruction!(
        "WHERE run_id = ? AND delivered_at_ms IS NULL"
    ))
    .bind(run_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(RunInstruction::from))
}

/// Indicaciones de un intento del proyecto (otro proyecto o inexistente → «no encontrado»),
/// de la primera a la última. Solo lectura y solo para la app: el host las une por número a
/// las líneas `user` de la salida para mostrar el texto completo en la conversación.
pub async fn list_run_instructions(
    store: &Store,
    project_id: &str,
    run_id: &str,
) -> Result<Vec<RunInstruction>, CoreError> {
    validate_id("runId", run_id)?;
    let mut conn = store.reader().acquire().await?;
    let run = require_run(&mut conn, project_id, run_id).await?;
    instructions_of_run(&mut conn, &run.id).await
}

/// Normaliza y valida el texto de una indicación: recorta los extremos, pasa `\r\n` y `\r` a
/// `\n`, y exige de 1 a [`MAX_INSTRUCTION_CHARS`] caracteres sin controles (salvo salto de línea
/// y tabulador), sin formato invisible y sin nada con forma de secreto. Error en `text`.
fn normalize_text(text: &str) -> Result<String, CoreError> {
    let invalid = |reason: &str| CoreError::Validation {
        field: "text",
        reason: reason.to_owned(),
    };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim();
    if text.is_empty() {
        return Err(invalid("Escribe la indicación para el agente."));
    }
    // Los adaptadores tratan un mensaje que empieza por «/» como una orden suya (`/clear`
    // reinicia la cuenta de gasto del SDK de Claude Code, y con ella el tope): no se envían.
    if text.starts_with('/') {
        return Err(invalid(
            "La indicación no puede empezar por «/»: el agente la tomaría como una orden suya. \
             Escríbela como una frase.",
        ));
    }
    if text.chars().count() > MAX_INSTRUCTION_CHARS {
        return Err(CoreError::Validation {
            field: "text",
            reason: format!("La indicación admite hasta {MAX_INSTRUCTION_CHARS} caracteres."),
        });
    }
    match multiline_text_problem(text) {
        Some(TextProblem::Control) => Err(invalid(
            "La indicación contiene caracteres de control: quítalos.",
        )),
        Some(TextProblem::Invisible) => Err(invalid(
            "La indicación contiene caracteres invisibles de formato: quítalos.",
        )),
        Some(TextProblem::SecretLike) => Err(invalid(
            "La indicación parece contener un secreto (token o clave): no se guarda ni se envía \
             al agente.",
        )),
        None => Ok(text.to_owned()),
    }
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Personas
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SendRunInstructionInput {
    /// Repítelo al reintentar el mismo envío.
    pub request_id: String,
    pub project_id: String,
    pub run_id: String,
    /// De 1 a 4 000 caracteres tras recortar; sin secretos ni formato invisible.
    pub text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SendPayload<'a> {
    project_id: &'a str,
    run_id: &'a str,
    text: &'a str,
}

/// Envía una indicación al coordinador de un intento que espera. Solo personas, con `requestId`
/// (reintentar devuelve el resultado original). Una transacción `BEGIN IMMEDIATE`: exige el
/// intento en `waiting_instruction`, sin petición de cancelación ni de fin de sesión y sin otra
/// indicación pendiente de entregar; si no → `instruction_closed` (nada cambia). Guarda el texto
/// en `run_instructions` y registra el evento `instruction_sent` (número, huella y longitud;
/// nunca el texto). Quien llama despierta al supervisor para que la entregue.
///
/// Errores: texto no válido → `validation` en `text`; intento de otro proyecto o inexistente →
/// `not_found`; un agente → `forbidden`.
pub async fn send_run_instruction(
    store: &Store,
    actor: &Actor,
    input: &SendRunInstructionInput,
) -> Result<RunInstruction, CoreError> {
    actor.require_human("enviar una indicación a un agente")?;
    validate_id("runId", &input.run_id)?;
    let text = normalize_text(&input.text)?;
    let key = MutationKey::new(actor.receipt_key(), SEND_OPERATION, &input.request_id)?;
    let payload = SendPayload {
        project_id: &input.project_id,
        run_id: &input.run_id,
        text: &text,
    };
    let (project_id, run_id, clock) = (
        input.project_id.clone(),
        input.run_id.clone(),
        store.clone(),
    );
    let stored_text = text.clone();
    store
        .write_idempotent(&key, &payload, move |conn| {
            Box::pin(async move {
                let now = clock.now_ms();
                let run = require_run(conn, &project_id, &run_id).await?;
                ensure_waiting(&run, false)?;
                if run.end_requested_at.is_some() {
                    return Err(CoreError::InstructionClosed {
                        reason: "Ya se pidió terminar la sesión: el agente no recibirá más \
                                 indicaciones en este intento.",
                    });
                }
                if pending_instruction(conn, &run.id).await?.is_some() {
                    return Err(CoreError::InstructionClosed {
                        reason: "Ya hay una indicación pendiente de entregar al agente: espera a \
                                 que la reciba.",
                    });
                }
                let number: i64 = sqlx::query_scalar(
                    "SELECT COALESCE(MAX(number), 0) + 1 FROM run_instructions WHERE run_id = ?",
                )
                .bind(&run.id)
                .fetch_one(&mut *conn)
                .await?;
                let id = uuid::Uuid::now_v7().to_string();
                let sha256 = sha256_hex(&stored_text);
                sqlx::query(
                    "INSERT INTO run_instructions (id, run_id, number, text, text_sha256, \
                     created_at_ms) VALUES (?, ?, ?, ?, ?, ?)",
                )
                .bind(&id)
                .bind(&run.id)
                .bind(number)
                .bind(&stored_text)
                .bind(&sha256)
                .bind(now)
                .execute(&mut *conn)
                .await?;
                append_event(
                    conn,
                    &run,
                    &RunEvent::InstructionSent {
                        number,
                        sha256,
                        chars: i64::try_from(stored_text.chars().count()).unwrap_or(i64::MAX),
                    },
                    now,
                )
                .await?;
                load_instruction(conn, &id).await
            })
        })
        .await
}

/// El intento espera una indicación y nadie pidió cancelarlo; si no → `instruction_closed`.
/// `ending` = lo pide «terminar la sesión» (cambia el mensaje).
fn ensure_waiting(run: &RunSummary, ending: bool) -> Result<(), CoreError> {
    if run.state != RunState::WaitingInstruction {
        return Err(CoreError::InstructionClosed {
            reason: match (ending, run.state.is_terminal()) {
                (_, true) => "El intento ya terminó: su sesión está cerrada.",
                (true, false) => {
                    "El intento no está esperando una indicación: para detenerlo ahora, cancélalo."
                }
                (false, false) => {
                    "El agente no está esperando una indicación ahora: espera a que termine su \
                     turno."
                }
            },
        });
    }
    if run.cancel_requested_at.is_some() {
        return Err(CoreError::InstructionClosed {
            reason: "El intento se está cancelando: su sesión se cierra.",
        });
    }
    Ok(())
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EndRunSessionInput {
    /// Repítelo al reintentar la misma petición.
    pub request_id: String,
    pub project_id: String,
    pub run_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EndPayload<'a> {
    project_id: &'a str,
    run_id: &'a str,
}

/// Termina la sesión de un intento que espera una indicación. Solo personas, con `requestId`.
/// Una transacción `BEGIN IMMEDIATE`: exige `waiting_instruction` sin petición de cancelación
/// (si no → `instruction_closed`) y registra una **petición de fin** (`endRequestedAt`, evento
/// `session_end_requested`); el intento sigue esperando hasta que el supervisor cierra el
/// adaptador y registra `completed` («La persona terminó la sesión.»). Pedirlo otra vez no
/// cambia nada. Una indicación que quedara sin entregar ya no se entrega. Nunca acepta la
/// historia ni la mueve de columna. Quien llama despierta al supervisor.
pub async fn end_run_session(
    store: &Store,
    actor: &Actor,
    input: &EndRunSessionInput,
) -> Result<RunSummary, CoreError> {
    actor.require_human("terminar la sesión de un agente")?;
    validate_id("runId", &input.run_id)?;
    let key = MutationKey::new(actor.receipt_key(), END_OPERATION, &input.request_id)?;
    let payload = EndPayload {
        project_id: &input.project_id,
        run_id: &input.run_id,
    };
    let (input, clock) = (input.clone(), store.clone());
    store
        .write_idempotent(&key, &payload, move |conn| {
            Box::pin(async move {
                let now = clock.now_ms();
                let run = require_run(conn, &input.project_id, &input.run_id).await?;
                ensure_waiting(&run, true)?;
                // La primera petición manda.
                if run.end_requested_at.is_none() {
                    sqlx::query("UPDATE runs SET end_requested_at_ms = ? WHERE id = ?")
                        .bind(now)
                        .bind(&run.id)
                        .execute(&mut *conn)
                        .await?;
                    append_event(conn, &run, &RunEvent::SessionEndRequested, now).await?;
                }
                require_run(conn, &input.project_id, &input.run_id).await
            })
        })
        .await
}

// ---------------------------------------------------------------------------------------------
// Supervisor
// ---------------------------------------------------------------------------------------------

/// Cómo terminó el turno que deja la sesión esperando.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEndKind {
    /// `stopReason: end_turn`.
    EndTurn,
    /// El agente detuvo el turno tras un permiso rechazado (Codex, HU-021).
    StoppedAfterRejection,
}

impl TurnEndKind {
    fn reason(self) -> &'static str {
        match self {
            Self::EndTurn => "El agente terminó su turno.",
            Self::StoppedAfterRejection => "El agente detuvo su turno tras un permiso rechazado.",
        }
    }
}

/// La sesión quedó esperando una indicación (ver [`TurnBoundary`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwaitingInstruction {
    pub run: RunSummary,
    /// Turno que acaba de terminar (1 = el de las instrucciones de la instantánea).
    pub turn: i64,
    /// Minutos sin indicaciones tras los que la sesión se cierra, según la configuración al
    /// empezar esta espera (informativo: [`close_idle_session`] usa la vigente al cerrar).
    pub idle_minutes: i64,
}

/// Resultado de [`await_instruction`]: qué pasa al terminar un turno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnBoundary {
    /// El intento pasó a `waiting_instruction`.
    Awaiting(AwaitingInstruction),
    /// Era el último turno admitido ([`MAX_RUN_TURNS`]): el intento sigue `running` (con su
    /// `turn_ended` registrado) y el supervisor cierra el adaptador y llama a `finish_run` con
    /// `RunOutcome::TurnLimitReached`.
    TurnLimit { run: RunSummary, turn: i64 },
}

/// El agente terminó un turno: `running → waiting_instruction`, en una transacción
/// `BEGIN IMMEDIATE`. Antes cierra como `cancelled` las peticiones de permiso pendientes y las
/// decididas sin entregar (igual que una transición terminal: ninguna decisión se aplica
/// después del turno) y, si el intento estaba en `waiting_approval`, lo devuelve a `running`.
/// Eventos: `turn_ended` con el número de turno y el cambio de estado con el motivo.
///
/// El último turno admitido ([`MAX_RUN_TURNS`]) no deja la sesión esperando: se cierran igual
/// las peticiones de permiso, se registra su `turn_ended` y devuelve
/// [`TurnBoundary::TurnLimit`] con el intento en `running`. El recuento de turnos es del núcleo
/// (indicaciones entregadas + 1): el supervisor no lleva el suyo.
///
/// Errores: intento inexistente → `not_found`; otro estado → `invalid_run_transition`.
pub async fn await_instruction(
    store: &Store,
    token: &SupervisorToken,
    run_id: &str,
    kind: TurnEndKind,
) -> Result<TurnBoundary, CoreError> {
    ensure_token(store, token)?;
    validate_id("runId", run_id)?;
    let (run_id, clock) = (run_id.to_owned(), store.clone());
    store
        .write(move |conn| {
            Box::pin(async move {
                let now = clock.now_ms();
                let run = require_run_any(conn, &run_id).await?;
                if !matches!(run.state, RunState::Running | RunState::WaitingApproval) {
                    return Err(CoreError::InvalidRunTransition {
                        from: run.state.label(),
                        to: RunState::WaitingInstruction.label(),
                    });
                }
                let turn = run.turn;
                close_open_approvals(conn, &run.id, ApprovalCloseCause::TurnEnded, now).await?;
                resume_if_none_pending(conn, &run.id, now).await?;
                let run = require_run_any(conn, &run.id).await?;
                // Repetir la llamada tras el último turno no añade otro `turn_ended`.
                let already: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM run_events WHERE run_id = ? \
                     AND kind = 'turn_ended' AND json_extract(payload, '$.turn') = ?)",
                )
                .bind(&run.id)
                .bind(turn)
                .fetch_one(&mut *conn)
                .await?;
                if !already {
                    append_event(conn, &run, &RunEvent::TurnEnded { turn }, now).await?;
                }
                let run = require_run_any(conn, &run.id).await?;
                if turn >= MAX_RUN_TURNS {
                    return Ok(TurnBoundary::TurnLimit { run, turn });
                }
                append_event(
                    conn,
                    &run,
                    &RunEvent::StateChanged {
                        to: RunState::WaitingInstruction,
                        reason: Some(kind.reason().to_owned()),
                    },
                    now,
                )
                .await?;
                let idle_minutes = load_settings(conn).await?.idle_minutes;
                Ok(TurnBoundary::Awaiting(AwaitingInstruction {
                    run: require_run_any(conn, &run.id).await?,
                    turn,
                    idle_minutes,
                }))
            })
        })
        .await
}

/// Qué hacer con una sesión que espera (ver [`next_instruction`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionStep {
    /// Hay una indicación sin entregar: llama a [`begin_turn`] con su id.
    Instruction { instruction_id: String },
    /// Una persona pidió terminar la sesión: cierra el adaptador y llama a `finish_run` con
    /// `RunOutcome::SessionEndedByPerson`.
    EndRequested,
    /// Nada todavía: sigue esperando. `idle_remaining_ms` = lo que falta, según el reloj del
    /// núcleo y la configuración vigente, para que la sesión se pueda cerrar por inactividad
    /// (≤ 0 = ya se puede: llama a [`close_idle_session`]).
    Waiting { idle_remaining_ms: i64 },
    /// El intento ya no espera una indicación (terminó o cambió por otra vía) o tiene una
    /// petición de cancelación: no hay nada que entregar.
    Closed,
}

/// Siguiente paso de una sesión que espera una indicación (solo lectura). La petición de fin
/// tiene prioridad sobre una indicación pendiente (que ya no se entrega). No reserva nada:
/// [`begin_turn`] lo vuelve a comprobar en su transacción.
pub async fn next_instruction(
    store: &Store,
    token: &SupervisorToken,
    run_id: &str,
) -> Result<SessionStep, CoreError> {
    ensure_token(store, token)?;
    validate_id("runId", run_id)?;
    let mut conn = store.reader().acquire().await?;
    let run = require_run_any(&mut conn, run_id).await?;
    if run.state != RunState::WaitingInstruction || run.cancel_requested_at.is_some() {
        return Ok(SessionStep::Closed);
    }
    if run.end_requested_at.is_some() {
        return Ok(SessionStep::EndRequested);
    }
    if let Some(instruction) = pending_instruction(&mut conn, &run.id).await? {
        return Ok(SessionStep::Instruction {
            instruction_id: instruction.id,
        });
    }
    let idle_remaining_ms = idle_remaining_ms(&mut conn, &run.id, store.now_ms()).await?;
    Ok(SessionStep::Waiting { idle_remaining_ms })
}

/// Milisegundos que faltan para que la espera del intento cumpla los minutos de inactividad de
/// la configuración vigente, y esos minutos. Sin hora de espera (no debería pasar en
/// `waiting_instruction`), cuenta desde `now`.
async fn idle_remaining(
    conn: &mut SqliteConnection,
    run_id: &str,
    now: i64,
) -> Result<(i64, i64), CoreError> {
    let idle_minutes = load_settings(conn).await?.idle_minutes;
    let since: Option<i64> =
        sqlx::query_scalar("SELECT waiting_instruction_since_ms FROM runs WHERE id = ?")
            .bind(run_id)
            .fetch_one(&mut *conn)
            .await?;
    let waited = now - since.unwrap_or(now);
    Ok((idle_minutes * 60_000 - waited, idle_minutes))
}

async fn idle_remaining_ms(
    conn: &mut SqliteConnection,
    run_id: &str,
    now: i64,
) -> Result<i64, CoreError> {
    Ok(idle_remaining(conn, run_id, now).await?.0)
}

/// Resultado de [`close_idle_session`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdleClose {
    /// La sesión se cerró: el intento está `completed` («Sesión cerrada tras N min sin
    /// indicaciones.», con los minutos de la configuración que se comprobó).
    Closed(Box<RunSummary>),
    /// Aún no ha pasado el tiempo de inactividad según el reloj del núcleo: sigue esperando.
    NotYet { idle_remaining_ms: i64 },
    /// Hay algo que atender antes (una indicación sin entregar, una petición de fin o de
    /// cancelación) o el intento ya no espera: no se cierra por inactividad.
    Pending,
}

/// Cierra por inactividad una sesión que espera, en una transacción `BEGIN IMMEDIATE` que lo
/// comprueba todo con el reloj del núcleo: el intento está en `waiting_instruction`, sin
/// indicación pendiente de entregar ni petición de fin o de cancelación (una indicación que
/// llegó justo antes gana), y han pasado al menos los `idle_minutes` de la configuración
/// vigente desde `waiting_instruction_since_ms`. Solo entonces → `completed`. El supervisor no
/// decide con su propio reloj: pregunta ([`next_instruction`]) y cierra aquí.
///
/// Errores: token de otro almacén → `forbidden`; intento inexistente → `not_found`.
pub async fn close_idle_session(
    store: &Store,
    token: &SupervisorToken,
    run_id: &str,
) -> Result<IdleClose, CoreError> {
    ensure_token(store, token)?;
    validate_id("runId", run_id)?;
    let (run_id, clock) = (run_id.to_owned(), store.clone());
    store
        .write(move |conn| {
            Box::pin(async move {
                let now = clock.now_ms();
                let run = require_run_any(conn, &run_id).await?;
                if run.state != RunState::WaitingInstruction
                    || run.cancel_requested_at.is_some()
                    || run.end_requested_at.is_some()
                    || pending_instruction(conn, &run.id).await?.is_some()
                {
                    return Ok(IdleClose::Pending);
                }
                let (idle_remaining_ms, idle_minutes) = idle_remaining(conn, &run.id, now).await?;
                if idle_remaining_ms > 0 {
                    return Ok(IdleClose::NotYet { idle_remaining_ms });
                }
                append_event(
                    conn,
                    &run,
                    &RunEvent::StateChanged {
                        to: RunState::Completed,
                        reason: Some(format!(
                            "Sesión cerrada tras {idle_minutes} min sin indicaciones."
                        )),
                    },
                    now,
                )
                .await?;
                Ok(IdleClose::Closed(Box::new(
                    require_run_any(conn, &run.id).await?,
                )))
            })
        })
        .await
}

/// Indicación entregada: lo que el supervisor envía al agente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveredInstruction {
    pub run: RunSummary,
    pub number: i64,
    /// Turno que empieza con ella.
    pub turn: i64,
    /// Texto completo (el único contenido del `session/prompt`).
    pub text: String,
}

/// Resultado de [`begin_turn`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnStart {
    /// Marcada como entregada y el intento en `running`: envíala al agente.
    Deliver(Box<DeliveredInstruction>),
    /// El coste registrado ya alcanzó el tope de gasto del intento: no se entrega. El supervisor
    /// cierra el adaptador y llama a `finish_run` con `RunOutcome::CostLimitReached`.
    CostLimitReached,
    /// Ya no se puede entregar: el intento no espera, se pidió cancelarlo o terminar la sesión,
    /// o la indicación ya se entregó. Nada cambió.
    Closed,
}

/// Entrega una indicación: marca `delivered_at_ms` y `waiting_instruction → running` en la
/// **misma** transacción `BEGIN IMMEDIATE` (eventos `instruction_delivered` y el cambio de
/// estado). Una cancelación o una petición de fin anteriores a esta transacción ganan: no se
/// entrega (`Closed`). Con el coste registrado ≥ tope de gasto, tampoco (`CostLimitReached`).
///
/// Errores: token de otro almacén → `forbidden`; intento o indicación inexistentes →
/// `not_found`; indicación de otro intento → `validation`.
pub async fn begin_turn(
    store: &Store,
    token: &SupervisorToken,
    run_id: &str,
    instruction_id: &str,
) -> Result<TurnStart, CoreError> {
    ensure_token(store, token)?;
    validate_id("runId", run_id)?;
    validate_id("instructionId", instruction_id)?;
    let (run_id, instruction_id, clock) =
        (run_id.to_owned(), instruction_id.to_owned(), store.clone());
    store
        .write(move |conn| {
            Box::pin(async move {
                let now = clock.now_ms();
                let run = require_run_any(conn, &run_id).await?;
                let instruction = load_instruction(conn, &instruction_id).await?;
                if instruction.run_id != run.id {
                    return Err(CoreError::Validation {
                        field: "instructionId",
                        reason: "La indicación no es de este intento.".into(),
                    });
                }
                if run.state != RunState::WaitingInstruction
                    || run.cancel_requested_at.is_some()
                    || run.end_requested_at.is_some()
                    || instruction.delivered_at.is_some()
                {
                    return Ok(TurnStart::Closed);
                }
                // El tope vale para la suma de los turnos (el coste es un total acumulado).
                if let (Some(limit), Some(cost)) =
                    (run.cost_limit_usd_micros, run.usage.cost_usd_micros)
                    && cost >= limit
                {
                    return Ok(TurnStart::CostLimitReached);
                }
                sqlx::query(
                    "UPDATE run_instructions SET delivered_at_ms = ? \
                     WHERE id = ? AND delivered_at_ms IS NULL",
                )
                .bind(now)
                .bind(&instruction.id)
                .execute(&mut *conn)
                .await?;
                let turn = run.turn + 1;
                append_event(
                    conn,
                    &run,
                    &RunEvent::InstructionDelivered {
                        number: instruction.number,
                        turn,
                    },
                    now,
                )
                .await?;
                let run = require_run_any(conn, &run.id).await?;
                append_event(
                    conn,
                    &run,
                    &RunEvent::StateChanged {
                        to: RunState::Running,
                        reason: None,
                    },
                    now,
                )
                .await?;
                Ok(TurnStart::Deliver(Box::new(DeliveredInstruction {
                    run: require_run_any(conn, &run.id).await?,
                    number: instruction.number,
                    turn,
                    text: instruction.text,
                })))
            })
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::{MAX_INSTRUCTION_CHARS, normalize_text};
    use crate::error::CoreError;

    fn rejected(text: &str) -> bool {
        matches!(
            normalize_text(text),
            Err(CoreError::Validation { field: "text", .. })
        )
    }

    #[test]
    fn text_is_trimmed_and_line_endings_normalized() {
        assert_eq!(
            normalize_text("  Añade pruebas.\r\n\tY documenta.\r \n").ok(),
            Some("Añade pruebas.\n\tY documenta.".to_owned())
        );
        let longest = "a".repeat(MAX_INSTRUCTION_CHARS);
        assert_eq!(normalize_text(&longest).ok(), Some(longest));
    }

    #[test]
    fn empty_long_control_invisible_and_secret_texts_are_rejected() {
        assert!(rejected(""));
        assert!(rejected(" \r\n\t "));
        // Órdenes del adaptador (también tras espacios: el texto se recorta antes).
        assert!(rejected("/clear"));
        assert!(rejected("  /compact ahora"));
        assert!(!rejected("revisa src/app y docs/"));
        assert!(rejected(&"a".repeat(MAX_INSTRUCTION_CHARS + 1)));
        assert!(rejected("campana\u{7}"));
        assert!(rejected("escape\u{1b}[31m"));
        assert!(rejected("oculto\u{202e}"));
        assert!(rejected("ancho\u{200b}cero"));
        assert!(rejected(
            "usa ghp_0123456789abcdefghijklmnopqrstuvwxyzAB para subirlo"
        ));
    }
}
