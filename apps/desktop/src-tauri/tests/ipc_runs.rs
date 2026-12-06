//! Contrato IPC de intentos (HU-017): crear, un activo por historia, cancelar, listar y
//! detalle con instantánea inmutable; otro proyecto → no encontrado.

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
use tauri::{App, Manager, WebviewUrl, WebviewWindowBuilder};

fn build_app(data_dir: &Path) -> App<MockRuntime> {
    let app = kanbania_desktop_lib::register_commands(mock_builder())
        .build(mock_context(noop_assets()))
        .unwrap();
    let slot = tauri::async_runtime::block_on(StorageSlot::open(data_dir.to_path_buf()));
    app.manage(slot);
    WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
        .build()
        .unwrap();
    app
}

fn invoke(app: &App<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    get_ipc_response(
        &app.get_webview_window("main").unwrap(),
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

#[test]
fn runs_flow_through_ipc() {
    let data = tempfile::tempdir().unwrap();
    let app = build_app(data.path());
    let pid = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p", "name": "P" } }),
    )
    .unwrap()["id"]
        .clone();
    let agent = invoke(
        &app,
        "create_agent",
        json!({ "input": {
            "requestId": "a", "name": "Bot", "role": "", "provider": "", "model": "m1",
            "capabilities": [],
            "avatar": { "head": 0, "skin": 0, "eyes": 0, "mouth": 0, "hair": 0,
                        "hairColor": 0, "accessory": 0, "background": 0 },
        } }),
    )
    .unwrap();
    let story = invoke(
        &app,
        "create_story",
        json!({ "input": { "requestId": "s", "projectId": pid, "title": "Original" } }),
    )
    .unwrap();
    let sid = story["id"].clone();
    invoke(
        &app,
        "set_story_agent",
        json!({ "input": { "projectId": pid, "storyId": sid, "agentId": agent["id"] } }),
    )
    .unwrap();

    let first = invoke(
        &app,
        "create_run",
        json!({ "input": {
            "requestId": "r1", "projectId": pid, "storyId": sid, "note": "Ve con cuidado",
        } }),
    )
    .unwrap();
    assert_eq!(first["number"], 1);
    assert_eq!(first["state"], "queued");
    assert_eq!(first["usage"]["inputTokens"], Value::Null);
    assert_eq!(first["usage"]["costUsdMicros"], Value::Null);

    // Un solo intento activo por historia.
    let active = invoke(
        &app,
        "create_run",
        json!({ "input": { "requestId": "r2", "projectId": pid, "storyId": sid } }),
    )
    .unwrap_err();
    assert_eq!(active["code"], "run_active");
    assert_eq!(active["requestId"], "r2");
    assert!(active["message"].as_str().unwrap().contains("Intento #1"));

    let cancelled = invoke(
        &app,
        "cancel_run",
        json!({ "input": { "requestId": "c1", "projectId": pid, "runId": first["id"] } }),
    )
    .unwrap();
    assert_eq!(cancelled["state"], "cancelled");
    assert!(cancelled["endedAt"].is_string());
    let again = invoke(
        &app,
        "cancel_run",
        json!({ "input": { "requestId": "c2", "projectId": pid, "runId": first["id"] } }),
    )
    .unwrap_err();
    assert_eq!(again["code"], "invalid_run_transition");

    // Sin supervisor en marcha, iniciar no registra nada y lo dice.
    let refused = invoke(
        &app,
        "start_run",
        json!({ "input": {
            "requestId": "st0", "projectId": pid, "runId": first["id"], "executor": { "kind": "testProcess", "scenario": "success" },
        } }),
    )
    .unwrap_err();
    assert_eq!(refused["code"], "validation");
    assert_eq!(refused["requestId"], "st0");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("vuelve a abrirlo")
    );

    // Editar la historia después no altera la instantánea del intento #1.
    let current = invoke(&app, "get_story", json!({ "projectId": pid, "id": sid })).unwrap();
    invoke(
        &app,
        "update_story",
        json!({ "input": {
            "projectId": pid, "id": sid, "expectedRevision": current["revision"],
            "title": "Editada", "description": "Nueva", "priority": "low",
            "criteria": [{ "text": "CA nuevo" }],
        } }),
    )
    .unwrap();
    let second = invoke(
        &app,
        "create_run",
        json!({ "input": { "requestId": "r3", "projectId": pid, "storyId": sid } }),
    )
    .unwrap();
    assert_eq!(second["number"], 2);

    let detail = invoke(
        &app,
        "get_run",
        json!({ "projectId": pid, "runId": first["id"] }),
    )
    .unwrap();
    assert_eq!(detail["snapshot"]["story"]["title"], "Original");
    assert_eq!(detail["snapshot"]["note"], "Ve con cuidado");
    assert_eq!(detail["snapshot"]["schemaVersion"], 2);
    assert_eq!(detail["snapshot"]["subagents"], json!([]));
    assert_eq!(detail["snapshotIntact"], true);
    assert_eq!(detail["run"]["snapshotSha256"], first["snapshotSha256"]);
    assert_eq!(detail["events"][0]["event"]["kind"], "state_changed");
    assert_eq!(detail["events"][0]["event"]["to"], "queued");
    assert_eq!(detail["events"][1]["event"]["to"], "cancelled");
    assert_eq!(detail["eventsTruncated"], false);
    let detail = invoke(
        &app,
        "get_run",
        json!({ "projectId": pid, "runId": second["id"] }),
    )
    .unwrap();
    assert_eq!(detail["snapshot"]["story"]["title"], "Editada");
    assert_eq!(detail["snapshot"]["criteria"][0]["text"], "CA nuevo");

    let list = invoke(
        &app,
        "list_story_runs",
        json!({ "projectId": pid, "storyId": sid }),
    )
    .unwrap();
    let numbers: Vec<_> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["number"].as_i64().unwrap(), r["state"].clone()))
        .collect();
    assert_eq!(numbers, vec![(2, json!("queued")), (1, json!("cancelled"))]);

    // Otro proyecto: no encontrado en todas las operaciones.
    let other = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p2", "name": "Otro" } }),
    )
    .unwrap()["id"]
        .clone();
    for (cmd, args) in [
        (
            "get_run",
            json!({ "projectId": other, "runId": second["id"] }),
        ),
        (
            "list_story_runs",
            json!({ "projectId": other, "storyId": sid }),
        ),
        (
            "cancel_run",
            json!({ "input": { "requestId": "c3", "projectId": other, "runId": second["id"] } }),
        ),
        (
            "create_run",
            json!({ "input": { "requestId": "r4", "projectId": other, "storyId": sid } }),
        ),
    ] {
        let error = invoke(&app, cmd, args).unwrap_err();
        assert_eq!(error["code"], "not_found", "{cmd}");
    }
}

