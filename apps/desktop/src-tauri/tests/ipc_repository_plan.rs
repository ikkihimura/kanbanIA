//! Contrato IPC de la planificación versionada en el repositorio (HU-050): exportar a
//! `kanbania/`, previsualizar y aplicar en el proyecto vinculado de otro perfil, con un
//! repositorio temporal real.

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

fn create(app: &App<MockRuntime>, cmd: &str, input: Value) -> Value {
    invoke(app, cmd, json!({ "input": input })).unwrap()
}

#[test]
fn repository_plan_is_exported_previewed_and_applied_through_ipc() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path().join("repo");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();

    // Perfil A: proyecto con una historia; exporta al repositorio.
    let data_a = tempfile::tempdir().unwrap();
    let a = build_app(data_a.path());
    let project_a = create(
        &a,
        "create_project",
        json!({ "requestId": "p", "name": "A" }),
    )["id"]
        .clone();
    create(
        &a,
        "create_story",
        json!({ "requestId": "s", "projectId": project_a, "title": "Historia ñ" }),
    );
    let link_a = create(
        &a,
        "link_repository",
        json!({ "requestId": "r", "projectId": project_a, "path": root }),
    );
    let ids = json!({ "projectId": project_a, "repositoryId": link_a["id"] });
    let exported = create(&a, "export_repository_plan", ids.clone());
    assert_eq!(exported["folderName"], "kanbania");
    assert_eq!(exported["stories"], 1);
    assert!(root.join("kanbania").join("manifest.json").is_file());

    let same = create(&a, "preview_repository_plan", ids);
    assert_eq!(same["found"], true);
    assert_eq!(same["foreignProject"], false);
    assert_eq!(same["preview"]["items"][0]["action"], "unchanged");

    // Perfil B: otro proyecto vinculado al mismo repositorio.
    let data_b = tempfile::tempdir().unwrap();
    let b = build_app(data_b.path());
    let project_b = create(
        &b,
        "create_project",
        json!({ "requestId": "p", "name": "B" }),
    )["id"]
        .clone();
    let link_b = create(
        &b,
        "link_repository",
        json!({ "requestId": "r", "projectId": project_b, "path": root }),
    );
    let ids_b = json!({ "projectId": project_b, "repositoryId": link_b["id"] });
    let plan = create(&b, "preview_repository_plan", ids_b.clone());
    assert_eq!(plan["repositoryId"], link_b["id"]);
    assert_eq!(plan["found"], true);
    assert_eq!(plan["foreignProject"], true);
    assert_eq!(plan["preview"]["projectId"], project_b);
    assert_eq!(plan["preview"]["items"][0]["action"], "create");
    let text = plan.to_string();
    assert!(
        !text.contains(link_b["path"].as_str().unwrap()),
        "sin rutas: {text}"
    );

    // Repositorio de otro proyecto: no se encuentra.
    let other = create(
        &b,
        "create_project",
        json!({ "requestId": "o", "name": "Otro" }),
    )["id"]
        .clone();
    let foreign = invoke(
        &b,
        "preview_repository_plan",
        json!({ "input": { "projectId": other, "repositoryId": link_b["id"] } }),
    )
    .unwrap_err();
    assert_eq!(foreign["code"], "not_found");

    // Huella equivocada: validación en `fingerprint`.
    let mut apply = ids_b.clone();
    apply["fingerprint"] = json!("0".repeat(64));
    apply["resolutions"] = json!([]);
    let stale = invoke(
        &b,
        "apply_repository_plan",
        json!({ "input": apply.clone() }),
    )
    .unwrap_err();
    assert_eq!(stale["code"], "validation");
    assert_eq!(stale["field"], "fingerprint");

    apply["fingerprint"] = plan["preview"]["fingerprint"].clone();
    let result = create(&b, "apply_repository_plan", apply);
    assert_eq!(result["projectId"], project_b);
    assert_eq!(result["created"], 1);
    let stories = invoke(
        &b,
        "list_stories",
        json!({ "projectId": project_b, "includeArchived": true }),
    )
    .unwrap();
    assert_eq!(stories.as_array().unwrap().len(), 1);
    assert_eq!(stories[0]["title"], "Historia ñ");

    // Sin carpeta: no hay planificación.
    std::fs::remove_dir_all(root.join("kanbania")).unwrap();
    let none = create(&b, "preview_repository_plan", ids_b);
    assert_eq!(none["found"], false);
    assert_eq!(none["preview"], Value::Null);
}
