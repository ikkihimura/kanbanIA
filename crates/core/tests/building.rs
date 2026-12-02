//! Edificio de proyectos (HU-034): una lectura que cruza todos los proyectos. SQLite temporal
//! real, reloj controlado; el supervisor lo hace la prueba con su token.

// Crate de pruebas: un fallo de preparación debe abortar la prueba.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use kanbania_core::features::building::{BuildingFloor, MAX_FLOOR_RUNS, get_building};
use kanbania_core::features::columns::{ColumnCategory, list_columns};
use kanbania_core::features::projects::{
    CreateProjectInput, Project, create_project, list_projects,
};
use kanbania_core::features::relations::{SetStoryAgentInput, set_story_agent};
use kanbania_core::features::repositories::{LinkRepositoryInput, link_repository};
use kanbania_core::features::review::{
    AcceptStoryInput, ReturnDeliveryInput, SubmitDeliveryInput, accept_story, return_delivery,
    submit_delivery,
};
use kanbania_core::features::runs::{
    APPROVAL_TTL_MS, ApprovalAsk, ApprovalDecision, CancelRunInput, CreateRunInput,
    DecideApprovalInput, DispatchOutcome, RecordRunEventInput, RunApproval, RunEvent, RunExecutor,
    RunOutcome, RunState, RunSummary, RunUsage, StartRunInput, SupervisorToken, TestScenario,
    begin_dispatch, cancel_run, create_run, decide_approval, finish_run, list_waiting_approvals,
    mark_running, record_run_event, record_worktree, request_approval, start_run,
};
use kanbania_core::features::stories::{
    ArchiveStoryInput, CreateStoryInput, CriterionDraft, Priority, StorySummary, UpdateStoryInput,
    archive_story, create_story, get_story, update_story,
};
use kanbania_core::features::team::{
    Agent, AgentFields, AvatarSpec, Capability, CreateAgentInput, UpdateAgentInput, create_agent,
    update_agent,
};
use kanbania_core::platform::actor::Actor;
use kanbania_core::platform::clock::ManualClock;
use kanbania_core::platform::storage::Store;

const UI: &str = "ui";
const START_MS: i64 = 1_794_744_000_000;
const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn rid() -> String {
    uuid::Uuid::now_v7().to_string()
}

struct Building {
    _data: tempfile::TempDir,
    repos: tempfile::TempDir,
    store: Store,
    clock: Arc<ManualClock>,
    agent: Agent,
    token: SupervisorToken,
}