/// Git para preparar el repositorio de la prueba (no el del runner).
fn git(repo: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=Prueba",
            "-c",
            "user.email=prueba@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// Espera a que el intento llegue a un estado terminal y devuelve el detalle.
fn wait_finished(app: &App<MockRuntime>, pid: &Value, run_id: &Value) -> Value {
    let started = std::time::Instant::now();
    loop {
        let detail = invoke(app, "get_run", json!({ "projectId": pid, "runId": run_id })).unwrap();
        let state = detail["run"]["state"].as_str().unwrap().to_owned();
        if ["completed", "failed", "cancelled", "interrupted"].contains(&state.as_str()) {
            return detail;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "sigue en {state}"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// HU-018 por IPC con el supervisor real del host y la propia app como proceso de prueba
/// (`--kanbania-test-process`): iniciar, salida, cambios del worktree, eliminar (limpio y
/// descartando cambios), configuración, aviso `run-change` y proyecto ajeno.
#[test]
fn runs_execute_through_the_host_supervisor() {
    use std::sync::{Arc, Mutex};
    use tauri::Listener;

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("datos con espacios");
    std::fs::create_dir(&data).unwrap();
    let repo = dir.path().join("repo con espacios");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "original\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "inicial"]);
    std::fs::write(repo.join("a.txt"), "cambio local sin commit\n").unwrap();

    let app = build_app(&data);
    app.manage(kanbania_desktop_lib::TestProcessProgram(Some(
        env!("CARGO_BIN_EXE_kanbania-desktop").into(),
    )));
    tauri::async_runtime::block_on(kanbania_desktop_lib::start_run_supervisor(app.handle()));
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = events.clone();
    app.listen_any(kanbania_desktop_lib::RUN_CHANGE_EVENT, move |event| {
        sink.lock()
            .unwrap()
            .push(serde_json::from_str(event.payload()).unwrap());
    });

    let pid = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p", "name": "P" } }),
    )
    .unwrap()["id"]
        .clone();
    invoke(
        &app,
        "link_repository",
        json!({ "input": { "requestId": "l", "projectId": pid, "path": repo.to_str().unwrap() } }),
    )
    .unwrap();
    let agent = invoke(
        &app,
        "create_agent",
        json!({ "input": {
            "requestId": "a", "name": "Bot", "role": "", "provider": "", "model": "m1",
            "capabilities": [],
            "avatar": { "head": 0, "skin": 0, "eyes": 0, "mouth": 0, "hair": 0,
                        "hairColor": 0, "accessory": 0, "background": 0 },
        } }),
    )
    .unwrap();

    let settings = invoke(&app, "get_run_settings", json!({})).unwrap();
    assert_eq!(settings["maxConcurrency"], 2);
    assert_eq!(settings["timeoutMinutes"], 30);
    let updated = invoke(
        &app,
        "update_run_settings",
        json!({ "input": {
            "expectedRevision": settings["revision"], "maxConcurrency": 3, "timeoutMinutes": 10,
            "claudeAcpPath": null, "codexAcpPath": null, "approvalNotifications": false,
        } }),
    )
    .unwrap();
    assert_eq!(updated["maxConcurrency"], 3);
    let out_of_range = invoke(
        &app,
        "update_run_settings",
        json!({ "input": {
            "expectedRevision": updated["revision"], "maxConcurrency": 9, "timeoutMinutes": 10,
            "claudeAcpPath": null, "codexAcpPath": null, "approvalNotifications": false,
        } }),
    )
    .unwrap_err();
    assert_eq!(out_of_range["code"], "validation");

    let mut run_ids = Vec::new();
    for (n, scenario) in [(1, "success"), (2, "write")] {
        let story = invoke(
            &app,
            "create_story",
            json!({ "input": { "requestId": format!("s{n}"), "projectId": pid, "title": format!("H{n}") } }),
        )
        .unwrap();
        invoke(
            &app,
            "set_story_agent",
            json!({ "input": { "projectId": pid, "storyId": story["id"], "agentId": agent["id"] } }),
        )
        .unwrap();
        let run = invoke(
            &app,
            "create_run",
            json!({ "input": { "requestId": format!("r{n}"), "projectId": pid, "storyId": story["id"] } }),
        )
        .unwrap();
        let started = invoke(
            &app,
            "start_run",
            json!({ "input": {
                "requestId": format!("st{n}"), "projectId": pid, "runId": run["id"],
                "executor": { "kind": "testProcess", "scenario": scenario },
            } }),
        )
        .unwrap();
        assert!(started["startRequestedAt"].is_string());
        run_ids.push(run["id"].clone());
    }

    let success = wait_finished(&app, &pid, &run_ids[0]);
    assert_eq!(
        success["run"]["state"], "completed",
        "{}",
        success["run"]["endReason"]
    );
    let written = wait_finished(&app, &pid, &run_ids[1]);
    assert_eq!(
        written["run"]["state"], "completed",
        "{}",
        written["run"]["endReason"]
    );

    let output = invoke(
        &app,
        "get_run_output",
        json!({ "projectId": pid, "runId": run_ids[0] }),
    )
    .unwrap();
    let lines = output["lines"].as_array().unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l["stream"] == "stdout" && l["text"] == "paso 1 de 3")
    );
    // HU-030: las líneas llevan el campo del participante (`null` = coordinador) y un intento
    // sin sesión de agente no tiene participantes.
    assert!(lines.iter().all(|l| l["participant"].is_null()));
    let participants = invoke(
        &app,
        "get_run_participants",
        json!({ "projectId": pid, "runId": run_ids[0] }),
    )
    .unwrap();
    assert_eq!(
        participants,
        json!({ "participants": [], "overflow": false })
    );
    // HU-033: conversación por participante, paginada hacia atrás desde la salida guardada
    // (aquí añadida a mano: el proceso de prueba no produce líneas de agente).
    let conversation = |participant: u32, before: Option<&str>| {
        invoke(
            &app,
            "get_run_conversation",
            json!({ "projectId": pid, "runId": run_ids[0], "participant": participant, "before": before }),
        )
    };
    assert_eq!(
        conversation(0, None).unwrap(),
        json!({ "entries": [], "olderCursor": null, "earlierDropped": false })
    );
    let run_output = data.join("runs").join(run_ids[0].as_str().unwrap());
    let mut extra = String::new();
    for n in 0..150 {
        extra.push_str(&format!(
            "{{\"t\":{n},\"s\":\"agent\",\"l\":\"mensaje {n}\",\"k\":\"message\"}}\n"
        ));
    }
    extra.push_str("{\"t\":900,\"s\":\"agent\",\"l\":\"del sub\",\"k\":\"tool\",\"p\":1}\n");
    extra.push_str("{\"t\":901,\"s\":\"agent\",\"l\":\"uso\",\"k\":\"usage\"}\n");
    std::fs::write(run_output.join("output-9.jsonl"), extra).unwrap();
    let last = conversation(0, None).unwrap();
    let entries = last["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 100);
    assert_eq!(entries[99]["text"], "mensaje 149");
    assert_eq!(entries[0]["text"], "mensaje 50");
    assert_eq!(entries[0]["kind"], "message");
    let cursor = last["olderCursor"].as_str().unwrap().to_owned();
    assert_eq!(cursor, entries[0]["cursor"].as_str().unwrap());
    let older = conversation(0, Some(&cursor)).unwrap();
    assert_eq!(older["entries"].as_array().unwrap().len(), 50);
    assert_eq!(older["entries"][49]["text"], "mensaje 49");
    assert!(older["olderCursor"].is_null());
    let sub = conversation(1, None).unwrap();
    assert_eq!(sub["entries"].as_array().unwrap().len(), 1);
    assert_eq!(sub["entries"][0]["text"], "del sub");
    // Participante o cursor con otra forma: error, sin tocar el disco.
    assert!(conversation(99, None).is_err());
    assert!(conversation(0, Some("../../etc")).is_err());
    std::fs::remove_file(run_output.join("output-9.jsonl")).unwrap();

    // Con una foto en la carpeta del intento (aquí escrita a mano: el recorrido con un agente
    // lo prueba `crates/runner/tests/acp.rs`), el comando la sirve saneada; como el intento ya
    // terminó, nadie figura trabajando aunque la foto lo diga.
    let run_dir = data.join("runs").join(run_ids[0].as_str().unwrap());
    std::fs::write(
        run_dir.join("participants.json"),
        json!({ "v": 1, "overflow": false, "participants": [
            { "p": 0, "state": "working", "startedMs": 1,
              "activity": { "k": "tool", "l": "Read a.txt" } },
            { "p": 1, "type": "lector", "description": "Leer\na.txt",
              "state": "waiting_permission", "startedMs": 2 },
        ] })
        .to_string(),
    )
    .unwrap();
    let participants = invoke(
        &app,
        "get_run_participants",
        json!({ "projectId": pid, "runId": run_ids[0] }),
    )
    .unwrap();
    assert_eq!(
        participants,
        json!({ "overflow": false, "participants": [
            { "index": 0, "agentId": null, "declaredType": null, "description": null,
              "state": "finished", "activity": null, "activityKind": null, "startedAtMs": 1, "endedAtMs": null },
            // «lector» no es un subagente definido en este intento: genérico.
            { "index": 1, "agentId": null, "declaredType": "lector", "description": "Leer a.txt",
              "state": "finished", "activity": null, "activityKind": null, "startedAtMs": 2,
              "endedAtMs": null },
        ] })
    );
    assert!(lines.iter().any(|l| l["stream"] == "stderr"));
    assert!(lines[0]["stream"] == "system");
    assert!(lines[0]["atMs"].is_number());
    assert_eq!(output["earlierDropped"], false);

    // Limpio → se elimina sin forzar.
    let clean = invoke(
        &app,
        "get_worktree_changes",
        json!({ "projectId": pid, "runId": run_ids[0] }),
    )
    .unwrap();
    assert_eq!(
        clean,
        json!({ "missing": false, "changes": 0, "ignored": 0, "complete": true, "commitsAtRisk": false })
    );
    let removed = invoke(
        &app,
        "remove_run_worktree",
        json!({ "input": { "projectId": pid, "runId": run_ids[0], "force": false } }),
    )
    .unwrap();
    assert_eq!(removed["removal"], "clean");
    assert!(!Path::new(removed["path"].as_str().unwrap()).exists());

    // Con cambios → hace falta forzar explícitamente; la rama se conserva.
    let dirty = invoke(
        &app,
        "get_worktree_changes",
        json!({ "projectId": pid, "runId": run_ids[1] }),
    )
    .unwrap();
    assert_eq!(dirty["changes"], 1);
    let refused = invoke(
        &app,
        "remove_run_worktree",
        json!({ "input": { "projectId": pid, "runId": run_ids[1], "force": false } }),
    )
    .unwrap_err();
    assert_eq!(refused["code"], "validation");
    assert_eq!(refused["field"], "force");
    let message = refused["message"].as_str().unwrap();
    assert!(message.contains("1 cambio"), "{message}");
    assert!(!message.contains(dir.path().to_str().unwrap()));
    let worktree_path = written["worktree"]["path"].as_str().unwrap().to_owned();
    assert!(
        Path::new(&worktree_path)
            .join("kanbania-prueba.txt")
            .exists()
    );
    let discarded = invoke(
        &app,
        "remove_run_worktree",
        json!({ "input": { "projectId": pid, "runId": run_ids[1], "force": true } }),
    )
    .unwrap();
    assert_eq!(discarded["removal"], "discarded");
    assert!(!Path::new(&worktree_path).exists());
    let branch = discarded["branch"].as_str().unwrap();
    git(
        &repo,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    );
    // El repositorio original sigue con su cambio sin commit.
    assert_eq!(
        std::fs::read_to_string(repo.join("a.txt")).unwrap(),
        "cambio local sin commit\n"
    );

    // Avisos con los intentos y sus historias.
    let seen = events.lock().unwrap().clone();
    assert!(
        seen.iter()
            .any(|e| e["runIds"] == json!([run_ids[0]])
                && e["storyIds"].as_array().unwrap().len() == 1),
        "{seen:?}"
    );

    // Otro proyecto: no encontrado.
    let other = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p2", "name": "Otro" } }),
    )
    .unwrap()["id"]
        .clone();
    for (cmd, args) in [
        (
            "get_run_output",
            json!({ "projectId": other, "runId": run_ids[0] }),
        ),
        (
            "get_run_participants",
            json!({ "projectId": other, "runId": run_ids[0] }),
        ),
        (
            "get_run_conversation",
            json!({ "projectId": other, "runId": run_ids[0], "participant": 0 }),
        ),
        (
            "get_worktree_changes",
            json!({ "projectId": other, "runId": run_ids[1] }),
        ),
        (
            "remove_run_worktree",
            json!({ "input": { "projectId": other, "runId": run_ids[1], "force": true } }),
        ),
        (
            "start_run",
            json!({ "input": {
                "requestId": "st9", "projectId": other, "runId": run_ids[0], "executor": { "kind": "testProcess", "scenario": "success" },
            } }),
        ),
    ] {
        let error = invoke(&app, cmd, args).unwrap_err();
        assert_eq!(error["code"], "not_found", "{cmd}: {error}");
    }
    // Un id con otra forma no llega a componer rutas.
    let error = invoke(
        &app,
        "get_run_output",
        json!({ "projectId": pid, "runId": "../../etc" }),
    )
    .unwrap_err();
    assert_eq!(error["code"], "not_found");
    let error = invoke(
        &app,
        "get_run_participants",
        json!({ "projectId": pid, "runId": "../../etc" }),
    )
    .unwrap_err();
    assert_eq!(error["code"], "not_found");

    tauri::async_runtime::block_on(
        app.state::<kanbania_desktop_lib::RunSupervisorSlot>()
            .stop(),
    );
    tauri::async_runtime::block_on(app.state::<StorageSlot>().close());
}

/// Restaurar una copia: el supervisor se para (interrumpiendo con su propio motivo) y no vuelve a
/// arrancar por ninguna vía hasta `resume`.
#[test]
fn restoring_suspends_the_supervisor_until_resumed() {
    use kanbania_desktop_lib::RunSupervisorSlot;
    use tauri::async_runtime::block_on;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "inicial"]);
    let data = dir.path().join("datos");
    std::fs::create_dir(&data).unwrap();
    let app = build_app(&data);
    app.manage(kanbania_desktop_lib::TestProcessProgram(Some(
        env!("CARGO_BIN_EXE_kanbania-desktop").into(),
    )));
    block_on(kanbania_desktop_lib::start_run_supervisor(app.handle()));
    let slot = app.state::<RunSupervisorSlot>();
    assert!(block_on(slot.is_running()));

    let pid = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p", "name": "P" } }),
    )
    .unwrap()["id"]
        .clone();
    invoke(
        &app,
        "link_repository",
        json!({ "input": { "requestId": "l", "projectId": pid, "path": repo.to_str().unwrap() } }),
    )
    .unwrap();
    let agent = invoke(
        &app,
        "create_agent",
        json!({ "input": {
            "requestId": "a", "name": "Bot", "role": "", "provider": "", "model": "m1",
            "capabilities": [],
            "avatar": { "head": 0, "skin": 0, "eyes": 0, "mouth": 0, "hair": 0,
                        "hairColor": 0, "accessory": 0, "background": 0 },
        } }),
    )
    .unwrap();
    let story = invoke(
        &app,
        "create_story",
        json!({ "input": { "requestId": "s", "projectId": pid, "title": "Lenta" } }),
    )
    .unwrap();
    invoke(
        &app,
        "set_story_agent",
        json!({ "input": { "projectId": pid, "storyId": story["id"], "agentId": agent["id"] } }),
    )
    .unwrap();
    let run = invoke(
        &app,
        "create_run",
        json!({ "input": { "requestId": "r", "projectId": pid, "storyId": story["id"] } }),
    )
    .unwrap();
    invoke(
        &app,
        "start_run",
        json!({ "input": { "requestId": "st", "projectId": pid, "runId": run["id"], "executor": { "kind": "testProcess", "scenario": "slow" } } }),
    )
    .unwrap();
    let started = std::time::Instant::now();
    loop {
        let detail = invoke(
            &app,
            "get_run",
            json!({ "projectId": pid, "runId": run["id"] }),
        )
        .unwrap();
        if detail["run"]["state"] == "running" {
            break;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(30));
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    // Una carpeta que no es una copia válida se rechaza antes de detener nada.
    let not_a_backup = dir.path().join("no es una copia");
    std::fs::create_dir(&not_a_backup).unwrap();
    let refused = invoke(
        &app,
        "restore_backup",
        json!({ "source": { "kind": "folder", "path": not_a_backup.to_str().unwrap() } }),
    )
    .unwrap_err();
    assert_eq!(refused["code"], "validation");
    assert!(block_on(slot.is_running()));
    let detail = invoke(
        &app,
        "get_run",
        json!({ "projectId": pid, "runId": run["id"] }),
    )
    .unwrap();
    assert_eq!(detail["run"]["state"], "running");

    block_on(slot.pause_for_restore());
    assert!(!block_on(slot.is_running()));
    let detail = invoke(
        &app,
        "get_run",
        json!({ "projectId": pid, "runId": run["id"] }),
    )
    .unwrap();
    assert_eq!(detail["run"]["state"], "interrupted");
    assert_eq!(
        detail["run"]["endReason"],
        "Se restauró una copia de los datos: no se puede verificar el proceso."
    );
    // Un reintento o cualquier otra vía no lo arranca mientras dura la restauración.
    block_on(kanbania_desktop_lib::start_run_supervisor(app.handle()));
    assert!(!block_on(slot.is_running()));
    block_on(slot.resume(app.handle()));
    assert!(block_on(slot.is_running()));

    block_on(slot.stop());
    block_on(app.state::<StorageSlot>().close());
}

