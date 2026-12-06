//! HU-050: planificación versionada en `kanbania/` de un repositorio vinculado. SQLite temporal
//! real y repositorios temporales reales, incluidos enlaces, contenido ajeno, paquetes de otro
//! proyecto y paquetes corruptos.

// Crate de pruebas: un fallo de preparación debe abortar la prueba.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use kanbania_core::error::{CoreError, ErrorCode};
use kanbania_core::features::columns::{ColumnCategory, list_columns};
use kanbania_core::features::portability::{
    ApplyImportInput, ApplyRepositoryPlanInput, ImportAction, ImportResolution, ImportResult,
    REPOSITORY_PLAN_DIR, RepositoryPlan, RepositoryPlanInput, ResolutionChoice, apply_import,
    apply_repository_plan, export_repository_plan, preview_import, preview_repository_plan,
};
use kanbania_core::features::projects::{CreateProjectInput, Project, create_project};
use kanbania_core::features::repositories::{LinkRepositoryInput, RepositoryLink, link_repository};
use kanbania_core::features::stories::{
    CreateStoryInput, MoveStoryInput, StorySummary, UpdateStoryInput, create_story, get_story,
    list_stories, move_story, update_story,
};
use kanbania_core::platform::actor::Actor;
use kanbania_core::platform::storage::Store;

const HUMAN: Actor = Actor::Human;

fn rid() -> String {
    uuid::Uuid::now_v7().to_string()
}

fn agent() -> Actor {
    Actor::Agent {
        agent_id: "agente".into(),
    }
}

/// Un perfil de datos (una «máquina») con su propio almacén.
struct Profile {
    _data: tempfile::TempDir,
    store: Store,
}

impl Profile {
    async fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path()).await.unwrap();
        Self { _data: data, store }
    }

    async fn project(&self, name: &str) -> Project {
        create_project(
            &self.store,
            "ui",
            &CreateProjectInput {
                request_id: rid(),
                name: name.into(),
            },
        )
        .await
        .unwrap()
    }

    async fn link(&self, project: &Project, root: &Path) -> RepositoryLink {
        link_repository(
            &self.store,
            "ui",
            &LinkRepositoryInput {
                request_id: rid(),
                project_id: project.id.clone(),
                path: root.to_string_lossy().into(),
            },
        )
        .await
        .unwrap()
    }

    async fn story(&self, project: &str, title: &str) -> StorySummary {
        create_story(
            &self.store,
            "ui",
            &CreateStoryInput {
                request_id: rid(),
                project_id: project.into(),
                title: title.into(),
                column_id: None,
                priority: None,
            },
        )
        .await
        .unwrap()
    }

    async fn rename(&self, project: &str, id: &str, title: &str) {
        let d = get_story(&self.store, project, id).await.unwrap();
        update_story(
            &self.store,
            &UpdateStoryInput {
                project_id: project.into(),
                id: id.into(),
                expected_revision: d.revision,
                title: title.into(),
                description: d.description.clone(),
                priority: d.priority,
                criteria: Vec::new(),
            },
        )
        .await
        .unwrap();
    }

    async fn stories(&self, project: &str) -> Vec<StorySummary> {
        list_stories(&self.store, project, true).await.unwrap()
    }

    async fn export(&self, project: &str, repository: &str) -> Result<(), CoreError> {
        export_repository_plan(&self.store, &HUMAN, &input(project, repository), "test")
            .await
            .map(|result| assert_eq!(result.folder_name, REPOSITORY_PLAN_DIR))
    }

    async fn preview(&self, project: &str, repository: &str) -> Result<RepositoryPlan, CoreError> {
        preview_repository_plan(&self.store, &HUMAN, &input(project, repository)).await
    }

    async fn apply(&self, project: &str, repository: &str) -> Result<ImportResult, CoreError> {
        let plan = self.preview(project, repository).await?;
        apply_repository_plan(
            &self.store,
            &HUMAN,
            &ApplyRepositoryPlanInput {
                project_id: project.into(),
                repository_id: repository.into(),
                fingerprint: plan.preview.unwrap().fingerprint,
                resolutions: Vec::new(),
            },
        )
        .await
    }
}

fn input(project: &str, repository: &str) -> RepositoryPlanInput {
    RepositoryPlanInput {
        project_id: project.into(),
        repository_id: repository.into(),
    }
}

fn repository(workspace: &Path, name: &str) -> PathBuf {
    let root = workspace.join(name);
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
    root
}

/// Perfil con un proyecto, un repositorio vinculado y dos historias.
struct Env {
    profile: Profile,
    // Mantiene viva la carpeta de los repositorios; por su ruta solo preguntan las pruebas de
    // enlaces (Unix).
    #[cfg_attr(not(unix), allow(dead_code))]
    workspace: tempfile::TempDir,
    project: Project,
    root: PathBuf,
    link: RepositoryLink,
}