impl Building {
    async fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(START_MS));
        let store = Store::open(data.path())
            .await
            .unwrap()
            .with_clock(clock.clone());
        let agent = agent(&store, "Constructor").await;
        let token = SupervisorToken::claim(&store).unwrap();
        Self {
            _data: data,
            repos: tempfile::tempdir().unwrap(),
            store,
            clock,
            agent,
            token,
        }
    }

    /// Proyecto con un repositorio propio vinculado (hace falta para iniciar intentos).
    async fn project(&self, name: &str) -> Project {
        let project = create_project(
            &self.store,
            UI,
            &CreateProjectInput {
                request_id: rid(),
                name: name.into(),
            },
        )
        .await
        .unwrap();
        let repo = git_repo(self.repos.path(), &project.id);
        link_repository(
            &self.store,
            UI,
            &LinkRepositoryInput {
                request_id: rid(),
                project_id: project.id.clone(),
                path: repo,
            },
        )
        .await
        .unwrap();
        project
    }

    /// Historia en «listo», con un criterio y asignada a `agent`.
    async fn story(&self, project: &Project, title: &str, agent: &Agent) -> StorySummary {
        let columns = list_columns(&self.store, &project.id).await.unwrap();
        let ready = columns
            .iter()
            .find(|c| c.category == ColumnCategory::Ready)
            .unwrap()
            .id
            .clone();
        let story = create_story(
            &self.store,
            UI,
            &CreateStoryInput {
                request_id: rid(),
                project_id: project.id.clone(),
                title: title.into(),
                column_id: Some(ready),
                priority: Some(Priority::High),
            },
        )
        .await
        .unwrap();
        update_story(
            &self.store,
            &UpdateStoryInput {
                project_id: project.id.clone(),
                id: story.id.clone(),
                expected_revision: story.revision,
                title: story.title.clone(),
                description: String::new(),
                priority: story.priority,
                criteria: vec![CriterionDraft {
                    id: None,
                    text: "Funciona".into(),
                }],
            },
        )
        .await
        .unwrap();
        set_story_agent(
            &self.store,
            &SetStoryAgentInput {
                project_id: project.id.clone(),
                story_id: story.id.clone(),
                agent_id: Some(agent.id.clone()),
            },
        )
        .await
        .unwrap();
        story
    }

    /// Intento en cola (sin petición de inicio) de una historia nueva.
    async fn queued(&self, project: &Project, title: &str) -> RunSummary {
        let story = self.story(project, title, &self.agent).await;
        self.queued_for(project, &story).await
    }

    async fn queued_for(&self, project: &Project, story: &StorySummary) -> RunSummary {
        self.queued_limited(project, story, None).await
    }

    /// Igual, con un tope de gasto (HU-038).
    async fn queued_limited(
        &self,
        project: &Project,
        story: &StorySummary,
        cost_limit_usd_micros: Option<i64>,
    ) -> RunSummary {
        // Cada intento nace en un instante distinto: el orden «más reciente primero» es exacto.
        self.clock.advance(Duration::from_secs(1));
        create_run(
            &self.store,
            &Actor::Human,
            &CreateRunInput {
                request_id: rid(),
                project_id: project.id.clone(),
                story_id: story.id.clone(),
                agent_id: None,
                note: None,
                subagent_ids: Vec::new(),
                cost_limit_usd_micros,
            },
        )
        .await
        .unwrap()
    }

    /// Lleva un intento en cola a `preparing`.
    async fn prepare(&self, run: &RunSummary) {
        start_run(
            &self.store,
            &Actor::Human,
            &StartRunInput {
                request_id: rid(),
                project_id: run.project_id.clone(),
                run_id: run.id.clone(),
                repository_id: None,
                executor: RunExecutor::TestProcess {
                    scenario: TestScenario::Success,
                },
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            begin_dispatch(&self.store, &self.token, &run.id)
                .await
                .unwrap(),
            DispatchOutcome::Ready(_)
        ));
    }

    async fn preparing(&self, project: &Project, title: &str) -> RunSummary {
        let run = self.queued(project, title).await;
        self.prepare(&run).await;
        run
    }

    async fn run_story(&self, project: &Project, story: &StorySummary) -> RunSummary {
        let run = self.queued_for(project, story).await;
        self.prepare(&run).await;
        record_worktree(&self.store, &self.token, &run.id)
            .await
            .unwrap();
        mark_running(&self.store, &self.token, &run.id)
            .await
            .unwrap()
    }

    /// Intento en `running` de una historia nueva.
    async fn running(&self, project: &Project, title: &str) -> RunSummary {
        let story = self.story(project, title, &self.agent).await;
        self.run_story(project, &story).await
    }

    async fn finish(&self, run: &RunSummary, outcome: RunOutcome) -> RunSummary {
        finish_run(&self.store, &self.token, &run.id, outcome)
            .await
            .unwrap()
    }

    async fn request(&self, run: &RunSummary) -> RunApproval {
        request_approval(
            &self.store,
            &self.token,
            &run.id,
            &ApprovalAsk {
                tool_title: "Editar recetas.py".into(),
                tool_kind: Some("edit".into()),
                scope: Some("recetas.py".into()),
                can_allow: true,
            },
        )
        .await
        .unwrap()
        .approval
    }

    async fn deliver(&self, project: &Project, story: &StorySummary) -> String {
        submit_delivery(
            &self.store,
            &Actor::Human,
            &SubmitDeliveryInput {
                request_id: rid(),
                project_id: project.id.clone(),
                story_id: story.id.clone(),
                summary: "Hecho".into(),
                references: Vec::new(),
                send_to_review: false,
            },
        )
        .await
        .unwrap()
        .id
    }

    async fn archive(&self, project: &Project, story_id: &str) {
        let story = get_story(&self.store, &project.id, story_id).await.unwrap();
        archive_story(
            &self.store,
            &ArchiveStoryInput {
                project_id: project.id.clone(),
                id: story.id.clone(),
                expected_revision: story.revision,
            },
        )
        .await
        .unwrap();
    }

    async fn accept(&self, project: &Project, story_id: &str) {
        let story = get_story(&self.store, &project.id, story_id).await.unwrap();
        accept_story(
            &self.store,
            &Actor::Human,
            &AcceptStoryInput {
                project_id: project.id.clone(),
                story_id: story.id.clone(),
                expected_revision: story.revision,
                satisfied_criteria: story.criteria.iter().map(|c| c.id.clone()).collect(),
                column_id: None,
                to_index: None,
            },
        )
        .await
        .unwrap();
    }

    async fn floors(&self) -> Vec<BuildingFloor> {
        get_building(&self.store).await.unwrap().floors
    }

    async fn floor(&self, project: &Project) -> BuildingFloor {
        let floors = self.floors().await;
        let mut own = floors.into_iter().filter(|f| f.project_id == project.id);
        let floor = own.next().unwrap();
        assert!(own.next().is_none(), "una sola planta por proyecto");
        floor
    }
}

