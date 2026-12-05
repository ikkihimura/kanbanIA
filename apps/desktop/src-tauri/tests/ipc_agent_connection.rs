//! Contrato IPC del asistente de conexión de agentes (HU-046): estado de cada vía, inicio de
//! sesión y cancelación. Los adaptadores son scripts de shell locales (nunca uno real, ni red
//! ni llavero): el contrato del cliente ACP y de los procesos lo prueba
//! `crates/runner/tests/connection.rs` con el agente falso.

// Crate de pruebas: un fallo de preparación debe abortar la prueba.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use kanbania_desktop_lib::StorageSlot;
use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
};
use tauri::webview::InvokeRequest;
use tauri::{App, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

fn build_app(data_dir: &Path) -> App<MockRuntime> {
    let app = kanbania_desktop_lib::register_commands(mock_builder())
        .build(mock_context(noop_assets()))
        .unwrap();
    let slot = tauri::async_runtime::block_on(StorageSlot::open(data_dir.to_path_buf()));
    app.manage(slot);
    // Llavero en memoria (nunca el real) y el ejecutable de la app como guardián.
    app.manage(kanbania_desktop_lib::SecretStoreState::memory());
    app.manage(kanbania_desktop_lib::TestProcessProgram(Some(
        env!("CARGO_BIN_EXE_kanbania-desktop").into(),
    )));
    WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
        .build()
        .unwrap();
    app
}

fn invoke_on(window: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    get_ipc_response(
        window,
        InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: (if cfg!(windows) {
                "http://tauri.localhost"
            } else {
                "tauri://localhost"
            })
            .parse()
            .unwrap(),
            body: InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        },
    )
    .map(|body| body.deserialize::<Value>().unwrap())
}

fn invoke(app: &App<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    invoke_on(&app.get_webview_window("main").unwrap(), cmd, args)
}

fn step<'a>(connection: &'a Value, kind: &str) -> &'a Value {
    connection["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["kind"] == kind)
        .unwrap()
}

// Solo lo usan los adaptadores en shell de la parte Unix de la prueba.
#[cfg(unix)]
fn save_adapters(app: &App<MockRuntime>, claude: Option<&Path>, codex: Option<&Path>) {
    let settings = invoke(app, "get_run_settings", json!({})).unwrap();
    invoke(
        app,
        "update_run_settings",
        json!({ "input": {
            "expectedRevision": settings["revision"],
            "maxConcurrency": settings["maxConcurrency"],
            "timeoutMinutes": settings["timeoutMinutes"],
            "claudeAcpPath": claude.map(|p| p.to_str().unwrap()),
            "codexAcpPath": codex.map(|p| p.to_str().unwrap()),
            "approvalNotifications": false,
        } }),
    )
    .unwrap();
}

/// Lo que escriben los scripts y nunca debe llegar a la UI.
#[cfg(unix)]
const SECRETS: [&str; 3] = ["example.invalid", "CODIGO-SECRETO", "CUENTA-SECRETA"];

/// Adaptador en shell (Unix) con las dos caras de `claude-agent-acp`:
/// - con `--cli auth login --claudeai` es el inicio de sesión: escribe una URL con código y un
///   correo en stdout y stderr, deja la marca `<script>.sesion` y sale con 0; si existe
///   `<script>.colgar`, deja `<script>.lanzado` y no termina;
/// - sin argumentos habla ACP: `initialize` (anuncia `auth.status`) y `auth/status`
///   (`authenticated` con una cuenta si existe la marca; si no, `unauthenticated`).
#[cfg(unix)]
fn claude_like_adapter(dir: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("adaptador claude");
    let script = r#"#!/bin/sh
if [ "$1" = "--cli" ]; then
  [ "$*" = "--cli auth login --claudeai" ] || exit 9
  echo "Abre https://example.invalid/oauth?code=CODIGO-SECRETO persona@example.invalid"
  echo "Abre https://example.invalid/oauth?code=CODIGO-SECRETO persona@example.invalid" >&2
  if [ -f "$0.colgar" ]; then
    : > "$0.lanzado"
    sleep 600
    exit 1
  fi
  : > "$0.sesion"
  exit 0
fi
read line
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentInfo":{"name":"adaptador-prueba","version":"1.0.0"},"authMethods":[],"agentCapabilities":{"auth":{"logout":{},"status":{}},"_meta":{"cuenta":"persona@example.invalid"}}}}\n' "$id"
read line
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
if [ -f "$0.sesion" ]; then
  printf '{"jsonrpc":"2.0","id":%s,"result":{"state":"authenticated","accounts":[{"label":"CUENTA-SECRETA","active":true,"email":"persona@example.invalid"}]}}\n' "$id"
else
  printf '{"jsonrpc":"2.0","id":%s,"result":{"state":"unauthenticated"}}\n' "$id"
fi
sleep 30
"#;
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// Adaptador en shell tipo `codex-acp`: `initialize` (anuncia `chat-gpt` solo sin `NO_BROWSER`)
/// y `authenticate`, que escribe `auth.json` en `CODEX_HOME` y una URL con código en stderr.
#[cfg(unix)]
fn codex_like_adapter(dir: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("adaptador codex");
    let script = r#"#!/bin/sh
read line
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
if [ -z "$NO_BROWSER" ]; then
  methods='[{"id":"api-key","name":"API key"},{"id":"chat-gpt","name":"ChatGPT"}]'
else
  methods='[{"id":"api-key","name":"API key"}]'
fi
printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentInfo":{"name":"codex-prueba","version":"1.0.0"},"authMethods":%s,"agentCapabilities":{}}}\n' "$id" "$methods"
read line || exit 0
id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
case "$line" in
  *'"authenticate"'*'"chat-gpt"'*)
    echo "Abre https://example.invalid/oauth?code=CODIGO-SECRETO persona@example.invalid" >&2
    printf '{}' > "$CODEX_HOME/auth.json"
    printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
    ;;
  *)
    printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id"
    ;;
