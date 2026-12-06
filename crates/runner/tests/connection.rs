//! Asistente de conexión de agentes (HU-046) con el agente falso `kanbania-fake-acp`: estado de
//! cada vía comprobado de verdad (SQLite temporal real, adaptador lanzado de verdad) e inicio de
//! sesión por ACP (Codex) y por proceso (Claude Code), con cancelación y límite de tiempo.
//! Nunca se lanza un adaptador real ni se usa la red: eso solo lo hace el propietario.

#![cfg(feature = "supervisor")]
#![allow(clippy::unwrap_used, clippy::panic)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use kanbania_core::error::{CoreError, ErrorCode};
use kanbania_core::features::agent_connection::{
    AgentConnection, ConnectionStepKind, ConnectionStepState, SignInOutcome,
};
use kanbania_core::features::runs::{
    AcpAgent, CostLimitChange, TextChange, UpdateRunSettingsInput, get_run_settings,
    update_run_settings,
};
use kanbania_core::platform::actor::Actor;
use kanbania_core::platform::secrets::{MemorySecretStore, SecretStore, SecretValue};
use kanbania_core::platform::storage::Store;
use kanbania_runner::acp::SignInGate;
use kanbania_runner::connection::{ConnectionConfig, check_agent_connection, start_agent_sign_in};
use kanbania_runner::guard::GuardLauncher;
use kanbania_runner::supervisor::SecretStoreHandle;

const FAKE_ACP: &str = env!("CARGO_BIN_EXE_kanbania-fake-acp");
const TEST_PROCESS: &str = env!("CARGO_BIN_EXE_kanbania-test-process");
/// Lo que el agente falso escribe o declara y nunca debe salir del runner (si cambia en
/// `src/bin/kanbania-fake-acp/scenarios.rs`, cámbialo aquí).
const SECRETS: [&str; 7] = [
    "persona.ficticia@example.invalid",
    "example.invalid",
    "CODIGO-SECRETO",
    "CUENTA-SECRETA",
    "ORGANIZACION-SECRETA",
    "PLAN-SECRETO",
    "META-SECRETO",
];
const FAKE_API_KEY: &str = "sk-ant-api03-CLAVEFICTICIA0123456789abcdefXYZ_-ficticia";

struct Env {
    _dir: tempfile::TempDir,
    base: PathBuf,
    data_dir: PathBuf,
    store: Store,
    adapter: PathBuf,
    log: PathBuf,
}