async fn agent(store: &Store, name: &str) -> Agent {
    create_agent(
        store,
        UI,
        &CreateAgentInput {
            request_id: rid(),
            fields: fields(name),
        },
    )
    .await
    .unwrap()
}

fn fields(name: &str) -> AgentFields {
    AgentFields {
        name: name.into(),
        role: "Implementa".into(),
        provider: "Proveedor".into(),
        model: "modelo-1".into(),
        capabilities: vec![Capability::Implement],
        avatar: AvatarSpec::DEFAULT_AGENT,
        specialty: String::new(),
        instructions: String::new(),
    }
}

fn git_repo(parent: &Path, name: &str) -> String {
    let root = parent.join(name);
    std::fs::create_dir_all(root.join(".git/refs/heads")).unwrap();
    std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(root.join(".git/refs/heads/main"), format!("{SHA_A}\n")).unwrap();
    root.to_str().unwrap().into()
}

fn run_ids(floor: &BuildingFloor) -> Vec<&str> {
    floor.runs.iter().map(|r| r.run_id.as_str()).collect()
}

fn names(floors: &[BuildingFloor]) -> Vec<&str> {
    floors.iter().map(|f| f.project_name.as_str()).collect()
}

#[tokio::test]
async fn an_empty_building_has_no_floors() {
    let b = Building::new().await;
    assert!(b.floors().await.is_empty());
}

#[tokio::test]
async fn a_project_without_activity_is_a_quiet_floor() {
    let b = Building::new().await;
    let project = b.project("Tranquilo").await;
    // Historias sin intentos no son actividad.
    b.story(&project, "Sin empezar", &b.agent).await;

    let floors = b.floors().await;
    assert_eq!(
        floors,
        [BuildingFloor {
            project_id: project.id.clone(),
            project_name: "Tranquilo".into(),
            runs: Vec::new(),
            runs_truncated: false,
            waiting_approvals: 0,
            pending_deliveries: 0,
            last_activity_at: None,
        }]
    );
}

