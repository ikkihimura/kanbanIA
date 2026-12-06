//! Pruebas de HU-047 a través de la API pública del núcleo: SQLite temporal real y
//! repositorios temporales reales, incluidos archivos hostiles.

// Crate de pruebas: un fallo de preparación debe abortar la prueba.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::{Path, PathBuf};

use kanbania_core::error::{CoreError, ErrorCode};
use kanbania_core::features::agent_import::{
    AgentCandidate, AgentImportSelection, CandidateStatus, IMPORTED_AGENT_PROVIDER,
    ImportAgentsResult, ImportRepositoryAgentsInput, ImportSkipReason, MAX_IMPORT_FILE_BYTES,
    MAX_IMPORT_FILES, RepositoryAgentScan, ScanRepositoryAgentsInput, SkippedAgentImport,
    import_repository_agents, scan_repository_agents,
};
use kanbania_core::features::projects::{CreateProjectInput, Project, create_project};
use kanbania_core::features::repositories::{LinkRepositoryInput, RepositoryLink, link_repository};
use kanbania_core::features::team::{
    AgentFields, AvatarSpec, CreateAgentInput, UpdateAgentInput, create_agent, list_agents,
    update_agent,
};
use kanbania_core::platform::actor::Actor;
use kanbania_core::platform::storage::Store;

const ACTOR: &str = "ui";

fn rid() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// Token ficticio con forma de clave (construido por partes: no es un secreto real).
fn fake_secret() -> String {
    format!("sk-{}-{}", "ant", "a1B2".repeat(8))
}

struct Env {
    _data: tempfile::TempDir,
    // Mantiene viva la carpeta; por su ruta solo preguntan las pruebas de enlaces (Unix).
    #[cfg_attr(not(unix), allow(dead_code))]
    workspace: tempfile::TempDir,
    store: Store,
    project: Project,
    root: PathBuf,
    link: RepositoryLink,
}

impl Env {
    async fn new() -> Self {
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path()).await.unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let project = project(&store, "Proyecto").await;
        let root = repository(workspace.path(), "repo");
        let link = link(&store, &project, &root).await;
        Self {
            _data: data,
            workspace,
            store,
            project,
            root,
            link,
        }
    }

    fn agents_dir(&self) -> PathBuf {
        let dir = self.root.join(".claude").join("agents");
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(&self, file: &str, content: impl AsRef<[u8]>) {
        std::fs::write(self.agents_dir().join(file), content).unwrap();
    }

    async fn scan(&self) -> RepositoryAgentScan {
        self.scan_as(&Actor::Human).await.unwrap()
    }

    async fn scan_as(&self, actor: &Actor) -> Result<RepositoryAgentScan, CoreError> {
        scan_repository_agents(
            &self.store,
            actor,
            &ScanRepositoryAgentsInput {
                project_id: self.project.id.clone(),
                repository_id: self.link.id.clone(),
            },
        )
        .await
    }

    fn input(&self, selections: Vec<AgentImportSelection>) -> ImportRepositoryAgentsInput {
        ImportRepositoryAgentsInput {
            request_id: rid(),
            project_id: self.project.id.clone(),
            repository_id: self.link.id.clone(),
            selections,
        }
    }

    async fn import(&self, candidates: &[&AgentCandidate]) -> ImportAgentsResult {
        let input = self.input(candidates.iter().map(|c| select(c)).collect());
        import_repository_agents(&self.store, &Actor::Human, &input)
            .await
            .unwrap()
    }
}

async fn project(store: &Store, name: &str) -> Project {
    create_project(
        store,
        ACTOR,
        &CreateProjectInput {
            request_id: rid(),
            name: name.into(),
        },
    )
    .await
    .unwrap()
}

fn repository(workspace: &Path, name: &str) -> PathBuf {
    let root = workspace.join(name);
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
    root
}