/// Si el supervisor no llega a arrancar (aquí, sin ejecutable), los intentos de la sesión
/// anterior pasan igual a `interrupted` y sus peticiones de inicio se anulan; iniciar se rechaza.
#[test]
fn the_previous_session_is_recovered_even_if_the_supervisor_cannot_start() {
    use kanbania_core::features::runs::{self, SupervisorToken};
    use kanbania_core::platform::actor::Actor;
    use kanbania_desktop_lib::RunSupervisorSlot;
    use tauri::async_runtime::block_on;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "inicial"]);
    let data = dir.path().join("datos");
    std::fs::create_dir(&data).unwrap();
    let app = build_app(&data);
    let pid = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p", "name": "P" } }),
    )
    .unwrap()["id"]
        .clone();
    invoke(
        &app,
        "link_repository",
        json!({ "input": { "requestId": "l", "projectId": pid, "path": repo.to_str().unwrap() } }),
    )
    .unwrap();
    let agent = invoke(
        &app,
        "create_agent",
        json!({ "input": {
            "requestId": "a", "name": "Bot", "role": "", "provider": "", "model": "m1",
            "capabilities": [],
            "avatar": { "head": 0, "skin": 0, "eyes": 0, "mouth": 0, "hair": 0,
                        "hairColor": 0, "accessory": 0, "background": 0 },
        } }),
    )
    .unwrap();
    let mut runs_by_title = Vec::new();
    for (n, title) in ["Activa", "En cola"].into_iter().enumerate() {
        let story = invoke(
            &app,
            "create_story",
            json!({ "input": { "requestId": format!("s{n}"), "projectId": pid, "title": title } }),
        )
        .unwrap();
        invoke(
            &app,
            "set_story_agent",
            json!({ "input": { "projectId": pid, "storyId": story["id"], "agentId": agent["id"] } }),
        )
        .unwrap();
        let run = invoke(
            &app,
            "create_run",
            json!({ "input": { "requestId": format!("r{n}"), "projectId": pid, "storyId": story["id"] } }),
        )
        .unwrap();
        runs_by_title.push(run["id"].as_str().unwrap().to_owned());
    }
    // «Sesión anterior»: uno despachado (`preparing`) y otro con petición de inicio, escritos
    // con el núcleo directamente (sin supervisor en esta app todavía).
    let store = block_on(app.state::<StorageSlot>().store()).unwrap();
    let project_id = pid.as_str().unwrap().to_owned();
    for run_id in &runs_by_title {
        block_on(runs::start_run(
            &store,
            &Actor::Human,
            &runs::StartRunInput {
                request_id: format!("st-{}", &run_id[run_id.len() - 8..]),
                project_id: project_id.clone(),
                run_id: run_id.clone(),
                repository_id: None,
                executor: runs::RunExecutor::TestProcess {
                    scenario: runs::TestScenario::Success,
                },
            },
        ))
        .unwrap();
    }
    {
        let token = SupervisorToken::claim(&store).unwrap();
        block_on(runs::begin_dispatch(&store, &token, &runs_by_title[0])).unwrap();
    }
    drop(store);

    app.manage(kanbania_desktop_lib::TestProcessProgram(None));
    block_on(kanbania_desktop_lib::start_run_supervisor(app.handle()));
    assert!(!block_on(app.state::<RunSupervisorSlot>().is_running()));
    let active = invoke(
        &app,
        "get_run",
        json!({ "projectId": pid, "runId": runs_by_title[0] }),
    )
    .unwrap();
    assert_eq!(active["run"]["state"], "interrupted");
    let waiting = invoke(
        &app,
        "get_run",
        json!({ "projectId": pid, "runId": runs_by_title[1] }),
    )
    .unwrap();
    assert_eq!(waiting["run"]["state"], "queued");
    assert_eq!(waiting["run"]["startRequestedAt"], Value::Null);
    // Soltó el token: otro arranque podría reclamarlo.
    let store = block_on(app.state::<StorageSlot>().store()).unwrap();
    drop(SupervisorToken::claim(&store).unwrap());
    // Sin supervisor, iniciar se rechaza sin registrar nada.
    let refused = invoke(
        &app,
        "start_run",
        json!({ "input": {
            "requestId": "st-x", "projectId": pid, "runId": runs_by_title[1], "executor": { "kind": "testProcess", "scenario": "success" },
        } }),
    )
    .unwrap_err();
    assert_eq!(refused["code"], "validation");
    block_on(app.state::<StorageSlot>().close());
}

