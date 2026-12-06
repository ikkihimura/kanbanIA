//! Indicaciones al coordinador durante un intento (HU-048): máquina de estados de la sesión de
//! varios turnos, validaciones, idempotencia, cierre de la sesión y lo que la rodea (cancelar,
//! aceptar, archivar, restaurar, aprobaciones, tope de gasto). SQLite temporal real y reloj
//! controlado; el supervisor lo hace la prueba con su `SupervisorToken`.

// Crate de pruebas: un fallo de preparación debe abortar la prueba.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kanbania_core::error::{CoreError, ErrorCode};
use kanbania_core::features::building::get_building;
use kanbania_core::features::columns::{Column, ColumnCategory, list_columns};
use kanbania_core::features::projects::{CreateProjectInput, Project, create_project};
use kanbania_core::features::relations::{SetStoryAgentInput, set_story_agent};
use kanbania_core::features::repositories::{LinkRepositoryInput, link_repository};
use kanbania_core::features::review::{AcceptStoryInput, accept_story};
use kanbania_core::features::runs::{
    ApprovalAsk, ApprovalDecision, ApprovalState, AwaitingInstruction, CancelRunInput,
    CostLimitChange, CreateRunInput, DecideApprovalInput, DispatchOutcome, EndRunSessionInput,
    IdleClose, InterruptCause, MAX_INSTRUCTION_CHARS, MAX_RUN_TURNS, RecordRunEventInput,
    RunDetail, RunEvent, RunExecutor, RunFailure, RunInstruction, RunOutcome, RunState, RunSummary,
    RunUsage, SendRunInstructionInput, SessionStep, StartRunInput, SupervisorToken, TestScenario,
    TextChange, TurnBoundary, TurnEndKind, TurnStart, UpdateRunSettingsInput, await_instruction,
    begin_dispatch, begin_turn, cancel_run, close_idle_session, create_run, decide_approval,
    end_run_session, finish_run, get_run, get_run_settings, interrupt_unverifiable_runs,
    list_run_instructions, list_story_runs, mark_running, next_instruction, pending_cancellations,
    record_run_event, record_worktree, request_approval, send_run_instruction, start_run,
    update_run_settings,
};
use kanbania_core::features::stories::{
    ArchiveStoryInput, CreateStoryInput, CriterionDraft, Priority, StorySummary, UpdateStoryInput,
    archive_story, create_story, get_story, update_story,
};
use kanbania_core::features::team::{
    Agent, AgentFields, AvatarSpec, Capability, CreateAgentInput, create_agent,
};
use kanbania_core::platform::actor::Actor;
use kanbania_core::platform::clock::ManualClock;
use kanbania_core::platform::storage::{BackupKind, Store, backup_path, restore_backup};

const UI: &str = "ui";
const START_MS: i64 = 1_794_744_000_000;
const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn rid() -> String {
    uuid::Uuid::now_v7().to_string()
}

fn code<T: std::fmt::Debug>(result: Result<T, CoreError>) -> ErrorCode {
    result.unwrap_err().code()
}

fn field<T: std::fmt::Debug>(result: Result<T, CoreError>) -> String {
    result
        .unwrap_err()
        .to_payload(None)
        .field
        .unwrap_or_default()
}

/// Repositorio falso: solo los archivos de `.git` que lee el núcleo para el HEAD.
fn git_repo(parent: &Path) -> PathBuf {
    let root = parent.join("repo");
    std::fs::create_dir_all(root.join(".git").join("refs").join("heads")).unwrap();
    std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(root.join(".git/refs/heads/main"), format!("{SHA}\n")).unwrap();
    root
}

struct Board {
    data: tempfile::TempDir,
    _repos: tempfile::TempDir,
    store: Store,
    clock: Arc<ManualClock>,
    project: Project,
    columns: Vec<Column>,
    agent: Agent,
    token: SupervisorToken,
}