#[tokio::test]
async fn a_running_run_shows_its_story_and_its_agent_with_the_current_name() {
    let b = Building::new().await;
    let project = b.project("Recetario").await;
    let run = b.running(&project, "Buscador").await;
    let story = get_story(&b.store, &project.id, &run.story_id)
        .await
        .unwrap();
    // El nombre es el actual, no el congelado en la instantánea.
    update_agent(
        &b.store,
        &UpdateAgentInput {
            id: b.agent.id.clone(),
            expected_revision: b.agent.revision,
            fields: fields("Renombrada"),
        },
    )
    .await
    .unwrap();

    let floor = b.floor(&project).await;
    assert_eq!(floor.runs.len(), 1);
    let shown = &floor.runs[0];
    assert_eq!(shown.run_id, run.id);
    assert_eq!(shown.run_number, run.number);
    assert_eq!(shown.state, RunState::Running);
    assert_eq!(shown.story_id, story.id);
    assert_eq!(shown.story_number, story.number);
    assert_eq!(shown.story_title, "Buscador");
    assert_eq!(shown.agent_id, b.agent.id);
    assert_eq!(shown.agent_number, b.agent.number);
    assert_eq!(shown.agent_name, "Renombrada");
    assert!(!shown.waiting_approval);
    assert!(!floor.runs_truncated);
    assert_eq!(floor.last_activity_at.as_deref(), Some(&*run.updated_at));
}

#[tokio::test]
async fn only_runs_with_a_process_count_as_in_progress() {
    let b = Building::new().await;
    let project = b.project("Estados").await;

    let queued = b.queued(&project, "En cola").await;
    let completed = b.running(&project, "Completado").await;
    b.finish(&completed, RunOutcome::Exited { code: 0 }).await;
    let failed = b.running(&project, "Fallido").await;
    b.finish(&failed, RunOutcome::Exited { code: 3 }).await;
    // Cancelado en cola (directo) y cancelado con proceso (lo confirma el supervisor).
    let cancelled_queued = b.queued(&project, "Cancelado en cola").await;
    let cancelled = b.running(&project, "Cancelado").await;
    for run in [&cancelled_queued, &cancelled] {
        cancel_run(
            &b.store,
            &Actor::Human,
            &CancelRunInput {
                request_id: rid(),
                project_id: project.id.clone(),
                run_id: run.id.clone(),
            },
        )
        .await
        .unwrap();
    }
    b.finish(&cancelled, RunOutcome::Cancelled).await;

    let preparing = b.preparing(&project, "Preparando").await;
    let running = b.running(&project, "En ejecución").await;
    let waiting = b.running(&project, "Esperando").await;
    b.request(&waiting).await;

    let floor = b.floor(&project).await;
    // Del más reciente al más antiguo.
    assert_eq!(
        run_ids(&floor),
        [&*waiting.id, &*running.id, &*preparing.id]
    );
    let states: Vec<_> = floor.runs.iter().map(|r| r.state).collect();
    assert_eq!(
        states,
        [
            RunState::WaitingApproval,
            RunState::Running,
            RunState::Preparing
        ]
    );
    assert!(!run_ids(&floor).contains(&&*queued.id));
    assert!(!floor.runs_truncated);
    assert_eq!(floor.waiting_approvals, 1);
}

#[tokio::test]
async fn a_cancel_request_keeps_the_run_on_the_floor_until_the_process_stops() {
    let b = Building::new().await;
    let project = b.project("Cancelando").await;
    let run = b.running(&project, "Se cancela").await;
    b.request(&run).await;
    cancel_run(
        &b.store,
        &Actor::Human,
        &CancelRunInput {
            request_id: rid(),
            project_id: project.id.clone(),
            run_id: run.id.clone(),
        },
    )
    .await
    .unwrap();

    // El proceso sigue vivo: el intento se ve, pero ya no espera ninguna decisión.
    let floor = b.floor(&project).await;
    assert_eq!(run_ids(&floor), [&*run.id]);
    assert!(!floor.runs[0].waiting_approval);
    assert!(floor.runs[0].cancel_requested);
    assert_eq!(floor.waiting_approvals, 0);

    b.finish(&run, RunOutcome::Cancelled).await;
    assert!(b.floor(&project).await.runs.is_empty());
}

