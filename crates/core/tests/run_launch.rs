//! Crear e iniciar un intento en un paso con la indicación de la persona (HU-049): mismas
//! precondiciones y errores que `create_run` + `start_run`, una sola transacción (si el inicio
//! falla no queda ningún intento) e idempotencia por `requestId`. SQLite temporal real.

// Crate de pruebas: un fallo de preparación debe abortar la prueba.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kanbania_core::error::{CoreError, ErrorCode, ErrorPayload};
use kanbania_core::features::columns::{ColumnCategory, list_columns};
use kanbania_core::features::projects::{CreateProjectInput, Project, create_project};
use kanbania_core::features::relations::{SetStoryAgentInput, set_story_agent};
use kanbania_core::features::repositories::{LinkRepositoryInput, link_repository};
use kanbania_core::features::review::{
    AcceptStoryInput, SetBlockerInput, accept_story, set_story_blocker,
};
use kanbania_core::features::runs::{
    CostLimitChange, CreateRunInput, DispatchOutcome, RunExecutor, RunSettings, RunState,
    RunSummary, StartNewRunInput, StartRunInput, SupervisorToken, TestScenario, TextChange,
    UpdateRunSettingsInput, begin_dispatch, create_run, get_run, get_run_settings, start_new_run,
    start_run, update_run_settings,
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
use kanbania_core::platform::storage::Store;

const UI: &str = "ui";
const START_MS: i64 = 1_794_744_000_000;
const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const INSTRUCTION: &str = "Empieza por las pruebas del buscador.";

fn rid() -> String {
    uuid::Uuid::now_v7().to_string()
}

fn payload<T: std::fmt::Debug>(result: Result<T, CoreError>) -> ErrorPayload {
    result.unwrap_err().to_payload(None)
}

fn field<T: std::fmt::Debug>(result: Result<T, CoreError>) -> String {
    payload(result).field.unwrap_or_default()
}

struct Board {
    _data: tempfile::TempDir,
    repos: tempfile::TempDir,
    store: Store,
    project: Project,
    agent: Agent,
    ready: String,
}

impl Board {
    /// Tablero con un repositorio vinculado (HEAD `SHA_A`).
    async fn new() -> Self {
        let b = Self::bare().await;
        let repo = git_repo(b.repos.path());
        link_repository(
            &b.store,
            UI,
            &LinkRepositoryInput {
                request_id: rid(),
                project_id: b.project.id.clone(),
                path: repo.to_str().unwrap().into(),
            },
        )
        .await
        .unwrap();
        b
    }

    /// Tablero sin repositorios.
    async fn bare() -> Self {
        let data = tempfile::tempdir().unwrap();
        let repos = tempfile::tempdir().unwrap();
        let store = Store::open(data.path())
            .await
            .unwrap()
            .with_clock(Arc::new(ManualClock::new(START_MS)));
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
        let ready = list_columns(&store, &project.id)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.category == ColumnCategory::Ready)
            .unwrap()
            .id;
        let agent = agent(&store, "Constructor", "Implementa").await;
        Self {
            _data: data,
            repos,
            store,
            project,
            agent,
            ready,
        }
    }

    async fn story(&self, title: &str) -> StorySummary {
        create_story(
            &self.store,
            UI,
            &CreateStoryInput {
                request_id: rid(),
                project_id: self.project.id.clone(),
                title: title.into(),
                column_id: Some(self.ready.clone()),
                priority: Some(Priority::High),
            },
        )
        .await
        .unwrap()
    }

    async fn assigned(&self, title: &str) -> StorySummary {
        let s = self.story(title).await;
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

    fn input(&self, s: &StorySummary) -> StartNewRunInput {
        StartNewRunInput {
            request_id: rid(),
            project_id: self.project.id.clone(),
            story_id: s.id.clone(),
            agent_id: None,
            instruction: INSTRUCTION.into(),
            subagent_ids: Vec::new(),
            cost_limit_usd_micros: None,
            repository_id: None,
            executor: RunExecutor::TestProcess {
                scenario: TestScenario::Success,
            },
        }
    }

    /// Entrada equivalente de `create_run` (la indicación como nota).
    fn create_input(&self, input: &StartNewRunInput) -> CreateRunInput {
        CreateRunInput {
            request_id: rid(),
            project_id: input.project_id.clone(),
            story_id: input.story_id.clone(),
            agent_id: input.agent_id.clone(),
            note: Some(input.instruction.clone()),
            subagent_ids: input.subagent_ids.clone(),
            cost_limit_usd_micros: input.cost_limit_usd_micros,
        }
    }

    /// `create_run` + `start_run` encadenados (la vía de dos pasos de antes de HU-049).
    async fn two_steps(&self, input: &StartNewRunInput) -> Result<RunSummary, CoreError> {
        let run = create_run(&self.store, &Actor::Human, &self.create_input(input)).await?;
        start_run(
            &self.store,
            &Actor::Human,
            &StartRunInput {
                request_id: rid(),
                project_id: input.project_id.clone(),
                run_id: run.id,
                repository_id: input.repository_id.clone(),
                executor: input.executor,
            },
        )
        .await
    }

    async fn run_count(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM runs")
            .fetch_one(self.store.reader())
            .await
            .unwrap()
    }

    async fn start_request_count(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM run_start_requests")
            .fetch_one(self.store.reader())
            .await
            .unwrap()
    }

    /// Falla con `start_new_run` sin dejar nada y con el mismo error que la vía de dos pasos.
    async fn rejects_like_two_steps(&self, input: &StartNewRunInput) -> ErrorPayload {
        let (runs, requests) = (self.run_count().await, self.start_request_count().await);
        let error = payload(start_new_run(&self.store, &Actor::Human, input).await);
        assert_eq!(self.run_count().await, runs, "no queda ningún intento");
        assert_eq!(self.start_request_count().await, requests);
        let before = payload(self.two_steps(input).await);
        assert_eq!(
            (error.code, &error.field, &error.message),
            (before.code, &before.field, &before.message),
            "mismo error que crear + iniciar"
        );
        error
    }

    async fn settings(
        &self,
        claude: Option<&Path>,
        codex: Option<&Path>,
    ) -> Result<RunSettings, CoreError> {
        let current = get_run_settings(&self.store).await.unwrap();
        update_run_settings(
            &self.store,
            &Actor::Human,
            &UpdateRunSettingsInput {
                expected_revision: current.revision,
                max_concurrency: current.max_concurrency,
                timeout_minutes: current.timeout_minutes,
                claude_acp_path: claude.map(|p| p.to_str().unwrap().to_owned()),
                codex_acp_path: codex.map(|p| p.to_str().unwrap().to_owned()),
                node_path: None,
                retention_days: None,
                idle_minutes: None,
                approval_notifications: false,
                default_cost_limit_usd_micros: CostLimitChange::Keep,
                local_model_base_url: TextChange::Keep,
                local_model_name: TextChange::Keep,
            },
        )
        .await
    }

    /// Ejecutable falso del adaptador (nunca se lanza en estas pruebas).
    fn adapter(&self, name: &str) -> PathBuf {
        let path = self.repos.path().join(name);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        set_mode(&path, 0o755);
        path
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) {}

async fn agent(store: &Store, name: &str, role: &str) -> Agent {
    create_agent(
        store,
        UI,
        &CreateAgentInput {
            request_id: rid(),
            fields: AgentFields {
                name: name.into(),
                role: role.into(),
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
    .unwrap()
}

/// Repositorio falso: solo los archivos de `.git` que lee el núcleo para el HEAD.
fn git_repo(parent: &Path) -> PathBuf {
    let root = parent.join("repo");
    std::fs::create_dir_all(root.join(".git/refs/heads")).unwrap();
    std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(root.join(".git/refs/heads/main"), format!("{SHA_A}\n")).unwrap();
    root
}

#[tokio::test]
async fn a_new_run_is_created_and_requested_in_one_step_with_the_instruction() {
    let b = Board::new().await;
    let s = b.assigned("Buscador").await;
    let input = StartNewRunInput {
        instruction: format!("  {INSTRUCTION}\r\nY después, la documentación.\n"),
        ..b.input(&s)
    };
    let run = start_new_run(&b.store, &Actor::Human, &input)
        .await
        .unwrap();
    assert_eq!(run.state, RunState::Queued);
    assert_eq!(run.agent_id, b.agent.id);
    assert_eq!(run.number, 1);
    assert!(run.start_requested_at.is_some());
    // Los mismos eventos que crear + iniciar: solo el de `queued` (iniciar no añade eventos).
    assert_eq!(run.last_sequence, 1);

    let detail = get_run(&b.store, &b.project.id, &run.id).await.unwrap();
    assert!(detail.snapshot_intact);
    let frozen = format!("{INSTRUCTION}\nY después, la documentación.");
    assert_eq!(detail.snapshot.note.as_deref(), Some(frozen.as_str()));
    let instructions = &detail.snapshot.instructions;
    let section = instructions
        .split("## Nota de la persona")
        .nth(1)
        .expect("sección «Nota de la persona»");
    assert!(section.contains(INSTRUCTION), "{instructions}");
    let request = detail.start_request.expect("petición de inicio");
    assert_eq!(
        request.executor,
        RunExecutor::TestProcess {
            scenario: TestScenario::Success
        }
    );
    assert_eq!(detail.events.len(), 1);

    // El supervisor lo despacha como cualquier intento iniciado.
    let token = SupervisorToken::claim(&b.store).unwrap();
    assert!(matches!(
        begin_dispatch(&b.store, &token, &run.id).await.unwrap(),
        DispatchOutcome::Ready(_)
    ));
}

#[tokio::test]
async fn the_instruction_is_required_and_validated_as_a_note() {
    let b = Board::new().await;
    let s = b.assigned("Indicaciones").await;
    for bad in ["", "  \r\n\t ", "x".repeat(4_001).as_str()] {
        let error = payload(
            start_new_run(
                &b.store,
                &Actor::Human,
                &StartNewRunInput {
                    instruction: bad.into(),
                    ..b.input(&s)
                },
            )
            .await,
        );
        assert_eq!(error.code, ErrorCode::Validation);
        assert_eq!(error.field.as_deref(), Some("instruction"));
    }
    let empty = payload(
        start_new_run(
            &b.store,
            &Actor::Human,
            &StartNewRunInput {
                instruction: String::new(),
                ..b.input(&s)
            },
        )
        .await,
    );
    assert_eq!(empty.message, "Escribe la indicación para el agente.");
    for bad in [
        "usa kbia_0123456789abcdef0123",
        "Usa AKIAIOSFODNN7EXAMPLE",
        "oculto\u{202E}",
        "campana\u{7}",
    ] {
        let error = payload(
            start_new_run(
                &b.store,
                &Actor::Human,
                &StartNewRunInput {
                    instruction: bad.into(),
                    ..b.input(&s)
                },
            )
            .await,
        );
        assert_eq!(error.field.as_deref(), Some("instruction"), "{bad}");
        assert!(!error.message.contains("kbia_"), "{}", error.message);
    }
    assert_eq!(b.run_count().await, 0);
    // 4 000 caracteres exactos (con varios bytes cada uno) sí caben.
    start_new_run(
        &b.store,
        &Actor::Human,
        &StartNewRunInput {
            instruction: "ñ".repeat(4_000),
            ..b.input(&s)
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn only_people_start_runs() {
    let b = Board::new().await;
    let s = b.assigned("Personas").await;
    let agent = Actor::Agent {
        agent_id: b.agent.id.clone(),
    };
    let error = start_new_run(&b.store, &agent, &b.input(&s))
        .await
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::Forbidden);
    assert_eq!(b.run_count().await, 0);
}

#[tokio::test]
async fn unrunnable_stories_fail_like_creating_and_starting() {
    let b = Board::new().await;

    // Sin agente asignado ni indicado, y agente inexistente.
    let unassigned = b.story("Sin agente").await;
    let error = b.rejects_like_two_steps(&b.input(&unassigned)).await;
    assert_eq!(error.field.as_deref(), Some("agentId"));
    let error = b
        .rejects_like_two_steps(&StartNewRunInput {
            agent_id: Some("no-existe".into()),
            ..b.input(&unassigned)
        })
        .await;
    assert_eq!(error.code, ErrorCode::NotFound);
    // Agente indicado explícitamente.
    let explicit = start_new_run(
        &b.store,
        &Actor::Human,
        &StartNewRunInput {
            agent_id: Some(b.agent.id.clone()),
            ..b.input(&unassigned)
        },
    )
    .await
    .unwrap();
    assert_eq!(explicit.agent_id, b.agent.id);

    // Bloqueada.
    let blocked = b.assigned("Bloqueada").await;
    set_story_blocker(
        &b.store,
        &Actor::Human,
        &SetBlockerInput {
            project_id: b.project.id.clone(),
            story_id: blocked.id.clone(),
            reason: Some("Esperando acceso".into()),
        },
    )
    .await
    .unwrap();
    let error = b.rejects_like_two_steps(&b.input(&blocked)).await;
    assert!(error.message.contains("bloqueada"), "{}", error.message);

    // Aceptada.
    let accepted = b.assigned("Aceptada").await;
    let current = get_story(&b.store, &b.project.id, &accepted.id)
        .await
        .unwrap();
    let detail = update_story(
        &b.store,
        &UpdateStoryInput {
            project_id: b.project.id.clone(),
            id: accepted.id.clone(),
            expected_revision: current.revision,
            title: current.title.clone(),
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
            story_id: accepted.id.clone(),
            expected_revision: detail.revision,
            satisfied_criteria: detail.criteria.iter().map(|c| c.id.clone()).collect(),
            column_id: None,
            to_index: None,
        },
    )
    .await
    .unwrap();
    let error = b.rejects_like_two_steps(&b.input(&accepted)).await;
    assert!(error.message.contains("aceptada"), "{}", error.message);

    // Archivada.
    let archived = b.assigned("Archivada").await;
    archive_story(
        &b.store,
        &ArchiveStoryInput {
            project_id: b.project.id.clone(),
            id: archived.id.clone(),
            expected_revision: archived.revision,
        },
    )
    .await
    .unwrap();
    let error = b.rejects_like_two_steps(&b.input(&archived)).await;
    assert!(error.message.contains("archivada"), "{}", error.message);

    // Con un intento activo (el creado con el agente explícito).
    let busy = StartNewRunInput {
        agent_id: Some(b.agent.id.clone()),
        ..b.input(&unassigned)
    };
    let runs = b.run_count().await;
    let error = payload(start_new_run(&b.store, &Actor::Human, &busy).await);
    assert_eq!(error.code, ErrorCode::RunActive);
    assert_eq!(b.run_count().await, runs);
    let before = payload(create_run(&b.store, &Actor::Human, &b.create_input(&busy)).await);
    assert_eq!((error.code, error.message), (before.code, before.message));

    // Otro proyecto → no encontrado.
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
    let blocked_input = b.input(&blocked);
    let error = payload(
        start_new_run(
            &b.store,
            &Actor::Human,
            &StartNewRunInput {
                project_id: other.id,
                ..blocked_input
            },
        )
        .await,
    );
    assert_eq!(error.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn a_failing_start_leaves_no_queued_run() {
    let b = Board::new().await;

    // Sin adaptador configurado → `executor`, ni intento ni petición. Una historia por caso:
    // la vía de dos pasos deja su intento en cola.
    for executor in [
        RunExecutor::ClaudeAcp,
        RunExecutor::CodexAcp,
        RunExecutor::CodexLocal,
        RunExecutor::ClaudeApiKey,
    ] {
        let s = b.assigned(&format!("Atómica {executor:?}")).await;
        let error = b
            .rejects_like_two_steps(&StartNewRunInput {
                executor,
                cost_limit_usd_micros: Some(1_000_000),
                ..b.input(&s)
            })
            .await;
        assert_eq!(error.field.as_deref(), Some("executor"), "{executor:?}");
    }
    // La vía de dos pasos sí dejaba intentos en cola: los quitamos de la cuenta.
    let leftovers = b.run_count().await;
    assert!(leftovers > 0);

    // Con los adaptadores configurados: clave de API sin tope y modelo local sin configurar.
    let claude = b.adapter("claude-acp");
    let codex = b.adapter("codex-acp");
    b.settings(Some(&claude), Some(&codex)).await.unwrap();
    let fresh = b.assigned("Atómica 2").await;
    let error = b
        .rejects_like_two_steps(&StartNewRunInput {
            executor: RunExecutor::ClaudeApiKey,
            ..b.input(&fresh)
        })
        .await;
    assert_eq!(error.field.as_deref(), Some("executor"));
    assert!(error.message.contains("tope de gasto"), "{}", error.message);
    let fresh = b.assigned("Atómica 3").await;
    let error = b
        .rejects_like_two_steps(&StartNewRunInput {
            executor: RunExecutor::CodexLocal,
            ..b.input(&fresh)
        })
        .await;
    assert_eq!(error.field.as_deref(), Some("executor"));
    assert!(error.message.contains("modelo local"), "{}", error.message);

    // Con tope, la clave de API sí se pide (la clave se lee al despachar, no aquí).
    let fresh = b.assigned("Atómica 4").await;
    let run = start_new_run(
        &b.store,
        &Actor::Human,
        &StartNewRunInput {
            executor: RunExecutor::ClaudeApiKey,
            cost_limit_usd_micros: Some(1_000_000),
            ..b.input(&fresh)
        },
    )
    .await
    .unwrap();
    assert_eq!(run.cost_limit_usd_micros, Some(1_000_000));
    assert!(run.start_requested_at.is_some());

    // Tope fuera de rango → `costLimitUsdMicros`, antes de nada.
    let fresh = b.assigned("Atómica 5").await;
    let runs = b.run_count().await;
    assert_eq!(
        field(
            start_new_run(
                &b.store,
                &Actor::Human,
                &StartNewRunInput {
                    cost_limit_usd_micros: Some(1),
                    ..b.input(&fresh)
                },
            )
            .await
        ),
        "costLimitUsdMicros"
    );
    assert_eq!(b.run_count().await, runs);
}

#[tokio::test]
async fn the_repository_must_be_in_the_snapshot_and_linked() {
    // Sin repositorios vinculados: no hay commit desde el que crear el worktree.
    let bare = Board::bare().await;
    let s = bare.assigned("Sin repositorio").await;
    let error = bare.rejects_like_two_steps(&bare.input(&s)).await;
    assert_eq!(error.field.as_deref(), Some("repositoryId"));
    assert!(
        error.message.contains("ningún repositorio"),
        "{}",
        error.message
    );

    // Un repositorio que no está en la instantánea (o un id vacío).
    let b = Board::new().await;
    let s = b.assigned("Repositorio ajeno").await;
    let error = b
        .rejects_like_two_steps(&StartNewRunInput {
            repository_id: Some("no-esta".into()),
            ..b.input(&s)
        })
        .await;
    assert_eq!(error.field.as_deref(), Some("repositoryId"));
    let runs = b.run_count().await;
    assert_eq!(
        field(
            start_new_run(
                &b.store,
                &Actor::Human,
                &StartNewRunInput {
                    repository_id: Some(String::new()),
                    ..b.input(&s)
                },
            )
            .await
        ),
        "repositoryId"
    );
    assert_eq!(b.run_count().await, runs);
}

#[tokio::test]
async fn subagents_are_validated_as_when_creating() {
    let b = Board::new().await;
    let s = b.assigned("Subagentes").await;
    let helper = agent(&b.store, "Revisor", "Revisa").await;

    // Repetido (sin leer la base) y el propio coordinador (en la transacción).
    for ids in [
        vec![helper.id.clone(), helper.id.clone()],
        vec![b.agent.id.clone()],
        vec!["no-existe".to_owned()],
    ] {
        let error = b
            .rejects_like_two_steps(&StartNewRunInput {
                subagent_ids: ids,
                ..b.input(&s)
            })
            .await;
        assert_eq!(error.field.as_deref(), Some("subagentIds"));
    }

    let fresh = b.assigned("Subagentes bien").await;
    let run = start_new_run(
        &b.store,
        &Actor::Human,
        &StartNewRunInput {
            subagent_ids: vec![helper.id.clone()],
            ..b.input(&fresh)
        },
    )
    .await
    .unwrap();
    let detail = get_run(&b.store, &b.project.id, &run.id).await.unwrap();
    assert_eq!(detail.snapshot.subagents.len(), 1);
    assert_eq!(detail.snapshot.subagents[0].agent_id, helper.id);
}

#[tokio::test]
async fn retries_are_idempotent_by_request_id() {
    let b = Board::new().await;
    let s = b.assigned("Reintentos").await;
    let input = b.input(&s);
    let first = start_new_run(&b.store, &Actor::Human, &input)
        .await
        .unwrap();
    // El reintento devuelve el resultado original, sin volver a leer el disco: aunque el
    // repositorio ya no exista.
    std::fs::remove_dir_all(b.repos.path().join("repo")).unwrap();
    let again = start_new_run(&b.store, &Actor::Human, &input)
        .await
        .unwrap();
    assert_eq!(again, first);
    assert_eq!(b.run_count().await, 1);
    assert_eq!(b.start_request_count().await, 1);

    // Mismo `requestId` con otro contenido → conflicto de idempotencia.
    for other in [
        StartNewRunInput {
            instruction: "Otra indicación".into(),
            ..input.clone()
        },
        StartNewRunInput {
            executor: RunExecutor::TestProcess {
                scenario: TestScenario::Fail,
            },
            ..input.clone()
        },
        StartNewRunInput {
            cost_limit_usd_micros: Some(1_000_000),
            ..input.clone()
        },
    ] {
        let error = start_new_run(&b.store, &Actor::Human, &other)
            .await
            .unwrap_err();
        assert_eq!(error.code(), ErrorCode::IdempotencyConflict);
    }
    // El recibo es de una operación propia: el mismo `requestId` en `create_run` es otra
    // operación → conflicto, nunca el resultado de esta.
    let other_story = b.assigned("Otra").await;
    let created = create_run(
        &b.store,
        &Actor::Human,
        &CreateRunInput {
            request_id: input.request_id.clone(),
            ..b.create_input(&b.input(&other_story))
        },
    )
    .await;
    assert_eq!(created.unwrap_err().code(), ErrorCode::IdempotencyConflict);
    assert_eq!(b.run_count().await, 1);
}
