//! Uso y coste por intento (HU-038) con SQLite temporal real y reloj controlado: tope de gasto
//! al crear, tope por defecto en la configuración, tokens de caché y motivo del tope.

// Crate de pruebas: un fallo de preparación debe abortar la prueba.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;

use kanbania_core::error::{CoreError, ErrorCode};
use kanbania_core::features::columns::{ColumnCategory, list_columns};
use kanbania_core::features::projects::{CreateProjectInput, Project, create_project};
use kanbania_core::features::relations::{SetStoryAgentInput, set_story_agent};
use kanbania_core::features::runs::{
    CostLimitChange, CreateRunInput, MAX_COST_LIMIT_USD_MICROS, MIN_COST_LIMIT_USD_MICROS,
    RecordRunEventInput, RunEvent, RunOutcome, RunState, RunSummary, RunUsage, SupervisorToken,
    UpdateRunSettingsInput, create_run, finish_run, get_run, get_run_settings, record_run_event,
    supervised_run, update_run_settings,
};
use kanbania_core::features::stories::{CreateStoryInput, Priority, StorySummary, create_story};
use kanbania_core::features::team::{
    Agent, AgentFields, AvatarSpec, Capability, CreateAgentInput, create_agent,
};
use kanbania_core::platform::actor::Actor;
use kanbania_core::platform::clock::ManualClock;
use kanbania_core::platform::storage::Store;

const UI: &str = "ui";
const START_MS: i64 = 1_794_744_000_000;

fn rid() -> String {
    uuid::Uuid::now_v7().to_string()
}

fn field<T: std::fmt::Debug>(result: Result<T, CoreError>) -> (ErrorCode, String) {
    let error = result.unwrap_err();
    let code = error.code();
    (code, error.to_payload(None).field.unwrap_or_default())
}

struct Board {
    _data: tempfile::TempDir,
    store: Store,
    project: Project,
    agent: Agent,
    ready: String,
    token: SupervisorToken,
}

