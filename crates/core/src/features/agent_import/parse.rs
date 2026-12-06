//! Formato de un agente de Claude Code: cabecera YAML entre `---` y `---` al principio y,
//! después, el cuerpo Markdown. Lector propio y mínimo (sin dependencia de YAML): de la cabecera
//! solo se leen las claves de primer nivel `name` y `description`; todo lo demás se ignora.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParsedAgentFile {
    /// `name` de la cabecera, si lo hay y no está vacío.
    pub name: Option<String>,
    /// `description` de la cabecera tal cual (puede tener varias líneas); vacía si no hay.
    pub description: String,
    /// Texto tras la cabecera (o todo el archivo si no hay cabecera).
    pub body: String,
}

pub(super) fn parse_agent_file(raw: &str) -> ParsedAgentFile {
    let text = raw.replace("\r\n", "\n");
    // Una marca de orden de bytes inicial no es contenido.
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    let Some((header, body)) = split_header(text) else {
        return ParsedAgentFile {
            name: None,
            description: String::new(),
            body: text.to_owned(),
        };
    };
    let mut name = None;
    let mut description = None;
    let lines: Vec<&str> = header.lines().collect();
    let mut at = 0;
    while let Some(line) = lines.get(at) {
        at += 1;
        let Some((key, value)) = top_level_entry(line) else {
            continue;
        };
        let slot = match key {
            "name" => &mut name,
            "description" => &mut description,
            _ => continue,
        };
        // Líneas sangradas (o vacías) que siguen: continuación del valor.
        let start = at;
        while lines.get(at).is_some_and(|next| is_continuation(next)) {
            at += 1;
        }
        let continuation = lines.get(start..at).unwrap_or_default();
        // Una clave repetida no sustituye a la primera.
        if slot.is_none() {
            *slot = Some(scalar(value, continuation));
        }
    }
    ParsedAgentFile {
        name: name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()),
        description: description.unwrap_or_default(),
        body: body.to_owned(),
    }
}

/// Separa cabecera y cuerpo si el texto empieza por una línea `---` y hay otra que la cierra.
fn split_header(text: &str) -> Option<(&str, &str)> {
    let (first, rest) = text.split_once('\n')?;
    if first.trim_end() != "---" {
        return None;
    }
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((rest.get(..offset)?, rest.get(offset + line.len()..)?));
        }
        offset += line.len();
    }
    None
}

/// `clave: valor` sin sangría (primer nivel). Comentarios y líneas sangradas no lo son.
fn top_level_entry(line: &str) -> Option<(&str, &str)> {
    if line.starts_with([' ', '\t', '#', '-']) {
        return None;
    }
    let (key, value) = line.split_once(':')?;
    // En YAML el separador es «: » (o fin de línea): `a:b` no es una clave.
    if !(value.is_empty() || value.starts_with([' ', '\t'])) {
        return None;
    }
    Some((key.trim(), value.trim()))
}

fn is_continuation(line: &str) -> bool {
    line.trim().is_empty() || line.starts_with([' ', '\t'])
}

fn scalar(value: &str, continuation: &[&str]) -> String {
    match value.chars().next() {
        Some(style @ ('|' | '>')) if is_block_header(value) => block(style, continuation),
        Some('"') => double_quoted(value)
            .unwrap_or_else(|| plain(value, continuation))
            .trim()
            .to_owned(),
        Some('\'') => single_quoted(value)
            .unwrap_or_else(|| plain(value, continuation))
            .trim()
            .to_owned(),
        _ => plain(value, continuation),
    }
}

/// `|`, `>` con indicadores opcionales (`-`, `+`, dígito) y, como mucho, un comentario.
fn is_block_header(value: &str) -> bool {
    let rest = value.get(1..).unwrap_or_default();
    let indicators = rest.split(" #").next().unwrap_or_default().trim();
    indicators
        .chars()
        .all(|c| matches!(c, '-' | '+') || c.is_ascii_digit())
}

/// Bloque literal (`|`: líneas unidas con `\n`) o plegado (`>`: unidas con un espacio; una línea
/// vacía es un salto). Se quita la sangría de la primera línea con texto.
fn block(style: char, lines: &[&str]) -> String {
    let indent = lines
        .iter()
        .find(|line| !line.trim().is_empty())
        .map_or(0, |line| line.len() - line.trim_start().len());
    let stripped = lines.iter().map(|line| {
        if line.trim().is_empty() {
            ""
        } else {
            line.get(indent..).unwrap_or_else(|| line.trim_start())
        }
    });
    let mut out = String::new();
    for line in stripped {
        if !out.is_empty() {
            if style != '>' || line.is_empty() {
                out.push('\n');
            } else if !out.ends_with('\n') {
                out.push(' ');
            }
        }
        out.push_str(if style == '>' { line.trim_end() } else { line });
    }
    out.trim().to_owned()
}