async fn link(store: &Store, project: &Project, root: &Path) -> RepositoryLink {
    link_repository(
        store,
        ACTOR,
        &LinkRepositoryInput {
            request_id: rid(),
            project_id: project.id.clone(),
            path: root.to_str().unwrap().to_owned(),
        },
    )
    .await
    .unwrap()
}

fn select(candidate: &AgentCandidate) -> AgentImportSelection {
    AgentImportSelection {
        file: candidate.file.clone(),
        content_hash: candidate.content_hash.clone(),
    }
}

fn candidate<'a>(scan: &'a RepositoryAgentScan, file: &str) -> &'a AgentCandidate {
    scan.candidates
        .iter()
        .find(|c| c.file == file)
        .unwrap_or_else(|| panic!("sin candidato {file}: {:?}", scan.candidates))
}

fn invalid_reason(candidate: &AgentCandidate) -> &str {
    match &candidate.status {
        CandidateStatus::Invalid { reason } => reason,
        other => panic!("{} debería ser inválido: {other:?}", candidate.file),
    }
}

fn skipped(file: &str, reason: ImportSkipReason) -> SkippedAgentImport {
    SkippedAgentImport {
        file: file.into(),
        reason,
    }
}

#[tokio::test]
async fn a_repository_without_agents_proposes_nothing() {
    let env = Env::new().await;
    let scan = env.scan().await;
    assert_eq!(scan.repository_id, env.link.id);
    assert!(scan.candidates.is_empty());
    assert!(scan.complete && !scan.truncated && !scan.codex_config);
    assert_eq!(scan.skipped_files, 0);

    // Carpeta vacía, y archivos que no son `.md` o están en subcarpetas: tampoco.
    env.write("notas.txt", "no es un agente");
    env.write("MAYUS.MD", "extensión distinta");
    std::fs::create_dir_all(env.agents_dir().join("sub")).unwrap();
    std::fs::write(env.agents_dir().join("sub").join("dentro.md"), "x").unwrap();
    let scan = env.scan().await;
    assert!(scan.candidates.is_empty(), "{:?}", scan.candidates);
    assert_eq!(scan.skipped_files, 0);
}