/// Las plantas con intentos en marcha no cambian de sitio mientras sus intentos avanzan
/// (pedir un permiso, registrar uso…): solo al empezar o terminar un intento. Si bailaran, un
/// clic destinado a una planta caería en otra.
#[tokio::test]
async fn floors_in_progress_keep_their_place_while_their_runs_advance() {
    let b = Building::new().await;
    let first = b.project("Primero").await;
    let second = b.project("Segundo").await;
    let third = b.project("Tercero").await;
    let first_run = b.running(&first, "Uno").await;
    let second_run = b.running(&second, "Dos").await;
    b.running(&third, "Tres").await;
    let before: Vec<String> = names(&b.floors().await)
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert!(!b.floor(&first).await.runs[0].cancel_requested);

    // Actividad en dos de ellas, en otro orden: nada se mueve.
    b.request(&first_run).await;
    b.request(&second_run).await;
    b.request(&first_run).await;
    let after: Vec<String> = names(&b.floors().await)
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(after, before);
}

#[tokio::test]
async fn projects_never_mix() {
    let b = Building::new().await;
    let other_agent = agent(&b.store, "Revisora").await;
    let alpha = b.project("Alfa").await;
    let beta = b.project("Beta").await;

    // Alfa: dos intentos (uno esperando permiso) y dos entregas pendientes.
    let alpha_waiting = b.running(&alpha, "Alfa espera").await;
    b.request(&alpha_waiting).await;
    b.request(&alpha_waiting).await;
    let alpha_running = b.running(&alpha, "Alfa trabaja").await;
    for title in ["Alfa entrega 1", "Alfa entrega 2"] {
        let story = b.story(&alpha, title, &b.agent).await;
        b.deliver(&alpha, &story).await;
    }

    // Beta: un intento de otro agente esperando permiso y una entrega pendiente.
    let beta_story = b.story(&beta, "Beta espera", &other_agent).await;
    let beta_waiting = b.run_story(&beta, &beta_story).await;
    b.request(&beta_waiting).await;
    let beta_delivered = b.story(&beta, "Beta entrega", &other_agent).await;
    b.deliver(&beta, &beta_delivered).await;

    let alpha_floor = b.floor(&alpha).await;
    assert_eq!(
        run_ids(&alpha_floor),
        [&*alpha_running.id, &*alpha_waiting.id]
    );
    assert_eq!(
        alpha_floor
            .runs
            .iter()
            .map(|r| (r.story_title.as_str(), r.waiting_approval))
            .collect::<Vec<_>>(),
        [("Alfa trabaja", false), ("Alfa espera", true)]
    );
    assert!(alpha_floor.runs.iter().all(|r| r.agent_id == b.agent.id));
    // Dos peticiones del mismo intento son un intento esperando.
    assert_eq!(alpha_floor.waiting_approvals, 1);
    assert_eq!(alpha_floor.pending_deliveries, 2);

    let beta_floor = b.floor(&beta).await;
    assert_eq!(run_ids(&beta_floor), [&*beta_waiting.id]);
    assert_eq!(beta_floor.runs[0].story_title, "Beta espera");
    assert_eq!(beta_floor.runs[0].agent_id, other_agent.id);
    assert_eq!(beta_floor.runs[0].agent_name, "Revisora");
    assert!(beta_floor.runs[0].waiting_approval);
    assert_eq!(beta_floor.waiting_approvals, 1);
    assert_eq!(beta_floor.pending_deliveries, 1);
    assert_eq!(
        beta_floor.last_activity_at.as_deref(),
        Some(
            &*kanbania_core::features::runs::get_run(&b.store, &beta.id, &beta_waiting.id)
                .await
                .unwrap()
                .run
                .updated_at
        )
    );

    // Cada planta coincide con la consulta por proyecto que ya usa la app.
    for (project, floor) in [(&alpha, &alpha_floor), (&beta, &beta_floor)] {
        let waiting = list_waiting_approvals(&b.store, &project.id).await.unwrap();
        assert_eq!(
            i64::try_from(waiting.len()).unwrap(),
            floor.waiting_approvals
        );
    }
}

