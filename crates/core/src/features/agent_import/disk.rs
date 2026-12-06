//! Lectura de `.claude/agents/*.md` de un repositorio vinculado. Solo lectura, síncrona (se
//! llama desde `spawn_blocking`) y acotada: el repositorio es dato no confiable.
//!
//! - `.claude` y `.claude/agents` deben ser carpetas reales (`symlink_metadata`): un enlace
//!   simbólico no se sigue y cuenta como «sin agentes».
//! - Solo entradas directas que sean archivos normales (ni enlaces, ni FIFOs, ni carpetas) y
//!   terminen en `.md`. El tipo se comprueba antes de abrir: un FIFO bloquearía la lectura.
//! - Límites de entradas examinadas, archivos, bytes por archivo y tiempo total.

use std::io::Read;
use std::path::Path;
use std::time::Instant;

use crate::platform::text::has_invisible_formatting;

/// Archivos de agente que se proponen como mucho en un escaneo (ordenados por nombre).
pub const MAX_IMPORT_FILES: usize = 50;
/// Bytes máximos de un archivo de agente; uno mayor no se lee.
pub const MAX_IMPORT_FILE_BYTES: u64 = 64 * 1024;
/// Entradas de `.claude/agents` que se examinan como mucho.
pub const MAX_IMPORT_DIR_ENTRIES: usize = 1_000;
const MAX_FILE_NAME_CHARS: usize = 100;
const EXTENSION: &str = ".md";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FileContent {
    Text(String),
    TooLarge,
    NotUtf8,
    /// Dejó de ser un archivo normal o no se pudo abrir o leer.
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AgentFile {
    /// Nombre del archivo (con `.md`), ya comprobado: UTF-8, corto y sin caracteres ocultos.
    pub file: String,
    pub content: FileContent,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct DiskScan {
    pub files: Vec<AgentFile>,
    /// Había más archivos (o más entradas) de los que se examinan.
    pub truncated: bool,
    /// Entradas `.md` omitidas: nombre no aceptable o no son archivos normales.
    pub skipped_files: u32,
    /// `false` si se agotó el tiempo o no se pudo listar la carpeta: faltan archivos por leer.
    pub complete: bool,
    /// Existe `<raíz>/.codex` (de cualquier tipo). Nunca se lee.
    pub codex_config: bool,
}

/// Lee los archivos de agente de `root` (ruta guardada del repositorio). `None` si la carpeta
/// del repositorio no se puede resolver (movida, sin permiso…).
pub(super) fn scan_disk(root: &Path, deadline: Instant) -> Option<DiskScan> {
    let root = dunce::canonicalize(root).ok()?;
    if !std::fs::metadata(&root).ok()?.is_dir() {
        return None;
    }
    let mut scan = DiskScan {
        complete: true,
        codex_config: std::fs::symlink_metadata(root.join(".codex")).is_ok(),
        ..DiskScan::default()
    };
    let claude = root.join(".claude");
    let agents = claude.join("agents");
    if !is_real_dir(&claude) || !is_real_dir(&agents) {
        return Some(scan);
    }
    let Ok(entries) = std::fs::read_dir(&agents) else {
        scan.complete = false;
        return Some(scan);
    };

    let mut names = Vec::new();
    for (examined, entry) in entries.enumerate() {
        if examined >= MAX_IMPORT_DIR_ENTRIES {
            scan.truncated = true;
            break;
        }
        if Instant::now() >= deadline {
            scan.complete = false;
            break;
        }
        let Ok(entry) = entry else {
            scan.complete = false;
            continue;
        };
        let raw_name = entry.file_name();
        let Some(name) = raw_name.to_str() else {
            // Sin UTF-8 no se sabe si es `.md`: se compara en bytes para contarlo o no.
            if raw_name.as_encoded_bytes().ends_with(EXTENSION.as_bytes()) {
                scan.skipped_files += 1;
            }
            continue;
        };
        if !name.ends_with(EXTENSION) {
            continue;
        }
        if !acceptable_name(name) || !is_regular_file(&agents.join(name)) {
            scan.skipped_files += 1;
            continue;
        }
        names.push(name.to_owned());
    }
    names.sort_unstable();
    if names.len() > MAX_IMPORT_FILES {
        names.truncate(MAX_IMPORT_FILES);
        scan.truncated = true;
    }

    for name in names {
        if Instant::now() >= deadline {
            scan.complete = false;
            break;
        }
        let content = read_agent_file(&agents.join(&name));
        scan.files.push(AgentFile {
            file: name,
            content,
        });
    }
    Some(scan)
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

fn is_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

fn acceptable_name(name: &str) -> bool {
    name.chars().count() <= MAX_FILE_NAME_CHARS
        && !name.chars().any(char::is_control)
        && !has_invisible_formatting(name)
}

/// Lee un archivo de agente. El tipo y el tamaño se vuelven a mirar justo antes de abrir (entre
/// listar y leer pudo cambiar), y la lectura se corta en el límite aunque el archivo crezca.
fn read_agent_file(path: &Path) -> FileContent {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return FileContent::Unreadable;
    };
    if !metadata.file_type().is_file() {
        return FileContent::Unreadable;
    }
    if metadata.len() > MAX_IMPORT_FILE_BYTES {
        return FileContent::TooLarge;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return FileContent::Unreadable;
    };
    // Lo abierto debe seguir siendo un archivo normal (pudo sustituirse entre mirar y abrir).
    let Ok(opened) = file.metadata() else {
        return FileContent::Unreadable;
    };
    if !opened.is_file() || !same_file(&metadata, &opened) {
        return FileContent::Unreadable;
    }
    let mut bytes = Vec::new();
    if file
        .take(MAX_IMPORT_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return FileContent::Unreadable;
    }
    if bytes.len() as u64 > MAX_IMPORT_FILE_BYTES {
        return FileContent::TooLarge;
    }
    String::from_utf8(bytes).map_or(FileContent::NotUtf8, FileContent::Text)
}

/// Lo abierto es lo que se miró antes de abrir: un enlace plantado entre medias apuntaría a otro
/// archivo. En Windows no se puede comparar sin abrir de otro modo (no se comprueba).
#[cfg(unix)]
fn same_file(before: &std::fs::Metadata, opened: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    before.dev() == opened.dev() && before.ino() == opened.ino()
}

#[cfg(not(unix))]
fn same_file(_before: &std::fs::Metadata, _opened: &std::fs::Metadata) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".claude/agents")).unwrap();
        dir
    }

    #[test]
    fn an_expired_deadline_reads_nothing_and_says_so() {
        let dir = repo();
        std::fs::write(dir.path().join(".claude/agents/a.md"), "hola").unwrap();
        let scan = scan_disk(dir.path(), Instant::now()).unwrap();
        assert!(!scan.complete);
        assert!(scan.files.is_empty());

        let scan = scan_disk(dir.path(), Instant::now() + Duration::from_secs(30)).unwrap();
        assert!(scan.complete);
        assert_eq!(scan.files.len(), 1);
    }

    #[test]
    fn a_missing_repository_is_not_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        assert!(scan_disk(&dir.path().join("no-existe"), deadline).is_none());
        let empty = scan_disk(dir.path(), deadline).unwrap();
        assert!(empty.complete && empty.files.is_empty() && !empty.codex_config);
    }

    #[test]
    fn file_names_are_checked_before_anything_is_read() {
        assert!(acceptable_name("rust-engineer.md"));
        assert!(!acceptable_name("a\u{202E}b.md"));
        assert!(!acceptable_name("a\nb.md"));
        assert!(!acceptable_name(&format!("{}.md", "a".repeat(100))));
    }
}