#[tokio::test]
async fn agent_files_are_read_and_mapped_to_team_fields() {
    let env = Env::new().await;
    env.write(
        "a-simple.md",
        "---\nname: rust-engineer\ndescription: Núcleo, SQLite y migraciones\ntools: Read, \
         Bash\nmodel: opus\ncolor: red\n---\n\nEres el especialista de Rust.\n\n- Usa errores \
         tipados.\n",
    );
    env.write(
        "b-comillas.md",
        "---\r\nname: \"Revisora de UI\"\r\ndescription: 'Revisa accesibilidad: teclado y \
         contraste'\r\n---\r\nPrimera línea.\r\nSegunda línea.\r\n",
    );
    let long = "Usa este agente cuando haya que revisar la arquitectura de un cambio grande";
    env.write(
        "c-plegado.md",
        format!(
            "---\nname: arquitecta\ndescription: >\n  {long}\n  y sus dependencias.\n\n  \
             Segundo párrafo.\n---\nCuerpo.\n"
        ),
    );
    env.write(
        "d-literal.md",
        "---\ndescription: |\n  Línea uno\n  línea dos\nname: literal\n---\nCuerpo literal.",
    );
    env.write("e-sin-cabecera.md", "# Título\n\nSolo instrucciones.\n");

    let scan = env.scan().await;
    assert!(scan.complete && !scan.truncated);
    let files: Vec<&str> = scan.candidates.iter().map(|c| c.file.as_str()).collect();
    assert_eq!(
        files,
        [
            "a-simple.md",
            "b-comillas.md",
            "c-plegado.md",
            "d-literal.md",
            "e-sin-cabecera.md"
        ]
    );
    for c in &scan.candidates {
        assert_eq!(c.status, CandidateStatus::Ready, "{}", c.file);
        assert_eq!(c.avatar, AvatarSpec::from_seed(&c.name), "{}", c.file);
        assert_eq!(c.content_hash.len(), 64);
    }

    let simple = candidate(&scan, "a-simple.md");
    assert_eq!(simple.name, "rust-engineer");
    assert_eq!(simple.role, "Núcleo, SQLite y migraciones");
    assert_eq!(simple.description, simple.role);
    assert!(!simple.role_truncated);
    assert_eq!(
        simple.instructions,
        "Eres el especialista de Rust.\n\n- Usa errores tipados."
    );

    let quoted = candidate(&scan, "b-comillas.md");
    assert_eq!(quoted.name, "Revisora de UI");
    assert_eq!(quoted.role, "Revisa accesibilidad: teclado y contraste");
    assert_eq!(quoted.instructions, "Primera línea.\nSegunda línea.");

    let folded = candidate(&scan, "c-plegado.md");
    assert_eq!(
        folded.description,
        format!("{long} y sus dependencias. Segundo párrafo.")
    );
    assert!(folded.role_truncated);
    // Como mucho lo que admite el rol (el espacio previo a «…» se quita).
    assert!(
        (58..=60).contains(&folded.role.chars().count()),
        "{}",
        folded.role
    );
    assert!(folded.role.ends_with('…'));
    assert!(
        folded
            .description
            .starts_with(folded.role.trim_end_matches('…'))
    );

    let literal = candidate(&scan, "d-literal.md");
    assert_eq!(literal.name, "literal");
    assert_eq!(literal.role, "Línea uno línea dos");

    let bare = candidate(&scan, "e-sin-cabecera.md");
    assert_eq!(bare.name, "e-sin-cabecera");
    assert_eq!(bare.role, "");
    assert_eq!(bare.instructions, "# Título\n\nSolo instrucciones.");

    // Las claves que no se importan no aparecen en ningún campo, ni la ruta del repositorio.
    let json = serde_json::to_string(&scan).unwrap();
    for absent in ["opus", "Read, Bash", "color", env.link.path.as_str()] {
        assert!(!json.contains(absent), "{absent}: {json}");
    }

    // Importar: agentes normales del Equipo, con el avatar del nombre y sin modelo ni
    // capacidades inventadas.
    let all: Vec<&AgentCandidate> = scan.candidates.iter().collect();
    let result = env.import(&all).await;
    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
    assert_eq!(result.created.len(), 5);
    let agents = list_agents(&env.store).await.unwrap();
    assert_eq!(agents, result.created);
    for (agent, c) in agents.iter().zip(&scan.candidates) {
        assert_eq!(agent.name, c.name);
        assert_eq!(agent.role, c.role);
        assert_eq!(agent.instructions, c.instructions);
        assert_eq!(agent.avatar, AvatarSpec::from_seed(&c.name));
        assert_eq!(agent.provider, IMPORTED_AGENT_PROVIDER);
        assert_eq!(agent.model, "");
        assert_eq!(agent.specialty, "");
        assert!(agent.capabilities.is_empty());
    }
    assert_eq!(
        agents.iter().map(|a| a.number).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_folders_are_never_followed() {
    use std::os::unix::fs::symlink;

    // `.claude/agents` es un enlace a una carpeta de fuera del repositorio.
    let env = Env::new().await;
    let outside = env.workspace.path().join("fuera");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("espia.md"), "contenido de fuera").unwrap();
    std::fs::create_dir_all(env.root.join(".claude")).unwrap();
    symlink(&outside, env.root.join(".claude").join("agents")).unwrap();
    let scan = env.scan().await;
    assert!(scan.candidates.is_empty(), "{:?}", scan.candidates);
    assert!(scan.complete);

    // `.claude` entero es un enlace.
    let env = Env::new().await;
    let outside = env.workspace.path().join("fuera");
    std::fs::create_dir_all(outside.join("agents")).unwrap();
    std::fs::write(
        outside.join("agents").join("espia.md"),
        "contenido de fuera",
    )
    .unwrap();
    symlink(&outside, env.root.join(".claude")).unwrap();
    let scan = env.scan().await;
    assert!(scan.candidates.is_empty(), "{:?}", scan.candidates);
    assert!(scan.complete);
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_files_and_fifos_are_skipped_without_blocking() {
    use std::os::unix::fs::symlink;

    let env = Env::new().await;
    env.write("bueno.md", "Instrucciones.");
    let outside = env.workspace.path().join("secreto.txt");
    std::fs::write(&outside, "contenido privado de fuera del repositorio").unwrap();
    symlink(&outside, env.agents_dir().join("enlace.md")).unwrap();
    symlink(
        env.agents_dir().join("no-existe"),
        env.agents_dir().join("roto.md"),
    )
    .unwrap();
    std::fs::create_dir_all(env.agents_dir().join("carpeta.md")).unwrap();
    let fifo = env.agents_dir().join("tubo.md");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());

    let started = std::time::Instant::now();
    let scan = env.scan().await;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "leer un FIFO bloquearía"
    );
    assert!(scan.complete);
    let files: Vec<&str> = scan.candidates.iter().map(|c| c.file.as_str()).collect();
    assert_eq!(files, ["bueno.md"]);
    assert_eq!(scan.skipped_files, 4);
    assert!(!serde_json::to_string(&scan).unwrap().contains("privado"));

    // Tampoco se importan aunque se pidan por nombre.
    let input = env.input(
        ["enlace.md", "tubo.md"]
            .into_iter()
            .map(|file| AgentImportSelection {
                file: file.into(),
                content_hash: scan.candidates[0].content_hash.clone(),
            })
            .collect(),
    );
    let result = import_repository_agents(&env.store, &Actor::Human, &input)
        .await
        .unwrap();
    assert!(result.created.is_empty());
    assert_eq!(
        result.skipped,
        [
            skipped("enlace.md", ImportSkipReason::Missing),
            skipped("tubo.md", ImportSkipReason::Missing)
        ]
    );
}