impl Env {
    async fn new() -> Self {
        let profile = Profile::new().await;
        let workspace = tempfile::tempdir().unwrap();
        let project = profile.project("Proyecto A").await;
        let root = repository(workspace.path(), "repo");
        let link = profile.link(&project, &root).await;
        profile.story(&project.id, "Inicio de sesión ñ").await;
        profile.story(&project.id, "API").await;
        Self {
            profile,
            workspace,
            project,
            root,
            link,
        }
    }

    fn plan_dir(&self) -> PathBuf {
        self.root.join(REPOSITORY_PLAN_DIR)
    }

    async fn export(&self) -> Result<(), CoreError> {
        self.profile.export(&self.project.id, &self.link.id).await
    }

    async fn preview(&self) -> Result<RepositoryPlan, CoreError> {
        self.profile.preview(&self.project.id, &self.link.id).await
    }

    async fn apply(&self) -> Result<ImportResult, CoreError> {
        self.profile.apply(&self.project.id, &self.link.id).await
    }

    /// Entradas de la raíz del repositorio (para comprobar que no quedan temporales).
    fn root_entries(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

fn actions(plan: &RepositoryPlan) -> Vec<ImportAction> {
    plan.preview
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|i| i.action)
        .collect()
}

fn action_of(plan: &RepositoryPlan, id: &str) -> ImportAction {
    plan.preview
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find(|i| i.id == id)
        .unwrap()
        .action
}

fn assert_repository_validation(error: &CoreError, contains: &str) {
    assert_eq!(error.code(), ErrorCode::Validation, "{error:?}");
    match error {
        CoreError::Validation { field, reason } => {
            assert_eq!(*field, "repositoryId", "{reason}");
            assert!(
                reason.contains(contains),
                "«{reason}» no contiene «{contains}»"
            );
        }
        other => panic!("{other:?}"),
    }
}

fn story_file(dir: &Path, number: i64) -> PathBuf {
    let prefix = format!("{number:04}-");
    std::fs::read_dir(dir.join("stories"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&prefix)
        })
        .unwrap()
}

#[tokio::test]
async fn without_the_folder_there_is_no_plan() {
    let env = Env::new().await;
    let plan = env.preview().await.unwrap();
    assert!(!plan.found);
    assert!(plan.preview.is_none());
    assert!(!plan.foreign_project);
    assert_eq!(plan.repository_id, env.link.id);
    // Los formatos propios del proyecto no se interpretan.
    std::fs::create_dir_all(env.root.join("docs/stories")).unwrap();
    std::fs::write(env.root.join("docs/stories/HU-001.md"), "# HU-001\n").unwrap();
    assert!(!env.preview().await.unwrap().found);
}

#[tokio::test]
async fn export_and_reimport_in_the_same_project_changes_nothing_until_someone_edits() {
    let env = Env::new().await;
    env.export().await.unwrap();
    assert!(env.plan_dir().join("manifest.json").is_file());
    assert_eq!(env.root_entries(), [".git", REPOSITORY_PLAN_DIR]);

    let plan = env.preview().await.unwrap();
    assert!(plan.found);
    assert!(!plan.foreign_project);
    let preview = plan.preview.as_ref().unwrap();
    assert_eq!(preview.project_id, env.project.id);
    assert!(
        !preview.warnings.iter().any(|w| w.contains("otro proyecto")),
        "{:?}",
        preview.warnings
    );
    assert!(actions(&plan).iter().all(|a| *a == ImportAction::Unchanged));
    let result = env.apply().await.unwrap();
    assert_eq!((result.created, result.updated), (0, 0));
    assert_eq!(result.unchanged, 2);

    // Cambio local → se conserva lo local; cambio del paquete → actualización del paquete.
    let stories = env.profile.stories(&env.project.id).await;
    let (first, second) = (&stories[0], &stories[1]);
    env.profile
        .rename(&env.project.id, &first.id, "Inicio de sesión (local)")
        .await;
    let file = story_file(&env.plan_dir(), second.number);
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("title = \"API\"", "title = \"API v2\"")).unwrap();

    let plan = env.preview().await.unwrap();
    assert_eq!(action_of(&plan, &first.id), ImportAction::KeepLocal);
    assert_eq!(action_of(&plan, &second.id), ImportAction::Update);
    let result = env.apply().await.unwrap();
    assert_eq!((result.updated, result.kept_local), (1, 1));
    let stories = env.profile.stories(&env.project.id).await;
    assert_eq!(stories.len(), 2);
    assert!(stories.iter().any(|s| s.title == "API v2"));
    assert!(
        stories
            .iter()
            .any(|s| s.title == "Inicio de sesión (local)")
    );
}