#[tokio::test]
async fn an_approval_counts_only_while_pending_and_not_expired() {
    let b = Building::new().await;
    let project = b.project("Permisos").await;
    let decided_run = b.running(&project, "Decidida").await;
    let expiring_run = b.running(&project, "Caduca").await;

    let decided = b.request(&decided_run).await;
    assert_eq!(b.floor(&project).await.waiting_approvals, 1);
    decide_approval(
        &b.store,
        &Actor::Human,
        &DecideApprovalInput {
            request_id: rid(),
            project_id: project.id.clone(),
            approval_id: decided.id.clone(),
            decision: ApprovalDecision::AllowOnce,
        },
    )
    .await
    .unwrap();
    // Decidida (aunque el supervisor aún no la haya entregado): ya no espera a nadie.
    let floor = b.floor(&project).await;
    assert_eq!(floor.waiting_approvals, 0);
    assert!(floor.runs.iter().all(|r| !r.waiting_approval));

    b.request(&expiring_run).await;
    b.clock.advance(Duration::from_millis(
        u64::try_from(APPROVAL_TTL_MS).unwrap() - 1,
    ));
    let floor = b.floor(&project).await;
    assert_eq!(floor.waiting_approvals, 1);
    let shown = floor.runs.iter().find(|r| r.run_id == expiring_run.id);
    assert!(shown.unwrap().waiting_approval);

    // Caducada: el intento sigue `waiting_approval` hasta que el supervisor la resuelva, pero
    // ya no hay nada que decidir. Igual que la bandeja del proyecto.
    b.clock.advance(Duration::from_millis(1));
    let floor = b.floor(&project).await;
    assert_eq!(floor.waiting_approvals, 0);
    let shown = floor.runs.iter().find(|r| r.run_id == expiring_run.id);
    assert_eq!(shown.unwrap().state, RunState::WaitingApproval);
    assert!(!shown.unwrap().waiting_approval);
    assert!(
        list_waiting_approvals(&b.store, &project.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_delivery_counts_only_while_pending() {
    let b = Building::new().await;
    let project = b.project("Entregas").await;
    let pending = b.story(&project, "Pendiente", &b.agent).await;
    let returned = b.story(&project, "Devuelta", &b.agent).await;
    let accepted = b.story(&project, "Aceptada", &b.agent).await;

    b.deliver(&project, &pending).await;
    // Dos entregas pendientes de la misma historia son una historia por revisar.
    b.deliver(&project, &pending).await;
    let returned_delivery = b.deliver(&project, &returned).await;
    b.deliver(&project, &accepted).await;
    assert_eq!(b.floor(&project).await.pending_deliveries, 3);

    return_delivery(
        &b.store,
        &Actor::Human,
        &ReturnDeliveryInput {
            project_id: project.id.clone(),
            delivery_id: returned_delivery,
            reason: "Falta la prueba".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(b.floor(&project).await.pending_deliveries, 2);

    b.accept(&project, &accepted.id).await;
    let floor = b.floor(&project).await;
    assert_eq!(floor.pending_deliveries, 1);
    // Las entregas no son intentos: la planta no tiene actividad de ejecución.
    assert!(floor.runs.is_empty());
    assert_eq!(floor.last_activity_at, None);
}

#[tokio::test]
async fn archived_and_accepted_stories_leave_the_floor() {
    let b = Building::new().await;
    let project = b.project("Archivo").await;

    // Archivada con intento en marcha, petición pendiente y entrega pendiente.
    let archived = b.story(&project, "Se archiva", &b.agent).await;
    let archived_run = b.run_story(&project, &archived).await;
    b.request(&archived_run).await;
    b.deliver(&project, &archived).await;
    // Aceptada con intento en marcha.
    let accepted_run = b.running(&project, "Se acepta").await;
    let kept = b.running(&project, "Sigue").await;

    let before = b.floor(&project).await;
    assert_eq!(before.runs.len(), 3);
    assert_eq!(before.waiting_approvals, 1);
    assert_eq!(before.pending_deliveries, 1);

    b.archive(&project, &archived.id).await;
    b.accept(&project, &accepted_run.story_id).await;

    // El núcleo solo pide la cancelación: los dos intentos siguen `running` hasta que el
    // supervisor los pare. El edificio ya no los muestra.
    for run in [&archived_run, &accepted_run] {
        let state = kanbania_core::features::runs::get_run(&b.store, &project.id, &run.id)
            .await
            .unwrap()
            .run
            .state;
        assert!(matches!(
            state,
            RunState::Running | RunState::WaitingApproval
        ));
    }
    let after = b.floor(&project).await;
    assert_eq!(run_ids(&after), [&*kept.id]);
    assert!(!after.runs_truncated);
    assert_eq!(after.waiting_approvals, 0);
    assert_eq!(after.pending_deliveries, 0);
}

#[tokio::test]
async fn floors_are_ordered_by_runs_in_progress_then_recent_activity_then_name() {
    let b = Building::new().await;
    // Se crean en un orden que no coincide con el esperado.
    let quiet_b = b.project("beta tranquila").await;
    let old = b.project("Antigua").await;
    let busy_old = b.project("Zeta en marcha").await;
    let quiet_a = b.project("Alfa tranquila").await;
    let recent = b.project("Reciente").await;
    let busy_new = b.project("En marcha").await;

    // Actividad terminada, primero la antigua.
    let run = b.running(&old, "Vieja").await;
    b.finish(&run, RunOutcome::Exited { code: 0 }).await;
    // En marcha desde hace más tiempo.
    b.running(&busy_old, "Lleva rato").await;
    b.clock.advance(Duration::from_secs(60));
    b.running(&busy_new, "Acaba de empezar").await;
    b.clock.advance(Duration::from_secs(60));
    // Lo más reciente de todo es un intento terminado: no adelanta a las plantas en marcha.
    let run = b.running(&recent, "Nueva").await;
    b.finish(&run, RunOutcome::Exited { code: 0 }).await;
    // Un intento en cola no es «en marcha», pero sí actividad reciente.
    b.clock.advance(Duration::from_secs(60));
    b.queued(&quiet_b, "En cola").await;

    let floors = b.floors().await;
    assert_eq!(
        names(&floors),
        [
            "En marcha",
            "Zeta en marcha",
            "beta tranquila",
            "Reciente",
            "Antigua",
            "Alfa tranquila",
        ]
    );
    assert_eq!(floors[5].project_id, quiet_a.id);
    assert_eq!(floors[5].last_activity_at, None);

    // Sin actividad: por nombre, sin distinguir mayúsculas.
    let b = Building::new().await;
    for name in ["cebra", "Barco", "abeja", "Ancla"] {
        b.project(name).await;
    }
    assert_eq!(
        names(&b.floors().await),
        ["abeja", "Ancla", "Barco", "cebra"]
    );
}

#[tokio::test]
async fn a_floor_shows_at_most_twelve_runs_and_says_when_there_are_more() {
    let b = Building::new().await;
    let full = b.project("Lleno").await;
    let exact = b.project("Justo").await;

    let mut newest_first = Vec::new();
    for n in 0..=MAX_FLOOR_RUNS {
        newest_first.insert(0, b.running(&full, &format!("Historia {n}")).await.id);
    }
    for n in 0..MAX_FLOOR_RUNS {
        b.running(&exact, &format!("Justa {n}")).await;
    }
    // La más antigua espera permiso: no cabe en `runs`, pero cuenta.
    let oldest = newest_first.last().unwrap().clone();
    request_approval(
        &b.store,
        &b.token,
        &oldest,
        &ApprovalAsk {
            tool_title: "Editar".into(),
            tool_kind: None,
            scope: None,
            can_allow: true,
        },
    )
    .await
    .unwrap();

    let floor = b.floor(&full).await;
    assert_eq!(floor.runs.len(), MAX_FLOOR_RUNS);
    assert!(floor.runs_truncated);
    assert_eq!(
        run_ids(&floor),
        newest_first[..MAX_FLOOR_RUNS]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );
    assert_eq!(floor.waiting_approvals, 1);

    let floor = b.floor(&exact).await;
    assert_eq!(floor.runs.len(), MAX_FLOOR_RUNS);
    assert!(!floor.runs_truncated);
}

/// El número de sentencias no depende del número de proyectos: `get_building` ejecuta siempre
/// dos (`building/overview.rs`: una fila por proyecto y los intentos en marcha de todos), sin
/// bucles que consulten. sqlx no ofrece un contador de sentencias barato, así que aquí se
/// comprueba el resultado con muchos proyectos, cada uno con datos distintos.
#[tokio::test]
async fn thirty_projects_are_read_at_once_with_their_own_data() {
    let b = Building::new().await;
    let mut projects = Vec::new();
    for n in 0..30_usize {
        let project = b.project(&format!("Proyecto {n:02}")).await;
        // Uno de cada tres con un intento en marcha; uno de cada cinco con una entrega; uno de
        // cada seis, además, esperando permiso.
        let run = if n % 3 == 0 {
            Some(b.running(&project, &format!("Trabajo {n}")).await)
        } else {
            None
        };
        if n % 5 == 0 {
            let story = b.story(&project, &format!("Entrega {n}"), &b.agent).await;
            b.deliver(&project, &story).await;
        }
        if let (Some(run), true) = (&run, n % 6 == 0) {
            b.request(run).await;
        }
        projects.push((n, project, run));
    }

    let floors = b.floors().await;
    assert_eq!(floors.len(), 30);
    assert_eq!(floors.len(), list_projects(&b.store).await.unwrap().len());
    // Primero las diez plantas en marcha, de la más reciente a la más antigua.
    let busy: Vec<_> = floors.iter().take_while(|f| !f.runs.is_empty()).collect();
    assert_eq!(busy.len(), 10);
    assert!(floors[10..].iter().all(|f| f.runs.is_empty()));
    assert!(
        busy.windows(2)
            .all(|w| w[0].last_activity_at > w[1].last_activity_at)
    );

    for (n, project, run) in &projects {
        let floor = floors.iter().find(|f| f.project_id == project.id).unwrap();
        assert_eq!(floor.project_name, format!("Proyecto {n:02}"));
        match run {
            Some(run) => {
                assert_eq!(run_ids(floor), [&*run.id]);
                assert_eq!(floor.runs[0].story_title, format!("Trabajo {n}"));
                assert_eq!(floor.runs[0].waiting_approval, n % 6 == 0);
                assert!(floor.last_activity_at.is_some());
            }
            None => {
                assert!(floor.runs.is_empty());
                assert_eq!(floor.last_activity_at, None);
            }
        }
        assert_eq!(floor.waiting_approvals, i64::from(n % 6 == 0));
        assert_eq!(floor.pending_deliveries, i64::from(n % 5 == 0));
    }
}

/// HU-038: el intento en marcha muestra su uso y su tope en la misma lectura; lo no informado
/// sigue siendo `null`.
#[tokio::test]
async fn a_running_run_shows_its_reported_usage_and_its_cost_limit() {
    let b = Building::new().await;
    let project = b.project("Recetario").await;
    let quiet = b.running(&project, "Sin uso").await;
    let story = b.story(&project, "Con uso", &b.agent).await;
    let run = b.queued_limited(&project, &story, Some(2_000_000)).await;
    b.prepare(&run).await;
    record_worktree(&b.store, &b.token, &run.id).await.unwrap();
    let run = mark_running(&b.store, &b.token, &run.id).await.unwrap();
    let usage = RunUsage {
        input_tokens: None,
        output_tokens: None,
        cost_usd_micros: Some(750_000),
        cached_input_tokens: None,
    };
    record_run_event(
        &b.store,
        &b.token,
        &RecordRunEventInput {
            project_id: project.id.clone(),
            run_id: run.id.clone(),
            sequence: run.last_sequence + 1,
            event: RunEvent::UsageReported(usage.clone()),
        },
    )
    .await
    .unwrap();

    let floor = b.floor(&project).await;
    let shown = floor.runs.iter().find(|r| r.run_id == run.id).unwrap();
    assert_eq!(shown.usage, usage);
    assert_eq!(shown.cost_limit_usd_micros, Some(2_000_000));
    let other = floor.runs.iter().find(|r| r.run_id == quiet.id).unwrap();
    assert_eq!(other.usage, RunUsage::default());
    assert_eq!(other.cost_limit_usd_micros, None);
}