/// Adaptador ACP mínimo en shell (Unix): responde a `initialize` con la versión indicada y
/// después duerme (la comprobación debe terminar su árbol). Incluye `_meta` con un correo que
/// nunca debe llegar a la UI.
#[cfg(unix)]
fn fake_adapter(dir: &Path, name: &str, version: u32) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\nread line\nid=$(printf '%s' \"$line\" | sed 's/.*\"id\":\\([0-9]*\\).*/\\1/')\n\
             printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"protocolVersion\":{version},\
             \"agentInfo\":{{\"name\":\"adaptador-prueba\",\"title\":\"Adaptador de prueba\",\"version\":\"1.2.3\"}},\
             \"authMethods\":[],\"agentCapabilities\":{{\"loadSession\":true,\"promptCapabilities\":{{\"image\":true}},\
             \"_meta\":{{\"cuenta\":\"persona@example.invalid\"}}}}}}}}\\n' \"$id\"\nsleep 30\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn acp_adapter_check_through_ipc() {
    let data = tempfile::tempdir().unwrap();
    let app = build_app(data.path());

    // Sin ruta y sin adaptador configurado.
    // El agente es obligatorio y solo admite los conocidos.
    assert!(invoke(&app, "check_acp_adapter", json!({})).is_err());
    assert!(invoke(&app, "check_acp_adapter", json!({ "agent": "gemini" })).is_err());
    let none = invoke(&app, "check_acp_adapter", json!({ "agent": "claudeCode" })).unwrap_err();
    assert_eq!(none["field"], "claudeAcpPath");
    assert_eq!(none["code"], "validation");
    assert!(
        none["message"]
            .as_str()
            .unwrap()
            .contains("No hay ningún adaptador configurado")
    );
    // Misma validación que la configuración: relativa o inexistente → `validation`, sin la
    // ruta en el mensaje.
    let relative = invoke(
        &app,
        "check_acp_adapter",
        json!({ "agent": "claudeCode", "path": "bin/claude-agent-acp" }),
    )
    .unwrap_err();
    assert_eq!(relative["code"], "validation");
    let missing_path = data.path().join("no existe");
    let missing = invoke(
        &app,
        "check_acp_adapter",
        json!({ "agent": "claudeCode", "path": missing_path.to_str().unwrap() }),
    )
    .unwrap_err();
    assert_eq!(missing["code"], "validation");
    assert!(!missing.to_string().contains("no existe\""));

    #[cfg(unix)]
    {
        let base = data.path().join("carpeta con espacios");
        std::fs::create_dir(&base).unwrap();
        let adapter = fake_adapter(&base, "adaptador de prueba", 1);
        let started = std::time::Instant::now();
        let check = invoke(
            &app,
            "check_acp_adapter",
            json!({ "agent": "claudeCode", "path": adapter.to_str().unwrap() }),
        )
        .unwrap();
        // Solo `initialize`: no espera a que el adaptador termine (duerme 30 s).
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        assert_eq!(
            check,
            json!({
                "protocolVersion": 1,
                "agentName": "adaptador-prueba",
                "agentTitle": "Adaptador de prueba",
                "agentVersion": "1.2.3",
                "capabilities": ["loadSession", "image"],
            })
        );
        assert!(!check.to_string().contains("example.invalid"));

        // Sin `path`, comprueba la ruta configurada.
        let settings = invoke(&app, "get_run_settings", json!({})).unwrap();
        invoke(
            &app,
            "update_run_settings",
            json!({ "input": {
                "expectedRevision": settings["revision"],
                "maxConcurrency": settings["maxConcurrency"],
                "timeoutMinutes": settings["timeoutMinutes"],
                "claudeAcpPath": adapter.to_str().unwrap(),
                "codexAcpPath": null,
                "approvalNotifications": false,
            } }),
        )
        .unwrap();
        let configured =
            invoke(&app, "check_acp_adapter", json!({ "agent": "claudeCode" })).unwrap();
        assert_eq!(configured["agentName"], "adaptador-prueba");
        // Codex no tiene ruta configurada: su propio campo.
        let codex_none =
            invoke(&app, "check_acp_adapter", json!({ "agent": "codex" })).unwrap_err();
        assert_eq!(codex_none["code"], "validation");
        assert_eq!(codex_none["field"], "codexAcpPath");

        // Otra versión de ACP → `validation` con un mensaje fijo, sin la ruta.
        let v2 = fake_adapter(&base, "adaptador v2", 2);
        let error = invoke(
            &app,
            "check_acp_adapter",
            json!({ "agent": "claudeCode", "path": v2.to_str().unwrap() }),
        )
        .unwrap_err();
        assert_eq!(error["code"], "validation");
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("versión de ACP compatible")
        );
        assert!(!error.to_string().contains("carpeta con espacios"));
    }
}

/// Adaptador mínimo en shell que declara en su identidad parte del entorno que recibió: el modo
/// inicial y `NO_BROWSER`, y el nombre de la carpeta de `CODEX_HOME`.
#[cfg(unix)]
fn env_echo_adapter(dir: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("adaptador codex");
    std::fs::write(
        &path,
        "#!/bin/sh\nread line\nid=$(printf '%s' \"$line\" | sed 's/.*\"id\":\\([0-9]*\\).*/\\1/')\n\
         printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"protocolVersion\":1,\
         \"agentInfo\":{\"name\":\"modo-%s\",\"title\":\"navegador-%s\",\"version\":\"%s\"},\
         \"authMethods\":[],\"agentCapabilities\":{}}}\\n' \"$id\" \"$INITIAL_AGENT_MODE\" \"$NO_BROWSER\" \"${CODEX_HOME##*/}\"\nsleep 30\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// HU-021: «Comprobar adaptador» de Codex lanza con su entorno (carpeta propia creada 0700,
/// modo inicial, sin navegador) y el estado de la carpeta de Codex por IPC.
#[test]
fn codex_adapter_check_and_home_status_through_ipc() {
    let data = tempfile::tempdir().unwrap();
    let app = build_app(data.path());
    let home = data.path().join("codex-home");

    let status = invoke(&app, "get_codex_home_status", json!({})).unwrap();
    assert_eq!(
        status,
        json!({ "path": home.to_str().unwrap(), "signedIn": false })
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let base = data.path().join("carpeta con espacios");
        std::fs::create_dir(&base).unwrap();
        let adapter = env_echo_adapter(&base);
        let check = invoke(
            &app,
            "check_acp_adapter",
            json!({ "agent": "codex", "path": adapter.to_str().unwrap() }),
        )
        .unwrap();
        assert_eq!(check["agentName"], "modo-read-only");
        assert_eq!(check["agentTitle"], "navegador-1");
        assert_eq!(check["agentVersion"], "codex-home");
        let mode = std::fs::metadata(&home).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        // Claude Code no recibe nada de Codex.
        let claude = invoke(
            &app,
            "check_acp_adapter",
            json!({ "agent": "claudeCode", "path": adapter.to_str().unwrap() }),
        )
        .unwrap();
        // (Con valores vacíos el núcleo omite toda la identidad declarada.)
        assert_ne!(claude["agentName"], "modo-read-only");
        assert_ne!(claude["agentVersion"], "codex-home");
        assert_eq!(claude["protocolVersion"], 1);

        // Configurada como ruta de Codex: sin `path`, la de ese agente.
        let settings = invoke(&app, "get_run_settings", json!({})).unwrap();
        let saved = invoke(
            &app,
            "update_run_settings",
            json!({ "input": {
                "expectedRevision": settings["revision"],
                "maxConcurrency": settings["maxConcurrency"],
                "timeoutMinutes": settings["timeoutMinutes"],
                "claudeAcpPath": null,
                "codexAcpPath": adapter.to_str().unwrap(),
                "approvalNotifications": false,
            } }),
        )
        .unwrap();
        assert_eq!(saved["codexAcpPath"], adapter.to_str().unwrap());
        let configured = invoke(&app, "check_acp_adapter", json!({ "agent": "codex" })).unwrap();
        assert_eq!(configured["agentName"], "modo-read-only");
        let missing_claude =
            invoke(&app, "check_acp_adapter", json!({ "agent": "claudeCode" })).unwrap_err();
        assert_eq!(missing_claude["field"], "claudeAcpPath");
    }

    // Solo se mira que exista `auth.json` (nunca se lee).
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("auth.json"), "{}").unwrap();
    let status = invoke(&app, "get_codex_home_status", json!({})).unwrap();
    assert_eq!(status["signedIn"], true);
}

/// Aprobaciones (HU-020) por IPC: listar las que esperan y decidir. El recorrido completo con un
/// agente lo prueban `crates/core/tests/run_approvals.rs` y `crates/runner/tests/acp.rs`.
/// Edificio (HU-034) por IPC: todas las plantas en una lectura, también las que no tienen
/// actividad. Las reglas (estados, aprobaciones, entregas, proyectos que no se mezclan) las
/// prueba `crates/core/tests/building.rs`.
#[test]
fn building_through_ipc() {
    let data = tempfile::tempdir().unwrap();
    let app = build_app(data.path());
    assert_eq!(
        invoke(&app, "get_building", json!({})).unwrap(),
        json!({ "floors": [] })
    );
    for (request, name) in [("p1", "Beta"), ("p2", "Alfa")] {
        invoke(
            &app,
            "create_project",
            json!({ "input": { "requestId": request, "name": name } }),
        )
        .unwrap();
    }
    let building = invoke(&app, "get_building", json!({})).unwrap();
    let floors = building["floors"].as_array().unwrap();
    // Sin actividad: por nombre, plantas tranquilas y sin nada inventado.
    assert_eq!(floors.len(), 2);
    assert_eq!(floors[0]["projectName"], "Alfa");
    assert_eq!(floors[1]["projectName"], "Beta");
    for floor in floors {
        assert_eq!(floor["runs"], json!([]));
        assert_eq!(floor["runsTruncated"], false);
        assert_eq!(floor["waitingApprovals"], 0);
        assert_eq!(floor["pendingDeliveries"], 0);
        assert!(floor["lastActivityAt"].is_null());
    }
    tauri::async_runtime::block_on(app.state::<StorageSlot>().close());
}

#[test]
fn approvals_through_ipc() {
    let data = tempfile::tempdir().unwrap();
    let app = build_app(data.path());
    let pid = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p", "name": "P" } }),
    )
    .unwrap()["id"]
        .clone();
    let waiting = invoke(&app, "list_waiting_approvals", json!({ "projectId": pid })).unwrap();
    assert_eq!(waiting, json!([]));
    let missing = invoke(
        &app,
        "decide_approval",
        json!({ "input": {
            "requestId": "d1", "projectId": pid,
            "approvalId": "01a1e1aa-0000-7000-8000-000000000000", "decision": "allow_once",
        } }),
    )
    .unwrap_err();
    assert_eq!(missing["code"], "not_found");
    assert_eq!(missing["requestId"], "d1");
    // Una decisión desconocida no se deserializa (nunca «permitir siempre»).
    let always = invoke(
        &app,
        "decide_approval",
        json!({ "input": {
            "requestId": "d2", "projectId": pid,
            "approvalId": "01a1e1aa-0000-7000-8000-000000000000", "decision": "allow_always",
        } }),
    );
    assert!(always.is_err());
    let unknown_project = invoke(
        &app,
        "list_waiting_approvals",
        json!({ "projectId": "no-existe" }),
    )
    .unwrap_err();
    assert_eq!(unknown_project["code"], "not_found");
}

