//! De un archivo leído a un candidato para el Equipo: mapeo de campos, validación (las reglas
//! del Equipo y, además, nombre y descripción sin formato invisible ni secretos) y saneado de lo
//! que se devuelve a la UI cuando no es válido.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ts_rs::TS;

use super::disk::{AgentFile, FileContent};
use super::parse::parse_agent_file;
use crate::error::CoreError;
use crate::features::team::{
    AgentFields, AvatarSpec, MAX_AGENT_INSTRUCTIONS_CHARS, MAX_AGENT_ROLE_CHARS, ValidFields,
    validate_agent_fields,
};
use crate::platform::text::{contains_secret_like, has_invisible_formatting};

/// Proveedor (texto informativo) de los agentes importados de `.claude/agents`.
pub const IMPORTED_AGENT_PROVIDER: &str = "Claude Code";
const MAX_DESCRIPTION_CHARS: usize = 1_000;
const MAX_SHOWN_NAME_CHARS: usize = 100;
const HASH_DOMAIN: &str = "kanbania.agent-import.v1";

/// Estado de un candidato en el momento del escaneo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "kind")]
#[ts(export)]
pub enum CandidateStatus {
    /// Pasa las validaciones del Equipo y no hay ningún agente con ese nombre.
    Ready,
    /// Ya hay un agente con ese nombre (sin distinguir mayúsculas): no se importaría.
    Exists {
        #[serde(rename = "agentId")]
        agent_id: String,
    },
    /// No se puede importar. `reason` es un mensaje del núcleo (sin rutas ni contenido).
    Invalid { reason: String },
}

/// Agente definido en un archivo del repositorio, tal como quedaría en el Equipo. Todo el texto
/// es dato no confiable del repositorio: la UI lo muestra como texto plano.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgentCandidate {
    /// Solo el nombre del archivo (p. ej. `revisor.md`), nunca una ruta.
    pub file: String,
    pub name: String,
    /// La descripción en una línea, recortada a lo que admite el rol.
    pub role: String,
    pub role_truncated: bool,
    /// Descripción completa en una línea (recortada a 1 000 caracteres); solo para la vista
    /// previa: no se importa.
    pub description: String,
    pub instructions: String,
    /// Avatar estable generado a partir del nombre.
    pub avatar: AvatarSpec,
    /// SHA-256 (hex) de los campos que se importarían. Importar exige el mismo valor: nunca se
    /// importa algo distinto de lo que se vio.
    pub content_hash: String,
    pub status: CandidateStatus,
}

/// Candidato con sus campos ya validados si se puede importar.
pub(super) struct Built {
    pub candidate: AgentCandidate,
    pub valid: Option<ValidFields>,
}

/// Construye los candidatos en el orden de los archivos. Dos archivos con el mismo nombre de
/// agente: el segundo no es válido.
pub(super) fn build_candidates(files: Vec<AgentFile>) -> Vec<Built> {
    let mut seen = HashSet::new();
    files
        .into_iter()
        .map(|file| {
            let mut built = build(file);
            if let Some(valid) = &built.valid
                && !seen.insert(valid.name_key().to_owned())
            {
                built.valid = None;
                built.candidate.status = CandidateStatus::Invalid {
                    reason: "Nombre repetido en el repositorio: otro archivo define un agente \
                             con el mismo nombre."
                        .into(),
                };
            }
            built
        })
        .collect()
}