impl Board {
    async fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
        let repos = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(START_MS));
        let store = Store::open(data.path())
            .await
            .unwrap()
            .with_clock(clock.clone());
        let project = create_project(
            &store,
            UI,
            &CreateProjectInput {
                request_id: rid(),
                name: "Proyecto".into(),
            },
        )
        .await
        .unwrap();
        link_repository(
            &store,
            UI,
            &LinkRepositoryInput {
                request_id: rid(),
                project_id: project.id.clone(),
                path: git_repo(repos.path()).to_str().unwrap().into(),
            },
        )
        .await
        .unwrap();
        let columns = list_columns(&store, &project.id).await.unwrap();
        let agent = create_agent(
            &store,
            UI,
            &CreateAgentInput {
                request_id: rid(),
                fields: AgentFields {
                    name: "Constructor".into(),
                    role: "Implementa".into(),
                    provider: "Proveedor".into(),
                    model: "modelo-1".into(),
                    capabilities: vec![Capability::Implement],
                    avatar: AvatarSpec::DEFAULT_AGENT,
                    specialty: String::new(),
                    instructions: String::new(),
                },
            },
        )
        .await
        .unwrap();
        let token = SupervisorToken::claim(&store).unwrap();
        Self {
            data,
            _repos: repos,
            store,
            clock,
            project,
            columns,
            agent,
            token,
        }
    }

    fn column(&self, category: ColumnCategory) -> String {
        self.columns
            .iter()
            .find(|c| c.category == category)
            .unwrap()
            .id
            .clone()
    }

    async fn story(&self, title: &str) -> StorySummary {
        let s = create_story(
            &self.store,
            UI,
            &CreateStoryInput {
                request_id: rid(),
                project_id: self.project.id.clone(),
                title: title.into(),
                column_id: Some(self.column(ColumnCategory::Ready)),
                priority: Some(Priority::High),
            },
        )
        .await
        .unwrap();
        set_story_agent(
            &self.store,
            &SetStoryAgentInput {
                project_id: self.project.id.clone(),
                story_id: s.id.clone(),
                agent_id: Some(self.agent.id.clone()),
            },
        )
        .await
        .unwrap();
        s
    }

    async fn queued(&self, story: &StorySummary, cost_limit: Option<i64>) -> RunSummary {
        create_run(
            &self.store,
            &Actor::Human,
            &CreateRunInput {
                request_id: rid(),
                project_id: self.project.id.clone(),
                story_id: story.id.clone(),
                agent_id: None,
                note: None,
                subagent_ids: Vec::new(),
                cost_limit_usd_micros: cost_limit,
            },
        )
        .await
        .unwrap()
    }

    /// Intento despachado y en `running` (el primer turno en curso).
    async fn running_with(&self, title: &str, cost_limit: Option<i64>) -> RunSummary {
        let story = self.story(title).await;
        let run = self.queued(&story, cost_limit).await;
        start_run(
            &self.store,
            &Actor::Human,
            &StartRunInput {
                request_id: rid(),
                project_id: self.project.id.clone(),
                run_id: run.id.clone(),
                repository_id: None,
                executor: RunExecutor::TestProcess {
                    scenario: TestScenario::Success,
                },
            },
        )
        .await
        .unwrap();
        let outcome = begin_dispatch(&self.store, &self.token, &run.id)
            .await
            .unwrap();
        assert!(matches!(outcome, DispatchOutcome::Ready(_)), "{outcome:?}");
        record_worktree(&self.store, &self.token, &run.id)
            .await
            .unwrap();
        mark_running(&self.store, &self.token, &run.id)
            .await
            .unwrap()
    }

    async fn running(&self, title: &str) -> RunSummary {
        self.running_with(title, None).await
    }

    /// Intento cuyo primer turno ya terminó: espera una indicación.
    async fn waiting(&self, title: &str) -> RunSummary {
        let run = self.running(title).await;
        self.end_turn(&run).await
    }

    async fn end_turn(&self, run: &RunSummary) -> RunSummary {
        self.awaiting(run, TurnEndKind::EndTurn).await.run
    }

    /// Fin de un turno que deja la sesión esperando (no el último admitido).
    async fn awaiting(&self, run: &RunSummary, kind: TurnEndKind) -> AwaitingInstruction {
        match await_instruction(&self.store, &self.token, &run.id, kind)
            .await
            .unwrap()
        {
            TurnBoundary::Awaiting(waiting) => waiting,
            TurnBoundary::TurnLimit { turn, .. } => panic!("tope de turnos en el {turn}"),
        }
    }

    async fn close_idle(&self, run: &RunSummary) -> IdleClose {
        close_idle_session(&self.store, &self.token, &run.id)
            .await
            .unwrap()
    }

    fn minutes(&self, minutes: u64) {
        self.clock
            .advance(std::time::Duration::from_secs(minutes * 60));
    }

    fn send_input(&self, run: &RunSummary, text: &str) -> SendRunInstructionInput {
        SendRunInstructionInput {
            request_id: rid(),
            project_id: self.project.id.clone(),
            run_id: run.id.clone(),
            text: text.into(),
        }
    }

    async fn send(&self, run: &RunSummary, text: &str) -> Result<RunInstruction, CoreError> {
        send_run_instruction(&self.store, &Actor::Human, &self.send_input(run, text)).await
    }

    fn end_input(&self, run: &RunSummary) -> EndRunSessionInput {
        EndRunSessionInput {
            request_id: rid(),
            project_id: self.project.id.clone(),
            run_id: run.id.clone(),
        }
    }

    async fn end(&self, run: &RunSummary) -> Result<RunSummary, CoreError> {
        end_run_session(&self.store, &Actor::Human, &self.end_input(run)).await
    }

    async fn cancel(&self, run: &RunSummary) -> RunSummary {
        cancel_run(
            &self.store,
            &Actor::Human,
            &CancelRunInput {
                request_id: rid(),
                project_id: self.project.id.clone(),
                run_id: run.id.clone(),
            },
        )
        .await
        .unwrap()
    }

    async fn step(&self, run: &RunSummary) -> SessionStep {
        next_instruction(&self.store, &self.token, &run.id)
            .await
            .unwrap()
    }

    /// Entrega la indicación pendiente (debe haberla).
    async fn deliver(&self, run: &RunSummary) -> TurnStart {
        let SessionStep::Instruction { instruction_id } = self.step(run).await else {
            panic!("no hay una indicación pendiente");
        };
        begin_turn(&self.store, &self.token, &run.id, &instruction_id)
            .await
            .unwrap()
    }

    async fn reload(&self, run: &RunSummary) -> RunSummary {
        get_run(&self.store, &self.project.id, &run.id)
            .await
            .unwrap()
            .run
    }

    async fn events(&self, run: &RunSummary) -> Vec<RunEvent> {
        get_run(&self.store, &self.project.id, &run.id)
            .await
            .unwrap()
            .events
            .into_iter()
            .map(|e| e.event)
            .collect()
    }

    /// Estado y columna de la espera tal como están en la base.
    async fn stored(&self, run: &RunSummary) -> (String, Option<i64>) {
        sqlx::query_as("SELECT state, waiting_instruction_since_ms FROM runs WHERE id = ?")
            .bind(&run.id)
            .fetch_one(self.store.reader())
            .await
            .unwrap()
    }

    async fn record_usage(&self, run: &RunSummary, usage: RunUsage) {
        let current = self.reload(run).await;
        record_run_event(
            &self.store,
            &self.token,
            &RecordRunEventInput {
                project_id: self.project.id.clone(),
                run_id: run.id.clone(),
                sequence: current.last_sequence + 1,
                event: RunEvent::UsageReported(usage),
            },
        )
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn a_session_goes_through_several_turns_and_a_person_ends_it() {
    let b = Board::new().await;
    let run = b.running("Varios turnos").await;
    assert_eq!(run.turn, 1);
    assert!(run.waiting_instruction_since.is_none());

    // Fin del primer turno: la sesión queda esperando (en la base sigue `running`).
    let waiting = b.awaiting(&run, TurnEndKind::EndTurn).await;
    assert_eq!(waiting.turn, 1);
    assert_eq!(waiting.idle_minutes, 10);
    assert_eq!(waiting.run.state, RunState::WaitingInstruction);
    assert!(waiting.run.waiting_instruction_since.is_some());
    assert!(waiting.run.ended_at.is_none());
    assert_eq!(b.stored(&run).await, ("running".to_owned(), Some(START_MS)));
    let events = b.events(&run).await;
    assert_eq!(
        events[events.len() - 2..],
        [
            RunEvent::TurnEnded { turn: 1 },
            RunEvent::StateChanged {
                to: RunState::WaitingInstruction,
                reason: Some("El agente terminó su turno.".into()),
            },
        ]
    );
    assert_eq!(
        b.step(&run).await,
        SessionStep::Waiting {
            idle_remaining_ms: 600_000
        }
    );

    // El estado se deriva igual en el detalle, la lista de la historia y el edificio.
    assert_eq!(b.reload(&run).await.state, RunState::WaitingInstruction);
    let listed = list_story_runs(&b.store, &b.project.id, &run.story_id)
        .await
        .unwrap();
    assert_eq!(listed[0].state, RunState::WaitingInstruction);
    let building = get_building(&b.store).await.unwrap();
    let floor_run = &building.floors[0].runs[0];
    assert_eq!(floor_run.state, RunState::WaitingInstruction);
    assert!(floor_run.waiting_instruction);
    assert!(!floor_run.waiting_approval && !floor_run.cancel_requested);

    // Sigue siendo el intento activo de la historia: no admite otro.
    let story = get_story(&b.store, &b.project.id, &run.story_id)
        .await
        .unwrap();
    let again = create_run(
        &b.store,
        &Actor::Human,
        &CreateRunInput {
            request_id: rid(),
            project_id: b.project.id.clone(),
            story_id: story.id.clone(),
            agent_id: None,
            note: None,
            subagent_ids: Vec::new(),
            cost_limit_usd_micros: None,
        },
    )
    .await;
    assert_eq!(code(again), ErrorCode::RunActive);
    // Y `mark_running` no es una vía para salir de la espera.
    assert_eq!(
        code(mark_running(&b.store, &b.token, &run.id).await),
        ErrorCode::InvalidRunTransition
    );

    // La persona envía una indicación: queda guardada, pendiente, con su evento sin el texto.
    b.clock.advance(std::time::Duration::from_secs(1));
    let sent = b
        .send(&run, "  Añade pruebas.\r\nY documenta.  ")
        .await
        .unwrap();
    assert_eq!(sent.number, 1);
    assert_eq!(sent.text, "Añade pruebas.\nY documenta.");
    assert!(sent.delivered_at.is_none());
    assert_eq!(b.reload(&run).await.state, RunState::WaitingInstruction);
    let events = b.events(&run).await;
    let Some(RunEvent::InstructionSent {
        number,
        sha256,
        chars,
    }) = events.last()
    else {
        panic!("{events:?}");
    };
    assert_eq!((*number, *chars), (1, 27));
    assert_eq!(sha256.len(), 64);
    let payloads: Vec<String> =
        sqlx::query_scalar("SELECT payload FROM run_events WHERE run_id = ?")
            .bind(&run.id)
            .fetch_all(b.store.reader())
            .await
            .unwrap();
    assert!(
        payloads.iter().all(|p| !p.contains("Añade pruebas")),
        "el texto no va en los eventos"
    );

    // El supervisor la entrega: marcada y `running` en la misma transacción; empieza el turno 2.
    b.clock.advance(std::time::Duration::from_millis(500));
    let TurnStart::Deliver(delivered) = b.deliver(&run).await else {
        panic!("no se entregó");
    };
    assert_eq!((delivered.number, delivered.turn), (1, 2));
    assert_eq!(delivered.text, "Añade pruebas.\nY documenta.");
    assert_eq!(delivered.run.state, RunState::Running);
    assert_eq!(delivered.run.turn, 2);
    assert!(delivered.run.waiting_instruction_since.is_none());
    assert_eq!(b.stored(&run).await, ("running".to_owned(), None));
    let events = b.events(&run).await;
    assert_eq!(
        events[events.len() - 2..],
        [
            RunEvent::InstructionDelivered { number: 1, turn: 2 },
            RunEvent::StateChanged {
                to: RunState::Running,
                reason: None,
            },
        ]
    );
    let instructions = list_run_instructions(&b.store, &b.project.id, &run.id)
        .await
        .unwrap();
    assert_eq!(instructions.len(), 1);
    assert!(instructions[0].delivered_at.is_some());
    let detail = get_run(&b.store, &b.project.id, &run.id).await.unwrap();
    assert_eq!(detail.instructions, instructions);
    // Entregada una vez: la segunda llamada no hace nada.
    assert_eq!(
        begin_turn(&b.store, &b.token, &run.id, &sent.id)
            .await
            .unwrap(),
        TurnStart::Closed
    );
    // En mitad de un turno no se admite otra indicación ni terminar la sesión.
    assert_eq!(
        code(b.send(&run, "Otra").await),
        ErrorCode::InstructionClosed
    );
    assert_eq!(code(b.end(&run).await), ErrorCode::InstructionClosed);

    // Fin del turno 2 (esta vez tras un rechazo) y la persona termina la sesión.
    let waiting = b.awaiting(&run, TurnEndKind::StoppedAfterRejection).await;
    assert_eq!(waiting.turn, 2);
    // Sin petición de fin, el supervisor no puede cerrarla «por la persona».
    assert_eq!(
        field(
            finish_run(
                &b.store,
                &b.token,
                &run.id,
                RunOutcome::SessionEndedByPerson
            )
            .await
        ),
        "runId"
    );
    let requested = b.end(&run).await.unwrap();
    assert_eq!(requested.state, RunState::WaitingInstruction);
    assert!(requested.end_requested_at.is_some());
    assert_eq!(
        b.events(&run).await.last(),
        Some(&RunEvent::SessionEndRequested)
    );
    assert_eq!(b.step(&run).await, SessionStep::EndRequested);
    // Pedirlo otra vez no añade nada; ya no se admiten indicaciones.
    let again = b.end(&run).await.unwrap();
    assert_eq!(again.last_sequence, requested.last_sequence);
    assert_eq!(
        code(b.send(&run, "Tarde").await),
        ErrorCode::InstructionClosed
    );
    let ended = finish_run(
        &b.store,
        &b.token,
        &run.id,
        RunOutcome::SessionEndedByPerson,
    )
    .await
    .unwrap();
    assert_eq!(ended.state, RunState::Completed);
    assert_eq!(
        ended.end_reason.as_deref(),
        Some("La persona terminó la sesión.")
    );
    assert!(ended.waiting_instruction_since.is_none());
    assert_eq!(b.stored(&run).await, ("completed".to_owned(), None));

    // CA-4: terminar la sesión no acepta la historia ni la mueve.
    let after = get_story(&b.store, &b.project.id, &run.story_id)
        .await
        .unwrap();
    assert!(after.accepted_at.is_none());
    assert_eq!(after.column_id, story.column_id);
    assert_eq!(after.revision, story.revision);
    // Terminado: ni indicaciones ni fin.
    assert_eq!(
        code(b.send(&run, "Tarde").await),
        ErrorCode::InstructionClosed
    );
    assert_eq!(code(b.end(&run).await), ErrorCode::InstructionClosed);
    assert_eq!(b.step(&run).await, SessionStep::Closed);
}

#[tokio::test]
async fn instruction_text_is_validated() {
    let b = Board::new().await;
    let run = b.waiting("Validaciones").await;
    let before = b.reload(&run).await.last_sequence;
    let too_long = "a".repeat(MAX_INSTRUCTION_CHARS + 1);
    for text in [
        "",
        "   \r\n\t ",
        too_long.as_str(),
        "campana\u{7}",
        "color \u{1b}[31m",
        "bidi \u{202e}oculto",
        "ancho\u{200b}cero",
        "usa ghp_0123456789abcdefghijklmnopqrstuvwxyzAB",
        "clave sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUVWXYZ012345",
    ] {
        let result = b.send(&run, text).await;
        assert_eq!(
            result.as_ref().unwrap_err().code(),
            ErrorCode::Validation,
            "{text:?}"
        );
        assert_eq!(field(result), "text", "{text:?}");
    }
    // Nada cambió: ni filas ni eventos.
    assert_eq!(b.reload(&run).await.last_sequence, before);
    assert!(
        list_run_instructions(&b.store, &b.project.id, &run.id)
            .await
            .unwrap()
            .is_empty()
    );
    // El máximo exacto, con saltos de línea y tabuladores, sí.
    let longest = format!("a\n\tb{}", "c".repeat(MAX_INSTRUCTION_CHARS - 4));
    assert_eq!(b.send(&run, &longest).await.unwrap().text, longest);
}

#[tokio::test]
async fn sending_is_idempotent_and_only_one_instruction_waits() {
    let b = Board::new().await;
    let run = b.waiting("Idempotencia").await;
    let input = b.send_input(&run, "Primera");
    let first = send_run_instruction(&b.store, &Actor::Human, &input)
        .await
        .unwrap();
    let sequence = b.reload(&run).await.last_sequence;
    // El mismo `requestId` devuelve el resultado original sin crear nada.
    let retried = send_run_instruction(&b.store, &Actor::Human, &input)
        .await
        .unwrap();
    assert_eq!(retried, first);
    assert_eq!(b.reload(&run).await.last_sequence, sequence);
    // El mismo `requestId` con otro texto es un conflicto de idempotencia.
    let mut other = input.clone();
    other.text = "Distinta".into();
    assert_eq!(
        code(send_run_instruction(&b.store, &Actor::Human, &other).await),
        ErrorCode::IdempotencyConflict
    );
    // Con una pendiente de entregar no se admite otra.
    let second = b.send(&run, "Segunda").await;
    assert_eq!(
        second.as_ref().unwrap_err().code(),
        ErrorCode::InstructionClosed
    );
    assert!(second.unwrap_err().to_payload(None).recoverable);
    assert_eq!(
        list_run_instructions(&b.store, &b.project.id, &run.id)
            .await
            .unwrap()
            .len(),
        1
    );
    // Entregada la primera y terminado el turno, la siguiente es la #2.
    assert!(matches!(b.deliver(&run).await, TurnStart::Deliver(_)));
    b.end_turn(&run).await;
    assert_eq!(b.send(&run, "Segunda").await.unwrap().number, 2);

    // Terminar la sesión también es idempotente.
    let other_run = b.waiting("Otra").await;
    let end = b.end_input(&other_run);
    let first = end_run_session(&b.store, &Actor::Human, &end)
        .await
        .unwrap();
    let retried = end_run_session(&b.store, &Actor::Human, &end)
        .await
        .unwrap();
    assert_eq!(retried, first);
}

#[tokio::test]
async fn instructions_need_a_waiting_run_of_the_project() {
    let b = Board::new().await;
    // En cola y en ejecución: no espera una indicación.
    let story = b.story("En cola").await;
    let queued = b.queued(&story, None).await;
    assert_eq!(
        code(b.send(&queued, "Hola").await),
        ErrorCode::InstructionClosed
    );
    assert_eq!(code(b.end(&queued).await), ErrorCode::InstructionClosed);
    let running = b.running("En ejecución").await;
    assert_eq!(
        code(b.send(&running, "Hola").await),
        ErrorCode::InstructionClosed
    );
    // El supervisor tampoco puede dejar esperando un intento que no está en su turno.
    assert_eq!(
        code(await_instruction(&b.store, &b.token, &queued.id, TurnEndKind::EndTurn).await),
        ErrorCode::InvalidRunTransition
    );
    // Otro proyecto: el intento no existe para quien pregunta.
    let other = create_project(
        &b.store,
        UI,
        &CreateProjectInput {
            request_id: rid(),
            name: "Ajeno".into(),
        },
    )
    .await
    .unwrap();
    let waiting = b.waiting("Esperando").await;
    let mut foreign = b.send_input(&waiting, "Hola");
    foreign.project_id = other.id.clone();
    assert_eq!(
        code(send_run_instruction(&b.store, &Actor::Human, &foreign).await),
        ErrorCode::NotFound
    );
    let mut foreign = b.end_input(&waiting);
    foreign.project_id = other.id.clone();
    assert_eq!(
        code(end_run_session(&b.store, &Actor::Human, &foreign).await),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(list_run_instructions(&b.store, &other.id, &waiting.id).await),
        ErrorCode::NotFound
    );
    // Una indicación de otro intento no se entrega en este.
    let sent = b.send(&waiting, "Para este").await.unwrap();
    let another = b.waiting("Otro esperando").await;
    assert_eq!(
        field(begin_turn(&b.store, &b.token, &another.id, &sent.id).await),
        "instructionId"
    );
}

#[tokio::test]
async fn only_people_send_instructions_or_end_sessions() {
    let b = Board::new().await;
    let run = b.waiting("Solo personas").await;
    let agent = Actor::Agent {
        agent_id: b.agent.id.clone(),
    };
    assert_eq!(
        code(send_run_instruction(&b.store, &agent, &b.send_input(&run, "Sigue")).await),
        ErrorCode::Forbidden
    );
    assert_eq!(
        code(end_run_session(&b.store, &agent, &b.end_input(&run)).await),
        ErrorCode::Forbidden
    );
    let unchanged = b.reload(&run).await;
    assert_eq!(unchanged.last_sequence, run.last_sequence);
    assert!(unchanged.end_requested_at.is_none());
}

#[tokio::test]
async fn cancelling_while_waiting_closes_the_session_without_delivering() {
    let b = Board::new().await;
    let run = b.waiting("Cancelar esperando").await;
    let sent = b.send(&run, "No llegará").await.unwrap();
    let requested = b.cancel(&run).await;
    // Con el adaptador vivo es una petición: el intento sigue esperando hasta que el supervisor
    // lo confirma.
    assert_eq!(requested.state, RunState::WaitingInstruction);
    assert!(requested.cancel_requested_at.is_some());
    let pending = pending_cancellations(&b.store, &b.token).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].run_id, run.id);
    assert_eq!(pending[0].state, RunState::WaitingInstruction);
    // La cancelación gana: nada que entregar, ni indicaciones nuevas, ni «terminar».
    assert_eq!(b.step(&run).await, SessionStep::Closed);
    assert_eq!(
        begin_turn(&b.store, &b.token, &run.id, &sent.id)
            .await
            .unwrap(),
        TurnStart::Closed
    );
    assert_eq!(
        code(b.send(&run, "Otra").await),
        ErrorCode::InstructionClosed
    );
    assert_eq!(code(b.end(&run).await), ErrorCode::InstructionClosed);
    let ended = finish_run(&b.store, &b.token, &run.id, RunOutcome::Cancelled)
        .await
        .unwrap();
    assert_eq!(ended.state, RunState::Cancelled);
    assert_eq!(
        ended.end_reason.as_deref(),
        Some("Cancelado por una persona.")
    );
    assert_eq!(b.stored(&run).await, ("cancelled".to_owned(), None));
    let instructions = list_run_instructions(&b.store, &b.project.id, &run.id)
        .await
        .unwrap();
    assert!(instructions[0].delivered_at.is_none());
}