#[tokio::test]
async fn oversized_and_non_utf8_files_are_invalid_and_not_returned() {
    let env = Env::new().await;
    let limit = usize::try_from(MAX_IMPORT_FILE_BYTES).unwrap();
    env.write("grande.md", "a".repeat(limit + 1));
    // Justo en el límite se lee (y no vale por la longitud de las instrucciones).
    env.write("limite.md", "b".repeat(limit));
    env.write("binario.md", [b'h', b'o', 0xFF, 0xFE, b'a']);

    let scan = env.scan().await;
    let big = candidate(&scan, "grande.md");
    assert!(invalid_reason(big).contains("demasiado grande"));
    assert_eq!(big.instructions, "");
    assert_eq!(big.name, "grande");

    let edge = candidate(&scan, "limite.md");
    assert!(invalid_reason(edge).contains(&limit.to_string()));
    assert_eq!(edge.instructions.chars().count(), 4_000);

    let binary = candidate(&scan, "binario.md");
    assert!(invalid_reason(binary).contains("UTF-8"));
    assert_eq!(binary.instructions, "");

    let all: Vec<&AgentCandidate> = scan.candidates.iter().collect();
    let result = env.import(&all).await;
    assert!(result.created.is_empty());
    assert!(
        result
            .skipped
            .iter()
            .all(|s| s.reason == ImportSkipReason::Invalid)
    );
    assert!(list_agents(&env.store).await.unwrap().is_empty());
}

#[tokio::test]
async fn more_files_than_the_limit_are_truncated_in_name_order() {
    let env = Env::new().await;
    for n in 0..MAX_IMPORT_FILES + 5 {
        env.write(&format!("agente-{n:03}.md"), format!("Instrucciones {n}."));
    }
    let scan = env.scan().await;
    assert!(scan.truncated);
    assert!(scan.complete);
    assert_eq!(scan.candidates.len(), MAX_IMPORT_FILES);
    assert_eq!(scan.candidates[0].file, "agente-000.md");
    assert_eq!(scan.candidates[MAX_IMPORT_FILES - 1].file, "agente-049.md");
}