/// HU-026: la ruta de node por IPC. Se valida (errores en `nodePath`), se guarda, «Comprobar
/// adaptador» pone su carpeta delante del `PATH` (la escrita sin guardar o, sin ella, la
/// guardada; vacía = ninguna) y «Buscar node» devuelve una lista.
#[cfg(unix)]
#[test]
fn node_path_through_ipc() {
    use std::os::unix::fs::PermissionsExt;
    let data = tempfile::tempdir().unwrap();
    let app = build_app(data.path());
    let base = data.path().join("carpeta con espacios");
    // Fuera de los datos de la app: dentro se rechaza (un agente podría reescribirlo).
    let outside = tempfile::tempdir().unwrap();
    let node_dir = outside.path().join("mi-node");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::create_dir_all(&node_dir).unwrap();
    let node = node_dir.join("node");
    std::fs::write(&node, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Declara como versión el nombre de la primera carpeta de su `PATH`.
    let adapter = base.join("adaptador path");
    std::fs::write(
        &adapter,
        "#!/bin/sh\nread line\nid=$(printf '%s' \"$line\" | sed 's/.*\"id\":\\([0-9]*\\).*/\\1/')\n\
         first=${PATH%%:*}\n\
         printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"protocolVersion\":1,\
         \"agentInfo\":{\"name\":\"path\",\"version\":\"%s\"},\
         \"authMethods\":[],\"agentCapabilities\":{}}}\\n' \"$id\" \"${first##*/}\"\nsleep 30\n",
    )
    .unwrap();
    std::fs::set_permissions(&adapter, std::fs::Permissions::from_mode(0o755)).unwrap();
    let check = |node_path: Option<&str>| {
        let mut args = json!({ "agent": "claudeCode", "path": adapter.to_str().unwrap() });
        if let Some(node_path) = node_path {
            args["nodePath"] = json!(node_path);
        }
        invoke(&app, "check_acp_adapter", args)
    };

    let typed = check(Some(node.to_str().unwrap())).unwrap();
    assert_eq!(typed["agentVersion"], "mi-node");
    let wrong = check(Some(adapter.to_str().unwrap())).unwrap_err();
    assert_eq!(
        (wrong["code"].as_str(), wrong["field"].as_str()),
        (Some("validation"), Some("nodePath"))
    );
    assert_ne!(check(None).unwrap()["agentVersion"], "mi-node");

    let settings = invoke(&app, "get_run_settings", json!({})).unwrap();
    assert_eq!(settings["nodePath"], serde_json::Value::Null);
    let input = |node_path: serde_json::Value, revision: &serde_json::Value| {
        json!({ "input": {
            "expectedRevision": revision,
            "maxConcurrency": 2,
            "timeoutMinutes": 30,
            "claudeAcpPath": null,
            "codexAcpPath": null,
            "nodePath": node_path,
            "approvalNotifications": false,
        } })
    };
    let rejected = invoke(
        &app,
        "update_run_settings",
        input(json!("node"), &settings["revision"]),
    )
    .unwrap_err();
    assert_eq!(rejected["field"], "nodePath");
    let saved = invoke(
        &app,
        "update_run_settings",
        input(json!(node.to_str().unwrap()), &settings["revision"]),
    )
    .unwrap();
    assert_eq!(saved["nodePath"], node.to_str().unwrap());
    // Sin `nodePath`, la guardada; vacía, ninguna.
    assert_eq!(check(None).unwrap()["agentVersion"], "mi-node");
    assert_ne!(check(Some("")).unwrap()["agentVersion"], "mi-node");
    // Una ruta guardada que desaparece (p. ej. otra versión con nvm): error en su campo.
    std::fs::remove_file(&node).unwrap();
    let gone = check(None).unwrap_err();
    assert_eq!(gone["field"], "nodePath");

    let found = invoke(&app, "find_node_candidates", json!({})).unwrap();
    for candidate in found.as_array().unwrap() {
        assert!(candidate["path"].as_str().unwrap().starts_with('/'));
        assert!(candidate["source"].is_string());
    }
}

/// HU-025: la limpieza por IPC. El plan no borra nada; limpiar o eliminar algo que no existe
/// (otro proyecto, ruta que no es una carpeta huérfana) → no encontrado. El comportamiento con
/// worktrees reales y reloj controlable está en `crates/runner/tests/cleanup.rs`.
#[test]
fn retention_through_ipc() {
    let data = tempfile::tempdir().unwrap();
    let app = build_app(data.path());
    let plan = invoke(&app, "get_retention_plan", json!({})).unwrap();
    assert_eq!(plan["retentionDays"], 30);
    assert_eq!(plan["items"], json!([]));
    assert_eq!(plan["orphans"], json!([]));
    assert!(plan["cutoff"].is_string());
    assert!(plan["runsUsage"]["bytes"].is_number());

    let pid = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p", "name": "P" } }),
    )
    .unwrap()["id"]
        .clone();
    let missing = invoke(
        &app,
        "clean_run",
        json!({ "input": {
            "projectId": pid, "runId": "no-existe", "output": true, "worktree": false,
            "discardWorktreeChanges": false, "branch": false,
        } }),
    )
    .unwrap_err();
    assert_eq!(missing["code"], "not_found");
    let orphan = invoke(
        &app,
        "remove_orphan_worktree",
        json!({ "input": { "path": data.path().to_str().unwrap(), "discardChanges": true } }),
    )
    .unwrap_err();
    assert_eq!(orphan["code"], "not_found");
    assert!(data.path().exists());

    // Los días de retención se guardan con la configuración (y sin enviarlos no cambian).
    let settings = invoke(&app, "get_run_settings", json!({})).unwrap();
    assert_eq!(settings["retentionDays"], 30);
    let saved = invoke(
        &app,
        "update_run_settings",
        json!({ "input": {
            "expectedRevision": settings["revision"], "maxConcurrency": 2, "timeoutMinutes": 30,
            "claudeAcpPath": null, "codexAcpPath": null, "nodePath": null,
            "approvalNotifications": false, "retentionDays": 90,
        } }),
    )
    .unwrap();
    assert_eq!(saved["retentionDays"], 90);
    let plan = invoke(&app, "get_retention_plan", json!({})).unwrap();
    assert_eq!(plan["retentionDays"], 90);
}

