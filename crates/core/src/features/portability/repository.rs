//! Planificación versionada en el repositorio (HU-050): el mismo paquete de HU-010 en una
//! carpeta convenida, `<raíz del repositorio>/kanbania/`, de un repositorio vinculado.
//!
//! - La ruta sale solo de `repository_links` (`repositories::linked_repository_path`), nunca
//!   del cliente. Todo exige persona y nada se expone a agentes (servicio local ni MCP).
//! - El contenido del repositorio es dato no confiable: `kanbania` debe ser una carpeta real
//!   (no un enlace) dentro de la raíz; después se lee con `read_package` (sin enlaces, rutas de
//!   lista blanca y límites de tamaño), fuera del runtime y con límite de tiempo. No se ejecuta
//!   nada del repositorio ni se llama a `git`.
//! - Importar siempre aplica al proyecto vinculado (destino explícito del plan), aunque el
//!   paquete se exportara desde otro proyecto: se avisa en la vista previa.
//! - Exportar es la única escritura de la app en un repositorio: solo dentro de `kanbania/`,
//!   solo si lo que hay es un paquete anterior de Kanban IA (o nada) y de forma atómica.
//! - Sin sincronización automática: todo ocurre a petición.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use ts_rs::TS;

use super::apply::{ImportResolution, ImportResult, ImportTarget, apply_package};
use super::export::{ExportResult, package_files, write_files};
use super::package::{FORMAT, MANIFEST, MAX_MANIFEST_BYTES, Package, read_package};
use super::plan::{ImportPreview, PlanTarget, build_plan};
use crate::error::CoreError;
use crate::features::repositories::linked_repository_path;
use crate::platform::actor::Actor;
use crate::platform::storage::Store;