#[tokio::test]
async fn accepting_or_archiving_the_story_requests_cancelling_a_waiting_session() {
    let b = Board::new().await;
    let archived = b.waiting("Archivada").await;
    let story = get_story(&b.store, &b.project.id, &archived.story_id)
        .await
        .unwrap();
    archive_story(
        &b.store,
        &ArchiveStoryInput {
            project_id: b.project.id.clone(),
            id: story.id.clone(),
            expected_revision: story.revision,
        },
    )
    .await
    .unwrap();
    let detail = get_run(&b.store, &b.project.id, &archived.id)
        .await
        .unwrap();
    assert_eq!(detail.run.state, RunState::WaitingInstruction);
    assert!(detail.run.cancel_requested_at.is_some());
    assert_eq!(
        detail.cancel_reason.as_deref(),
        Some("La historia se archivó.")
    );

    let accepted = b.waiting("Aceptada").await;
    let story = get_story(&b.store, &b.project.id, &accepted.story_id)
        .await
        .unwrap();
    let story = update_story(
        &b.store,
        &UpdateStoryInput {
            project_id: b.project.id.clone(),
            id: story.id.clone(),
            expected_revision: story.revision,
            title: story.title.clone(),
            description: String::new(),
            priority: Priority::High,
            criteria: vec![CriterionDraft {
                id: None,
                text: "Hecho".into(),
            }],
        },
    )
    .await
    .unwrap();
    accept_story(
        &b.store,
        &Actor::Human,
        &AcceptStoryInput {
            project_id: b.project.id.clone(),
            story_id: story.id.clone(),
            expected_revision: story.revision,
            satisfied_criteria: story.criteria.iter().map(|c| c.id.clone()).collect(),
            column_id: None,
            to_index: None,
        },
    )
    .await
    .unwrap();
    let detail = get_run(&b.store, &b.project.id, &accepted.id)
        .await
        .unwrap();
    assert!(detail.run.cancel_requested_at.is_some());
    assert_eq!(
        detail.cancel_reason.as_deref(),
        Some("La historia se aceptó.")
    );
    for run in [&archived, &accepted] {
        assert_eq!(b.step(run).await, SessionStep::Closed);
        let ended = finish_run(&b.store, &b.token, &run.id, RunOutcome::Cancelled)
            .await
            .unwrap();
        assert_eq!(ended.state, RunState::Cancelled);
    }
    // Ya no aparecen en el edificio (ni antes de confirmarse la cancelación lo harían).
    assert!(
        get_building(&b.store).await.unwrap().floors[0]
            .runs
            .is_empty()
    );
}

