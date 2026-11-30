//! Participantes de un intento (HU-030): el coordinador (la sesión ACP) y los subagentes que
//! lanza, con su estado y su actividad actual.
//!
//! El cliente ACP los calcula (`acp::participants`) y el escritor del registro guarda la
//! última foto en `<data_dir>/runs/<id>/participants.json` (0600, sustituida de forma atómica),
//! junto a la salida: se borra con ella y nunca va a SQLite. La foto es lo que el agente
//! **reporta**, no algo observado: tipos, descripciones y actividad son datos no confiables y
//! se muestran como texto plano. Al leerla se vuelve a acotar todo (tamaño, número de
//! participantes, longitud y limpieza de los textos), porque el archivo vive en disco.

use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::acp::normalize::single_line;

/// Archivo de la foto dentro de la carpeta de salida del intento.
pub const PARTICIPANTS_FILE: &str = "participants.json";
/// Subagentes que se distinguen como mucho por intento; la actividad de los demás se atribuye
/// al coordinador y la foto lo indica (`overflow`).
pub const MAX_SUBAGENTS: usize = 16;
/// Caracteres máximos de la línea de actividad y de la descripción de un subagente.
pub const MAX_ACTIVITY_CHARS: usize = 160;
/// Caracteres máximos del tipo que declara un subagente.
pub const MAX_TYPE_CHARS: usize = 64;
/// Versión del formato de la foto.
pub const ROSTER_VERSION: u32 = 1;

const TMP_FILE: &str = "participants.json.tmp";
/// Lo que se lee como mucho del archivo (una foto válida ocupa mucho menos).
const MAX_ROSTER_BYTES: u64 = 64 * 1024;

/// Estado de un participante según lo que reporta el agente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantState {
    Working,
    /// Tiene una petición de permiso sin responder.
    WaitingPermission,
    Finished,
}

/// De dónde sale la línea de actividad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    /// Título de la herramienta en curso.
    Tool,
    /// Primera línea del mensaje en curso.
    Message,
    /// El agente informó de que razona (nunca el contenido).
    Thought,
}

/// Actividad actual: una línea de texto plano.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    #[serde(rename = "k")]
    pub kind: ActivityKind,
    #[serde(rename = "l")]
    pub line: String,
}

/// Un participante. `index` 0 = coordinador; 1..n = subagentes en orden de lanzamiento (el
/// mismo número que el campo `p` de sus líneas de salida).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    #[serde(rename = "p")]
    pub index: u32,
    /// Tipo que declara el subagente (`subagent_type`); `None` en el coordinador o si no lo
    /// declaró con un nombre válido.
    #[serde(rename = "type", default)]
    pub declared_type: Option<String>,
    /// Descripción del encargo que declara quien lo lanza.
    #[serde(default)]
    pub description: Option<String>,
    pub state: ParticipantState,
    #[serde(default)]
    pub activity: Option<Activity>,
    /// Horas del reloj del sistema, informativas.
    #[serde(rename = "startedMs")]
    pub started_ms: i64,
    #[serde(rename = "endedMs", default)]
    pub ended_ms: Option<i64>,
}

/// Foto de los participantes de un intento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roster {
    pub v: u32,
    pub participants: Vec<Participant>,
    /// Se lanzaron más subagentes de los que se distinguen ([`MAX_SUBAGENTS`]).
    #[serde(default)]
    pub overflow: bool,
}

/// Sustituye la foto de `dir` (que debe existir) por `bytes`: archivo temporal 0600 nuevo y
/// renombrado, para que quien lee nunca vea una foto a medias.
pub(crate) fn write(dir: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = dir.join(TMP_FILE);
    match std::fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(bytes)?;
    file.flush()?;
    drop(file);
    std::fs::rename(&tmp, dir.join(PARTICIPANTS_FILE))
}

/// Lee la foto de `dir`. `None` si no hay (intento sin sesión ACP, salida ya limpiada) o si no
/// es un archivo normal o no se entiende. Todo texto se vuelve a limpiar y recortar.
pub fn read(dir: &Path) -> io::Result<Option<Roster>> {
    let path = dir.join(PARTICIPANTS_FILE);
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() || metadata.len() > MAX_ROSTER_BYTES {
        return Ok(None);
    }
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    // Lo abierto debe seguir siendo un archivo normal (pudo cambiar entre mirar y abrir).
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(MAX_ROSTER_BYTES).read_to_end(&mut bytes)?;
    let Ok(roster) = serde_json::from_slice::<Roster>(&bytes) else {
        return Ok(None);
    };
    if roster.v != ROSTER_VERSION {
        return Ok(None);
    }
    Ok(Some(sanitized(roster)))
}