#[tokio::test]
async fn a_package_from_another_machine_is_imported_into_the_linked_project() {
    // Máquina A: proyecto con una historia en una columna «en curso».
    let a = Env::new().await;
    let active_a = list_columns(&a.profile.store, &a.project.id)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.category == ColumnCategory::Active)
        .unwrap();
    let moved = a.profile.stories(&a.project.id).await[1].clone();
    let revision = get_story(&a.profile.store, &a.project.id, &moved.id)
        .await
        .unwrap()
        .revision;
    move_story(
        &a.profile.store,
        &MoveStoryInput {
            project_id: a.project.id.clone(),
            id: moved.id.clone(),
            expected_revision: revision,
            to_column_id: active_a.id.clone(),
            to_index: 0,
        },
    )
    .await
    .unwrap();
    a.export().await.unwrap();

    // Máquina B: el mismo repositorio (clonado), vinculado a un proyecto con otro id, otro
    // nombre y sus propias columnas.
    let b = Profile::new().await;
    let project_b = b.project("Proyecto B").await;
    let link_b = b.link(&project_b, &a.root).await;
    let plan = b.preview(&project_b.id, &link_b.id).await.unwrap();
    assert!(plan.found && plan.foreign_project);
    let preview = plan.preview.as_ref().unwrap();
    assert_eq!(preview.project_id, project_b.id);
    assert_eq!(preview.project_name, "Proyecto B");
    assert!(preview.project_exists);
    assert!(
        preview
            .warnings
            .iter()
            .any(|w| w.contains("otro proyecto") && w.contains("«Proyecto A»")),
        "{:?}",
        preview.warnings
    );
    assert!(
        !preview.warnings.iter().any(|w| w.contains('/')),
        "sin rutas: {:?}",
        preview.warnings
    );
    assert!(actions(&plan).iter().all(|x| *x == ImportAction::Create));
    let result = b.apply(&project_b.id, &link_b.id).await.unwrap();
    assert_eq!(result.project_id, project_b.id);
    assert_eq!(result.created, 2);

    let columns_b = list_columns(&b.store, &project_b.id).await.unwrap();
    let stories_b = b.stories(&project_b.id).await;
    assert_eq!(stories_b.len(), 2);
    let moved_b = stories_b.iter().find(|s| s.id == moved.id).unwrap();
    let column = columns_b
        .iter()
        .find(|c| c.id == moved_b.column_id)
        .unwrap();
    assert_eq!(
        column.category,
        ColumnCategory::Active,
        "columna por categoría"
    );
    assert_ne!(column.id, active_a.id);
    // El nombre del proyecto no cambia.
    assert_eq!(
        kanbania_core::features::projects::list_projects(&b.store)
            .await
            .unwrap()
            .iter()
            .find(|p| p.id == project_b.id)
            .unwrap()
            .name,
        "Proyecto B"
    );

    // Reimportar no duplica.
    let again = b.preview(&project_b.id, &link_b.id).await.unwrap();
    assert!(
        actions(&again)
            .iter()
            .all(|x| *x == ImportAction::Unchanged)
    );
    b.apply(&project_b.id, &link_b.id).await.unwrap();
    assert_eq!(b.stories(&project_b.id).await.len(), 2);

    // B cambia una historia y exporta; A la empareja por id, sin duplicar.
    b.rename(&project_b.id, &moved.id, "API desde B").await;
    b.export(&project_b.id, &link_b.id).await.unwrap();
    let plan = a.preview().await.unwrap();
    assert!(plan.foreign_project);
    assert!(!actions(&plan).contains(&ImportAction::Create));
    // La base es la de la última sincronización de A con el repositorio (su exportación), no
    // la del manifiesto (el estado de B al exportar): el cambio de B llega como actualización.
    assert_eq!(action_of(&plan, &moved.id), ImportAction::Update);
    let result = a.apply().await.unwrap();
    assert_eq!((result.created, result.updated), (0, 1));
    let stories_a = a.profile.stories(&a.project.id).await;
    assert_eq!(stories_a.len(), 2);
    let back = stories_a.iter().find(|s| s.id == moved.id).unwrap();
    assert_eq!(back.title, "API desde B");
    assert_eq!(back.column_id, active_a.id, "conserva su columna local");
    let again = a.preview().await.unwrap();
    assert!(
        actions(&again)
            .iter()
            .all(|x| *x == ImportAction::Unchanged)
    );
}

/// A exporta y B lo importa en su proyecto vinculado al mismo repositorio.
struct TwoMachines {
    a: Env,
    b: Profile,
    project_b: Project,
    link_b: RepositoryLink,
    /// Historias de A (y de B, con los mismos ids), por número.
    stories: Vec<StorySummary>,
}

impl TwoMachines {
    async fn new() -> Self {
        let a = Env::new().await;
        a.export().await.unwrap();
        let b = Profile::new().await;
        let project_b = b.project("Proyecto B").await;
        let link_b = b.link(&project_b, &a.root).await;
        assert_eq!(b.apply(&project_b.id, &link_b.id).await.unwrap().created, 2);
        let stories = a.profile.stories(&a.project.id).await;
        Self {
            a,
            b,
            project_b,
            link_b,
            stories,
        }
    }

    async fn rename_in_a(&self, index: usize, title: &str) {
        self.a
            .profile
            .rename(&self.a.project.id, &self.stories[index].id, title)
            .await;
    }