esac
sleep 30
"#;
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn agent_connection_through_ipc() {
    let data = tempfile::tempdir().unwrap();
    let app = build_app(data.path());

    // El agente es obligatorio y solo admite los conocidos.
    assert!(invoke(&app, "check_agent_connection", json!({})).is_err());
    assert!(invoke(&app, "check_agent_connection", json!({ "agent": "gemini" })).is_err());
    assert!(invoke(&app, "start_agent_sign_in", json!({ "agent": "gemini" })).is_err());

    // Sin nada configurado: cada vía dice qué falta, con sus tres pasos.
    for (agent, own, can_sign_in) in [
        ("claudeCode", "session", true),
        ("codex", "session", true),
        ("claudeCodeApiKey", "apiKey", false),
        ("codexLocal", "localModel", false),
    ] {
        let connection = invoke(&app, "check_agent_connection", json!({ "agent": agent })).unwrap();
        assert_eq!(connection["agent"], agent);
        assert_eq!(connection["ready"], false, "{connection}");
        assert_eq!(connection["canSignIn"], can_sign_in);
        let kinds: Vec<&str> = connection["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| step["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["adapter", "node", own]);
        assert_eq!(step(&connection, "adapter")["state"], "missing");
        assert_eq!(step(&connection, "node")["state"], "unknown");
        assert!(
            connection["steps"]
                .as_array()
                .unwrap()
                .iter()
                .all(|step| step["message"].as_str().is_some_and(|m| !m.is_empty()))
        );
    }
    let api_key = invoke(
        &app,
        "check_agent_connection",
        json!({ "agent": "claudeCodeApiKey" }),
    )
    .unwrap();
    assert_eq!(step(&api_key, "apiKey")["state"], "missing");
    let local = invoke(
        &app,
        "check_agent_connection",
        json!({ "agent": "codexLocal" }),
    )
    .unwrap();
    assert_eq!(step(&local, "localModel")["state"], "missing");

    // Sin inicio de sesión en curso, cancelar no hace nada.
    assert_eq!(
        invoke(&app, "cancel_agent_sign_in", json!({})).unwrap(),
        json!(false)
    );
    // Las vías sin suscripción no inician sesión; sin adaptador, `validation` en su campo.
    for agent in ["claudeCodeApiKey", "codexLocal"] {
        let refused = invoke(&app, "start_agent_sign_in", json!({ "agent": agent })).unwrap_err();
        assert_eq!(
            (refused["code"].as_str(), refused["field"].as_str()),
            (Some("validation"), Some("agent"))
        );
    }
    let unset = invoke(
        &app,
        "start_agent_sign_in",
        json!({ "agent": "claudeCode" }),
    )
    .unwrap_err();
    assert_eq!(
        (unset["code"].as_str(), unset["field"].as_str()),
        (Some("validation"), Some("claudeAcpPath"))
    );
    let unset = invoke(&app, "start_agent_sign_in", json!({ "agent": "codex" })).unwrap_err();
    assert_eq!(unset["field"], "codexAcpPath");

    #[cfg(unix)]
    {
        let base = data.path().join("carpeta con espacios");
        std::fs::create_dir(&base).unwrap();
        let claude = claude_like_adapter(&base);
        let codex = codex_like_adapter(&base);
        save_adapters(&app, Some(&claude), Some(&codex));
        let clean = |value: &Value| {
            let text = value.to_string();
            for secret in SECRETS {
                assert!(!text.contains(secret), "{secret}: {text}");
            }
            assert!(!text.contains("carpeta con espacios"), "{text}");
        };

        // Claude Code: el adaptador responde y dice que no hay sesión.
        let before = invoke(
            &app,
            "check_agent_connection",
            json!({ "agent": "claudeCode" }),
        )
        .unwrap();
        assert_eq!(step(&before, "adapter")["state"], "ok");
        assert_eq!(step(&before, "node")["state"], "ok");
        assert_eq!(step(&before, "session")["state"], "missing");
        assert_eq!(before["ready"], false);
        // La app lanza `<adaptador> --cli auth login --claudeai` y espera a que termine.
        let outcome = invoke(
            &app,
            "start_agent_sign_in",
            json!({ "agent": "claudeCode" }),
        )
        .unwrap();
        assert_eq!(outcome, json!("completed"));
        let after = invoke(
            &app,
            "check_agent_connection",
            json!({ "agent": "claudeCode" }),
        )
        .unwrap();
        assert_eq!(step(&after, "session")["state"], "ok");
        assert_eq!(after["ready"], true);
        // Ni la cuenta de `auth/status` ni la salida del inicio de sesión llegan a la UI.
        clean(&before);
        clean(&after);

        // Clave de API: mismo adaptador; la clave decide.
        let key = "sk-ant-api03-CLAVEFICTICIA0123456789abcdefXYZ_-ficticia";
        invoke(
            &app,
            "set_anthropic_api_key",
            json!({ "input": { "key": key } }),
        )
        .unwrap();
        let api_key = invoke(
            &app,
            "check_agent_connection",
            json!({ "agent": "claudeCodeApiKey" }),
        )
        .unwrap();
        assert_eq!(step(&api_key, "apiKey")["state"], "ok");
        assert_eq!(api_key["ready"], true);
        assert!(!api_key.to_string().contains("sk-ant"));

        // Codex: sin credenciales en su carpeta de la app → falta la sesión; iniciar sesión
        // (`authenticate chat-gpt`, sin `NO_BROWSER`) las deja en `codex-home`.
        let before = invoke(&app, "check_agent_connection", json!({ "agent": "codex" })).unwrap();
        assert_eq!(step(&before, "adapter")["state"], "ok");
        assert_eq!(step(&before, "session")["state"], "missing");
        let outcome = invoke(&app, "start_agent_sign_in", json!({ "agent": "codex" })).unwrap();
        assert_eq!(outcome, json!("completed"));
        assert!(data.path().join("codex-home").join("auth.json").is_file());
        let after = invoke(&app, "check_agent_connection", json!({ "agent": "codex" })).unwrap();
        assert_eq!(step(&after, "session")["state"], "ok");
        assert_eq!(after["ready"], true);
        clean(&after);

        // Un inicio de sesión colgado: otro no arranca, y cancelar lo termina.
        std::fs::write(base.join("adaptador claude.colgar"), "").unwrap();
        let window = app.get_webview_window("main").unwrap();
        let pending = std::thread::spawn(move || {
            invoke_on(
                &window,
                "start_agent_sign_in",
                json!({ "agent": "claudeCode" }),
            )
        });
        let launched = base.join("adaptador claude.lanzado");
        let started = std::time::Instant::now();
        while !launched.exists() {
            assert!(started.elapsed() < std::time::Duration::from_secs(30));
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let busy = invoke(&app, "start_agent_sign_in", json!({ "agent": "codex" })).unwrap_err();
        assert_eq!(
            (busy["code"].as_str(), busy["field"].as_str()),
            (Some("validation"), Some("agent"))
        );
        assert!(busy["message"].as_str().unwrap().contains("en curso"));
        assert_eq!(
            invoke(&app, "cancel_agent_sign_in", json!({})).unwrap(),
            json!(true)
        );
        let cancelled = pending.join().unwrap().unwrap();
        assert_eq!(cancelled, json!("cancelled"));
        assert!(started.elapsed() < std::time::Duration::from_secs(40));
        assert_eq!(
            invoke(&app, "cancel_agent_sign_in", json!({})).unwrap(),
            json!(false)
        );

        // Nada de lo que escribieron los inicios de sesión quedó en los datos de la app.
        let mut pending = vec![data.path().to_path_buf()];
        while let Some(dir) = pending.pop() {
            if dir == base {
                continue;
            }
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
    tauri::async_runtime::block_on(app.state::<kanbania_desktop_lib::SignInSlot>().stop());
    tauri::async_runtime::block_on(app.state::<StorageSlot>().close());
}