#[tokio::test]
async fn an_idle_session_closes_only_after_the_idle_time_with_nothing_pending() {
    let b = Board::new().await;
    // Solo desde la espera.
    let running = b.running("En su turno").await;
    b.minutes(11);
    assert_eq!(b.close_idle(&running).await, IdleClose::Pending);
    assert_eq!(b.reload(&running).await.state, RunState::Running);

    // El núcleo lo comprueba con su reloj: antes de los minutos configurados no se cierra,
    // lo pida quien lo pida.
    let run = b.waiting("Inactiva").await;
    b.minutes(9);
    assert_eq!(
        b.close_idle(&run).await,
        IdleClose::NotYet {
            idle_remaining_ms: 60_000
        }
    );
    assert_eq!(
        b.step(&run).await,
        SessionStep::Waiting {
            idle_remaining_ms: 60_000
        }
    );
    assert_eq!(b.reload(&run).await.state, RunState::WaitingInstruction);

    // Carrera: la indicación llega justo antes de vencer la inactividad → gana la indicación,
    // aunque el cierre se pida ya vencida.
    b.send(&run, "Justo a tiempo").await.unwrap();
    b.minutes(5);
    assert!(matches!(
        b.step(&run).await,
        SessionStep::Instruction { .. }
    ));
    assert_eq!(b.close_idle(&run).await, IdleClose::Pending);
    assert_eq!(b.reload(&run).await.state, RunState::WaitingInstruction);
    assert!(matches!(b.deliver(&run).await, TurnStart::Deliver(_)));
    // La espera siguiente cuenta desde su propio inicio.
    b.end_turn(&run).await;
    assert_eq!(
        b.step(&run).await,
        SessionStep::Waiting {
            idle_remaining_ms: 600_000
        }
    );
    // Igual una petición de fin o de cancelación.
    let ending = b.waiting("Terminando").await;
    b.end(&ending).await.unwrap();
    let cancelling = b.waiting("Cancelando").await;
    b.cancel(&cancelling).await;
    b.minutes(10);
    assert_eq!(b.close_idle(&ending).await, IdleClose::Pending);
    assert_eq!(b.close_idle(&cancelling).await, IdleClose::Pending);
    // Vencida y sin nada pendiente, se cierra como completada con los minutos comprobados.
    let IdleClose::Closed(ended) = b.close_idle(&run).await else {
        panic!("no se cerró");
    };
    assert_eq!(ended.state, RunState::Completed);
    assert_eq!(
        ended.end_reason.as_deref(),
        Some("Sesión cerrada tras 10 min sin indicaciones.")
    );
    assert_eq!(b.stored(&run).await, ("completed".to_owned(), None));
    // Ya cerrada: repetirlo no hace nada.
    assert_eq!(b.close_idle(&run).await, IdleClose::Pending);
    // Token de otro almacén.
    let other = Board::new().await;
    assert_eq!(
        code(close_idle_session(&b.store, &other.token, &run.id).await),
        ErrorCode::Forbidden
    );
}