impl Env {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(dir.path()).unwrap();
        let data_dir = base.join("datos con espacios");
        std::fs::create_dir(&data_dir).unwrap();
        let adapter_dir = base.join("adaptador con espacios");
        std::fs::create_dir(&adapter_dir).unwrap();
        let adapter = adapter_dir.join(if cfg!(windows) {
            "agente falso.exe"
        } else {
            "agente falso"
        });
        std::fs::copy(FAKE_ACP, &adapter).unwrap();
        let store = Store::open(&data_dir).await.unwrap();
        let env = Self {
            log: base.join("registro del falso.txt"),
            _dir: dir,
            base,
            data_dir,
            store,
            adapter,
        };
        env.set_adapter(Some(env.adapter.to_str().unwrap().to_owned()))
            .await;
        env
    }

    async fn set_adapter(&self, path: Option<String>) {
        self.update(path, TextChange::Keep, TextChange::Keep).await;
    }

    async fn update(&self, path: Option<String>, url: TextChange, model: TextChange) {
        let current = get_run_settings(&self.store).await.unwrap();
        update_run_settings(
            &self.store,
            &Actor::Human,
            &UpdateRunSettingsInput {
                expected_revision: current.revision,
                max_concurrency: current.max_concurrency,
                timeout_minutes: current.timeout_minutes,
                // El mismo agente falso para todos: su variante la decide el entorno.
                claude_acp_path: path.clone(),
                codex_acp_path: path,
                node_path: None,
                retention_days: None,
                idle_minutes: None,
                approval_notifications: false,
                default_cost_limit_usd_micros: CostLimitChange::Keep,
                local_model_base_url: url,
                local_model_name: model,
            },
        )
        .await
        .unwrap();
    }

    /// Configuración con el escenario del agente falso (y su registro).
    fn config(&self, scenario: &str) -> ConnectionConfig {
        let mut config = ConnectionConfig::new(self.data_dir.clone());
        config.adapter_args = [scenario, "--log", self.log.to_str().unwrap()]
            .iter()
            .map(OsString::from)
            .collect();
        config.probe_limit = Duration::from_secs(20);
        config.sign_in_limit = Duration::from_secs(30);
        config.sign_in_grace = Duration::from_millis(500);
        config.guard = Some(GuardLauncher::new(TEST_PROCESS.into()));
        config
    }

    async fn check(&self, scenario: &str, agent: AcpAgent) -> AgentConnection {
        let _ = std::fs::remove_file(&self.log);
        let connection =
            check_agent_connection(&self.store, &Actor::Human, &self.config(scenario), agent)
                .await
                .unwrap();
        self.assert_clean(&serde_json::to_string(&connection).unwrap());
        connection
    }

    async fn sign_in(
        &self,
        config: &ConnectionConfig,
        gate: &SignInGate,
        agent: AcpAgent,
    ) -> Result<SignInOutcome, CoreError> {
        let result = start_agent_sign_in(&self.store, &Actor::Human, config, gate, agent).await;
        match &result {
            Ok(outcome) => self.assert_clean(&serde_json::to_string(outcome).unwrap()),
            Err(error) => self.assert_clean(&format!("{:?}", error.to_payload(None))),
        }
        result
    }

    /// El resultado no lleva nada de lo que escribió o declaró el agente, ni rutas locales.
    fn assert_clean(&self, text: &str) {
        for secret in SECRETS {
            assert!(!text.contains(secret), "{secret}: {text}");
        }
        assert!(!text.contains(self.base.to_str().unwrap()), "{text}");
        assert!(!text.contains("con espacios"), "{text}");
    }

    fn received(&self) -> Vec<String> {
        received(&self.log)
    }

    async fn wait_logged(&self, line: &str) {
        let started = Instant::now();
        while !self.received().iter().any(|got| got == line) {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "{line}: {:?}",
                self.received()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Nada de lo que escribe un inicio de sesión queda en los datos de la app.
    fn assert_nothing_stored(&self) {
        let mut pending = vec![self.data_dir.clone()];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_dir() {
                    pending.push(entry.path());
                    continue;
                }
                let bytes = std::fs::read(entry.path()).unwrap_or_default();
                for secret in SECRETS {
                    assert!(
                        !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                        "{secret} en {:?}",
                        entry.path()
                    );
                }
            }
        }
    }
}

fn received(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn states(connection: &AgentConnection) -> Vec<(ConnectionStepKind, ConnectionStepState)> {
    connection
        .steps
        .iter()
        .map(|step| (step.kind, step.state))
        .collect()
}

fn validation_field(error: &CoreError) -> Option<&'static str> {
    match error {
        CoreError::Validation { field, .. } => Some(field),
        _ => None,
    }
}

use ConnectionStepKind::{Adapter, ApiKey, LocalModel, Node, Session};
use ConnectionStepState::{Failed, Missing, Ok as Ready, Unknown};

/// La sesión de Claude Code es la que informa su adaptador en `auth/status`, y solo su estado.
#[tokio::test(flavor = "multi_thread")]
async fn claude_code_session_is_what_the_adapter_reports() {
    let env = Env::new().await;
    let signed_in = env.check("auth_status_ok", AcpAgent::ClaudeCode).await;
    assert_eq!(
        states(&signed_in),
        [(Adapter, Ready), (Node, Ready), (Session, Ready)]
    );
    assert!(signed_in.ready && signed_in.can_sign_in);
    // Solo `initialize` y `auth/status`: ni sesión ni instrucciones.
    assert_eq!(
        env.received()
            .into_iter()
            .filter(|line| line.contains('/') || line == "initialize")
            .collect::<Vec<_>>(),
        ["initialize", "auth/status"]
    );

    let signed_out = env.check("auth_status_none", AcpAgent::ClaudeCode).await;
    assert_eq!(
        states(&signed_out),
        [(Adapter, Ready), (Node, Ready), (Session, Missing)]
    );
    assert!(!signed_out.ready);

    // El adaptador anuncia la capacidad pero responde con un error: no se sabe.
    let error = env.check("auth_status_error", AcpAgent::ClaudeCode).await;
    assert_eq!(error.steps[2].state, Unknown);
    assert!(error.ready);

    // Sin la capacidad no se pregunta.
    let silent = env.check("ok", AcpAgent::ClaudeCode).await;
    assert_eq!(
        states(&silent),
        [(Adapter, Ready), (Node, Ready), (Session, Unknown)]
    );
    assert!(silent.ready);
    let log = env.received();
    assert!(log.contains(&"initialize".to_owned()), "{log:?}");
    assert!(!log.contains(&"auth/status".to_owned()), "{log:?}");
    assert!(!log.iter().any(|line| line.starts_with("mal:")), "{log:?}");

    // Con clave de API no se pregunta por la sesión (no es lo que usa esa vía).
    let mut config = env.config("auth_status_ok");
    config.secret_store = Some(SecretStoreHandle(Arc::new(MemorySecretStore::new())));
    let _ = std::fs::remove_file(&env.log);
    let with_key = check_agent_connection(
        &env.store,
        &Actor::Human,
        &config,
        AcpAgent::ClaudeCodeApiKey,
    )
    .await
    .unwrap();
    assert_eq!(
        states(&with_key),
        [(Adapter, Ready), (Node, Ready), (ApiKey, Missing)]
    );
    assert!(!env.received().contains(&"auth/status".to_owned()));
}