fn build(file: AgentFile) -> Built {
    let stem = file.file.strip_suffix(".md").unwrap_or(&file.file).trim();
    let unreadable = match &file.content {
        FileContent::Text(_) => None,
        FileContent::TooLarge => Some("El archivo es demasiado grande (más de 64 KiB)."),
        FileContent::NotUtf8 => Some("El archivo no es texto UTF-8 válido."),
        FileContent::Unreadable => Some("No se pudo leer el archivo."),
    };
    let text = match &file.content {
        FileContent::Text(text) => text.as_str(),
        _ => "",
    };
    let parsed = parse_agent_file(text);
    // Espacios repetidos o de otro tipo (de no separación, ideográfico…) → un espacio: un
    // nombre que solo se distingue por ellos se vería igual que el de otro agente.
    let name = one_line(&parsed.name.unwrap_or_else(|| stem.to_owned()));
    let description = one_line(&parsed.description);
    let (role, role_truncated) = truncate(&description, MAX_AGENT_ROLE_CHARS);
    let instructions = collapse_blank_lines(parsed.body.trim());
    let avatar = AvatarSpec::from_seed(&name);
    let content_hash = content_hash(&name, &role, &instructions);

    let checked = match unreadable {
        Some(reason) => Err(reason.to_owned()),
        None => check(&name, &role, &description, &instructions, avatar),
    };
    match checked {
        Ok(valid) => Built {
            candidate: AgentCandidate {
                file: file.file,
                name,
                role,
                role_truncated,
                description: truncate(&description, MAX_DESCRIPTION_CHARS).0,
                instructions,
                avatar,
                content_hash,
                status: CandidateStatus::Ready,
            },
            valid: Some(valid),
        },
        Err(reason) => {
            // Lo que no pasó las validaciones vuelve saneado: sin controles ni formato
            // invisible, recortado, y vacío si contiene algo con forma de secreto.
            let description = sanitize(&description, false);
            let (role, role_truncated) = truncate(&description, MAX_AGENT_ROLE_CHARS);
            Built {
                candidate: AgentCandidate {
                    file: file.file,
                    name: truncate(&sanitize(&name, false), MAX_SHOWN_NAME_CHARS).0,
                    role,
                    role_truncated,
                    description: truncate(&description, MAX_DESCRIPTION_CHARS).0,
                    instructions: truncate(
                        &sanitize(&instructions, true),
                        MAX_AGENT_INSTRUCTIONS_CHARS,
                    )
                    .0,
                    avatar,
                    content_hash,
                    status: CandidateStatus::Invalid { reason },
                },
                valid: None,
            }
        }
    }
}

/// Validaciones del Equipo más las propias de la importación. El motivo es siempre un mensaje
/// del núcleo.
fn check(
    name: &str,
    role: &str,
    description: &str,
    instructions: &str,
    avatar: AvatarSpec,
) -> Result<ValidFields, String> {
    let chars = instructions.chars().count();
    if chars > MAX_AGENT_INSTRUCTIONS_CHARS {
        return Err(format!(
            "Las instrucciones tienen {chars} caracteres; el Equipo admite como máximo 4 000."
        ));
    }
    // La descripción se comprueba entera: recortada al rol, un secreto partido no se detectaría.
    for (label, text) in [("El nombre", name), ("La descripción", description)] {
        if text.chars().any(char::is_control) {
            return Err(format!("{label} contiene caracteres de control."));
        }
        if has_invisible_formatting(text) || text.chars().any(is_blank_filler) {
            return Err(format!(
                "{label} contiene caracteres de formato invisibles."
            ));
        }
        if contains_secret_like(text) {
            return Err(format!(
                "{label} contiene algo con forma de secreto (token, clave de API o clave \
                 privada)."
            ));
        }
    }
    let fields = AgentFields {
        name: name.to_owned(),
        role: role.to_owned(),
        provider: IMPORTED_AGENT_PROVIDER.to_owned(),
        model: String::new(),
        capabilities: Vec::new(),
        avatar,
        specialty: String::new(),
        instructions: instructions.to_owned(),
    };
    validate_agent_fields(&fields).map_err(|error| match error {
        CoreError::Validation { reason, .. } => reason,
        _ => "No cumple las reglas de un agente del Equipo.".to_owned(),
    })
}

/// Caracteres que se pintan en blanco sin ser espacios (rellenos de hangul, braille vacío): con
/// ellos un nombre se vería igual que otro.
fn is_blank_filler(c: char) -> bool {
    matches!(
        c,
        '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}' | '\u{2800}'
    )
}

/// Varias líneas en blanco seguidas → una: el relleno no puede empujar texto fuera de la parte
/// visible de la vista previa. Se aplica antes de calcular la huella (lo mostrado es lo
/// importado).
fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = false;
    for line in text.lines() {
        let empty = line.trim().is_empty();
        if empty && blank {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        if !empty {
            out.push_str(line);
        }
        blank = empty;
    }
    out
}