/// Acota una foto leída del disco: un coordinador (índice 0) y como mucho [`MAX_SUBAGENTS`]
/// subagentes con índices distintos; textos de una línea y recortados.
fn sanitized(roster: Roster) -> Roster {
    let mut seen = std::collections::HashSet::new();
    let mut participants: Vec<Participant> = roster
        .participants
        .into_iter()
        .filter(|p| p.index as usize <= MAX_SUBAGENTS && seen.insert(p.index))
        .map(|mut p| {
            p.declared_type = p.declared_type.as_deref().and_then(type_name);
            p.description = p
                .description
                .map(|d| single_line(&d, MAX_ACTIVITY_CHARS))
                .filter(|d| !d.is_empty());
            p.activity = p
                .activity
                .map(|a| Activity {
                    kind: a.kind,
                    line: single_line(&a.line, MAX_ACTIVITY_CHARS),
                })
                .filter(|a| !a.line.is_empty());
            p
        })
        .collect();
    participants.sort_by_key(|p| p.index);
    Roster {
        v: ROSTER_VERSION,
        participants,
        overflow: roster.overflow,
    }
}

/// Tipo de subagente válido: ASCII visible sin comillas ni barras, como mucho
/// [`MAX_TYPE_CHARS`]. Lo demás se descarta (es un dato del agente).
pub(crate) fn type_name(name: &str) -> Option<String> {
    let valid = !name.is_empty()
        && name.len() <= MAX_TYPE_CHARS
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'));
    valid.then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn participant(index: u32) -> Participant {
        Participant {
            index,
            declared_type: None,
            description: None,
            state: ParticipantState::Working,
            activity: None,
            started_ms: 1,
            ended_ms: None,
        }
    }

    #[test]
    fn writes_atomically_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()).unwrap(), None);
        let roster = Roster {
            v: ROSTER_VERSION,
            participants: vec![participant(0), participant(1)],
            overflow: false,
        };
        // Un temporal que quedara de una escritura interrumpida no estorba.
        std::fs::write(dir.path().join(TMP_FILE), b"a medias").unwrap();
        write(dir.path(), &serde_json::to_vec(&roster).unwrap()).unwrap();
        assert_eq!(read(dir.path()).unwrap(), Some(roster));
        assert!(!dir.path().join(TMP_FILE).exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(PARTICIPANTS_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_roster_from_disk_is_bounded_and_cleaned() {
        let dir = tempfile::tempdir().unwrap();
        let mut odd = participant(1);
        odd.declared_type = Some("tipo con espacios".into());
        odd.description = Some(format!("uno\ndos\u{202E}{}", "x".repeat(500)));
        odd.activity = Some(Activity {
            kind: ActivityKind::Tool,
            line: " \u{200B} ".into(),
        });
        let mut participants = vec![odd, participant(0), participant(1), participant(99)];
        participants.extend((2..40).map(participant));
        let raw = serde_json::to_vec(&Roster {
            v: ROSTER_VERSION,
            participants,
            overflow: true,
        })
        .unwrap();
        std::fs::write(dir.path().join(PARTICIPANTS_FILE), raw).unwrap();
        let roster = read(dir.path()).unwrap().unwrap();
        assert_eq!(roster.participants.len(), MAX_SUBAGENTS + 1);
        assert_eq!(roster.participants[0].index, 0);
        let odd = &roster.participants[1];
        assert_eq!(odd.declared_type, None);
        let description = odd.description.as_deref().unwrap();
        assert!(description.starts_with("uno dos x"), "{description}");
        assert_eq!(description.chars().count(), MAX_ACTIVITY_CHARS + 1);
        assert_eq!(odd.activity, None);
        assert!(roster.overflow);
    }

    #[test]
    fn unreadable_rosters_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PARTICIPANTS_FILE);
        std::fs::write(&path, b"{no es json").unwrap();
        assert_eq!(read(dir.path()).unwrap(), None);
        std::fs::write(&path, br#"{"v":2,"participants":[]}"#).unwrap();
        assert_eq!(read(dir.path()).unwrap(), None);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert_eq!(read(dir.path()).unwrap(), None);
    }
}