/// Adaptador ausente, roto o incompatible: es el estado de un paso, nunca un error ni una ruta.
#[tokio::test(flavor = "multi_thread")]
async fn adapter_problems_are_step_states() {
    let env = Env::new().await;
    let version = env.check("version2", AcpAgent::ClaudeCode).await;
    assert_eq!(
        states(&version),
        [(Adapter, Failed), (Node, Unknown), (Session, Unknown)]
    );
    assert!(version.steps[0].message.contains("versión de ACP"));
    assert!(!version.ready);

    // No responde a `initialize` en el límite (acortado): fallo del adaptador, sin esperar más.
    let mut config = env.config("hang_init");
    config.probe_limit = Duration::from_millis(1500);
    let started = Instant::now();
    let silent = check_agent_connection(&env.store, &Actor::Human, &config, AcpAgent::Codex)
        .await
        .unwrap();
    assert_eq!(silent.steps[0].state, Failed, "{silent:?}");
    assert!(silent.steps[0].message.contains("initialize"));
    assert!(started.elapsed() < Duration::from_secs(15));

    // La ruta guardada dejó de existir.
    std::fs::remove_file(&env.adapter).unwrap();
    let gone = env.check("ok", AcpAgent::ClaudeCode).await;
    assert_eq!(
        states(&gone),
        [(Adapter, Failed), (Node, Unknown), (Session, Unknown)]
    );
    assert!(!gone.ready);

    env.set_adapter(None).await;
    for agent in AcpAgent::ALL {
        let none = env.check("ok", agent).await;
        assert_eq!(none.agent, agent);
        assert_eq!(none.steps[0].kind, Adapter);
        assert_eq!(none.steps[0].state, Missing, "{agent:?}");
        assert!(!none.ready);
        assert_eq!(
            none.can_sign_in,
            matches!(agent, AcpAgent::ClaudeCode | AcpAgent::Codex)
        );
    }

    // Un agente nunca: ni comprobar ni iniciar sesión.
    let agent = Actor::Agent {
        agent_id: "a1".into(),
    };
    let config = env.config("ok");
    let refused = check_agent_connection(&env.store, &agent, &config, AcpAgent::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), ErrorCode::Forbidden);
    let gate = SignInGate::default();
    let refused = start_agent_sign_in(&env.store, &agent, &config, &gate, AcpAgent::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(refused.code(), ErrorCode::Forbidden);
}