/// Saltos y espacios repetidos → un espacio.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Recorta a `max` caracteres (en frontera de carácter), terminando en «…» si recortó.
fn truncate(text: &str, max: usize) -> (String, bool) {
    if text.chars().count() <= max {
        return (text.to_owned(), false);
    }
    let kept: String = text.chars().take(max.saturating_sub(1)).collect();
    (format!("{}…", kept.trim_end()), true)
}

/// Texto que se puede enseñar aunque no sea válido: sin caracteres de control (salvo saltos y
/// tabuladores si `multiline`) ni de formato invisible. Vacío si contiene algo con forma de
/// secreto, antes o después de limpiar (los caracteres invisibles podrían partirlo) y siempre
/// antes de recortar (un recorte también).
fn sanitize(text: &str, multiline: bool) -> String {
    if contains_secret_like(text) {
        return String::new();
    }
    let mut buffer = [0u8; 4];
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_control() || (multiline && matches!(c, '\n' | '\t')))
        .filter(|c| !has_invisible_formatting(c.encode_utf8(&mut buffer)))
        .collect();
    if contains_secret_like(&cleaned) {
        String::new()
    } else {
        cleaned
    }
}

fn content_hash(name: &str, role: &str, instructions: &str) -> String {
    let mut hasher = Sha256::new();
    // Longitud delante de cada parte: dos repartos distintos del mismo texto no coinciden.
    for part in [HASH_DOMAIN, name, role, instructions] {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_respects_characters_and_marks_it() {
        assert_eq!(truncate("corto", 60), ("corto".to_owned(), false));
        let (role, truncated) = truncate(&"ñ".repeat(61), 60);
        assert!(truncated);
        assert_eq!(role.chars().count(), 60);
        assert!(role.ends_with('…'));
        assert!(!truncate(&"ñ".repeat(60), 60).1);
    }

    #[test]
    fn sanitized_text_never_carries_secrets_or_hidden_characters() {
        let secret = format!("sk-{}-{}", "ant", "a1".repeat(15));
        assert_eq!(sanitize(&format!("clave {secret}"), true), "");
        // Partido por un carácter de ancho cero: al limpiarlo quedaría entero.
        let (head, tail) = secret.split_at(10);
        assert_eq!(sanitize(&format!("{head}\u{200B}{tail}"), true), "");
        assert_eq!(sanitize("a\u{202E}b\u{7}c\nd", false), "abcd");
        assert_eq!(sanitize("a\u{202E}b\u{7}c\nd\te", true), "abc\nd\te");
    }

    #[test]
    fn padding_and_lookalike_spacing_are_normalized_or_refused() {
        assert_eq!(collapse_blank_lines("a\n\n\n \n\t\nb\n\nc"), "a\n\nb\n\nc");
        assert_eq!(collapse_blank_lines("a\r\n\r\n\r\nb"), "a\n\nb");
        // Doble espacio, de no separación o ideográfico: el mismo nombre que con uno.
        for spaced in [
            "Rust  Engineer",
            "Rust\u{00A0}Engineer",
            "Rust\u{3000}Engineer",
        ] {
            assert_eq!(one_line(spaced), "Rust Engineer");
        }
        let avatar = AvatarSpec::from_seed("x");
        assert!(check("Rust Engineer", "", "", "", avatar).is_ok());
        for name in ["Rust Engineer\u{3164}", "Rust\u{2800}Engineer", "a\u{7}b"] {
            assert!(check(name, "", "", "", avatar).is_err(), "{name:?}");
        }
        assert!(check("ok", "", "descripción con \u{1B}[31m", "", avatar).is_err());
    }

    #[test]
    fn the_hash_depends_on_each_imported_field() {
        let base = content_hash("a", "b", "c");
        assert_eq!(base, content_hash("a", "b", "c"));
        assert_eq!(base.len(), 64);
        for other in [
            content_hash("a2", "b", "c"),
            content_hash("a", "b2", "c"),
            content_hash("a", "b", "c2"),
            content_hash("ab", "", "c"),
        ] {
            assert_ne!(base, other);
        }
    }
}
