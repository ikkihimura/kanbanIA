//! Contrato IPC de la importación de agentes del repositorio (HU-047): escanear e importar con
//! un repositorio temporal real.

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

fn repository(root: &Path) {
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
    let agents = root.join(".claude").join("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(
        agents.join("revisor.md"),
        "---\nname: Revisor\ndescription: Revisa los cambios\ntools: Read\n---\n\nRevisa con \
         cuidado.\n",
    )
    .unwrap();
    std::fs::write(agents.join("largo.md"), "x".repeat(4_001)).unwrap();
}

#[test]
fn repository_agents_are_scanned_and_imported_through_ipc() {
    let data = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path().join("repo");
    repository(&root);
    let app = build_app(data.path());

    let project = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p", "name": "P" } }),
    )
    .unwrap()["id"]
        .clone();
    let other = invoke(
        &app,
        "create_project",
        json!({ "input": { "requestId": "p2", "name": "Otro" } }),
    )
    .unwrap()["id"]
        .clone();
    let link = invoke(
        &app,
        "link_repository",
        json!({ "input": { "requestId": "r", "projectId": project, "path": root } }),
    )
    .unwrap();

    let scan = invoke(
        &app,
        "scan_repository_agents",
        json!({ "input": { "projectId": project, "repositoryId": link["id"] } }),
    )
    .unwrap();
    assert_eq!(scan["repositoryId"], link["id"]);
    assert_eq!(scan["complete"], true);
    assert_eq!(scan["truncated"], false);
    assert_eq!(scan["skippedFiles"], 0);
    assert_eq!(scan["codexConfig"], false);
    let candidates = scan["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 2);
    let long = &candidates[0];
    assert_eq!(long["file"], "largo.md");
    assert_eq!(long["status"]["kind"], "invalid");
    assert!(long["status"]["reason"].as_str().unwrap().contains("4001"));
    let reviewer = &candidates[1];
    assert_eq!(reviewer["file"], "revisor.md");
    assert_eq!(reviewer["name"], "Revisor");
    assert_eq!(reviewer["role"], "Revisa los cambios");
    assert_eq!(reviewer["roleTruncated"], false);
    assert_eq!(reviewer["instructions"], "Revisa con cuidado.");
    assert_eq!(reviewer["status"], json!({ "kind": "ready" }));
    assert!(reviewer["avatar"]["hairColor"].is_number());
    assert_eq!(reviewer["contentHash"].as_str().unwrap().len(), 64);
    // Ni rutas ni claves de la cabecera que no se importan.
    let text = scan.to_string();
    assert!(!text.contains(link["path"].as_str().unwrap()), "{text}");
    assert!(!text.contains("tools"), "{text}");

    // El repositorio pertenece a otro proyecto: no se encuentra.
    let foreign = invoke(
        &app,
        "scan_repository_agents",
        json!({ "input": { "projectId": other, "repositoryId": link["id"] } }),
    )
    .unwrap_err();
    assert_eq!(foreign["code"], "not_found");

    let input = json!({ "input": {
        "requestId": "i-1", "projectId": project, "repositoryId": link["id"],
        "selections": [
            { "file": "revisor.md", "contentHash": reviewer["contentHash"] },
            { "file": "largo.md", "contentHash": long["contentHash"] },
            { "file": "no-esta.md", "contentHash": "0".repeat(64) },
        ],
    } });
    let result = invoke(&app, "import_repository_agents", input.clone()).unwrap();
    assert_eq!(result["created"].as_array().unwrap().len(), 1);
    assert_eq!(result["created"][0]["name"], "Revisor");
    assert_eq!(result["created"][0]["provider"], "Claude Code");
    assert_eq!(result["created"][0]["avatar"], reviewer["avatar"]);
    assert_eq!(
        result["skipped"],
        json!([
            { "file": "largo.md", "reason": "invalid" },
            { "file": "no-esta.md", "reason": "missing" },
        ])
    );
    // El mismo envío devuelve lo mismo y no duplica.
    assert_eq!(
        invoke(&app, "import_repository_agents", input).unwrap(),
        result
    );
    assert_eq!(
        invoke(&app, "list_agents", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let empty = invoke(
        &app,
        "import_repository_agents",
        json!({ "input": {
            "requestId": "i-2", "projectId": project, "repositoryId": link["id"],
            "selections": [],
        } }),
    )
    .unwrap_err();
    assert_eq!(empty["code"], "validation");
    assert_eq!(empty["field"], "selections");
    assert_eq!(empty["requestId"], "i-2");

    let again = invoke(
        &app,
        "scan_repository_agents",
        json!({ "input": { "projectId": project, "repositoryId": link["id"] } }),
    )
    .unwrap();
    assert_eq!(again["candidates"][1]["status"]["kind"], "exists");
    assert_eq!(
        again["candidates"][1]["status"]["agentId"],
        result["created"][0]["id"]
    );
}