/// HU-038: tope de gasto por IPC. El tope por defecto de la configuración se pone, se
/// conserva si el campo no viene y se quita con `null`; el del intento se fija al crearlo y
/// sale en el resumen y en el detalle. Fuera de rango → `validation` en su campo.
#[test]
fn cost_limit_through_ipc() {
    let data = tempfile::tempdir().unwrap();
    let app = build_app(data.path());
    let settings = invoke(&app, "get_run_settings", json!({})).unwrap();
    assert_eq!(settings["defaultCostLimitUsdMicros"], Value::Null);
    let input = |limit: Option<Value>, revision: &Value| {
        let mut input = json!({
            "expectedRevision": revision,
            "maxConcurrency": 2,
            "timeoutMinutes": 30,
            "claudeAcpPath": null,
            "codexAcpPath": null,
            "nodePath": null,
            "approvalNotifications": false,
        });
        if let Some(limit) = limit {
            input["defaultCostLimitUsdMicros"] = limit;
        }
        json!({ "input": input })
    };
    let rejected = invoke(
        &app,
        "update_run_settings",
        input(Some(json!(9_999)), &settings["revision"]),
    )
    .unwrap_err();
    assert_eq!(
        (rejected["code"].as_str(), rejected["field"].as_str()),
        (Some("validation"), Some("defaultCostLimitUsdMicros"))
    );
    let set = invoke(
        &app,
        "update_run_settings",
        input(Some(json!(5_000_000)), &settings["revision"]),
    )
    .unwrap();
    assert_eq!(set["defaultCostLimitUsdMicros"], 5_000_000);
    let kept = invoke(&app, "update_run_settings", input(None, &set["revision"])).unwrap();
    assert_eq!(kept["defaultCostLimitUsdMicros"], 5_000_000);
    let cleared = invoke(
        &app,
        "update_run_settings",
        input(Some(Value::Null), &kept["revision"]),
    )
    .unwrap();
    assert_eq!(cleared["defaultCostLimitUsdMicros"], Value::Null);

    let pid = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p", "name": "P" } }),
    )
    .unwrap()["id"]
        .clone();
    let agent = invoke(
        &app,
        "create_agent",
        json!({ "input": {
            "requestId": "a", "name": "Bot", "role": "", "provider": "", "model": "m1",
            "capabilities": [],
            "avatar": { "head": 0, "skin": 0, "eyes": 0, "mouth": 0, "hair": 0,
                        "hairColor": 0, "accessory": 0, "background": 0 },
        } }),
    )
    .unwrap();
    let sid = invoke(
        &app,
        "create_story",
        json!({ "input": { "requestId": "s", "projectId": pid, "title": "Historia" } }),
    )
    .unwrap()["id"]
        .clone();
    invoke(
        &app,
        "set_story_agent",
        json!({ "input": { "projectId": pid, "storyId": sid, "agentId": agent["id"] } }),
    )
    .unwrap();
    let out_of_range = invoke(
        &app,
        "create_run",
        json!({ "input": {
            "requestId": "r0", "projectId": pid, "storyId": sid, "costLimitUsdMicros": 0,
        } }),
    )
    .unwrap_err();
    assert_eq!(
        (
            out_of_range["code"].as_str(),
            out_of_range["field"].as_str(),
            out_of_range["requestId"].as_str()
        ),
        (Some("validation"), Some("costLimitUsdMicros"), Some("r0"))
    );
    let run = invoke(
        &app,
        "create_run",
        json!({ "input": {
            "requestId": "r1", "projectId": pid, "storyId": sid, "costLimitUsdMicros": 2_500_000,
        } }),
    )
    .unwrap();
    assert_eq!(run["costLimitUsdMicros"], 2_500_000);
    assert_eq!(run["usage"]["cachedInputTokens"], Value::Null);
    let detail = invoke(
        &app,
        "get_run",
        json!({ "projectId": pid, "runId": run["id"] }),
    )
    .unwrap();
    assert_eq!(detail["run"]["costLimitUsdMicros"], 2_500_000);
    tauri::async_runtime::block_on(app.state::<StorageSlot>().close());
}

/// Servicio de modelos de prueba (HU-037): responde `body` a cada conexión en un hilo propio
/// y guarda la primera línea de cada petición.
fn model_server(body: &'static str) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let requests = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut head = Vec::new();
            let mut buf = [0_u8; 1024];
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => head.extend_from_slice(&buf[..n]),
                }
            }
            let text = String::from_utf8_lossy(&head).into_owned();
            seen.lock()
                .unwrap()
                .push(text.lines().next().unwrap_or_default().to_owned());
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (port, requests)
}

/// HU-037: la URL y el modelo locales se guardan y se quitan por IPC, y «Comprobar servicio
/// local» habla solo con loopback: con la URL escrita o la guardada, valida la lista que
/// devuelve el servicio y dice si tiene el modelo o si no responde.
#[test]
fn local_model_check_through_ipc() {
    let data = tempfile::tempdir().unwrap();
    let app = build_app(data.path());
    let (port, requests) = model_server(
        r#"{"object":"list","data":[{"id":"qwen3:0.6b"},{"id":"con espacio"},{"id":"llama3.2"}]}"#,
    );
    let url = format!("http://127.0.0.1:{port}/v1");
    let check = |args: Value| invoke(&app, "check_local_model", args);

    // Sin URL guardada ni escrita; una URL que no es de loopback; un nombre no válido.
    let none = check(json!({})).unwrap_err();
    assert_eq!(
        (none["code"].as_str(), none["field"].as_str()),
        (Some("validation"), Some("localModelBaseUrl"))
    );
    let remote = check(json!({ "baseUrl": "http://example.com:80/v1" })).unwrap_err();
    assert_eq!(remote["field"], "localModelBaseUrl");
    let bad_name = check(json!({ "baseUrl": url, "model": "mal nombre" })).unwrap_err();
    assert_eq!(bad_name["field"], "localModelName");
    assert!(requests.lock().unwrap().is_empty());

    // Con la URL escrita.
    let ready = check(json!({ "baseUrl": format!("{url}/"), "model": "qwen3:0.6b" })).unwrap();
    assert_eq!(ready["status"], "ready");
    assert_eq!(ready["baseUrl"], url);
    assert_eq!(ready["model"], "qwen3:0.6b");
    assert_eq!(ready["models"], json!(["qwen3:0.6b", "llama3.2"]));
    let missing = check(json!({ "baseUrl": url, "model": "otro" })).unwrap();
    assert_eq!(missing["status"], "modelMissing");
    let listed = check(json!({ "baseUrl": url, "model": "" })).unwrap();
    assert_eq!(
        (listed["status"].as_str(), &listed["model"]),
        (Some("ready"), &Value::Null)
    );
    assert_eq!(
        requests.lock().unwrap().first().map(String::as_str),
        Some("GET /v1/models HTTP/1.1")
    );
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let down =
        check(json!({ "baseUrl": format!("http://127.0.0.1:{closed}"), "model": "x" })).unwrap();
    assert_eq!(down["status"], "notResponding");
    assert_eq!(down["models"], json!([]));

    // Guardar, comprobar con lo guardado y quitar.
    let settings = invoke(&app, "get_run_settings", json!({})).unwrap();
    assert_eq!(settings["localModelBaseUrl"], Value::Null);
    let input = |url: Value, model: Value, revision: &Value| {
        json!({ "input": {
            "expectedRevision": revision,
            "maxConcurrency": 2,
            "timeoutMinutes": 30,
            "claudeAcpPath": null,
            "codexAcpPath": null,
            "nodePath": null,
            "approvalNotifications": false,
            "localModelBaseUrl": url,
            "localModelName": model,
        } })
    };
    let rejected = invoke(
        &app,
        "update_run_settings",
        input(
            json!("https://127.0.0.1:1"),
            json!("qwen3:0.6b"),
            &settings["revision"],
        ),
    )
    .unwrap_err();
    assert_eq!(rejected["field"], "localModelBaseUrl");
    let saved = invoke(
        &app,
        "update_run_settings",
        input(json!(url), json!("qwen3:0.6b"), &settings["revision"]),
    )
    .unwrap();
    assert_eq!(saved["localModelBaseUrl"], url);
    assert_eq!(saved["localModelName"], "qwen3:0.6b");
    let from_saved = check(json!({})).unwrap();
    assert_eq!(from_saved["status"], "ready");
    assert_eq!(from_saved["model"], "qwen3:0.6b");
    let cleared = invoke(
        &app,
        "update_run_settings",
        input(Value::Null, Value::Null, &saved["revision"]),
    )
    .unwrap();
    assert_eq!(cleared["localModelBaseUrl"], Value::Null);
    assert_eq!(cleared["localModelName"], Value::Null);
}

/// HU-039 (CA-2): la clave de API se guarda, se sustituye y se borra por IPC con un almacén en
/// memoria inyectado (nunca el llavero real); el estado solo dice si hay una; los errores no la
/// repiten; nada llega a la base.
#[test]
fn api_key_through_ipc() {
    let data = tempfile::tempdir().unwrap();
    let app = build_app(data.path());
    let memory = kanbania_desktop_lib::SecretStoreState::memory();
    app.manage(memory.clone());
    let key = "sk-ant-api03-CLAVEFICTICIA0123456789abcdefXYZ_-ficticia";

    let status = invoke(&app, "get_api_key_status", json!({})).unwrap();
    assert_eq!(status, json!({ "configured": false }));
    let rejected = invoke(
        &app,
        "set_anthropic_api_key",
        json!({ "input": { "key": "sk-proj-no-es-de-anthropic-0123456789" } }),
    )
    .unwrap_err();
    assert_eq!(
        (rejected["code"].as_str(), rejected["field"].as_str()),
        (Some("validation"), Some("key"))
    );
    assert!(!rejected.to_string().contains("no-es-de-anthropic"));
    // Un campo de más (p. ej. un `requestId`) se rechaza: la entrada solo admite la clave.
    assert!(
        invoke(
            &app,
            "set_anthropic_api_key",
            json!({ "input": { "key": key, "requestId": "r" } }),
        )
        .is_err()
    );
    let saved = invoke(
        &app,
        "set_anthropic_api_key",
        json!({ "input": { "key": format!(" {key} ") } }),
    )
    .unwrap();
    assert_eq!(saved, json!({ "configured": true }));
    let status = invoke(&app, "get_api_key_status", json!({})).unwrap();
    assert_eq!(status, json!({ "configured": true }));
    assert!(!status.to_string().contains("sk-ant"));
    let account = kanbania_core::features::api_keys::anthropic_account(data.path());
    assert_eq!(memory.0.get(&account).unwrap().unwrap().expose(), key);
    let deleted = invoke(&app, "delete_anthropic_api_key", json!({})).unwrap();
    assert_eq!(deleted, json!({ "configured": false }));
    assert_eq!(memory.0.get(&account).unwrap(), None);
    // Nada en la base ni en el resto del directorio de datos.
    let mut pending = vec![data.path().to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                pending.push(entry.path());
            } else {
                let bytes = std::fs::read(entry.path()).unwrap_or_default();
                assert!(
                    !bytes.windows(key.len()).any(|w| w == key.as_bytes()),
                    "{:?}",
                    entry.path()
                );
            }
        }
    }
}