#[tokio::test]
async fn a_session_has_at_most_twenty_turns() {
    let b = Board::new().await;
    let run = b.running("Muchos turnos").await;
    // Antes del último turno el supervisor no puede cerrarla «por el máximo».
    assert_eq!(
        field(finish_run(&b.store, &b.token, &run.id, RunOutcome::TurnLimitReached).await),
        "runId"
    );
    for turn in 1..MAX_RUN_TURNS {
        let waiting = b.awaiting(&run, TurnEndKind::EndTurn).await;
        assert_eq!(waiting.turn, turn);
        assert_eq!(
            field(finish_run(&b.store, &b.token, &run.id, RunOutcome::TurnLimitReached).await),
            "runId"
        );
        b.send(&run, &format!("Indicación {turn}")).await.unwrap();
        let TurnStart::Deliver(delivered) = b.deliver(&run).await else {
            panic!("no se entregó la {turn}");
        };
        assert_eq!(delivered.turn, turn + 1);
    }
    let last = b.reload(&run).await;
    assert_eq!((last.state, last.turn), (RunState::Running, MAX_RUN_TURNS));
    // El último turno no deja la sesión esperando: el núcleo lo dice, registra su fin y el
    // intento sigue `running` hasta que el supervisor cierra el adaptador.
    let boundary = await_instruction(&b.store, &b.token, &run.id, TurnEndKind::EndTurn)
        .await
        .unwrap();
    let TurnBoundary::TurnLimit { run: limited, turn } = boundary else {
        panic!("{boundary:?}");
    };
    assert_eq!((limited.state, turn), (RunState::Running, MAX_RUN_TURNS));
    let ended_turns = |events: Vec<RunEvent>| {
        events
            .into_iter()
            .filter(|e| matches!(e, RunEvent::TurnEnded { turn } if *turn == MAX_RUN_TURNS))
            .count()
    };
    // (El detalle devuelve los últimos eventos: el del último turno está entre ellos.)
    assert_eq!(ended_turns(b.events(&run).await), 1);
    // Repetirlo no duplica el evento.
    await_instruction(&b.store, &b.token, &run.id, TurnEndKind::EndTurn)
        .await
        .unwrap();
    assert_eq!(ended_turns(b.events(&run).await), 1);
    let ended = finish_run(&b.store, &b.token, &run.id, RunOutcome::TurnLimitReached)
        .await
        .unwrap();
    assert_eq!(ended.state, RunState::Completed);
    assert_eq!(
        ended.end_reason.as_deref(),
        Some("Sesión cerrada al alcanzar el máximo de 20 turnos.")
    );
}