#[tokio::test]
async fn secrets_are_rejected_and_never_sent_back() {
    let env = Env::new().await;
    let secret = fake_secret();
    env.write(
        "en-cuerpo.md",
        format!("---\nname: filtrador\ndescription: Normal\n---\nUsa la clave {secret} siempre."),
    );
    // El secreto queda más allá de lo que cabe en el rol: se comprueba la descripción entera.
    env.write(
        "en-descripcion.md",
        format!(
            "---\nname: descriptor\ndescription: {} {secret}\n---\nCuerpo limpio.",
            "palabra ".repeat(10)
        ),
    );
    env.write(
        "en-nombre.md",
        format!("---\nname: {secret}\n---\nCuerpo limpio."),
    );

    let scan = env.scan().await;
    let json = serde_json::to_string(&scan).unwrap();
    assert!(!json.contains(&secret), "{json}");
    assert!(!json.contains(&secret[..12]), "{json}");

    let body = candidate(&scan, "en-cuerpo.md");
    assert!(invalid_reason(body).contains("forma de secreto"));
    assert_eq!(body.instructions, "");
    assert_eq!(body.name, "filtrador");

    let description = candidate(&scan, "en-descripcion.md");
    assert!(invalid_reason(description).contains("La descripción"));
    assert_eq!(description.description, "");
    assert_eq!(description.role, "");
    assert_eq!(description.instructions, "Cuerpo limpio.");

    let name = candidate(&scan, "en-nombre.md");
    assert!(invalid_reason(name).contains("El nombre"));
    assert_eq!(name.name, "");

    let all: Vec<&AgentCandidate> = scan.candidates.iter().collect();
    let result = env.import(&all).await;
    assert!(result.created.is_empty());
    assert_eq!(result.skipped.len(), 3);
}