/// Valor sin comillas: hasta un comentario ` #`, más las líneas de continuación unidas con un
/// espacio.
fn plain(value: &str, continuation: &[&str]) -> String {
    let mut parts = vec![strip_comment(value)];
    parts.extend(continuation.iter().map(|line| strip_comment(line.trim())));
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn strip_comment(value: &str) -> &str {
    if value.starts_with('#') {
        return "";
    }
    value
        .find(" #")
        .and_then(|at| value.get(..at))
        .unwrap_or(value)
        .trim()
}

/// `"…"` en una línea, con los escapes habituales. `None` si no se cierra en la misma línea.
fn double_quoted(value: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = value.strip_prefix('"')?.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return trailing_is_comment(chars.as_str()).then_some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

/// `'…'` en una línea; `''` es una comilla. `None` si no se cierra en la misma línea.
fn single_quoted(value: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = value.strip_prefix('\'')?.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\'' {
            out.push(c);
        } else if chars.peek() == Some(&'\'') {
            chars.next();
            out.push('\'');
        } else {
            let rest: String = chars.collect();
            return trailing_is_comment(&rest).then_some(out);
        }
    }
    None
}

fn trailing_is_comment(rest: &str) -> bool {
    let rest = rest.trim();
    rest.is_empty() || rest.starts_with('#')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(raw: &str) -> (Option<String>, String, String) {
        let p = parse_agent_file(raw);
        (p.name, p.description, p.body)
    }

    #[test]
    fn reads_name_and_description_and_ignores_other_keys() {
        let (name, description, body) = parsed(
            "---\nname: rust-engineer\ndescription: Núcleo y SQLite  # comentario\n\
             tools: Read, Bash\nmodel: opus\n---\n\nEres el especialista.\n",
        );
        assert_eq!(name.as_deref(), Some("rust-engineer"));
        assert_eq!(description, "Núcleo y SQLite");
        assert_eq!(body, "\nEres el especialista.\n");
    }

    #[test]
    fn reads_quoted_values() {
        let (name, description, _) = parsed(
            "---\nname: \"Con \\\"comillas\\\"\"\ndescription: 'It''s: fine # no comment'\n---\nx",
        );
        assert_eq!(name.as_deref(), Some("Con \"comillas\""));
        assert_eq!(description, "It's: fine # no comment");
    }

    #[test]
    fn reads_block_scalars() {
        let (_, literal, _) =
            parsed("---\ndescription: |\n  Uno\n    dos\n\n  tres\nname: a\n---\ncuerpo");
        assert_eq!(literal, "Uno\n  dos\n\ntres");
        let (name, folded, body) =
            parsed("---\ndescription: >-\n  Uno\n  dos\n\n  tres\nname: b\n---\ncuerpo");
        assert_eq!(folded, "Uno dos\ntres");
        assert_eq!(name.as_deref(), Some("b"));
        assert_eq!(body, "cuerpo");
    }

    #[test]
    fn plain_values_may_continue_on_indented_lines() {
        let (_, description, _) = parsed("---\ndescription: Uno\n  dos\n  tres\n---\n");
        assert_eq!(description, "Uno dos tres");
    }

    #[test]
    fn nested_and_repeated_keys_do_not_replace_top_level_ones() {
        let (name, description, _) = parsed(
            "---\nmeta:\n  name: interior\n  description: interior\nname: fuera\nname: otro\n---\n",
        );
        assert_eq!(name.as_deref(), Some("fuera"));
        assert_eq!(description, "");
    }

    #[test]
    fn without_a_closed_header_everything_is_body() {
        for raw in [
            "Solo texto\n",
            "---\nname: x\nsin cierre\n",
            "--- \n",
            "",
            " ---\nname: x\n---\n",
        ] {
            let (name, description, body) = parsed(raw);
            assert_eq!(name, None, "{raw:?}");
            assert_eq!(description, "", "{raw:?}");
            assert_eq!(body, raw, "{raw:?}");
        }
    }

    #[test]
    fn normalizes_line_endings_and_a_leading_bom() {
        let (name, _, body) = parsed("\u{FEFF}---\r\nname: x\r\n---\r\nuno\r\ndos\r\n");
        assert_eq!(name.as_deref(), Some("x"));
        assert_eq!(body, "uno\ndos\n");
    }

    #[test]
    fn hostile_headers_never_panic() {
        for raw in [
            "---\n---\n",
            "---\nname:\n---\n",
            "---\nname: \"sin cierre\n---\n",
            "---\nname: 'sin cierre\n---\n",
            "---\nname: |\n---\n",
            "---\nname: >\n\n\n---\n",
            "---\n: valor\n---\n",
            "---\nname: \"\\\n---\n",
            "---\ndescription: |\n\tñ\n ñ\n---\n",
        ] {
            let _ = parse_agent_file(raw);
        }
        let (name, _, _) = parsed("---\nname: \"sin cierre\n---\n");
        assert_eq!(name.as_deref(), Some("\"sin cierre"));
    }
}