/// Un `RunSummary` o un `RunDetail` guardados antes de HU-048 (p. ej. en un recibo de
/// idempotencia) no traen los campos nuevos: se siguen leyendo, con sus valores por defecto.
#[tokio::test]
async fn summaries_saved_before_instructions_are_still_read() {
    let b = Board::new().await;
    let story = b.story("Antigua").await;
    let input = CreateRunInput {
        request_id: rid(),
        project_id: b.project.id.clone(),
        story_id: story.id.clone(),
        agent_id: None,
        note: None,
        subagent_ids: Vec::new(),
        cost_limit_usd_micros: None,
    };
    let created = create_run(&b.store, &Actor::Human, &input).await.unwrap();
    let detail = get_run(&b.store, &b.project.id, &created.id).await.unwrap();
    let strip = |mut value: serde_json::Value| {
        let nested = value.get("run").is_some();
        let run = if nested {
            &mut value["run"]
        } else {
            &mut value
        };
        let fields = run.as_object_mut().unwrap();
        for field in ["waitingInstructionSince", "endRequestedAt", "turn"] {
            assert!(fields.remove(field).is_some(), "{field}");
        }
        if nested {
            value.as_object_mut().unwrap().remove("instructions");
        }
        value
    };
    let old: RunSummary =
        serde_json::from_value(strip(serde_json::to_value(&created).unwrap())).unwrap();
    assert_eq!(old, created);
    assert_eq!((old.turn, old.waiting_instruction_since), (1, None));
    let old: RunDetail =
        serde_json::from_value(strip(serde_json::to_value(&detail).unwrap())).unwrap();
    assert_eq!(old, detail);
    assert!(old.instructions.is_empty());

    // Y un recibo real guardado sin esos campos devuelve el resultado original al reintentar.
    let stored: String =
        sqlx::query_scalar("SELECT response_json FROM mutation_receipts WHERE request_id = ?")
            .bind(&input.request_id)
            .fetch_one(b.store.reader())
            .await
            .unwrap();
    let legacy = strip(serde_json::from_str(&stored).unwrap()).to_string();
    let (store, request_id) = (b.store.clone(), input.request_id.clone());
    store
        .write(move |conn| {
            Box::pin(async move {
                sqlx::query("UPDATE mutation_receipts SET response_json = ? WHERE request_id = ?")
                    .bind(legacy)
                    .bind(request_id)
                    .execute(&mut *conn)
                    .await?;
                Ok(())
            })
        })
        .await
        .unwrap();
    let retried = create_run(&b.store, &Actor::Human, &input).await.unwrap();
    assert_eq!(retried, created);
}