/// Codex (credenciales guardadas, sin leerlas), clave de API (solo si hay una) y modelo local.
#[tokio::test(flavor = "multi_thread")]
async fn each_route_checks_its_own_step() {
    let env = Env::new().await;
    let codex = env.check("ok", AcpAgent::Codex).await;
    assert_eq!(
        states(&codex),
        [(Adapter, Ready), (Node, Ready), (Session, Missing)]
    );
    assert!(!codex.ready && codex.can_sign_in);
    // El adaptador se comprobó con el entorno de una ejecución (con `NO_BROWSER`).
    assert!(!env.received().contains(&"NO_BROWSER: ausente".to_owned()));
    // Solo se mira que exista: el contenido no importa (ni es JSON).
    let auth = env.data_dir.join("codex-home").join("auth.json");
    std::fs::write(&auth, "CUENTA-SECRETA").unwrap();
    let codex = env.check("ok", AcpAgent::Codex).await;
    assert_eq!(codex.steps[2].state, Ready);
    assert!(codex.ready);
    std::fs::remove_file(&auth).unwrap();

    // Clave de API: sin llavero, sin clave y con clave.
    let no_store = env.check("ok", AcpAgent::ClaudeCodeApiKey).await;
    assert_eq!(
        states(&no_store),
        [(Adapter, Ready), (Node, Ready), (ApiKey, Failed)]
    );
    let memory = Arc::new(MemorySecretStore::new());
    let mut config = env.config("ok");
    config.secret_store = Some(SecretStoreHandle(memory.clone()));
    async fn check(env: &Env, config: &ConnectionConfig) -> AgentConnection {
        check_agent_connection(
            &env.store,
            &Actor::Human,
            config,
            AcpAgent::ClaudeCodeApiKey,
        )
        .await
        .unwrap()
    }
    let missing = check(&env, &config).await;
    assert_eq!(missing.steps[2].state, Missing);
    assert!(!missing.ready && !missing.can_sign_in);
    memory
        .set(
            &kanbania_core::features::api_keys::anthropic_account(&env.data_dir),
            &SecretValue::new(FAKE_API_KEY.into()),
        )
        .unwrap();
    let configured = check(&env, &config).await;
    assert_eq!(configured.steps[2].state, Ready);
    assert!(configured.ready);
    assert!(
        !serde_json::to_string(&configured)
            .unwrap()
            .contains("sk-ant")
    );

    // Modelo local: sin configurar y con un servicio que no responde (puerto 9 de loopback).
    let unset = env.check("ok", AcpAgent::CodexLocal).await;
    assert_eq!(
        states(&unset),
        [(Adapter, Ready), (Node, Ready), (LocalModel, Missing)]
    );
    env.update(
        Some(env.adapter.to_str().unwrap().to_owned()),
        TextChange::Set("http://127.0.0.1:9/v1".into()),
        TextChange::Set("qwen3:0.6b".into()),
    )
    .await;
    let down = env.check("ok", AcpAgent::CodexLocal).await;
    assert_eq!(
        states(&down),
        [(Adapter, Ready), (Node, Ready), (LocalModel, Failed)]
    );
    assert!(!down.ready && !down.can_sign_in);
}

/// Codex inicia sesión por ACP: `authenticate chat-gpt`, sin `NO_BROWSER` solo para esto.
#[tokio::test(flavor = "multi_thread")]
async fn codex_signs_in_through_acp() {
    let env = Env::new().await;
    let gate = SignInGate::default();
    let outcome = env
        .sign_in(&env.config("sign_in_ok"), &gate, AcpAgent::Codex)
        .await
        .unwrap();
    assert_eq!(outcome, SignInOutcome::Completed);
    let log = env.received();
    assert!(log.contains(&"NO_BROWSER: ausente".to_owned()), "{log:?}");
    assert!(
        log.contains(&"authenticate: chat-gpt".to_owned()),
        "{log:?}"
    );
    // Con la carpeta propia de la app, y ni sesión ni instrucciones.
    assert!(
        log.iter()
            .any(|line| line.starts_with("codex_home: ") && line.ends_with("codex-home")),
        "{log:?}"
    );
    assert!(
        !log.iter().any(|line| line.starts_with("session/")),
        "{log:?}"
    );
    // El falso guardó sus credenciales en la carpeta de Codex de la app: ahora consta la sesión.
    let connection = env.check("ok", AcpAgent::Codex).await;
    assert_eq!(connection.steps[2].state, Ready);
    assert!(connection.ready);
    env.assert_nothing_stored();
    // La puerta queda libre.
    assert!(gate.begin().is_some());

    // El adaptador no ofrece ese método, o lo rechaza.
    let _ = std::fs::remove_file(&env.log);
    let no_method = env
        .sign_in(&env.config("sign_in_no_method"), &gate, AcpAgent::Codex)
        .await
        .unwrap();
    assert_eq!(no_method, SignInOutcome::Failed);
    assert!(!env.received().iter().any(|l| l.starts_with("authenticate")));
    let rejected = env
        .sign_in(&env.config("sign_in_rejected"), &gate, AcpAgent::Codex)
        .await
        .unwrap();
    assert_eq!(rejected, SignInOutcome::Failed);

    // Las mismas negativas que una ejecución: con configuración en la carpeta, no se lanza.
    let _ = std::fs::remove_file(&env.log);
    let planted = env.data_dir.join("codex-home").join("config.toml");
    std::fs::write(&planted, "model = \"otro\"\n").unwrap();
    let refused = env
        .sign_in(&env.config("sign_in_ok"), &gate, AcpAgent::Codex)
        .await
        .unwrap_err();
    assert_eq!(validation_field(&refused), Some("agent"));
    assert!(refused.to_string().contains("config.toml"));
    assert!(env.received().is_empty());
}