    async fn rename_in_b(&self, index: usize, title: &str) {
        self.b
            .rename(&self.project_b.id, &self.stories[index].id, title)
            .await;
    }

    async fn export_from_b(&self) {
        self.b
            .export(&self.project_b.id, &self.link_b.id)
            .await
            .unwrap();
    }

    async fn title_in_a(&self, index: usize) -> String {
        get_story(
            &self.a.profile.store,
            &self.a.project.id,
            &self.stories[index].id,
        )
        .await
        .unwrap()
        .title
    }
}

#[tokio::test]
async fn both_machines_editing_the_same_story_is_a_conflict() {
    let m = TwoMachines::new().await;
    let id = m.stories[1].id.clone();
    m.rename_in_a(1, "Versión de A").await;
    m.rename_in_b(1, "Versión de B").await;
    m.export_from_b().await;

    let plan = m.a.preview().await.unwrap();
    assert_eq!(action_of(&plan, &id), ImportAction::Conflict);
    assert_eq!(action_of(&plan, &m.stories[0].id), ImportAction::Unchanged);
    // Sin resolver, no se aplica.
    let err = m.a.apply().await.unwrap_err();
    assert!(
        matches!(
            err,
            CoreError::Validation {
                field: "fingerprint",
                ..
            }
        ),
        "{err:?}"
    );
    // Conservar lo local: la siguiente vista previa no propone deshacerlo.
    let result = apply_repository_plan(
        &m.a.profile.store,
        &HUMAN,
        &ApplyRepositoryPlanInput {
            project_id: m.a.project.id.clone(),
            repository_id: m.a.link.id.clone(),
            fingerprint: plan.preview.unwrap().fingerprint,
            resolutions: vec![ImportResolution {
                id: id.clone(),
                choice: ResolutionChoice::Local,
            }],
        },
    )
    .await
    .unwrap();
    assert_eq!(result.kept_local, 1);
    assert_eq!(m.title_in_a(1).await, "Versión de A");
    let again = m.a.preview().await.unwrap();
    assert_eq!(action_of(&again, &id), ImportAction::KeepLocal);
    m.a.apply().await.unwrap();
    assert_eq!(m.title_in_a(1).await, "Versión de A");
}

#[tokio::test]
async fn a_local_edit_is_kept_when_the_other_machine_did_not_change_it() {
    let m = TwoMachines::new().await;
    let id = m.stories[0].id.clone();
    m.rename_in_a(0, "Solo en A").await;
    // B vuelve a exportar sin haber cambiado esa historia.
    m.rename_in_b(1, "Otra de B").await;
    m.export_from_b().await;

    let plan = m.a.preview().await.unwrap();
    assert_eq!(action_of(&plan, &id), ImportAction::KeepLocal);
    assert_eq!(action_of(&plan, &m.stories[1].id), ImportAction::Update);
    m.a.apply().await.unwrap();
    assert_eq!(m.title_in_a(0).await, "Solo en A");
    assert_eq!(m.title_in_a(1).await, "Otra de B");
    // Estable: reimportar no lo deshace.
    let again = m.a.preview().await.unwrap();
    assert_eq!(action_of(&again, &id), ImportAction::KeepLocal);

    // A exporta y B, que no la había tocado, recibe el cambio como actualización.
    m.a.export().await.unwrap();
    let plan_b = m.b.preview(&m.project_b.id, &m.link_b.id).await.unwrap();
    assert_eq!(action_of(&plan_b, &id), ImportAction::Update);
    assert_eq!(
        action_of(&plan_b, &m.stories[1].id),
        ImportAction::Unchanged
    );
}

/// `mtime` y contenido de un archivo.
fn stamp(path: &Path) -> (std::time::SystemTime, Vec<u8>) {
    (
        std::fs::metadata(path).unwrap().modified().unwrap(),
        std::fs::read(path).unwrap(),
    )
}

#[tokio::test]
async fn exporting_an_identical_package_touches_nothing() {
    let env = Env::new().await;
    env.export().await.unwrap();
    let manifest = env.plan_dir().join("manifest.json");
    let stories = env.profile.stories(&env.project.id).await;
    let file = story_file(&env.plan_dir(), stories[0].number);
    let (before_manifest, before_file) = (stamp(&manifest), stamp(&file));
    std::thread::sleep(std::time::Duration::from_millis(20));

    env.export().await.unwrap();
    assert_eq!(stamp(&manifest), before_manifest, "manifiesto intacto");
    assert_eq!(stamp(&file), before_file);
    assert_eq!(env.root_entries(), [".git", REPOSITORY_PLAN_DIR]);

    // Con un cambio real, sí se escribe.
    env.profile
        .rename(&env.project.id, &stories[0].id, "Otro título")
        .await;
    env.export().await.unwrap();
    assert_ne!(stamp(&manifest).1, before_manifest.1);
}