/// Carpeta convenida dentro de la raíz del repositorio.
pub const REPOSITORY_PLAN_DIR: &str = "kanbania";
/// Tiempo máximo para leer el paquete del repositorio. Si se agota, la llamada responde con un
/// error (la lectura bloqueante puede seguir en su hilo hasta terminar, pero nadie la espera).
const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Tiempo máximo para escribir el paquete en el repositorio.
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);
/// Entradas que se examinan en un paquete anterior antes de sustituirlo.
const MAX_PREVIOUS_ENTRIES: usize = 10_000;
const IMPORT_ACTION: &str = "importar la planificación de un repositorio";
const EXPORT_ACTION: &str = "exportar la planificación a un repositorio";
const FIELD: &str = "repositoryId";

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RepositoryPlanInput {
    pub project_id: String,
    pub repository_id: String,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ApplyRepositoryPlanInput {
    pub project_id: String,
    pub repository_id: String,
    /// Huella de la vista previa: si el paquete, los datos o el destino cambiaron, no se aplica.
    pub fingerprint: String,
    /// Una por cada conflicto de la vista previa.
    pub resolutions: Vec<ImportResolution>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RepositoryPlan {
    pub repository_id: String,
    /// `false`: el repositorio no tiene la carpeta `kanbania/` (no es un error).
    pub found: bool,
    /// Vista previa sobre el proyecto vinculado, si hay paquete.
    pub preview: Option<ImportPreview>,
    /// El paquete se exportó desde otro proyecto (p. ej. el repositorio clonado en otra
    /// máquina): se importará igualmente en el proyecto vinculado.
    pub foreign_project: bool,
}

/// Busca `kanbania/` en el repositorio vinculado y calcula qué pasaría al importarlo en el
/// proyecto vinculado, sin cambiar nada.
pub async fn preview_repository_plan(
    store: &Store,
    actor: &Actor,
    input: &RepositoryPlanInput,
) -> Result<RepositoryPlan, CoreError> {
    actor.require_human(IMPORT_ACTION)?;
    let root = linked_root(store, &input.project_id, &input.repository_id).await?;
    let Some(package) = read_repository_package(root).await? else {
        return Ok(RepositoryPlan {
            repository_id: input.repository_id.clone(),
            found: false,
            preview: None,
            foreign_project: false,
        });
    };
    let mut conn = store.reader().acquire().await?;
    let target = PlanTarget {
        project_id: &input.project_id,
        repository_id: Some(&input.repository_id),
    };
    let plan = build_plan(&mut conn, &package, Some(target))
        .await
        .map_err(as_repository_error)?;
    Ok(RepositoryPlan {
        repository_id: input.repository_id.clone(),
        found: true,
        foreign_project: plan.foreign_project,
        preview: Some(plan.preview),
    })
}

/// Aplica `kanbania/` al proyecto vinculado en una transacción. Vuelve a leer el disco, exige
/// la huella de la vista previa (que incluye el destino) y que el repositorio siga vinculado
/// en la misma ruta.
pub async fn apply_repository_plan(
    store: &Store,
    actor: &Actor,
    input: &ApplyRepositoryPlanInput,
) -> Result<ImportResult, CoreError> {
    actor.require_human(IMPORT_ACTION)?;
    let root = linked_root(store, &input.project_id, &input.repository_id).await?;
    let package = read_repository_package(root.clone())
        .await?
        .ok_or_else(|| {
            repository_error(
                "El repositorio ya no tiene la carpeta kanbania/. Vuelve a comprobarlo.",
            )
        })?;
    apply_package(
        store,
        package,
        Some(ImportTarget {
            project_id: input.project_id.clone(),
            repository: Some((input.repository_id.clone(), root)),
        }),
        &input.fingerprint,
        &input.resolutions,
    )
    .await
    .map_err(as_repository_error)
}

/// Escribe el paquete del proyecto en `kanbania/` del repositorio vinculado. Nunca ejecuta
/// `git` ni hace commit; nunca escribe fuera de esa carpeta ni sustituye contenido que no sea
/// un paquete anterior de Kanban IA.
pub async fn export_repository_plan(
    store: &Store,
    actor: &Actor,
    input: &RepositoryPlanInput,
    app_version: &str,
) -> Result<ExportResult, CoreError> {
    actor.require_human(EXPORT_ACTION)?;
    let root = linked_root(store, &input.project_id, &input.repository_id).await?;
    let package = package_files(store, &input.project_id, app_version).await?;
    let result = ExportResult {
        folder_name: REPOSITORY_PLAN_DIR.into(),
        stories: package.stories,
        epics: package.epics,
    };
    let files = package.files;
    let task = tokio::task::spawn_blocking(move || write_repository_plan(Path::new(&root), &files));
    match tokio::time::timeout(WRITE_TIMEOUT, task).await {
        Ok(Ok(written)) => written?,
        Ok(Err(_)) => {
            return Err(repository_error(
                "No se pudo escribir la carpeta kanbania/.",
            ));
        }
        // La escritura bloqueante puede seguir en su hilo: no se guarda la base y se avisa.
        Err(_) => {
            return Err(repository_error(
                "La escritura de kanbania/ no terminó a tiempo y puede seguir en curso. \
                 Comprueba la carpeta (y si quedaron carpetas .kanbania-*) antes de repetir.",
            ));
        }
    }
    // Lo exportado es la base de la próxima importación de este repositorio. Solo tras escribir
    // (o comprobar que ya estaba igual) en disco; la escritura de archivos no puede ir en la
    // transacción.
    let hashes = package.hashes;
    let clock = store.clone();
    let project_id = input.project_id.clone();
    let repository_id = input.repository_id.clone();
    store
        .write(move |conn| {
            Box::pin(async move {
                // Sigue vinculado (si no, `not_found`): la clave foránea lo exige igualmente.
                linked_repository_path(conn, &project_id, &repository_id).await?;
                record_sync(conn, &project_id, &repository_id, &hashes, clock.now_ms()).await
            })
        })
        .await?;
    Ok(result)
}

/// Guarda (o sustituye) la base de sincronización de cada entidad con el repositorio.
pub(super) async fn record_sync(
    conn: &mut SqliteConnection,
    project_id: &str,
    repository_id: &str,
    hashes: &[(&'static str, String, String)],
    now_ms: i64,
) -> Result<(), CoreError> {
    for (kind, id, hash) in hashes {
        sqlx::query(
            "INSERT INTO repository_plan_sync \
             (project_id, repository_id, entity_kind, entity_id, content_hash, synced_at_ms) \
             VALUES (?, ?, ?, ?, ?, ?) \
             ON CONFLICT (project_id, repository_id, entity_kind, entity_id) DO UPDATE SET \
             content_hash = excluded.content_hash, synced_at_ms = excluded.synced_at_ms",
        )
        .bind(project_id)
        .bind(repository_id)
        .bind(kind)
        .bind(id)
        .bind(hash)
        .bind(now_ms)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

async fn linked_root(
    store: &Store,
    project_id: &str,
    repository_id: &str,
) -> Result<String, CoreError> {
    let mut conn = store.reader().acquire().await?;
    linked_repository_path(&mut conn, project_id, repository_id).await
}

fn repository_error(reason: impl Into<String>) -> CoreError {
    CoreError::Validation {
        field: FIELD,
        reason: reason.into(),
    }
}

/// Los errores del paquete (`package`) se refieren aquí al repositorio.
fn as_repository_error(error: CoreError) -> CoreError {
    match error {
        CoreError::Validation {
            field: "package",
            reason,
        } => repository_error(reason),
        other => other,
    }
}

fn foreign_content() -> CoreError {
    repository_error(
        "La carpeta kanbania/ del repositorio contiene archivos que no son de un paquete de \
         Kanban IA: no se sobrescribe contenido ajeno. Muévelos o borra la carpeta y vuelve a \
         exportar.",
    )
}

fn unreadable_root() -> CoreError {
    repository_error("No se pudo leer la carpeta del repositorio. Comprueba que sigue en su sitio.")
}

fn unreadable_plan() -> CoreError {
    repository_error("No se pudo leer la carpeta kanbania/ del repositorio.")
}

/// Raíz del repositorio resuelta. Debe seguir siendo la ruta canónica que se guardó al
/// vincularla: si ahora es (o pasa por) un enlace, no se usa.
fn checked_root(root: &Path) -> Result<PathBuf, CoreError> {
    let canonical = dunce::canonicalize(root).map_err(|_| unreadable_root())?;
    if canonical != root {
        return Err(repository_error(
            "La carpeta del repositorio ya no es la que se vinculó (¿se sustituyó por un \
             enlace?). Vuelve a vincularla.",
        ));
    }
    if !fs::metadata(&canonical).is_ok_and(|m| m.is_dir()) {
        return Err(unreadable_root());
    }
    Ok(canonical)
}

fn is_plain_file(meta: &fs::Metadata) -> bool {
    !meta.file_type().is_symlink() && meta.is_file()
}

fn is_plain_dir(meta: &fs::Metadata) -> bool {
    !meta.file_type().is_symlink() && meta.is_dir()
}

/// `Some(carpeta)` si `kanbania` es una carpeta real dentro de la raíz; `None` si no existe.
fn plan_dir(root: &Path) -> Result<Option<PathBuf>, CoreError> {
    let root = checked_root(root)?;
    let dir = root.join(REPOSITORY_PLAN_DIR);
    let meta = match fs::symlink_metadata(&dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(unreadable_plan()),
    };
    if meta.file_type().is_symlink() {
        return Err(repository_error(
            "kanbania/ es un enlace simbólico: no se sigue. Debe ser una carpeta del propio \
             repositorio.",
        ));
    }
    if !meta.is_dir() {
        return Err(repository_error(
            "kanbania en el repositorio no es una carpeta.",
        ));
    }
    // Defensa en profundidad (p. ej. puntos de unión de Windows): lo resuelto debe ser
    // exactamente la carpeta dentro de la raíz.
    let real = dunce::canonicalize(&dir).map_err(|_| unreadable_plan())?;
    if real != dir {
        return Err(repository_error(
            "kanbania/ no está dentro de la carpeta del repositorio.",
        ));
    }
    Ok(Some(dir))
}

/// Lee `kanbania/` fuera del runtime, con límite de tiempo. `None` = no hay planificación.
async fn read_repository_package(root: String) -> Result<Option<Package>, CoreError> {
    let task = tokio::task::spawn_blocking(move || -> Result<Option<Package>, CoreError> {
        let Some(dir) = plan_dir(Path::new(&root))? else {
            return Ok(None);
        };
        read_package(&dir).map(Some).map_err(as_repository_error)
    });
    match tokio::time::timeout(READ_TIMEOUT, task).await {
        Ok(Ok(read)) => read,
        Ok(Err(_)) => Err(unreadable_plan()),
        Err(_) => Err(repository_error(
            "La lectura de kanbania/ no terminó a tiempo. Comprueba el disco y vuelve a \
             intentarlo.",
        )),
    }
}

/// Lo que hay en un `kanbania/` existente y se sustituirá: rutas relativas comprobadas.
#[derive(Default)]
struct Previous {
    /// Archivos del paquete (`manifest.json`, `stories/*.md`, `epics/*.md`).
    files: Vec<PathBuf>,
    /// `.DS_Store` de Finder (macOS): se admiten y se borran con el paquete anterior.
    finder: Vec<PathBuf>,
    dirs: Vec<&'static str>,
}

/// Archivo que Finder crea al abrir una carpeta en macOS. Es el único ajeno que se admite.
const FINDER_FILE: &str = ".DS_Store";

fn count_entry(seen: &mut usize) -> Result<(), CoreError> {
    *seen += 1;
    if *seen > MAX_PREVIOUS_ENTRIES {
        return Err(foreign_content());
    }
    Ok(())
}

/// Comprueba que `dir` contiene solo un paquete anterior de Kanban IA: `manifest.json` con el
/// formato correcto y, aparte, únicamente `stories/*.md` y `epics/*.md` (archivos normales) y
/// esas dos carpetas. Una carpeta vacía vale. Cualquier otra cosa (otro archivo, subcarpeta,
/// enlace, nombre no UTF-8) → error sin tocar nada.
fn check_previous(dir: &Path) -> Result<Previous, CoreError> {
    let mut previous = Previous::default();
    let mut seen = 0;
    let mut has_manifest = false;
    for entry in fs::read_dir(dir).map_err(|_| unreadable_plan())? {
        let entry = entry.map_err(|_| unreadable_plan())?;
        count_entry(&mut seen)?;
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(foreign_content)?;
        let meta = fs::symlink_metadata(entry.path()).map_err(|_| unreadable_plan())?;
        match name {
            FINDER_FILE if is_plain_file(&meta) => previous.finder.push(PathBuf::from(name)),
            MANIFEST if is_plain_file(&meta) => {
                has_manifest = true;
                previous.files.push(PathBuf::from(MANIFEST));
            }
            "stories" | "epics" if is_plain_dir(&meta) => {
                let sub_dir: &'static str = if name == "stories" {
                    "stories"
                } else {
                    "epics"
                };
                for sub in fs::read_dir(entry.path()).map_err(|_| unreadable_plan())? {
                    let sub = sub.map_err(|_| unreadable_plan())?;
                    count_entry(&mut seen)?;
                    let file = sub.file_name();
                    let file = file.to_str().ok_or_else(foreign_content)?;
                    let meta = fs::symlink_metadata(sub.path()).map_err(|_| unreadable_plan())?;
                    if file == FINDER_FILE && is_plain_file(&meta) {
                        previous.finder.push(Path::new(sub_dir).join(file));
                        continue;
                    }
                    if !file.ends_with(".md") || !is_plain_file(&meta) {
                        return Err(foreign_content());
                    }
                    previous.files.push(Path::new(sub_dir).join(file));
                }
                previous.dirs.push(sub_dir);
            }
            _ => return Err(foreign_content()),
        }
    }
    let empty = previous.files.is_empty() && previous.dirs.is_empty();
    if empty {
        return Ok(previous);
    }
    // Solo los archivos que lista el manifiesto anterior: un `.md` escrito a mano junto al
    // paquete es contenido ajeno y no se borra.
    let listed = has_manifest
        .then(|| listed_files(&dir.join(MANIFEST)))
        .flatten()
        .ok_or_else(foreign_content)?;
    let all_listed = previous
        .files
        .iter()
        .filter(|f| f.as_path() != Path::new(MANIFEST))
        .all(|f| {
            let name = f
                .iter()
                .map(|c| c.to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            listed.contains(&name)
        });
    if !all_listed {
        return Err(foreign_content());
    }
    Ok(previous)
}

/// Archivos que lista un manifiesto de un paquete de Kanban IA (`format`), leído con tope de
/// tamaño y sin seguir enlaces. `None` si no es un manifiesto de Kanban IA.
fn listed_files(path: &Path) -> Option<std::collections::HashSet<String>> {
    let bytes = read_capped(path, MAX_MANIFEST_BYTES + 1)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_MANIFEST_BYTES {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    if value.get("format").and_then(serde_json::Value::as_str) != Some(FORMAT) {
        return None;
    }
    let mut files = std::collections::HashSet::new();
    for list in ["stories", "epics"] {
        for entry in value.get(list)?.as_array()? {
            files.insert(entry.get("file")?.as_str()?.to_owned());
        }
    }
    Some(files)
}

/// Sustituye `kanbania/` de forma atómica: genera el paquete en `.kanbania-export-<aleatorio>`
/// (dentro de la raíz), aparta la anterior a `.kanbania-old-<aleatorio>`, coloca la nueva y
/// borra de la anterior solo los archivos comprobados. Si algo falla, intenta devolver la
/// anterior a su sitio y borra los temporales.
fn write_repository_plan(root: &Path, files: &[(String, String)]) -> Result<(), CoreError> {
    let root = checked_root(root)?;
    let target = root.join(REPOSITORY_PLAN_DIR);
    let previous = match fs::symlink_metadata(&target) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(unreadable_plan()),
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(repository_error(
                "kanbania/ es un enlace simbólico: no se sustituye.",
            ));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(repository_error(
                "Ya existe un archivo «kanbania» en el repositorio: no se sobrescribe.",
            ));
        }
        Ok(_) => Some(check_previous(&target)?),
    };
    // Idéntico a lo que ya hay (salvo la fecha y la versión de la app del manifiesto): no se
    // toca el disco, para no ensuciar Git con un cambio que no lo es.
    if let Some(previous) = &previous
        && same_package(&target, previous, files)
    {
        return Ok(());
    }

    let token = uuid::Uuid::now_v7().simple().to_string();
    let temp_name = format!(".kanbania-export-{token}");
    let old_name = format!(".kanbania-old-{token}");
    let temp = root.join(&temp_name);
    let old = root.join(&old_name);
    let write_failed =
        || repository_error("No se pudo escribir la carpeta kanbania/ en el repositorio.");
    let leftover = |names: &[&str]| {
        repository_error(format!(
            "La exportación falló y quedaron en el repositorio: {}. Revísalas y bórralas.",
            names
                .iter()
                .map(|n| format!("«{n}»"))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    };

    // Si ya existe, no es nuestra: no se toca.
    fs::create_dir(&temp).map_err(|_| write_failed())?;
    if !parent_is(&temp, &temp) || write_files(&temp, files).is_err() {
        return Err(if fs::remove_dir_all(&temp).is_ok() {
            write_failed()
        } else {
            leftover(&[&temp_name])
        });
    }
    if previous.is_some() {
        // Un nombre aleatorio que ya existiera no se reutiliza (renombrar sobre una carpeta
        // vacía la sustituiría).
        let taken = fs::symlink_metadata(&old).is_ok();
        if taken || fs::rename(&target, &old).is_err() {
            return Err(if fs::remove_dir_all(&temp).is_ok() {
                write_failed()
            } else {
                leftover(&[&temp_name])
            });
        }
    }
    if fs::rename(&temp, &target).is_err() {
        let restored = previous.is_none() || fs::rename(&old, &target).is_ok();
        let cleaned = fs::remove_dir_all(&temp).is_ok();
        return Err(match (restored, cleaned) {
            (true, true) => write_failed(),
            (true, false) => leftover(&[&temp_name]),
            (false, true) => leftover(&[&old_name]),
            (false, false) => leftover(&[&temp_name, &old_name]),
        });
    }
    if let Some(previous) = previous
        && remove_previous(&old, &previous).is_err()
    {
        return Err(repository_error(format!(
            "Se exportó a kanbania/, pero la versión anterior quedó en «{old_name}» (tenía \
             contenido que no se reconoció o no se pudo borrar). Revísala y bórrala."
        )));
    }
    Ok(())
}

/// Borra la copia apartada: solo los archivos comprobados (si siguen siendo archivos normales)
/// y después las carpetas, que solo se quitan si quedaron vacías. Nunca sigue un enlace.
fn remove_previous(old: &Path, previous: &Previous) -> std::io::Result<()> {
    let not_ours = || std::io::Error::other("contenido no reconocido");
    if !fs::symlink_metadata(old).is_ok_and(|m| is_plain_dir(&m)) {
        return Err(not_ours());
    }
    // `old` es canónica (raíz canónica + nombre propio): toda carpeta padre debe resolverse a
    // la esperada justo antes de borrar (mitigación parcial de carreras con enlaces).
    if !parent_is(old, old) {
        return Err(not_ours());
    }
    for dir in &previous.dirs {
        if !fs::symlink_metadata(old.join(dir)).is_ok_and(|m| is_plain_dir(&m)) {
            return Err(not_ours());
        }
    }
    for file in previous.files.iter().chain(&previous.finder) {
        let path = old.join(file);
        let expected_parent = path.parent().unwrap_or(old);
        if !parent_is(expected_parent, expected_parent)
            || !fs::symlink_metadata(&path).is_ok_and(|m| is_plain_file(&m))
        {
            return Err(not_ours());
        }
        fs::remove_file(path)?;
    }
    for dir in &previous.dirs {
        fs::remove_dir(old.join(dir))?;
    }
    fs::remove_dir(old)
}

/// Ruta relativa del paquete (`stories/0001-x.md`) como ruta del sistema.
fn relative(name: &str) -> PathBuf {
    name.split('/').collect()
}

/// Lee como mucho `cap` bytes de un archivo normal (sin seguir enlaces).
fn read_capped(path: &Path, cap: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    if !fs::symlink_metadata(path).is_ok_and(|m| is_plain_file(&m)) {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(cap)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// Manifiesto sin los campos que cambian en cada exportación aunque no cambie nada más.
fn stable_manifest(bytes: &[u8]) -> Option<serde_json::Value> {
    let mut value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let object = value.as_object_mut()?;
    object.remove("exportedAt");
    object.remove("appVersion");
    Some(value)
}

/// El paquete anterior tiene exactamente los mismos archivos con el mismo contenido (el
/// manifiesto, salvo `exportedAt` y `appVersion`).
fn same_package(dir: &Path, previous: &Previous, files: &[(String, String)]) -> bool {
    let mut expected: Vec<PathBuf> = files.iter().map(|(name, _)| relative(name)).collect();
    let mut current = previous.files.clone();
    expected.sort();
    current.sort();
    if expected != current || previous.dirs.len() != 2 {
        return false;
    }
    files.iter().all(|(name, content)| {
        let cap = if name == MANIFEST {
            MAX_MANIFEST_BYTES + 1
        } else {
            u64::try_from(content.len())
                .unwrap_or(u64::MAX)
                .saturating_add(1)
        };
        let Some(bytes) = read_capped(&dir.join(relative(name)), cap) else {
            return false;
        };
        if name == MANIFEST {
            stable_manifest(&bytes)
                .is_some_and(|old| Some(old) == stable_manifest(content.as_bytes()))
        } else {
            bytes == content.as_bytes()
        }
    })
}

/// La carpeta `dir` se resuelve (siguiendo enlaces) exactamente a `expected`.
fn parent_is(dir: &Path, expected: &Path) -> bool {
    dunce::canonicalize(dir).is_ok_and(|real| real == expected)
}