#[tokio::test]
async fn ending_a_turn_closes_pending_and_undelivered_approvals() {
    let b = Board::new().await;
    let run = b.running("Con permisos").await;
    let ask = |title: &str| ApprovalAsk {
        tool_title: title.into(),
        tool_kind: Some("edit".into()),
        scope: Some("recetas.py".into()),
        can_allow: true,
    };
    let decided = request_approval(&b.store, &b.token, &run.id, &ask("Write a.txt"))
        .await
        .unwrap()
        .approval;
    let pending = request_approval(&b.store, &b.token, &run.id, &ask("Write b.txt"))
        .await
        .unwrap()
        .approval;
    decide_approval(
        &b.store,
        &Actor::Human,
        &DecideApprovalInput {
            request_id: rid(),
            project_id: b.project.id.clone(),
            approval_id: decided.id.clone(),
            decision: ApprovalDecision::AllowOnce,
        },
    )
    .await
    .unwrap();
    assert_eq!(b.reload(&run).await.state, RunState::WaitingApproval);

    // El agente termina el turno con una pendiente y una decidida sin entregar.
    let waiting = b.end_turn(&run).await;
    assert_eq!(waiting.state, RunState::WaitingInstruction);
    let detail = get_run(&b.store, &b.project.id, &run.id).await.unwrap();
    for approval in &detail.approvals {
        assert_eq!(approval.state, ApprovalState::Cancelled, "{approval:?}");
        assert!(!approval.delivered);
        assert_eq!(
            approval.end_reason.as_deref(),
            Some("El agente terminó su turno antes de aplicar una decisión.")
        );
    }
    // La máquina de estados se respeta: `waiting_approval → running → waiting_instruction`.
    let states: Vec<RunState> = detail
        .events
        .iter()
        .filter_map(|e| match &e.event {
            RunEvent::StateChanged { to, .. } => Some(*to),
            _ => None,
        })
        .collect();
    assert_eq!(
        states[states.len() - 3..],
        [
            RunState::WaitingApproval,
            RunState::Running,
            RunState::WaitingInstruction
        ]
    );
    // Esperando una indicación no se admiten peticiones ni decisiones.
    assert_eq!(
        code(request_approval(&b.store, &b.token, &run.id, &ask("Write c.txt")).await),
        ErrorCode::ApprovalClosed
    );
    let late = decide_approval(
        &b.store,
        &Actor::Human,
        &DecideApprovalInput {
            request_id: rid(),
            project_id: b.project.id.clone(),
            approval_id: pending.id.clone(),
            decision: ApprovalDecision::Reject,
        },
    )
    .await;
    assert_eq!(code(late), ErrorCode::ApprovalClosed);

    // En el turno siguiente vuelven a admitirse.
    b.send(&run, "Sigue").await.unwrap();
    assert!(matches!(b.deliver(&run).await, TurnStart::Deliver(_)));
    let next = request_approval(&b.store, &b.token, &run.id, &ask("Write c.txt"))
        .await
        .unwrap();
    assert_eq!(next.approval.sequence, 3);
    assert_eq!(b.reload(&run).await.state, RunState::WaitingApproval);
}

#[tokio::test]
async fn the_cost_limit_covers_the_whole_session() {
    let b = Board::new().await;
    let run = b.running_with("Con tope", Some(1_000_000)).await;
    b.record_usage(
        &run,
        RunUsage {
            input_tokens: Some(100),
            output_tokens: Some(20),
            cost_usd_micros: Some(600_000),
            cached_input_tokens: None,
        },
    )
    .await;
    b.end_turn(&run).await;
    // Por debajo del tope, la indicación se entrega.
    b.send(&run, "Segundo turno").await.unwrap();
    assert!(matches!(b.deliver(&run).await, TurnStart::Deliver(_)));
    b.end_turn(&run).await;
    // El uso se registra también esperando; los totales son acumulados y no bajan.
    b.record_usage(
        &run,
        RunUsage {
            input_tokens: Some(200),
            output_tokens: Some(40),
            cost_usd_micros: Some(1_000_000),
            cached_input_tokens: None,
        },
    )
    .await;
    let waiting = b.reload(&run).await;
    assert_eq!(waiting.state, RunState::WaitingInstruction);
    assert_eq!(waiting.usage.cost_usd_micros, Some(1_000_000));
    // Con el coste registrado en el tope, la siguiente indicación no se entrega.
    let sent = b.send(&run, "Tercer turno").await.unwrap();
    assert_eq!(b.deliver(&run).await, TurnStart::CostLimitReached);
    let unchanged = b.reload(&run).await;
    assert_eq!(unchanged.state, RunState::WaitingInstruction);
    let instructions = list_run_instructions(&b.store, &b.project.id, &run.id)
        .await
        .unwrap();
    assert_eq!(instructions[1].id, sent.id);
    assert!(instructions[1].delivered_at.is_none());
    let ended = finish_run(&b.store, &b.token, &run.id, RunOutcome::CostLimitReached)
        .await
        .unwrap();
    assert_eq!(ended.state, RunState::Failed);
    assert_eq!(
        ended.end_reason.as_deref(),
        Some("Alcanzó el tope de gasto de 1,00 USD (coste estimado que informa el agente).")
    );
    assert_eq!(ended.usage.input_tokens, Some(200));
}

#[tokio::test]
async fn waiting_sessions_fail_or_are_interrupted_like_running_ones() {
    let b = Board::new().await;
    // El adaptador murió mientras esperaba.
    let failed = b.waiting("Desconectado").await;
    let ended = finish_run(
        &b.store,
        &b.token,
        &failed.id,
        RunOutcome::Failed(RunFailure::AgentDisconnected),
    )
    .await
    .unwrap();
    assert_eq!(ended.state, RunState::Failed);
    assert_eq!(b.stored(&failed).await, ("failed".to_owned(), None));

    // Al salir (o al arrancar tras un cierre brusco), la sesión que esperaba queda interrumpida
    // y su indicación pendiente no se entrega nunca.
    let run = b.waiting("Interrumpida").await;
    let sent = b.send(&run, "Pendiente").await.unwrap();
    let changed = interrupt_unverifiable_runs(&b.store, &b.token, InterruptCause::AppExiting)
        .await
        .unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].state, RunState::Interrupted);
    assert_eq!(b.stored(&run).await, ("interrupted".to_owned(), None));
    assert_eq!(b.step(&run).await, SessionStep::Closed);
    assert_eq!(
        begin_turn(&b.store, &b.token, &run.id, &sent.id)
            .await
            .unwrap(),
        TurnStart::Closed
    );
}