#[tokio::test]
async fn finder_files_are_accepted_and_removed_with_the_previous_package() {
    let env = Env::new().await;
    // Solo `.DS_Store`: cuenta como carpeta vacía.
    std::fs::create_dir(env.plan_dir()).unwrap();
    std::fs::write(env.plan_dir().join(".DS_Store"), "finder").unwrap();
    env.export().await.unwrap();
    assert!(!env.plan_dir().join(".DS_Store").exists());

    for dir in ["", "stories", "epics"] {
        std::fs::write(env.plan_dir().join(dir).join(".DS_Store"), "finder").unwrap();
    }
    let stories = env.profile.stories(&env.project.id).await;
    env.profile
        .rename(&env.project.id, &stories[0].id, "Cambio")
        .await;
    env.export().await.unwrap();
    for dir in ["", "stories", "epics"] {
        assert!(
            !env.plan_dir().join(dir).join(".DS_Store").exists(),
            "{dir}"
        );
    }
    assert_eq!(env.root_entries(), [".git", REPOSITORY_PLAN_DIR]);

    // Otros archivos de Finder (`._*`) siguen siendo ajenos.
    std::fs::write(env.plan_dir().join("._manifest.json"), "x").unwrap();
    assert_repository_validation(&env.export().await.unwrap_err(), "contenido ajeno");
    assert!(env.plan_dir().join("._manifest.json").exists());
}

#[tokio::test]
async fn unlinking_forgets_the_sync_base() {
    let env = Env::new().await;
    env.export().await.unwrap();
    let rows = |store: &Store| {
        let store = store.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM repository_plan_sync")
                .fetch_one(store.reader())
                .await
                .unwrap()
        }
    };
    assert_eq!(rows(&env.profile.store).await, 2);
    kanbania_core::features::repositories::unlink_repository(
        &env.profile.store,
        &kanbania_core::features::repositories::UnlinkRepositoryInput {
            project_id: env.project.id.clone(),
            id: env.link.id.clone(),
            expected_revision: env.link.revision,
        },
    )
    .await
    .unwrap();
    assert_eq!(rows(&env.profile.store).await, 0);
}