/// Un inicio de sesión que no termina: solo uno a la vez, se cancela y tiene límite.
#[tokio::test(flavor = "multi_thread")]
async fn a_pending_codex_sign_in_is_exclusive_cancellable_and_bounded() {
    let env = Arc::new(Env::new().await);
    let gate = Arc::new(SignInGate::default());
    let task = {
        let (env, gate) = (env.clone(), gate.clone());
        tokio::spawn(async move {
            env.sign_in(&env.config("sign_in_hang"), &gate, AcpAgent::Codex)
                .await
        })
    };
    env.wait_logged("authenticate: chat-gpt").await;
    // Otro (de cualquier agente) mientras tanto: no se lanza.
    let second = env
        .sign_in(&env.config("login_ok"), &gate, AcpAgent::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(validation_field(&second), Some("agent"));
    assert!(second.to_string().contains("en curso"));
    let started = Instant::now();
    assert!(gate.cancel());
    assert_eq!(task.await.unwrap().unwrap(), SignInOutcome::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(!gate.cancel());

    // Límite de tiempo (inyectado corto).
    let mut config = env.config("sign_in_hang");
    config.sign_in_limit = Duration::from_millis(1500);
    let started = Instant::now();
    let outcome = env.sign_in(&config, &gate, AcpAgent::Codex).await.unwrap();
    assert_eq!(outcome, SignInOutcome::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(15));
    env.assert_nothing_stored();
}

/// Claude Code inicia sesión con su propia CLI: `<adaptador> --cli auth login --claudeai`, sin
/// entrada y con la salida descartada.
#[tokio::test(flavor = "multi_thread")]
async fn claude_code_signs_in_with_its_own_cli() {
    let env = Arc::new(Env::new().await);
    let gate = Arc::new(SignInGate::default());
    let outcome = env
        .sign_in(&env.config("login_ok"), &gate, AcpAgent::ClaudeCode)
        .await
        .unwrap();
    assert_eq!(outcome, SignInOutcome::Completed);
    let log = env.received();
    assert_eq!(
        log,
        [
            "arranque",
            "argumentos: --cli auth login --claudeai",
            "entrada: cerrada",
            "fin: 0"
        ]
    );
    env.assert_nothing_stored();

    let failed = env
        .sign_in(&env.config("login_fail"), &gate, AcpAgent::ClaudeCode)
        .await
        .unwrap();
    assert_eq!(failed, SignInOutcome::Failed);

    // Colgado: cancelar mata el árbol y responde en seguida.
    let _ = std::fs::remove_file(&env.log);
    let task = {
        let (env, gate) = (env.clone(), gate.clone());
        tokio::spawn(async move {
            env.sign_in(&env.config("login_hang"), &gate, AcpAgent::ClaudeCode)
                .await
        })
    };
    env.wait_logged("esperando").await;
    let started = Instant::now();
    assert!(gate.cancel());
    assert_eq!(task.await.unwrap().unwrap(), SignInOutcome::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(10));

    // Colgado con límite corto.
    let mut config = env.config("login_hang");
    config.sign_in_limit = Duration::from_millis(1500);
    let timed_out = env.sign_in(&config, &gate, AcpAgent::ClaudeCode).await;
    assert_eq!(timed_out.unwrap(), SignInOutcome::TimedOut);

    // Las vías sin suscripción no inician sesión.
    for agent in [AcpAgent::ClaudeCodeApiKey, AcpAgent::CodexLocal] {
        let refused = env
            .sign_in(&env.config("login_ok"), &gate, agent)
            .await
            .unwrap_err();
        assert_eq!(validation_field(&refused), Some("agent"), "{agent:?}");
    }
    // Sin adaptador configurado: `validation` en su campo, y la puerta queda libre.
    env.set_adapter(None).await;
    let unset = env
        .sign_in(&env.config("login_ok"), &gate, AcpAgent::ClaudeCode)
        .await
        .unwrap_err();
    assert_eq!(validation_field(&unset), Some("claudeAcpPath"));
    let unset = env
        .sign_in(&env.config("sign_in_ok"), &gate, AcpAgent::Codex)
        .await
        .unwrap_err();
    assert_eq!(validation_field(&unset), Some("codexAcpPath"));
    assert!(gate.begin().is_some());
}

/// Inicio de sesión **real** de Codex con la suscripción (HU-046). Abre el navegador del sistema
/// y espera a que una persona complete el acceso (≤ 5 min): solo con autorización del
/// propietario, nunca en CI. No llama a ningún modelo. Necesita `KANBANIA_ACP_REAL_CODEX` (ruta
/// absoluta de `codex-acp`) y `KANBANIA_SIGN_IN_DATA_DIR` (carpeta de datos aparte, absoluta;
/// nunca la del perfil real). De las credenciales solo se mira que exista el archivo.
///
/// ```sh
/// KANBANIA_ACP_REAL_CODEX=/ruta/codex-acp KANBANIA_SIGN_IN_DATA_DIR=/ruta/datos \
///   cargo test -p kanbania-runner --features supervisor --test connection \
///   real_codex_sign_in_completes -- --ignored --nocapture
/// ```
#[tokio::test(flavor = "multi_thread")]
#[ignore = "inicia sesión de verdad con Codex (abre el navegador): solo con autorización del propietario"]
async fn real_codex_sign_in_completes() {
    let Some(adapter) = std::env::var_os("KANBANIA_ACP_REAL_CODEX").map(PathBuf::from) else {
        println!("KANBANIA_ACP_REAL_CODEX no está definida: no se ejecuta nada.");
        return;
    };
    let Some(data_dir) = std::env::var_os("KANBANIA_SIGN_IN_DATA_DIR").map(PathBuf::from) else {
        println!("KANBANIA_SIGN_IN_DATA_DIR no está definida: no se ejecuta nada.");
        return;
    };
    assert!(
        adapter.is_absolute() && data_dir.is_absolute(),
        "rutas absolutas"
    );
    std::fs::create_dir_all(&data_dir).unwrap();
    let data_dir = dunce::canonicalize(&data_dir).unwrap();
    let store = Store::open(&data_dir).await.unwrap();
    let current = get_run_settings(&store).await.unwrap();
    update_run_settings(
        &store,
        &Actor::Human,
        &UpdateRunSettingsInput {
            expected_revision: current.revision,
            max_concurrency: current.max_concurrency,
            timeout_minutes: current.timeout_minutes,
            claude_acp_path: None,
            codex_acp_path: Some(adapter.to_str().unwrap().to_owned()),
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
    .unwrap();
    let mut config = ConnectionConfig::new(data_dir.clone());
    config.guard = Some(GuardLauncher::new(TEST_PROCESS.into()));
    let credentials = data_dir.join("codex-home").join("auth.json");

    let before = check_agent_connection(&store, &Actor::Human, &config, AcpAgent::Codex)
        .await
        .unwrap();
    println!("antes: {:?}", states(&before));
    assert_eq!(states(&before)[0], (Adapter, Ready), "{before:?}");

    println!("Se abre el navegador: completa el acceso con tu cuenta (hasta 5 min).");
    let started = Instant::now();
    let gate = SignInGate::default();
    let outcome = start_agent_sign_in(&store, &Actor::Human, &config, &gate, AcpAgent::Codex)
        .await
        .unwrap();
    println!(
        "resultado: {outcome:?} en {} s; credenciales guardadas: {}",
        started.elapsed().as_secs(),
        credentials.exists()
    );
    assert_eq!(outcome, SignInOutcome::Completed);
    assert!(
        credentials.exists(),
        "sin credenciales en la carpeta de la app"
    );

    let after = check_agent_connection(&store, &Actor::Human, &config, AcpAgent::Codex)
        .await
        .unwrap();
    println!("después: {:?}", states(&after));
    assert!(after.ready, "{after:?}");
    assert_eq!(
        states(&after),
        [(Adapter, Ready), (Node, Ready), (Session, Ready)]
    );
    // La carpeta de trabajo del inicio de sesión no queda atrás.
    let leftovers = std::fs::read_dir(data_dir.join("connection-work"))
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(leftovers, 0);
}