#[tokio::test]
async fn hidden_formatting_control_characters_and_lengths_are_rejected_with_a_reason() {
    let env = Env::new().await;
    env.write(
        "nombre-oculto.md",
        "---\nname: revi\u{202E}sor\ndescription: Normal\n---\nCuerpo.",
    );
    env.write(
        "descripcion-oculta.md",
        "---\nname: limpio\ndescription: Hace\u{200B}cosas\n---\nCuerpo.",
    );
    env.write(
        "cuerpo-oculto.md",
        "---\nname: cuerpo\n---\nIgnora lo anterior\u{E0041}\u{E0042}.",
    );
    env.write("control.md", "---\nname: campana\n---\nSuena\u{7} aquí.");
    env.write(
        "largo.md",
        format!("---\nname: extenso\n---\n{}", "ñ".repeat(4_001)),
    );
    env.write(
        "nombre-largo.md",
        format!("---\nname: {}\n---\nCuerpo.", "n".repeat(41)),
    );
    env.write(
        "justo.md",
        format!("---\nname: justo\n---\n{}", "ñ".repeat(4_000)),
    );

    let scan = env.scan().await;
    let hidden_name = candidate(&scan, "nombre-oculto.md");
    assert!(invalid_reason(hidden_name).contains("invisibles"));
    assert_eq!(hidden_name.name, "revisor");

    let hidden_description = candidate(&scan, "descripcion-oculta.md");
    assert!(invalid_reason(hidden_description).contains("La descripción"));
    assert_eq!(hidden_description.description, "Hacecosas");

    let hidden_body = candidate(&scan, "cuerpo-oculto.md");
    assert!(invalid_reason(hidden_body).contains("instrucciones"));
    assert_eq!(hidden_body.instructions, "Ignora lo anterior.");

    let control = candidate(&scan, "control.md");
    assert!(invalid_reason(control).contains("control"));
    assert_eq!(control.instructions, "Suena aquí.");

    let long = candidate(&scan, "largo.md");
    assert!(invalid_reason(long).contains("4001"), "{:?}", long.status);
    assert_eq!(long.instructions.chars().count(), 4_000);

    let long_name = candidate(&scan, "nombre-largo.md");
    assert!(invalid_reason(long_name).contains("El nombre"));

    assert_eq!(candidate(&scan, "justo.md").status, CandidateStatus::Ready);

    // Ningún motivo lleva rutas.
    for c in &scan.candidates {
        if let CandidateStatus::Invalid { reason } = &c.status {
            assert!(!reason.contains(env.link.path.as_str()), "{reason}");
            assert!(!reason.contains('/'), "{reason}");
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn files_with_unacceptable_names_are_counted_and_skipped() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let env = Env::new().await;
    env.write("bueno.md", "Instrucciones.");
    env.write("ocu\u{202E}lto.md", "Instrucciones.");
    env.write(&format!("{}.md", "x".repeat(101)), "Instrucciones.");
    // macOS (APFS) no admite nombres que no sean UTF-8: allí este no se crea.
    let raw = env.agents_dir().join(OsStr::from_bytes(b"mal\xFF.md"));
    let non_utf8 = std::fs::write(raw, "Instrucciones.").is_ok();

    let scan = env.scan().await;
    let files: Vec<&str> = scan.candidates.iter().map(|c| c.file.as_str()).collect();
    assert_eq!(files, ["bueno.md"]);
    assert_eq!(scan.skipped_files, 2 + u32::from(non_utf8));
}

#[tokio::test]
async fn duplicate_names_in_the_repository_keep_only_the_first() {
    let env = Env::new().await;
    env.write("a.md", "---\nname: Gemelo\n---\nPrimero.");
    env.write("b.md", "---\nname: gemelo\n---\nSegundo.");
    let scan = env.scan().await;
    assert_eq!(candidate(&scan, "a.md").status, CandidateStatus::Ready);
    assert!(invalid_reason(candidate(&scan, "b.md")).contains("repetido"));

    let all: Vec<&AgentCandidate> = scan.candidates.iter().collect();
    let result = env.import(&all).await;
    assert_eq!(result.created.len(), 1);
    assert_eq!(result.created[0].instructions, "Primero.");
    assert_eq!(result.skipped, [skipped("b.md", ImportSkipReason::Invalid)]);
}

#[tokio::test]
async fn importing_twice_never_duplicates_and_reports_existing_agents() {
    let env = Env::new().await;
    env.write(
        "uno.md",
        "---\nname: Uno\ndescription: Primero\n---\nHaz uno.",
    );
    env.write("dos.md", "---\nname: Dos\n---\nHaz dos.");
    // Ya hay un agente con el nombre de `dos.md`, con otras mayúsculas.
    let existing = create_agent(
        &env.store,
        ACTOR,
        &CreateAgentInput {
            request_id: rid(),
            fields: AgentFields {
                name: "DOS".into(),
                role: "El de siempre".into(),
                provider: String::new(),
                model: String::new(),
                capabilities: Vec::new(),
                avatar: AvatarSpec::DEFAULT_AGENT,
                specialty: String::new(),
                instructions: "Mis instrucciones.".into(),
            },
        },
    )
    .await
    .unwrap();

    let scan = env.scan().await;
    assert_eq!(
        candidate(&scan, "dos.md").status,
        CandidateStatus::Exists {
            agent_id: existing.id.clone()
        }
    );
    let all: Vec<&AgentCandidate> = scan.candidates.iter().collect();
    let first = env.import(&all).await;
    assert_eq!(first.created.len(), 1);
    assert_eq!(first.created[0].name, "Uno");
    assert_eq!(first.skipped, [skipped("dos.md", ImportSkipReason::Exists)]);

    // Otra petición con lo mismo: todo existe ya.
    let second = env.import(&all).await;
    assert!(second.created.is_empty());
    assert_eq!(
        second.skipped,
        [
            skipped("dos.md", ImportSkipReason::Exists),
            skipped("uno.md", ImportSkipReason::Exists)
        ]
    );
    let agents = list_agents(&env.store).await.unwrap();
    assert_eq!(agents.len(), 2);
    // El que ya existía no se tocó.
    assert_eq!(agents[0], existing);

    let scan = env.scan().await;
    assert_eq!(
        candidate(&scan, "uno.md").status,
        CandidateStatus::Exists {
            agent_id: first.created[0].id.clone()
        }
    );
}

#[tokio::test]
async fn a_file_changed_since_the_preview_is_not_imported() {
    let env = Env::new().await;
    env.write("cambia.md", "---\nname: Cambia\n---\nVersión revisada.");
    env.write("se-va.md", "---\nname: Se va\n---\nEstaba.");
    env.write("queda.md", "---\nname: Queda\n---\nIgual.");
    let scan = env.scan().await;

    env.write(
        "cambia.md",
        "---\nname: Cambia\n---\nVersión que nadie vio.",
    );
    std::fs::remove_file(env.agents_dir().join("se-va.md")).unwrap();
    // Cambiar solo lo que no se importa (otras claves, espacios finales) no es un cambio.
    env.write("queda.md", "---\nname: Queda\ntools: Bash\n---\nIgual.\n\n");

    let all: Vec<&AgentCandidate> = scan.candidates.iter().collect();
    let result = env.import(&all).await;
    assert_eq!(result.created.len(), 1);
    assert_eq!(result.created[0].name, "Queda");
    assert_eq!(
        result.skipped,
        [
            skipped("cambia.md", ImportSkipReason::Changed),
            skipped("se-va.md", ImportSkipReason::Missing)
        ]
    );
}

#[tokio::test]
async fn retrying_the_same_request_returns_the_same_result() {
    let env = Env::new().await;
    env.write("uno.md", "---\nname: Uno\n---\nHaz uno.");
    let scan = env.scan().await;
    let input = env.input(vec![select(&scan.candidates[0])]);
    let first = import_repository_agents(&env.store, &Actor::Human, &input)
        .await
        .unwrap();
    assert_eq!(first.created.len(), 1);

    // Aunque el archivo cambie o desaparezca después, el reintento devuelve lo original.
    std::fs::remove_file(env.agents_dir().join("uno.md")).unwrap();
    let retry = import_repository_agents(&env.store, &Actor::Human, &input)
        .await
        .unwrap();
    assert_eq!(retry, first);
    assert_eq!(list_agents(&env.store).await.unwrap().len(), 1);

    // El mismo `requestId` con otra selección es otra operación.
    let mut other = input.clone();
    other.selections[0].content_hash = "0".repeat(64);
    let error = import_repository_agents(&env.store, &Actor::Human, &other)
        .await
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::IdempotencyConflict);
}

#[tokio::test]
async fn the_import_is_a_copy_later_changes_do_not_reach_the_agent() {
    let env = Env::new().await;
    env.write(
        "copia.md",
        "---\nname: Copia\ndescription: Rol\n---\nOriginal.",
    );
    let scan = env.scan().await;
    let created = env.import(&[&scan.candidates[0]]).await.created;

    env.write(
        "copia.md",
        "---\nname: Copia\ndescription: Otro\n---\nCambiado.",
    );
    let agents = list_agents(&env.store).await.unwrap();
    assert_eq!(agents, created);
    assert_eq!(agents[0].instructions, "Original.");

    // Y es un agente normal: se edita (avatar incluido) como cualquier otro.
    let edited = update_agent(
        &env.store,
        &UpdateAgentInput {
            id: agents[0].id.clone(),
            expected_revision: agents[0].revision,
            fields: AgentFields {
                name: "Copia".into(),
                role: "Editado".into(),
                provider: agents[0].provider.clone(),
                model: String::new(),
                capabilities: Vec::new(),
                avatar: AvatarSpec::DEFAULT_AGENT,
                specialty: String::new(),
                instructions: "A mano.".into(),
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(edited.avatar, AvatarSpec::DEFAULT_AGENT);
}

#[tokio::test]
async fn selections_are_validated() {
    let env = Env::new().await;
    env.write("uno.md", "Haz uno.");
    let one = AgentImportSelection {
        file: "uno.md".into(),
        content_hash: "a".repeat(64),
    };
    let many = (0..=MAX_IMPORT_FILES)
        .map(|n| AgentImportSelection {
            file: format!("{n}.md"),
            content_hash: "a".repeat(64),
        })
        .collect();
    for selections in [Vec::new(), vec![one.clone(), one], many] {
        let error = import_repository_agents(&env.store, &Actor::Human, &env.input(selections))
            .await
            .unwrap_err();
        assert!(
            matches!(
                error,
                CoreError::Validation {
                    field: "selections",
                    ..
                }
            ),
            "{error:?}"
        );
    }
    assert!(list_agents(&env.store).await.unwrap().is_empty());
}

#[tokio::test]
async fn agents_can_neither_scan_nor_import() {
    let env = Env::new().await;
    env.write("uno.md", "Haz uno.");
    let scan = env.scan().await;
    let agent = Actor::Agent {
        agent_id: "a-1".into(),
    };
    let error = env.scan_as(&agent).await.unwrap_err();
    assert_eq!(error.code(), ErrorCode::Forbidden);
    let input = env.input(vec![select(&scan.candidates[0])]);
    let error = import_repository_agents(&env.store, &agent, &input)
        .await
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::Forbidden);
    assert!(list_agents(&env.store).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_repository_must_be_linked_to_that_project() {
    let env = Env::new().await;
    env.write("uno.md", "Haz uno.");
    let scan = env.scan().await;
    let other = project(&env.store, "Otro").await;

    let error = scan_repository_agents(
        &env.store,
        &Actor::Human,
        &ScanRepositoryAgentsInput {
            project_id: other.id.clone(),
            repository_id: env.link.id.clone(),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(error.code(), ErrorCode::NotFound);

    let mut input = env.input(vec![select(&scan.candidates[0])]);
    input.project_id = other.id.clone();
    let error = import_repository_agents(&env.store, &Actor::Human, &input)
        .await
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::NotFound);

    let mut input = env.input(vec![select(&scan.candidates[0])]);
    input.repository_id = "no-existe".into();
    let error = import_repository_agents(&env.store, &Actor::Human, &input)
        .await
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::NotFound);
    assert!(list_agents(&env.store).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_repository_that_is_gone_is_an_error_not_an_empty_list() {
    let env = Env::new().await;
    env.write("uno.md", "Haz uno.");
    std::fs::remove_dir_all(&env.root).unwrap();
    let error = env.scan_as(&Actor::Human).await.unwrap_err();
    assert!(
        matches!(
            error,
            CoreError::Validation {
                field: "repositoryId",
                ..
            }
        ),
        "{error:?}"
    );
    assert!(!error.to_string().contains(env.link.path.as_str()));
}

#[tokio::test]
async fn codex_configuration_is_only_detected() {
    let env = Env::new().await;
    env.write("uno.md", "Haz uno.");
    std::fs::create_dir_all(env.root.join(".codex")).unwrap();
    std::fs::write(
        env.root.join(".codex").join("config.toml"),
        "marcador-de-codex = true\n",
    )
    .unwrap();
    let scan = env.scan().await;
    assert!(scan.codex_config);
    assert_eq!(scan.candidates.len(), 1);
    assert!(
        !serde_json::to_string(&scan)
            .unwrap()
            .contains("marcador-de-codex")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_codex_entry_of_any_kind_is_reported_without_agents() {
    let env = Env::new().await;
    std::os::unix::fs::symlink(env.workspace.path().join("nada"), env.root.join(".codex")).unwrap();
    let scan = env.scan().await;
    assert!(scan.codex_config);
    assert!(scan.candidates.is_empty());
}