#[tokio::test]
async fn the_fingerprint_is_bound_to_the_target_project() {
    // Paquete exportado en otro perfil; aquí, dos proyectos vinculados al mismo repositorio.
    let source = Env::new().await;
    source.export().await.unwrap();
    let env = Profile::new().await;
    let first = env.project("Uno").await;
    let first_link = env.link(&first, &source.root).await;
    let other = env.project("Otro").await;
    let other_link = env.link(&other, &source.root).await;

    let for_a = env
        .preview(&first.id, &first_link.id)
        .await
        .unwrap()
        .preview
        .unwrap();
    let for_other = env
        .preview(&other.id, &other_link.id)
        .await
        .unwrap()
        .preview
        .unwrap();
    assert_ne!(for_a.fingerprint, for_other.fingerprint);

    // La huella previsualizada para A no sirve para el otro proyecto.
    let err = apply_repository_plan(
        &env.store,
        &HUMAN,
        &ApplyRepositoryPlanInput {
            project_id: other.id.clone(),
            repository_id: other_link.id.clone(),
            fingerprint: for_a.fingerprint.clone(),
            resolutions: Vec::new(),
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            CoreError::Validation {
                field: "fingerprint",
                ..
            }
        ),
        "{err:?}"
    );
    // Ni para «Importar paquete» sin destino, aunque el manifiesto sea de A.
    let path = source.plan_dir().to_string_lossy().into_owned();
    let plain = preview_import(&env.store, &HUMAN, &path).await.unwrap();
    assert_ne!(plain.fingerprint, for_a.fingerprint);
    let err = apply_import(
        &env.store,
        &HUMAN,
        &ApplyImportInput {
            path,
            fingerprint: for_a.fingerprint,
            resolutions: Vec::new(),
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            CoreError::Validation {
                field: "fingerprint",
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(env.stories(&other.id).await.len(), 0);
    assert_eq!(env.stories(&first.id).await.len(), 0);
    // Con su propia huella, sí.
    assert_eq!(
        env.apply(&other.id, &other_link.id).await.unwrap().created,
        2
    );
}

#[tokio::test]
async fn a_corrupt_package_is_a_validation_error_on_the_repository() {
    let env = Env::new().await;
    std::fs::create_dir(env.plan_dir()).unwrap();
    std::fs::write(env.plan_dir().join("manifest.json"), "{ no es json").unwrap();
    let err = env.preview().await.unwrap_err();
    assert_repository_validation(&err, "manifest.json no es JSON válido");

    // `kanbania` como archivo.
    std::fs::remove_dir_all(env.plan_dir()).unwrap();
    std::fs::write(env.plan_dir(), "x").unwrap();
    assert_repository_validation(&env.preview().await.unwrap_err(), "no es una carpeta");
    assert_repository_validation(&env.export().await.unwrap_err(), "no se sobrescribe");
    assert_eq!(std::fs::read_to_string(env.plan_dir()).unwrap(), "x");
}

#[tokio::test]
async fn export_replaces_a_previous_package_without_leaving_temporaries() {
    let env = Env::new().await;
    // Carpeta vacía: vale.
    std::fs::create_dir(env.plan_dir()).unwrap();
    env.export().await.unwrap();
    let stories = env.profile.stories(&env.project.id).await;
    let old_file = story_file(&env.plan_dir(), stories[1].number);

    // Cambiar el título cambia el nombre del archivo: el anterior debe desaparecer.
    env.profile
        .rename(&env.project.id, &stories[1].id, "Otro nombre")
        .await;
    env.export().await.unwrap();
    assert!(!old_file.exists(), "el archivo anterior se borra");
    let new_file = story_file(&env.plan_dir(), stories[1].number);
    assert!(
        new_file
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("otro-nombre")
    );
    assert_eq!(env.root_entries(), [".git", REPOSITORY_PLAN_DIR]);
    let plan = env.preview().await.unwrap();
    assert!(actions(&plan).iter().all(|a| *a == ImportAction::Unchanged));
}

/// Exportar se rechaza por contenido ajeno sin tocar nada ni dejar temporales.
async fn refused(env: &Env, manifest: &[u8], label: &str) {
    let err = env.export().await.unwrap_err();
    assert_repository_validation(&err, "no se sobrescribe contenido ajeno");
    assert_eq!(
        std::fs::read(env.plan_dir().join("manifest.json")).unwrap(),
        manifest,
        "{label}: nada tocado"
    );
    assert_eq!(
        env.root_entries(),
        [".git", REPOSITORY_PLAN_DIR],
        "{label}: sin temporales"
    );
}

#[tokio::test]
async fn export_never_overwrites_foreign_content() {
    let env = Env::new().await;
    env.export().await.unwrap();
    let manifest = std::fs::read(env.plan_dir().join("manifest.json")).unwrap();

    std::fs::write(env.plan_dir().join("README.md"), "mío").unwrap();
    refused(&env, &manifest, "README").await;
    assert_eq!(
        std::fs::read_to_string(env.plan_dir().join("README.md")).unwrap(),
        "mío"
    );
    std::fs::remove_file(env.plan_dir().join("README.md")).unwrap();

    std::fs::create_dir(env.plan_dir().join("otros")).unwrap();
    refused(&env, &manifest, "subcarpeta").await;
    std::fs::remove_dir(env.plan_dir().join("otros")).unwrap();

    std::fs::create_dir(env.plan_dir().join("stories").join("anidada")).unwrap();
    refused(&env, &manifest, "subcarpeta en stories").await;
    std::fs::remove_dir(env.plan_dir().join("stories").join("anidada")).unwrap();

    std::fs::write(env.plan_dir().join("stories").join("notas.txt"), "x").unwrap();
    refused(&env, &manifest, "archivo que no es .md").await;
    std::fs::remove_file(env.plan_dir().join("stories").join("notas.txt")).unwrap();

    // Un manifiesto que no es de Kanban IA.
    std::fs::write(
        env.plan_dir().join("manifest.json"),
        "{\"format\":\"otro\"}",
    )
    .unwrap();
    let err = env.export().await.unwrap_err();
    assert_repository_validation(&err, "no se sobrescribe contenido ajeno");
    assert_eq!(
        std::fs::read_to_string(env.plan_dir().join("manifest.json")).unwrap(),
        "{\"format\":\"otro\"}"
    );
    std::fs::write(env.plan_dir().join("manifest.json"), &manifest).unwrap();

    // Sin `manifest.json` pero con historias: tampoco.
    std::fs::remove_file(env.plan_dir().join("manifest.json")).unwrap();
    assert_repository_validation(&env.export().await.unwrap_err(), "contenido ajeno");
    std::fs::write(env.plan_dir().join("manifest.json"), &manifest).unwrap();

    // Limpio otra vez: se puede exportar.
    env.export().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn symlinks_are_never_followed() {
    use std::os::unix::fs::symlink;
    let env = Env::new().await;
    // Un paquete válido fuera del repositorio.
    let elsewhere = repository(env.workspace.path(), "fuera");
    let other = Env::new().await;
    other.export().await.unwrap();
    std::fs::rename(other.plan_dir(), elsewhere.join("paquete")).unwrap();
    let outside = elsewhere.join("paquete");
    let before = std::fs::read(outside.join("manifest.json")).unwrap();

    // `kanbania` como enlace.
    symlink(&outside, env.plan_dir()).unwrap();
    assert_repository_validation(&env.preview().await.unwrap_err(), "enlace simbólico");
    assert_repository_validation(&env.export().await.unwrap_err(), "enlace simbólico");
    assert_eq!(
        std::fs::read(outside.join("manifest.json")).unwrap(),
        before
    );
    std::fs::remove_file(env.plan_dir()).unwrap();

    // Archivo de historia que es un enlace: error de lectura del paquete.
    env.export().await.unwrap();
    let file = std::fs::read_dir(env.plan_dir().join("stories"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let target = env.workspace.path().join("secreto.md");
    std::fs::rename(&file, &target).unwrap();
    symlink(&target, &file).unwrap();
    assert_repository_validation(&env.preview().await.unwrap_err(), "no es un archivo normal");
    // Y exportar no lo sustituye (no es un archivo normal del paquete).
    assert_repository_validation(&env.export().await.unwrap_err(), "contenido ajeno");
    assert!(
        std::fs::symlink_metadata(&file)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(target.is_file());

    // `stories` como enlace a una carpeta.
    std::fs::remove_file(&file).unwrap();
    std::fs::remove_dir_all(env.plan_dir().join("stories")).unwrap();
    symlink(
        elsewhere.join("paquete").join("stories"),
        env.plan_dir().join("stories"),
    )
    .unwrap();
    assert_repository_validation(&env.export().await.unwrap_err(), "contenido ajeno");
    assert_eq!(
        std::fs::read(outside.join("manifest.json")).unwrap(),
        before
    );
}

#[tokio::test]
async fn only_people_and_only_the_linked_project() {
    let env = Env::new().await;
    env.export().await.unwrap();
    let (p, r) = (env.project.id.as_str(), env.link.id.as_str());

    // Agente → forbidden en las tres.
    let err = preview_repository_plan(&env.profile.store, &agent(), &input(p, r))
        .await
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::Forbidden);
    let err = apply_repository_plan(
        &env.profile.store,
        &agent(),
        &ApplyRepositoryPlanInput {
            project_id: p.into(),
            repository_id: r.into(),
            fingerprint: "x".into(),
            resolutions: Vec::new(),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), ErrorCode::Forbidden);
    let err = export_repository_plan(&env.profile.store, &agent(), &input(p, r), "test")
        .await
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::Forbidden);

    // Repositorio vinculado a otro proyecto → not_found en las tres.
    let other = env.profile.project("Otro").await;
    for err in [
        env.profile.preview(&other.id, r).await.unwrap_err(),
        env.profile.export(&other.id, r).await.unwrap_err(),
        apply_repository_plan(
            &env.profile.store,
            &HUMAN,
            &ApplyRepositoryPlanInput {
                project_id: other.id.clone(),
                repository_id: r.into(),
                fingerprint: "x".into(),
                resolutions: Vec::new(),
            },
        )
        .await
        .unwrap_err(),
    ] {
        assert_eq!(err.code(), ErrorCode::NotFound, "{err:?}");
    }
    assert_eq!(env.profile.stories(&other.id).await.len(), 0);
}

#[tokio::test]
async fn applying_after_the_folder_disappears_fails_without_changes() {
    let env = Env::new().await;
    env.export().await.unwrap();
    let preview = env.preview().await.unwrap().preview.unwrap();
    std::fs::remove_dir_all(env.plan_dir()).unwrap();
    let err = apply_repository_plan(
        &env.profile.store,
        &HUMAN,
        &ApplyRepositoryPlanInput {
            project_id: env.project.id.clone(),
            repository_id: env.link.id.clone(),
            fingerprint: preview.fingerprint,
            resolutions: Vec::new(),
        },
    )
    .await
    .unwrap_err();
    assert_repository_validation(&err, "ya no tiene la carpeta");
}

#[tokio::test]
async fn the_fingerprint_covers_the_sync_base() {
    let m = TwoMachines::new().await;
    m.rename_in_b(1, "Cambio de B").await;
    m.export_from_b().await;
    let plan = m.a.preview().await.unwrap();
    assert_eq!(action_of(&plan, &m.stories[1].id), ImportAction::Update);
    // La base guardada cambia entre la vista previa y la aplicación: hay que previsualizar.
    sqlx::query("UPDATE repository_plan_sync SET content_hash = ? WHERE entity_id = ?")
        .bind("0".repeat(64))
        .bind(&m.stories[1].id)
        .execute(m.a.profile.store.reader())
        .await
        .unwrap();
    let err = apply_repository_plan(
        &m.a.profile.store,
        &HUMAN,
        &ApplyRepositoryPlanInput {
            project_id: m.a.project.id.clone(),
            repository_id: m.a.link.id.clone(),
            fingerprint: plan.preview.unwrap().fingerprint,
            resolutions: Vec::new(),
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            CoreError::Validation {
                field: "fingerprint",
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(m.title_in_a(1).await, m.stories[1].title);
}

/// Sustituye un texto en un archivo del paquete.
fn edit(path: &Path, from: &str, to: &str) {
    let text = std::fs::read_to_string(path).unwrap();
    assert!(text.contains(from), "{from} no está en {}", path.display());
    std::fs::write(path, text.replace(from, to)).unwrap();
}

#[tokio::test]
async fn without_a_sync_base_the_manifest_cannot_force_an_update() {
    let env = Env::new().await;
    env.export().await.unwrap();
    // Sin base guardada (p. ej. un repositorio vinculado que ya traía `kanbania/`): el
    // manifiesto declara como base el hash local actual, pero el contenido es otro.
    sqlx::query("DELETE FROM repository_plan_sync")
        .execute(env.profile.store.reader())
        .await
        .unwrap();
    let stories = env.profile.stories(&env.project.id).await;
    edit(
        &story_file(&env.plan_dir(), stories[1].number),
        "title = \"API\"",
        "title = \"API cambiada\"",
    );
    let plan = env.preview().await.unwrap();
    assert_eq!(action_of(&plan, &stories[1].id), ImportAction::Conflict);
    assert_eq!(action_of(&plan, &stories[0].id), ImportAction::Unchanged);
    // Sin resolver, nada cambia.
    assert!(env.apply().await.is_err());
    assert_eq!(
        get_story(&env.profile.store, &env.project.id, &stories[1].id)
            .await
            .unwrap()
            .title,
        "API"
    );
}

#[tokio::test]
async fn hand_written_files_next_to_the_package_are_foreign() {
    let env = Env::new().await;
    env.export().await.unwrap();
    let note = env.plan_dir().join("stories").join("nota-a-mano.md");
    std::fs::write(&note, "mía").unwrap();
    let manifest = std::fs::read(env.plan_dir().join("manifest.json")).unwrap();
    let stories = env.profile.stories(&env.project.id).await;
    env.profile
        .rename(&env.project.id, &stories[0].id, "Cambio")
        .await;
    refused(&env, &manifest, "nota a mano").await;
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "mía");
}

#[tokio::test]
async fn invisible_formatting_from_a_repository_is_rejected() {
    let env = Env::new().await;
    env.export().await.unwrap();
    let stories = env.profile.stories(&env.project.id).await;
    let file = story_file(&env.plan_dir(), stories[1].number);
    edit(&file, "title = \"API\"", "title = \"AP\u{202E}I\"");
    let err = env.preview().await.unwrap_err();
    assert_repository_validation(&err, "formato invisibles");
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    assert_repository_validation(&err, &name);
}

#[tokio::test]
async fn package_text_in_errors_is_sanitized() {
    let env = Env::new().await;
    env.export().await.unwrap();
    let manifest = env.plan_dir().join("manifest.json");
    let original = std::fs::read_to_string(&manifest).unwrap();
    let id = env.project.id.clone();

    // Identificador con formato invisible y controles.
    std::fs::write(&manifest, original.replace(&id, "malo\\u202e\\u0007-id")).unwrap();
    let CoreError::Validation { reason, .. } = env.preview().await.unwrap_err() else {
        panic!()
    };
    assert!(reason.contains("malo"), "{reason}");
    assert!(
        !reason.contains('\u{202E}') && !reason.contains('\u{7}'),
        "{reason:?}"
    );

    // Error de esquema que cita un campo desconocido con formato invisible.
    std::fs::write(&manifest, original.replacen('{', "{\"x\\u202ey\": 1,", 1)).unwrap();
    let CoreError::Validation { reason, .. } = env.preview().await.unwrap_err() else {
        panic!()
    };
    assert!(reason.contains("no cumple el esquema"), "{reason}");
    assert!(!reason.contains('\u{202E}'), "{reason:?}");
    assert!(reason.chars().count() < 300, "{reason}");
}

#[tokio::test]
async fn agent_assignments_are_not_imported_from_a_repository() {
    use kanbania_core::features::team::{AgentFields, AvatarSpec, CreateAgentInput, create_agent};
    let m = TwoMachines::new().await;
    let agent = create_agent(
        &m.b.store,
        "ui",
        &CreateAgentInput {
            request_id: rid(),
            fields: AgentFields {
                name: "Robota".into(),
                role: String::new(),
                provider: String::new(),
                model: String::new(),
                capabilities: Vec::new(),
                avatar: AvatarSpec::DEFAULT_AGENT,
                specialty: String::new(),
                instructions: String::new(),
            },
        },
    )
    .await
    .unwrap();
    // Una historia nueva en A, exportada con una asignación a un agente que existe en B.
    let new = m.a.profile.story(&m.a.project.id, "Nueva").await;
    m.a.export().await.unwrap();
    let file = story_file(&m.a.plan_dir(), new.number);
    let text = std::fs::read_to_string(&file).unwrap();
    let (header, body) = text[4..].split_once("+++\n").unwrap();
    std::fs::write(
        &file,
        format!(
            "+++\n{header}\n[review]\nagentId = \"{}\"\nagentName = \"Robota\"\n+++\n{body}",
            agent.id
        ),
    )
    .unwrap();

    let plan = m.b.preview(&m.project_b.id, &m.link_b.id).await.unwrap();
    assert_eq!(action_of(&plan, &new.id), ImportAction::Create);
    let warnings = &plan.preview.as_ref().unwrap().warnings;
    assert!(
        !warnings.iter().any(|w| w.contains("se asignará")),
        "{warnings:?}"
    );
    m.b.apply(&m.project_b.id, &m.link_b.id).await.unwrap();
    let created =
        m.b.stories(&m.project_b.id)
            .await
            .into_iter()
            .find(|s| s.id == new.id)
            .unwrap();
    assert_eq!(created.agent_id, None);
}