#[tokio::test]
async fn restoring_a_backup_interrupts_a_waiting_session_and_never_delivers_its_instruction() {
    let b = Board::new().await;
    let run = b.waiting("En la copia").await;
    let sent = b.send(&run, "Quedó pendiente").await.unwrap();
    let backup = b.store.create_backup(BackupKind::Manual).await.unwrap();
    let Board {
        data,
        store,
        project,
        token,
        ..
    } = b;
    drop(token);
    store.close().await;
    drop(store);

    restore_backup(data.path(), &backup_path(data.path(), &backup.id).unwrap())
        .await
        .unwrap();
    let store = Store::open(data.path()).await.unwrap();
    let detail = get_run(&store, &project.id, &run.id).await.unwrap();
    assert_eq!(detail.run.state, RunState::Interrupted);
    assert!(detail.run.waiting_instruction_since.is_none());
    assert!(
        detail
            .run
            .end_reason
            .as_deref()
            .unwrap()
            .contains("restauró una copia")
    );
    // La indicación va en la copia, sin entregar, y ya no se entrega.
    assert_eq!(detail.instructions.len(), 1);
    assert_eq!(detail.instructions[0].text, "Quedó pendiente");
    assert!(detail.instructions[0].delivered_at.is_none());
    let token = SupervisorToken::claim(&store).unwrap();
    assert_eq!(
        next_instruction(&store, &token, &run.id).await.unwrap(),
        SessionStep::Closed
    );
    assert_eq!(
        begin_turn(&store, &token, &run.id, &sent.id).await.unwrap(),
        TurnStart::Closed
    );
    let waiting: Option<i64> =
        sqlx::query_scalar("SELECT waiting_instruction_since_ms FROM runs WHERE id = ?")
            .bind(&run.id)
            .fetch_one(store.reader())
            .await
            .unwrap();
    assert_eq!(waiting, None);
}

#[tokio::test]
async fn instructions_are_append_only_in_the_database() {
    let b = Board::new().await;
    let run = b.waiting("Solo adición").await;
    let sent = b.send(&run, "Texto original").await.unwrap();
    let attempt = |sql: &'static str| {
        let (store, id) = (b.store.clone(), sent.id.clone());
        async move {
            store
                .write(move |conn| {
                    Box::pin(async move {
                        sqlx::query(sql).bind(&id).execute(&mut *conn).await?;
                        Ok(())
                    })
                })
                .await
        }
    };
    assert!(
        attempt("UPDATE run_instructions SET text = 'otro' WHERE id = ?")
            .await
            .is_err()
    );
    assert!(
        attempt("UPDATE run_instructions SET number = 9 WHERE id = ?")
            .await
            .is_err()
    );
    assert!(
        attempt("DELETE FROM run_instructions WHERE id = ?")
            .await
            .is_err()
    );
    // Entregada una vez; la hora de entrega no se reescribe ni se borra.
    assert!(matches!(b.deliver(&run).await, TurnStart::Deliver(_)));
    assert!(
        attempt("UPDATE run_instructions SET delivered_at_ms = 1 WHERE id = ?")
            .await
            .is_err()
    );
    assert!(
        attempt("UPDATE run_instructions SET delivered_at_ms = NULL WHERE id = ?")
            .await
            .is_err()
    );
    // La columna de la espera solo puede tener valor en `running`.
    let (store, id) = (b.store.clone(), run.id.clone());
    let broken = store
        .write(move |conn| {
            Box::pin(async move {
                sqlx::query(
                    "UPDATE runs SET state = 'failed', ended_at_ms = 1, \
                     waiting_instruction_since_ms = 1 WHERE id = ?",
                )
                .bind(&id)
                .execute(&mut *conn)
                .await?;
                Ok(())
            })
        })
        .await;
    assert!(broken.is_err());
    let stored = list_run_instructions(&b.store, &b.project.id, &run.id)
        .await
        .unwrap();
    assert_eq!(stored[0].text, "Texto original");
}

#[tokio::test]
async fn idle_minutes_have_a_default_limits_and_are_kept_when_absent() {
    let b = Board::new().await;
    let settings = get_run_settings(&b.store).await.unwrap();
    assert_eq!(settings.idle_minutes, 10);
    let input = |revision: i64, idle_minutes: Option<i64>| UpdateRunSettingsInput {
        expected_revision: revision,
        max_concurrency: 2,
        timeout_minutes: 30,
        claude_acp_path: None,
        codex_acp_path: None,
        node_path: None,
        approval_notifications: false,
        retention_days: None,
        idle_minutes,
        default_cost_limit_usd_micros: CostLimitChange::Keep,
        local_model_base_url: TextChange::Keep,
        local_model_name: TextChange::Keep,
    };
    for invalid in [0, -1, 121] {
        let result = update_run_settings(
            &b.store,
            &Actor::Human,
            &input(settings.revision, Some(invalid)),
        )
        .await;
        assert_eq!(field(result), "idleMinutes", "{invalid}");
    }
    let updated = update_run_settings(
        &b.store,
        &Actor::Human,
        &input(settings.revision, Some(120)),
    )
    .await
    .unwrap();
    assert_eq!(updated.idle_minutes, 120);
    // Ausente (o `null`): se conserva.
    let kept = update_run_settings(&b.store, &Actor::Human, &input(updated.revision, None))
        .await
        .unwrap();
    assert_eq!(kept.idle_minutes, 120);
    let from_json: UpdateRunSettingsInput = serde_json::from_value(serde_json::json!({
        "expectedRevision": kept.revision,
        "maxConcurrency": 2,
        "timeoutMinutes": 30,
        "claudeAcpPath": null,
        "codexAcpPath": null,
        "nodePath": null,
        "approvalNotifications": false,
    }))
    .unwrap();
    assert_eq!(from_json.idle_minutes, None);
    let one = update_run_settings(&b.store, &Actor::Human, &input(kept.revision, Some(1)))
        .await
        .unwrap();
    assert_eq!(one.idle_minutes, 1);
    // La espera siguiente usa el valor vigente.
    let run = b.running("Con un minuto").await;
    let waiting = b.awaiting(&run, TurnEndKind::EndTurn).await;
    assert_eq!(waiting.idle_minutes, 1);
    // El cierre usa los minutos vigentes y los dice en el motivo.
    b.minutes(1);
    let IdleClose::Closed(ended) = b.close_idle(&run).await else {
        panic!("no se cerró");
    };
    assert_eq!(
        ended.end_reason.as_deref(),
        Some("Sesión cerrada tras 1 min sin indicaciones.")
    );
    // Un agente no cambia la configuración.
    let agent = Actor::Agent {
        agent_id: b.agent.id.clone(),
    };
    assert_eq!(
        code(update_run_settings(&b.store, &agent, &input(one.revision, Some(5))).await),
        ErrorCode::Forbidden
    );
}