impl Board {
    async fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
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
        let agent = create_agent(
            &store,
            UI,
            &CreateAgentInput {
                request_id: rid(),
                fields: AgentFields {
                    name: "Constructor".into(),
                    role: "Implementa".into(),
                    provider: "Anthropic".into(),
                    model: "claude".into(),
                    capabilities: vec![Capability::Implement],
                    avatar: AvatarSpec::DEFAULT_AGENT,
                    specialty: String::new(),
                    instructions: String::new(),
                },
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
        let token = SupervisorToken::claim(&store).unwrap();
        Self {
            _data: data,
            store,
            project,
            agent,
            ready,
            token,
        }
    }

    async fn story(&self) -> StorySummary {
        let story = create_story(
            &self.store,
            UI,
            &CreateStoryInput {
                request_id: rid(),
                project_id: self.project.id.clone(),
                title: "Historia".into(),
                column_id: Some(self.ready.clone()),
                priority: Some(Priority::High),
            },
        )
        .await
        .unwrap();
        set_story_agent(
            &self.store,
            &SetStoryAgentInput {
                project_id: self.project.id.clone(),
                story_id: story.id.clone(),
                agent_id: Some(self.agent.id.clone()),
            },
        )
        .await
        .unwrap();
        story
    }

    fn input(&self, story: &StorySummary, limit: Option<i64>) -> CreateRunInput {
        CreateRunInput {
            request_id: rid(),
            project_id: self.project.id.clone(),
            story_id: story.id.clone(),
            agent_id: None,
            note: None,
            subagent_ids: Vec::new(),
            cost_limit_usd_micros: limit,
        }
    }

    async fn run(&self, limit: Option<i64>) -> RunSummary {
        let story = self.story().await;
        create_run(&self.store, &Actor::Human, &self.input(&story, limit))
            .await
            .unwrap()
    }

    async fn report(&self, run_id: &str, usage: RunUsage) -> Result<RunSummary, CoreError> {
        let current = supervised_run(&self.store, &self.token, run_id).await?;
        record_run_event(
            &self.store,
            &self.token,
            &RecordRunEventInput {
                project_id: self.project.id.clone(),
                run_id: run_id.into(),
                sequence: current.last_sequence + 1,
                event: RunEvent::UsageReported(usage),
            },
        )
        .await
        .map(|recorded| recorded.run)
    }

    async fn settings(&self, change: CostLimitChange) -> Result<Option<i64>, CoreError> {
        let current = get_run_settings(&self.store).await.unwrap();
        update_run_settings(
            &self.store,
            &Actor::Human,
            &UpdateRunSettingsInput {
                expected_revision: current.revision,
                max_concurrency: current.max_concurrency,
                timeout_minutes: current.timeout_minutes,
                claude_acp_path: None,
                codex_acp_path: None,
                node_path: None,
                approval_notifications: current.approval_notifications,
                retention_days: None,
                idle_minutes: None,
                default_cost_limit_usd_micros: change,
                local_model_base_url: kanbania_core::features::runs::TextChange::Keep,
                local_model_name: kanbania_core::features::runs::TextChange::Keep,
            },
        )
        .await
        .map(|settings| settings.default_cost_limit_usd_micros)
    }
}

fn usage(input: Option<i64>, cost: Option<i64>, cached: Option<i64>) -> RunUsage {
    RunUsage {
        input_tokens: input,
        output_tokens: None,
        cost_usd_micros: cost,
        cached_input_tokens: cached,
    }
}

#[tokio::test]
async fn a_run_keeps_the_cost_limit_it_was_created_with() {
    let b = Board::new().await;
    let limited = b.run(Some(5_000_000)).await;
    assert_eq!(limited.cost_limit_usd_micros, Some(5_000_000));
    let detail = get_run(&b.store, &b.project.id, &limited.id).await.unwrap();
    assert_eq!(detail.run.cost_limit_usd_micros, Some(5_000_000));
    // Sin tope: `null`, nunca 0; uso sin informar, todo `null`.
    let free = b.run(None).await;
    assert_eq!(free.cost_limit_usd_micros, None);
    assert_eq!(free.usage, RunUsage::default());
    // Límites exactos (0,01 y 1 000 USD).
    for limit in [MIN_COST_LIMIT_USD_MICROS, MAX_COST_LIMIT_USD_MICROS] {
        assert_eq!(b.run(Some(limit)).await.cost_limit_usd_micros, Some(limit));
    }
}

#[tokio::test]
async fn a_cost_limit_out_of_range_is_rejected_before_creating_anything() {
    let b = Board::new().await;
    let story = b.story().await;
    for bad in [0, -1, 9_999, 1_000_000_001, i64::MAX] {
        let (code, name) =
            field(create_run(&b.store, &Actor::Human, &b.input(&story, Some(bad))).await);
        assert_eq!(
            (code, name.as_str()),
            (ErrorCode::Validation, "costLimitUsdMicros"),
            "{bad}"
        );
    }
    // Nada se creó: el primer intento válido es el #1.
    let run = create_run(&b.store, &Actor::Human, &b.input(&story, Some(10_000)))
        .await
        .unwrap();
    assert_eq!(run.number, 1);
}

#[tokio::test]
async fn the_cost_limit_is_part_of_the_idempotent_request() {
    let b = Board::new().await;
    let story = b.story().await;
    let input = b.input(&story, Some(1_000_000));
    let first = create_run(&b.store, &Actor::Human, &input).await.unwrap();
    let again = create_run(&b.store, &Actor::Human, &input).await.unwrap();
    assert_eq!(first.id, again.id);
    let other = CreateRunInput {
        cost_limit_usd_micros: Some(2_000_000),
        ..input
    };
    assert_eq!(
        create_run(&b.store, &Actor::Human, &other)
            .await
            .unwrap_err()
            .code(),
        ErrorCode::IdempotencyConflict
    );
}

#[tokio::test]
async fn the_default_cost_limit_can_be_set_changed_kept_and_removed() {
    let b = Board::new().await;
    assert_eq!(
        get_run_settings(&b.store)
            .await
            .unwrap()
            .default_cost_limit_usd_micros,
        None
    );
    assert_eq!(
        b.settings(CostLimitChange::Set(5_000_000)).await.unwrap(),
        Some(5_000_000)
    );
    assert_eq!(
        b.settings(CostLimitChange::Set(2_000_000)).await.unwrap(),
        Some(2_000_000)
    );
    // Guardar otra cosa sin el campo no lo toca.
    assert_eq!(
        b.settings(CostLimitChange::Keep).await.unwrap(),
        Some(2_000_000)
    );
    assert_eq!(b.settings(CostLimitChange::Clear).await.unwrap(), None);
    assert_eq!(b.settings(CostLimitChange::Keep).await.unwrap(), None);
    for bad in [0, 9_999, 1_000_000_001] {
        let (code, name) = field(b.settings(CostLimitChange::Set(bad)).await);
        assert_eq!(
            (code, name.as_str()),
            (ErrorCode::Validation, "defaultCostLimitUsdMicros")
        );
    }
    // Cambiar el tope por defecto no cambia los intentos ya creados.
    b.settings(CostLimitChange::Set(3_000_000)).await.unwrap();
    let run = b.run(None).await;
    assert_eq!(run.cost_limit_usd_micros, None);
}

#[test]
fn the_default_cost_limit_distinguishes_absent_null_and_a_number() {
    let base = serde_json::json!({
        "expectedRevision": 1,
        "maxConcurrency": 2,
        "timeoutMinutes": 30,
        "claudeAcpPath": null,
        "codexAcpPath": null,
        "nodePath": null,
        "approvalNotifications": false,
    });
    let parse = |extra: Option<serde_json::Value>| {
        let mut value = base.clone();
        if let Some(extra) = extra {
            value["defaultCostLimitUsdMicros"] = extra;
        }
        serde_json::from_value::<UpdateRunSettingsInput>(value)
            .unwrap()
            .default_cost_limit_usd_micros
    };
    assert_eq!(parse(None), CostLimitChange::Keep);
    assert_eq!(parse(Some(serde_json::Value::Null)), CostLimitChange::Clear);
    assert_eq!(
        parse(Some(serde_json::json!(5_000_000))),
        CostLimitChange::Set(5_000_000)
    );
    let mut text = base.clone();
    text["defaultCostLimitUsdMicros"] = serde_json::json!("5");
    assert!(serde_json::from_value::<UpdateRunSettingsInput>(text).is_err());
}

#[tokio::test]
async fn cached_input_tokens_are_a_cumulative_total() {
    let b = Board::new().await;
    let run = b.run(None).await;
    let after = b
        .report(&run.id, usage(Some(100), None, Some(1_000)))
        .await
        .unwrap();
    assert_eq!(after.usage, usage(Some(100), None, Some(1_000)));
    // Lo que no se informa se conserva.
    let after = b
        .report(&run.id, usage(None, Some(20_000), None))
        .await
        .unwrap();
    assert_eq!(after.usage, usage(Some(100), Some(20_000), Some(1_000)));
    // Un total de caché menor es un error del emisor.
    let (code, name) = field(b.report(&run.id, usage(None, None, Some(999))).await);
    assert_eq!((code, name.as_str()), (ErrorCode::Validation, "event"));
    let (code, _) = field(b.report(&run.id, usage(None, None, Some(-1))).await);
    assert_eq!(code, ErrorCode::Validation);
    let stored: (Option<i64>,) =
        sqlx::query_as("SELECT cached_input_tokens FROM runs WHERE id = ?")
            .bind(&run.id)
            .fetch_one(b.store.reader())
            .await
            .unwrap();
    assert_eq!(stored, (Some(1_000),));
}

#[tokio::test]
async fn usage_events_recorded_before_hu038_are_still_read() {
    let b = Board::new().await;
    let run = b.run(None).await;
    // Un evento con la forma anterior (sin `cachedInputTokens`), tal como lo guardaba la app.
    let old = r#"{"kind":"usage_reported","inputTokens":7,"outputTokens":3,"costUsdMicros":null}"#;
    let event: RunEvent = serde_json::from_str(old).unwrap();
    assert_eq!(
        event,
        RunEvent::UsageReported(RunUsage {
            input_tokens: Some(7),
            output_tokens: Some(3),
            cost_usd_micros: None,
            cached_input_tokens: None,
        })
    );
    let (run_id, old_payload) = (run.id.clone(), old.to_owned());
    b.store
        .write(move |conn| {
            Box::pin(async move {
                sqlx::query(
                    "INSERT INTO run_events (run_id, sequence, kind, payload, at_ms) \
                     VALUES (?, 2, 'usage_reported', ?, 0)",
                )
                .bind(&run_id)
                .bind(&old_payload)
                .execute(&mut *conn)
                .await?;
                sqlx::query(
                    "UPDATE runs SET last_sequence = 2, input_tokens = 7, output_tokens = 3 \
                     WHERE id = ?",
                )
                .bind(&run_id)
                .execute(&mut *conn)
                .await?;
                Ok::<_, CoreError>(())
            })
        })
        .await
        .unwrap();
    let detail = get_run(&b.store, &b.project.id, &run.id).await.unwrap();
    assert_eq!(detail.events.last().unwrap().event, event);
    assert_eq!(detail.run.usage.cached_input_tokens, None);
}

#[test]
fn only_increases_over_the_stored_totals_are_reported() {
    let stored = usage(Some(100), Some(5_000), None);
    // Un total menor o igual se omite (p. ej. ceros de un resultado de error).
    assert_eq!(
        stored.increase_over(&usage(Some(0), Some(5_000), Some(10))),
        usage(None, None, Some(10))
    );
    assert!(
        stored
            .increase_over(&usage(Some(100), None, None))
            .is_empty()
    );
    assert_eq!(
        stored.increase_over(&usage(Some(150), Some(6_000), None)),
        usage(Some(150), Some(6_000), None)
    );
}

#[tokio::test]
async fn reaching_the_cost_limit_fails_the_run_with_a_reason_of_the_core() {
    let b = Board::new().await;
    for (limit, reason) in [
        (
            Some(2_500_000),
            "Alcanzó el tope de gasto de 2,50 USD (coste estimado que informa el agente).",
        ),
        (
            None,
            "Alcanzó el tope de gasto (coste estimado que informa el agente).",
        ),
    ] {
        let run = b.run(limit).await;
        // Un intento en cola no tiene proceso, pero la transición `queued → failed` existe: el
        // motivo es lo que se comprueba aquí (el recorrido completo está en el runner).
        let ended = finish_run(&b.store, &b.token, &run.id, RunOutcome::CostLimitReached)
            .await
            .unwrap();
        assert_eq!(ended.state, RunState::Failed);
        assert_eq!(ended.end_reason.as_deref(), Some(reason));
    }
}

#[tokio::test]
async fn the_supervisor_reads_runs_only_with_its_token() {
    let b = Board::new().await;
    let run = b.run(None).await;
    assert_eq!(
        supervised_run(&b.store, &b.token, &run.id)
            .await
            .unwrap()
            .id,
        run.id
    );
    let other = tempfile::tempdir().unwrap();
    let foreign = Store::open(other.path()).await.unwrap();
    let foreign_token = SupervisorToken::claim(&foreign).unwrap();
    assert_eq!(
        supervised_run(&b.store, &foreign_token, &run.id)
            .await
            .unwrap_err()
            .code(),
        ErrorCode::Forbidden
    );
    assert_eq!(
        supervised_run(&b.store, &b.token, "no-existe")
            .await
            .unwrap_err()
            .code(),
        ErrorCode::NotFound
    );
}