/// Adaptador ACP mínimo en shell (Unix) para una sesión de varios turnos: negocia
/// (`initialize`, `session/new` con el modo `default`, `session/set_mode`) y responde a cada
/// `session/prompt` con un mensaje y `end_turn`. No es un agente: solo ejercita el recorrido
/// del host.
#[cfg(unix)]
fn turns_adapter(dir: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("adaptador-turnos");
    std::fs::write(
        &path,
        r#"#!/bin/sh
turn=0
while IFS= read -r line; do
  id=$(printf '%s' "$line" | grep -o '"id":[0-9]*' | head -n 1 | cut -d: -f2)
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentInfo":{"name":"adaptador-turnos","title":"Adaptador de prueba","version":"1"},"authMethods":[],"agentCapabilities":{}}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"s1","modes":{"currentModeId":"default","availableModes":[{"id":"default","name":"Default"}]}}}\n' "$id" ;;
    *'"method":"session/set_mode"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      turn=$((turn + 1))
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk","messageId":"m%s","content":{"type":"text","text":"Hecho el turno %s."}}}}\n' "$turn" "$turn"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
  esac
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// Espera a que el intento quede esperando una indicación tras el turno indicado.
#[cfg(unix)]
fn wait_instruction(app: &App<MockRuntime>, pid: &Value, run_id: &Value, turn: i64) -> Value {
    let started = std::time::Instant::now();
    loop {
        let detail = invoke(app, "get_run", json!({ "projectId": pid, "runId": run_id })).unwrap();
        let run = &detail["run"];
        if run["state"] == "waiting_instruction" && run["turn"] == turn {
            return detail;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "sigue en {} (turno {}): {}",
            run["state"],
            run["turn"],
            run["endReason"]
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// HU-048 por IPC con el supervisor real del host y un adaptador ACP de prueba: al terminar el
/// turno el intento espera una indicación; la persona la envía (otro turno en la misma sesión),
/// la ve en la conversación con su texto completo y termina la sesión. Validaciones, proyecto
/// ajeno, `idleMinutes`, edificio, participantes y aviso `run-change`.
#[cfg(unix)]
#[test]
fn instructions_through_ipc() {
    use std::sync::{Arc, Mutex};
    use tauri::Listener;

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("datos");
    std::fs::create_dir(&data).unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "original\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "inicial"]);
    let adapter = turns_adapter(dir.path());

    let app = build_app(&data);
    app.manage(kanbania_desktop_lib::TestProcessProgram(Some(
        env!("CARGO_BIN_EXE_kanbania-desktop").into(),
    )));

    let pid = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p", "name": "P" } }),
    )
    .unwrap()["id"]
        .clone();
    let other = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p2", "name": "Ajeno" } }),
    )
    .unwrap()["id"]
        .clone();
    invoke(
        &app,
        "link_repository",
        json!({ "input": { "requestId": "l", "projectId": pid, "path": repo.to_str().unwrap() } }),
    )
    .unwrap();
    let agent = invoke(
        &app,
        "create_agent",
        json!({ "input": {
            "requestId": "a", "name": "Bot", "role": "", "provider": "", "model": "m1",
            "capabilities": [],
            "avatar": { "head": 0, "skin": 0, "eyes": 0, "mouth": 0, "hair": 0,
                        "hairColor": 0, "accessory": 0, "background": 0 },
        } }),
    )
    .unwrap();

    // Configuración: los minutos de inactividad se leen, se validan y se conservan si no vienen.
    let settings = invoke(&app, "get_run_settings", json!({})).unwrap();
    assert_eq!(settings["idleMinutes"], 10);
    let update = |revision: &Value, idle: Option<i64>| {
        let mut input = json!({
            "expectedRevision": revision, "maxConcurrency": 2, "timeoutMinutes": 30,
            "claudeAcpPath": adapter.to_str().unwrap(), "codexAcpPath": null,
            "nodePath": null, "approvalNotifications": false,
        });
        if let Some(idle) = idle {
            input["idleMinutes"] = json!(idle);
        }
        invoke(&app, "update_run_settings", json!({ "input": input }))
    };
    let rejected = update(&settings["revision"], Some(121)).unwrap_err();
    assert_eq!(
        (rejected["code"].as_str(), rejected["field"].as_str()),
        (Some("validation"), Some("idleMinutes"))
    );
    let saved = update(&settings["revision"], Some(5)).unwrap();
    assert_eq!(saved["idleMinutes"], 5);
    let kept = update(&saved["revision"], None).unwrap();
    assert_eq!(kept["idleMinutes"], 5);

    let story = invoke(
        &app,
        "create_story",
        json!({ "input": { "requestId": "s", "projectId": pid, "title": "Historia" } }),
    )
    .unwrap();
    invoke(
        &app,
        "set_story_agent",
        json!({ "input": { "projectId": pid, "storyId": story["id"], "agentId": agent["id"] } }),
    )
    .unwrap();
    let run = invoke(
        &app,
        "create_run",
        json!({ "input": { "requestId": "r", "projectId": pid, "storyId": story["id"] } }),
    )
    .unwrap();
    let run_id = run["id"].clone();
    let send = |request: &str, project: &Value, text: &str| {
        invoke(
            &app,
            "send_run_instruction",
            json!({ "input": {
                "requestId": request, "projectId": project, "runId": run_id, "text": text,
            } }),
        )
    };
    let end = |request: &str, project: &Value| {
        invoke(
            &app,
            "end_run_session",
            json!({ "input": { "requestId": request, "projectId": project, "runId": run_id } }),
        )
    };

    // Sin supervisor nadie entregaría la indicación ni cerraría la sesión: no se registran.
    for unavailable in [
        send("i0", &pid, "Hola").unwrap_err(),
        end("e-sin-supervisor", &pid).unwrap_err(),
    ] {
        assert_eq!(
            (unavailable["code"].as_str(), unavailable["field"].as_str()),
            (Some("validation"), Some("runId"))
        );
    }

    tauri::async_runtime::block_on(kanbania_desktop_lib::start_run_supervisor(app.handle()));
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = events.clone();
    app.listen_any(kanbania_desktop_lib::RUN_CHANGE_EVENT, move |event| {
        sink.lock()
            .unwrap()
            .push(serde_json::from_str(event.payload()).unwrap());
    });

    // En cola: ni indicaciones ni fin de sesión.
    let closed = send("i1", &pid, "Hola").unwrap_err();
    assert_eq!(closed["code"], "instruction_closed");
    assert_eq!(closed["recoverable"], true);
    assert_eq!(closed["requestId"], "i1");
    assert_eq!(end("e0", &pid).unwrap_err()["code"], "instruction_closed");

    invoke(
        &app,
        "start_run",
        json!({ "input": {
            "requestId": "st", "projectId": pid, "runId": run_id,
            "executor": { "kind": "claudeAcp" },
        } }),
    )
    .unwrap();

    // Fin del primer turno: la sesión queda abierta.
    let waiting = wait_instruction(&app, &pid, &run_id, 1);
    assert!(waiting["run"]["waitingInstructionSince"].is_string());
    assert!(waiting["run"]["endedAt"].is_null());
    assert_eq!(waiting["instructions"], json!([]));
    let building = invoke(&app, "get_building", json!({})).unwrap();
    let floor = building["floors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["projectId"] == pid)
        .unwrap();
    assert_eq!(floor["runs"][0]["state"], "waiting_instruction");
    assert_eq!(floor["runs"][0]["waitingInstruction"], true);
    assert_eq!(floor["runs"][0]["workingSubagentIds"], json!([]));
    let participants = invoke(
        &app,
        "get_run_participants",
        json!({ "projectId": pid, "runId": run_id }),
    )
    .unwrap();
    assert_eq!(participants["participants"][0]["index"], 0);
    assert_eq!(
        participants["participants"][0]["state"],
        "waiting_instruction"
    );
    assert!(participants["participants"][0]["endedAtMs"].is_null());

    // Validación, proyecto ajeno y envío.
    let invalid = send("i2", &pid, "oculto\u{202e}").unwrap_err();
    assert_eq!(
        (invalid["code"].as_str(), invalid["field"].as_str()),
        (Some("validation"), Some("text"))
    );
    let secret = send("i3", &pid, "usa ghp_0123456789abcdefghijklmnopqrstuvwxyzAB").unwrap_err();
    assert_eq!(secret["field"], "text");
    assert_eq!(send("i4", &other, "Hola").unwrap_err()["code"], "not_found");
    assert_eq!(end("e1", &other).unwrap_err()["code"], "not_found");
    // Más larga que una línea de salida (4 KiB): la conversación la muestra entera.
    let text = format!("Segunda indicación:\nrevisa esto.\n{}", "ñ".repeat(3000));
    let before = events.lock().unwrap().len();
    let sent = send("i5", &pid, &format!("  {text}  ")).unwrap();
    assert_eq!(sent["number"], 1);
    assert_eq!(sent["text"], text);
    assert!(
        events.lock().unwrap().len() > before,
        "sin aviso run-change"
    );
    // Reintentar el mismo envío devuelve el original.
    assert_eq!(
        send("i5", &pid, &format!("  {text}  ")).unwrap()["id"],
        sent["id"]
    );

    let second = wait_instruction(&app, &pid, &run_id, 2);
    assert!(second["instructions"][0]["deliveredAt"].is_string());
    let kinds: Vec<&str> = second["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["event"]["kind"].as_str().unwrap())
        .collect();
    for kind in ["turn_ended", "instruction_sent", "instruction_delivered"] {
        assert!(kinds.contains(&kind), "{kinds:?}");
    }
    // Los eventos no llevan el texto.
    assert!(!second["events"].to_string().contains("revisa esto"));

    // Conversación del coordinador: la indicación como «tú», con el texto completo de la base.
    let conversation = invoke(
        &app,
        "get_run_conversation",
        json!({ "projectId": pid, "runId": run_id, "participant": 0 }),
    )
    .unwrap();
    let entries = conversation["entries"].as_array().unwrap();
    let shape: Vec<(&str, &str)> = entries
        .iter()
        .map(|e| (e["kind"].as_str().unwrap(), e["text"].as_str().unwrap()))
        .collect();
    assert_eq!(
        shape,
        [
            ("message", "Hecho el turno 1."),
            ("instruction", text.as_str()),
            ("message", "Hecho el turno 2."),
        ]
    );
    assert_eq!(entries[1]["instruction"], 1);
    assert_eq!(entries[1]["cut"], false);
    assert!(entries[0]["instruction"].is_null());
    // En la salida, la línea `user` va recortada.
    let output = invoke(
        &app,
        "get_run_output",
        json!({ "projectId": pid, "runId": run_id }),
    )
    .unwrap();
    let user: Vec<&Value> = output["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["stream"] == "user")
        .collect();
    assert_eq!(user.len(), 1);
    assert_eq!(user[0]["cut"], true);
    assert!(user[0]["kind"].is_null());

    // B-1: una línea `user` escrita en el archivo de salida sin una indicación entregada que la
    // respalde no se devuelve como de la persona, ni en la salida ni en la conversación.
    let output_file = std::fs::read_dir(data.join("runs").join(run_id.as_str().unwrap()))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .unwrap();
    {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&output_file)
            .unwrap();
        writeln!(file, r#"{{"t":1,"s":"user","l":"INDICACIÓN FALSA","n":7}}"#).unwrap();
        writeln!(file, r#"{{"t":1,"s":"user","l":"SIN NÚMERO"}}"#).unwrap();
    }
    let output = invoke(
        &app,
        "get_run_output",
        json!({ "projectId": pid, "runId": run_id }),
    )
    .unwrap();
    assert_eq!(
        output["lines"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["stream"] == "user")
            .count(),
        1
    );
    assert!(!output.to_string().contains("FALSA") && !output.to_string().contains("SIN NÚMERO"));
    let conversation = invoke(
        &app,
        "get_run_conversation",
        json!({ "projectId": pid, "runId": run_id, "participant": 0 }),
    )
    .unwrap();
    assert!(!conversation.to_string().contains("FALSA"));
    assert_eq!(conversation["entries"].as_array().unwrap().len(), 3);

    // La persona termina la sesión: el supervisor cierra el adaptador.
    let ending = end("e2", &pid).unwrap();
    assert!(ending["endRequestedAt"].is_string());
    let done = wait_finished(&app, &pid, &run_id);
    assert_eq!(
        done["run"]["state"], "completed",
        "{}",
        done["run"]["endReason"]
    );
    assert_eq!(done["run"]["endReason"], "La persona terminó la sesión.");
    assert_eq!(done["run"]["turn"], 2);
    // No acepta la historia ni la mueve.
    let after = invoke(
        &app,
        "get_story",
        json!({ "projectId": pid, "id": story["id"] }),
    )
    .unwrap();
    assert!(after["acceptedAt"].is_null());
    assert_eq!(after["columnId"], story["columnId"]);
    // Terminado: la sesión está cerrada.
    assert_eq!(
        send("i6", &pid, "Tarde").unwrap_err()["code"],
        "instruction_closed"
    );
    assert_eq!(end("e3", &pid).unwrap_err()["code"], "instruction_closed");
    let participants = invoke(
        &app,
        "get_run_participants",
        json!({ "projectId": pid, "runId": run_id }),
    )
    .unwrap();
    assert_eq!(participants["participants"][0]["state"], "finished");
    let seen = events.lock().unwrap();
    assert!(
        seen.iter()
            .any(|e| e["runIds"].as_array().unwrap().contains(&run_id))
    );
    drop(seen);

    tauri::async_runtime::block_on(
        app.state::<kanbania_desktop_lib::RunSupervisorSlot>()
            .stop(),
    );
    tauri::async_runtime::block_on(app.state::<StorageSlot>().close());
}

/// HU-049 por IPC: crear e iniciar en un paso con la indicación de la persona, con el supervisor
/// real del host y el proceso de prueba. Sin supervisor no se crea nada; una indicación vacía
/// llega con su campo; el reintento devuelve el mismo intento; avisa con `run-change`.
#[test]
fn start_new_run_through_ipc() {
    use std::sync::{Arc, Mutex};
    use tauri::Listener;

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("datos");
    std::fs::create_dir(&data).unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("a.txt"), "original\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "inicial"]);

    let app = build_app(&data);
    app.manage(kanbania_desktop_lib::TestProcessProgram(Some(
        env!("CARGO_BIN_EXE_kanbania-desktop").into(),
    )));
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = events.clone();
    app.listen_any(kanbania_desktop_lib::RUN_CHANGE_EVENT, move |event| {
        sink.lock()
            .unwrap()
            .push(serde_json::from_str(event.payload()).unwrap());
    });

    let pid = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p", "name": "P" } }),
    )
    .unwrap()["id"]
        .clone();
    invoke(
        &app,
        "link_repository",
        json!({ "input": { "requestId": "l", "projectId": pid, "path": repo.to_str().unwrap() } }),
    )
    .unwrap();
    let agent = invoke(
        &app,
        "create_agent",
        json!({ "input": {
            "requestId": "a", "name": "Bot", "role": "", "provider": "", "model": "m1",
            "capabilities": [],
            "avatar": { "head": 0, "skin": 0, "eyes": 0, "mouth": 0, "hair": 0,
                        "hairColor": 0, "accessory": 0, "background": 0 },
        } }),
    )
    .unwrap();
    let story = invoke(
        &app,
        "create_story",
        json!({ "input": { "requestId": "s", "projectId": pid, "title": "H" } }),
    )
    .unwrap();
    invoke(
        &app,
        "set_story_agent",
        json!({ "input": { "projectId": pid, "storyId": story["id"], "agentId": agent["id"] } }),
    )
    .unwrap();
    let input = |request: &str, instruction: &str| {
        json!({ "input": {
            "requestId": request, "projectId": pid, "storyId": story["id"],
            "instruction": instruction,
            "executor": { "kind": "testProcess", "scenario": "success" },
        } })
    };
    let story_runs = || {
        invoke(
            &app,
            "list_story_runs",
            json!({ "projectId": pid, "storyId": story["id"] }),
        )
        .unwrap()
        .as_array()
        .unwrap()
        .len()
    };

    // Sin supervisor no se crea nada.
    let unavailable = invoke(&app, "start_new_run", input("n0", "Empieza")).unwrap_err();
    assert_eq!(unavailable["code"], "validation");
    assert_eq!(unavailable["field"], "executor");
    assert_eq!(unavailable["requestId"], "n0");
    assert_eq!(story_runs(), 0);

    tauri::async_runtime::block_on(kanbania_desktop_lib::start_run_supervisor(app.handle()));

    // Indicación vacía → `validation` en `instruction`, sin intento.
    let empty = invoke(&app, "start_new_run", input("n1", "  \n ")).unwrap_err();
    assert_eq!(empty["code"], "validation");
    assert_eq!(empty["field"], "instruction");
    assert_eq!(story_runs(), 0);

    let started = invoke(
        &app,
        "start_new_run",
        input("n2", "Empieza por las pruebas."),
    )
    .unwrap();
    assert!(started["startRequestedAt"].is_string());
    let again = invoke(
        &app,
        "start_new_run",
        input("n2", "Empieza por las pruebas."),
    )
    .unwrap();
    assert_eq!(again["id"], started["id"]);
    assert_eq!(story_runs(), 1);

    let finished = wait_finished(&app, &pid, &started["id"]);
    assert_eq!(
        finished["run"]["state"], "completed",
        "{}",
        finished["run"]["endReason"]
    );
    assert_eq!(finished["snapshot"]["note"], "Empieza por las pruebas.");
    assert!(
        finished["snapshot"]["instructions"]
            .as_str()
            .unwrap()
            .contains("Empieza por las pruebas.")
    );
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| e["runIds"].as_array().unwrap().contains(&started["id"])),
        "aviso run-change"
    );
}
