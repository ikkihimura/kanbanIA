//! Salida de un proceso en JSONL acotado y rotado (nunca en SQLite ni acumulada en memoria).
//!
//! Cada línea es un objeto `{"t":ms,"s":"out"|"err"|"sys"|"agent"|"user","l":"texto"}` (+ `"cut":true`
//! si se cortó). `user` (HU-048) es una indicación de la persona entregada al agente, con su
//! número en `"n"`; el texto completo vive en la base (`run_instructions`) y aquí va recortado a
//! lo que cabe en una línea. `sys` son mensajes del propio runner (p. ej. el detalle de un error de Git),
//! nunca del proceso. `agent` (HU-019) es lo que un agente **reporta** vía ACP, ya normalizado
//! por el runner, con su tipo en `"k"` (`message`, `thought`, `tool`, `plan`, `usage`,
//! `permission`); `out`/`err` son lo observado en stdout/stderr. Archivos `output-<n>.jsonl` con `n` creciente desde 1: se rota al superar
//! [`MAX_FILE_BYTES`] y se conservan como mucho [`MAX_FILES`] (los más viejos se borran, y lo
//! borrado se cuenta en [`OutputStats`]).
//!
//! El texto del proceso es dato no confiable: se guarda tal cual (como texto JSON escapado) y
//! la UI debe mostrarlo como texto plano, nunca como HTML. La única excepción son los mensajes
//! del agente en su conversación (HU-033), que pasan por el Markdown seguro de la app
//! (`MarkdownPreview`: sin HTML, sin enlaces navegables ni imágenes).

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Bytes máximos de texto por línea; el resto se descarta y la línea se marca `cut`.
pub const MAX_LINE_BYTES: usize = 4 * 1024;
/// Tamaño a partir del cual se abre un archivo nuevo.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Archivos que se conservan como mucho (≈ 4 MiB de salida por intento).
pub const MAX_FILES: usize = 4;
/// Líneas máximas que devuelve [`read_tail`].
pub const MAX_TAIL_LINES: usize = 500;

const FILE_PREFIX: &str = "output-";
const FILE_SUFFIX: &str = ".jsonl";
/// Lo que se lee como mucho de un archivo al buscar la cola (holgura sobre `MAX_FILE_BYTES`:
/// un archivo puede pasarse en un registro).
const MAX_TAIL_READ: u64 = 2 * MAX_FILE_BYTES;

/// Origen de una línea.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stream {
    #[serde(rename = "out")]
    Stdout,
    #[serde(rename = "err")]
    Stderr,
    /// Mensaje del runner (no del proceso).
    #[serde(rename = "sys")]
    System,
    /// Reportado por el agente vía ACP y normalizado por el runner (HU-019).
    #[serde(rename = "agent")]
    Agent,
    /// Indicación de la persona entregada al agente (HU-048). No es dato del agente.
    #[serde(rename = "user")]
    User,
}

/// Tipo de una línea `agent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    /// Texto de un mensaje del agente.
    Message,
    /// «Pensando…» con la longitud, sin el contenido.
    Thought,
    /// Herramienta: título, tipo y estado (sin entrada ni contenido).
    Tool,
    /// Plan: entradas con su estado.
    Plan,
    /// Uso de contexto y coste tal como los informa el agente.
    Usage,
    /// Permiso pedido y la respuesta de la app.
    Permission,
}

/// Una línea guardada.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputLine {
    /// Hora de recepción, ms Unix (reloj del sistema: es informativa, ninguna regla depende de
    /// ella).
    #[serde(rename = "t")]
    pub time_ms: i64,
    #[serde(rename = "s")]
    pub stream: Stream,
    #[serde(rename = "l")]
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    /// Tipo de una línea `agent` (en las demás, ausente).
    #[serde(rename = "k", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<AgentKind>,
    /// Subagente que produjo una línea `agent` (HU-030; índice ≥ 1 de la foto de
    /// participantes). Ausente = el coordinador, también en las salidas anteriores a HU-030.
    #[serde(rename = "p", default, skip_serializing_if = "Option::is_none")]
    pub participant: Option<u32>,
    /// Número de la indicación de una línea `user` (HU-048); ausente en las demás.
    #[serde(rename = "n", default, skip_serializing_if = "Option::is_none")]
    pub instruction: Option<i64>,
}

/// Aviso tras guardar una foto nueva de los participantes (HU-030). Lo llama el hilo que
/// escribe el registro: debe ser breve y no bloquear.
#[derive(Clone)]
pub struct ParticipantsHook(pub std::sync::Arc<dyn Fn() + Send + Sync>);

impl std::fmt::Debug for ParticipantsHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ParticipantsHook")
    }
}

/// Recuento de lo escrito y lo descartado.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct OutputStats {
    /// Líneas escritas.
    pub lines: u64,
    /// Líneas cortadas a [`MAX_LINE_BYTES`].
    pub cut_lines: u64,
    /// Bytes descartados al cortar líneas (en texto no UTF-8, sobre el texto ya convertido).
    pub cut_bytes: u64,
    /// Archivos viejos borrados por la rotación.
    pub dropped_files: u64,
    /// Bytes de esos archivos.
    pub dropped_bytes: u64,
    /// Líneas perdidas por errores de escritura (disco lleno…). El proceso no se detiene.
    pub lost_lines: u64,
}

/// Escritor del JSONL de un intento. Síncrono: el proceso lo usa desde un hilo bloqueante.
#[derive(Debug)]
pub struct OutputLog {
    dir: PathBuf,
    /// Archivos en disco, del más viejo al más nuevo: (índice, tamaño).
    files: VecDeque<(u64, u64)>,
    current: Option<BufWriter<File>>,
    stats: OutputStats,
    participants_hook: Option<ParticipantsHook>,
    /// Ya se anotó que la foto de participantes no se pudo guardar.
    participants_failed: bool,
    /// Secretos que nunca se escriben (HU-039): se sustituyen por `[oculto]` en toda línea y en
    /// la foto de participantes.
    scrub: Scrub,
}

/// Valores secretos que el registro sustituye; `Debug` no los muestra.
#[derive(Default)]
struct Scrub(Vec<zeroize::Zeroizing<String>>);

impl std::fmt::Debug for Scrub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Scrub({} valores)", self.0.len())
    }
}

impl Scrub {
    /// Valores literales y, además, todo lo que tenga forma de clave de Anthropic
    /// ([`mask_anthropic_keys`]).
    fn apply<'a>(&self, text: std::borrow::Cow<'a, str>) -> std::borrow::Cow<'a, str> {
        let mut text = text;
        for secret in &self.0 {
            if text.contains(secret.as_str()) {
                text =
                    std::borrow::Cow::Owned(text.replace(secret.as_str(), crate::redact::REDACTED));
            }
        }
        mask_anthropic_keys(text)
    }
}

/// Prefijo de las claves de API de Anthropic.
const ANTHROPIC_KEY_PREFIX: &str = "sk-ant-";
/// Caracteres tras el prefijo a partir de los que se tapa (un trozo cortado de una clave, o la
/// de otra cuenta, también).
const MIN_MASKED_KEY_CHARS: usize = 4;

fn is_key_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// HU-039: sustituye por `[oculto]` todo `sk-ant-[A-Za-z0-9_-]{4,}` (el prefijo y todos los
/// caracteres de clave que lo siguen), en cualquier flujo de la salida y en la foto de
/// participantes. Sin coincidencias devuelve el texto sin copiarlo.
pub(crate) fn mask_anthropic_keys(text: std::borrow::Cow<'_, str>) -> std::borrow::Cow<'_, str> {
    if !text.contains(ANTHROPIC_KEY_PREFIX) {
        return text;
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    let mut copied = 0;
    let mut search = 0;
    while let Some(found) = text[search..].find(ANTHROPIC_KEY_PREFIX) {
        let start = search + found;
        let body = start + ANTHROPIC_KEY_PREFIX.len();
        let end = body
            + bytes[body..]
                .iter()
                .take_while(|b| is_key_char(**b))
                .count();
        if end - body >= MIN_MASKED_KEY_CHARS {
            out.push_str(&text[copied..start]);
            out.push_str(crate::redact::REDACTED);
            copied = end;
            changed = true;
        }
        search = end;
    }
    if !changed {
        return text;
    }
    out.push_str(&text[copied..]);
    std::borrow::Cow::Owned(out)
}

impl OutputLog {
    /// Abre el registro en `dir` (lo crea si falta). Si ya hay archivos, continúa con el índice
    /// siguiente: nunca sobrescribe.
    pub fn create(dir: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let mut existing = list_files(dir)?;
        existing.sort_unstable();
        let files = existing
            .into_iter()
            .map(|(index, path)| {
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                (index, size)
            })
            .collect();
        let mut log = Self {
            dir: dir.to_path_buf(),
            files,
            current: None,
            stats: OutputStats::default(),
            participants_hook: None,
            participants_failed: false,
            scrub: Scrub::default(),
        };
        log.open_next()?;
        Ok(log)
    }

    pub fn stats(&self) -> OutputStats {
        self.stats
    }

    /// Escribe una línea (sin el salto final). `already_cut` = bytes que quien lee ya descartó
    /// por exceder [`MAX_LINE_BYTES`].
    pub fn write_line(&mut self, stream: Stream, bytes: &[u8], already_cut: u64) {
        self.write_record(stream, None, None, bytes, already_cut);
    }

    /// Línea `agent` con su tipo. El texto es dato no confiable del agente.
    pub fn write_agent(&mut self, kind: AgentKind, text: &str) {
        self.write_record(Stream::Agent, Some(kind), None, text.as_bytes(), 0);
    }

    /// Nunca escribir este valor (HU-039: la clave de API del agente): en cualquier línea y en
    /// la foto de participantes se sustituye por `[oculto]`. Valores de menos de 8 caracteres se
    /// ignoran (taparían texto normal).
    pub fn scrub_secret(&mut self, secret: &str) {
        if secret.len() >= 8 {
            self.scrub
                .0
                .push(zeroize::Zeroizing::new(secret.to_owned()));
        }
    }

    /// Aviso tras cada foto nueva de los participantes.
    pub fn on_participants(&mut self, hook: ParticipantsHook) {
        self.participants_hook = Some(hook);
    }

    /// Guarda la foto de los participantes (JSON ya formado por el cliente ACP) junto a la
    /// salida, después de volcar las líneas pendientes, y avisa. Si no se puede escribir, el
    /// intento continúa: se borra la foto anterior (mejor ninguna que una obsoleta) y se anota
    /// una vez en `sys`; la siguiente foto lo vuelve a intentar.
    pub(crate) fn write_participants(&mut self, bytes: &[u8]) {
        let _ = self.flush();
        let scrubbed = match std::str::from_utf8(bytes) {
            Ok(text) => self.scrub.apply(std::borrow::Cow::Borrowed(text)),
            // La foto la forma el cliente en JSON (UTF-8): otra cosa no se guarda.
            Err(_) => std::borrow::Cow::Borrowed(""),
        };
        if !scrubbed.is_empty() && crate::roster::write(&self.dir, scrubbed.as_bytes()).is_ok() {
            if let Some(hook) = &self.participants_hook {
                (hook.0)();
            }
            return;
        }
        let _ = std::fs::remove_file(self.dir.join(crate::roster::PARTICIPANTS_FILE));
        if !self.participants_failed {
            self.participants_failed = true;
            self.write_system(
                "No se pudo guardar la lista de participantes del intento: puede no mostrarse o \
                 quedar atrasada.",
            );
        }
    }

    /// Indicación de la persona entregada al agente (HU-048): una sola línea `user` con su
    /// número (los saltos de línea del texto van escapados en el JSON). Se recorta a
    /// [`MAX_LINE_BYTES`]: el texto completo está en la base.
    pub fn write_user(&mut self, number: i64, text: &str) {
        self.write_entry(Stream::User, None, None, Some(number), text.as_bytes(), 0);
    }

    /// Escribe un registro (sin el salto final). Una línea `agent` sin tipo no se escribe; el
    /// participante solo se guarda en las líneas `agent` de un subagente.
    pub(crate) fn write_record(
        &mut self,
        stream: Stream,
        kind: Option<AgentKind>,
        participant: Option<u32>,
        bytes: &[u8],
        already_cut: u64,
    ) {
        self.write_entry(stream, kind, participant, None, bytes, already_cut);
    }

    fn write_entry(
        &mut self,
        stream: Stream,
        kind: Option<AgentKind>,
        participant: Option<u32>,
        instruction: Option<i64>,
        bytes: &[u8],
        already_cut: u64,
    ) {
        let kind = if stream == Stream::Agent { kind } else { None };
        let participant = if stream == Stream::Agent {
            participant.filter(|index| *index > 0)
        } else {
            None
        };
        if stream == Stream::Agent && kind.is_none() {
            return;
        }
        let instruction = if stream == Stream::User {
            instruction.filter(|number| *number >= 1)
        } else {
            None
        };
        if stream == Stream::User && instruction.is_none() {
            return;
        }
        let text = self.scrub.apply(String::from_utf8_lossy(bytes));
        let (text, extra_cut) = truncate_at_char(&text, MAX_LINE_BYTES);
        // Tras cortar, un trozo de clave al final de la línea también se tapa.
        let text = mask_anthropic_keys(std::borrow::Cow::Borrowed(text));
        let cut_bytes = already_cut + extra_cut as u64;
        let line = OutputLine {
            time_ms: now_ms(),
            stream,
            text: text.into_owned(),
            cut: cut_bytes > 0,
            kind,
            participant,
            instruction,
        };
        if cut_bytes > 0 {
            self.stats.cut_lines += 1;
            self.stats.cut_bytes += cut_bytes;
        }
        if self.append(&line).is_ok() {
            self.stats.lines += 1;
        } else {
            self.stats.lost_lines += 1;
        }
    }

    /// Mensaje del runner (detalle de un error, motivo de cierre…).
    pub fn write_system(&mut self, text: &str) {
        for line in text.lines() {
            self.write_line(Stream::System, line.as_bytes(), 0);
        }
    }

    /// Vuelca lo pendiente al disco (para que la UI lo pueda leer).
    pub fn flush(&mut self) -> io::Result<()> {
        match self.current.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }

    /// Vuelca y cierra; devuelve el recuento final.
    pub fn finish(mut self) -> OutputStats {
        let _ = self.flush();
        self.stats
    }

    fn append(&mut self, line: &OutputLine) -> io::Result<()> {
        let mut record = serde_json::to_vec(line).map_err(io::Error::other)?;
        record.push(b'\n');
        let len = record.len() as u64;
        let current_size = self.files.back().map_or(0, |(_, size)| *size);
        if self.current.is_none() || (current_size > 0 && current_size + len > MAX_FILE_BYTES) {
            self.open_next()?;
        }
        let file = self
            .current
            .as_mut()
            .ok_or_else(|| io::Error::other("sin archivo de salida"))?;
        file.write_all(&record)?;
        if let Some((_, size)) = self.files.back_mut() {
            *size += len;
        }
        Ok(())
    }

    /// Cierra el archivo actual, abre el siguiente y borra los que sobran.
    fn open_next(&mut self) -> io::Result<()> {
        if let Some(mut file) = self.current.take() {
            let _ = file.flush();
        }
        let index = self.files.back().map_or(1, |(index, _)| index + 1);
        let file = create_new(&file_path(&self.dir, index))?;
        self.current = Some(BufWriter::new(file));
        self.files.push_back((index, 0));
        while self.files.len() > MAX_FILES {
            if let Some((old, size)) = self.files.pop_front()
                && std::fs::remove_file(file_path(&self.dir, old)).is_ok()
            {
                self.stats.dropped_files += 1;
                self.stats.dropped_bytes += size;
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
fn create_new(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    // Solo el usuario: la salida puede contener datos sensibles del repositorio.
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn create_new(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// Últimas líneas de un intento, de la más vieja a la más nueva.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct OutputTail {
    pub lines: Vec<OutputLine>,
    /// Líneas ilegibles que se saltaron (p. ej. la última, a medio escribir).
    pub skipped_corrupt: u64,
    /// `true` si la rotación ya borró salida anterior a la que se conserva.
    pub earlier_dropped: bool,
}

/// Lee las últimas `max_lines` líneas (como mucho [`MAX_TAIL_LINES`]) guardadas en `dir`.
/// Una carpeta que no existe es una salida vacía. Las líneas corruptas se saltan.
pub fn read_tail(dir: &Path, max_lines: usize) -> io::Result<OutputTail> {
    let max_lines = max_lines.min(MAX_TAIL_LINES);
    let mut files = match list_files(dir) {
        Ok(files) => files,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(OutputTail::default()),
        Err(error) => return Err(error),
    };
    files.sort_unstable_by_key(|file| std::cmp::Reverse(file.0));
    let mut tail = OutputTail {
        earlier_dropped: files.last().is_some_and(|(index, _)| *index > 1),
        ..OutputTail::default()
    };
    // Recorre del archivo más nuevo al más viejo; dentro de cada uno, de la última línea a la
    // primera.
    let mut reversed: Vec<OutputLine> = Vec::new();
    for (_, path) in files {
        if reversed.len() >= max_lines {
            break;
        }
        let Some(raw_lines) = read_file_lines(&path)? else {
            continue;
        };
        for raw in raw_lines.iter().rev() {
            if reversed.len() >= max_lines {
                break;
            }
            match serde_json::from_slice::<OutputLine>(raw) {
                Ok(line) => reversed.push(line),
                Err(_) => tail.skipped_corrupt += 1,
            }
        }
    }
    reversed.reverse();
    tail.lines = reversed;
    Ok(tail)
}

/// Líneas que devuelve como mucho una página de [`read_conversation`].
pub const MAX_CONVERSATION_PAGE: usize = 200;

/// Posición de una línea en la salida guardada: archivo (`output-<n>.jsonl`) y línea dentro de
/// él (desde 0, contando también las ilegibles). Estable: los archivos solo crecen por el final.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct OutputPosition {
    pub file: u64,
    pub line: u64,
}

/// Una línea de la conversación de un participante, con su posición.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationEntry {
    pub position: OutputPosition,
    pub line: OutputLine,
}

/// Página de la conversación de un participante, de la más vieja a la más nueva.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConversationPage {
    pub entries: Vec<ConversationEntry>,
    /// Hay líneas anteriores de este participante: se piden con `before` = la posición de la
    /// primera entrada de esta página.
    pub has_older: bool,
    /// La rotación ya borró salida anterior a la que se conserva.
    pub earlier_dropped: bool,
    /// Líneas ilegibles encontradas al recorrer.
    pub skipped_corrupt: u64,
}

/// Conversación de un participante (HU-033): sus líneas `agent` de mensaje, pensamiento,
/// herramienta, plan y permiso (no las de uso), tomadas de la salida guardada. `participant`
/// 0 = coordinador (líneas sin `p`); la suya incluye además las indicaciones de la persona
/// (líneas `user`, HU-048), en su sitio. Devuelve como mucho `limit` (≤
/// [`MAX_CONVERSATION_PAGE`]) líneas anteriores a `before` (o las últimas, sin `before`). Una
/// carpeta que no existe es una conversación vacía. Recorre como mucho los archivos que se
/// conservan (≈ 4 MiB).
pub fn read_conversation(
    dir: &Path,
    participant: u32,
    before: Option<OutputPosition>,
    limit: usize,
) -> io::Result<ConversationPage> {
    let limit = limit.clamp(1, MAX_CONVERSATION_PAGE);
    let mut files = match list_files(dir) {
        Ok(files) => files,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(ConversationPage::default());
        }
        Err(error) => return Err(error),
    };
    files.sort_unstable_by_key(|file| std::cmp::Reverse(file.0));
    let mut page = ConversationPage {
        earlier_dropped: files.last().is_some_and(|(index, _)| *index > 1),
        ..ConversationPage::default()
    };
    let mut reversed = Vec::new();
    'files: for (file, path) in files {
        if before.is_some_and(|b| file > b.file) {
            continue;
        }
        let Some(raw_lines) = read_file_lines(&path)? else {
            continue;
        };
        for (index, raw) in raw_lines.iter().enumerate().rev() {
            let position = OutputPosition {
                file,
                line: index as u64,
            };
            if before.is_some_and(|b| position >= b) {
                continue;
            }
            let Ok(line) = serde_json::from_slice::<OutputLine>(raw) else {
                page.skipped_corrupt += 1;
                continue;
            };
            let spoken = line.stream == Stream::Agent
                && line.participant.unwrap_or(0) == participant
                && matches!(
                    line.kind,
                    Some(
                        AgentKind::Message
                            | AgentKind::Thought
                            | AgentKind::Tool
                            | AgentKind::Plan
                            | AgentKind::Permission
                    )
                );
            // Las indicaciones van al coordinador (la sesión): nunca a un subagente.
            let instructed =
                line.stream == Stream::User && participant == 0 && line.instruction.is_some();
            let shown = spoken || instructed;
            if !shown {
                continue;
            }
            if reversed.len() == limit {
                page.has_older = true;
                break 'files;
            }
            reversed.push(ConversationEntry { position, line });
        }
    }
    reversed.reverse();
    page.entries = reversed;
    Ok(page)
}

/// Líneas en bruto de un archivo normal (sin seguir enlaces); `None` si no es un archivo
/// normal. Si es mayor que [`MAX_TAIL_READ`], solo se lee el final (sin la primera línea,
/// incompleta).
fn read_file_lines(path: &Path) -> io::Result<Option<Vec<Vec<u8>>>> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !metadata.is_file() {
        return Ok(None);
    }
    let mut file = match File::open(path) {
        Ok(file) => file,
        // Borrado por la rotación entre listar y abrir.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut skip_first = false;
    if metadata.len() > MAX_TAIL_READ {
        file.seek(SeekFrom::Start(metadata.len() - MAX_TAIL_READ))?;
        skip_first = true;
    }
    let mut reader = BufReader::new(file.take(MAX_TAIL_READ));
    let mut lines = Vec::new();
    loop {
        let mut line = Vec::new();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if skip_first {
            skip_first = false;
            continue;
        }
        while line.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
            line.pop();
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    Ok(Some(lines))
}

/// Archivos `output-<n>.jsonl` de la carpeta, con su índice.
fn list_files(dir: &Path) -> io::Result<Vec<(u64, PathBuf)>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(index) = name
            .strip_prefix(FILE_PREFIX)
            .and_then(|rest| rest.strip_suffix(FILE_SUFFIX))
            .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|digits| digits.parse::<u64>().ok())
        else {
            continue;
        };
        if index > 0 {
            files.push((index, entry.path()));
        }
    }
    Ok(files)
}

fn file_path(dir: &Path, index: u64) -> PathBuf {
    dir.join(format!("{FILE_PREFIX}{index}{FILE_SUFFIX}"))
}

/// Recorta `text` a `max` bytes sin partir un carácter; devuelve los bytes quitados.
pub(crate) fn truncate_at_char(text: &str, max: usize) -> (&str, usize) {
    if text.len() <= max {
        return (text, 0);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], text.len() - end)
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_on_char_boundary() {
        let text = "aé"; // 'é' ocupa 2 bytes
        assert_eq!(truncate_at_char(text, 2), ("a", 2));
        assert_eq!(truncate_at_char(text, 3), ("aé", 0));
    }

    #[test]
    fn rotates_and_keeps_at_most_four_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = OutputLog::create(dir.path()).unwrap();
        let line = vec![b'x'; 1000];
        for _ in 0..6000 {
            log.write_line(Stream::Stdout, &line, 0);
        }
        let stats = log.finish();
        let files = list_files(dir.path()).unwrap();
        assert_eq!(files.len(), MAX_FILES);
        assert!(stats.dropped_files >= 1);
        for (_, path) in &files {
            assert!(std::fs::metadata(path).unwrap().len() <= MAX_FILE_BYTES);
        }
        let tail = read_tail(dir.path(), 10_000).unwrap();
        assert_eq!(tail.lines.len(), MAX_TAIL_LINES);
        assert!(tail.earlier_dropped);
    }

    #[test]
    fn tail_skips_corrupt_lines_and_missing_dir_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("output-1.jsonl"),
            "{\"t\":1,\"s\":\"out\",\"l\":\"uno\"}\nbasura\n{\"t\":2,\"s\":\"err\",\"l\":\"dos\",\"cut\":true}\n{\"t\":3,",
        )
        .unwrap();
        let tail = read_tail(dir.path(), 10).unwrap();
        assert_eq!(tail.skipped_corrupt, 2);
        assert_eq!(tail.lines.len(), 2);
        assert_eq!(tail.lines[0].text, "uno");
        assert!(tail.lines[1].cut);
        assert_eq!(tail.lines[1].stream, Stream::Stderr);
        assert!(!tail.earlier_dropped);

        let missing = read_tail(&dir.path().join("no-existe"), 10).unwrap();
        assert!(missing.lines.is_empty());
    }

    #[test]
    fn anthropic_keys_are_masked_even_when_cut() {
        use std::borrow::Cow;
        let mask = |text: &str| mask_anthropic_keys(Cow::Borrowed(text)).into_owned();
        assert_eq!(mask("sin claves"), "sin claves");
        assert_eq!(mask("k=sk-ant-api03-AbC_d-9 fin"), "k=[oculto] fin");
        assert_eq!(mask("sk-ant-abcd"), "[oculto]");
        assert_eq!(
            mask("dos sk-ant-aaaa y sk-ant-bbbb."),
            "dos [oculto] y [oculto]."
        );
        // Menos de 4 caracteres tras el prefijo: no es una clave (ni un trozo útil).
        assert_eq!(mask("sk-ant-abc"), "sk-ant-abc");
        assert_eq!(mask("sk-ant-"), "sk-ant-");

        // Una clave partida por el límite de 4 KiB de una línea: el trozo que queda se tapa.
        let dir = tempfile::tempdir().unwrap();
        let mut log = OutputLog::create(dir.path()).unwrap();
        let key = "sk-ant-api03-CLAVEFICTICIA0123456789abcdefXYZ_-ficticia";
        let padding = "x".repeat(MAX_LINE_BYTES - 20);
        for stream in [Stream::Stdout, Stream::Stderr, Stream::System] {
            log.write_line(stream, format!("{padding}{key} resto").as_bytes(), 0);
        }
        log.write_agent(AgentKind::Message, &format!("{padding}{key}"));
        // Así llega una línea que ya cortó quien lee la tubería.
        let cut = &format!("{padding}{key}")[..MAX_LINE_BYTES];
        log.write_line(Stream::Stderr, cut.as_bytes(), 100);
        log.finish();
        let tail = read_tail(dir.path(), 100).unwrap();
        assert_eq!(tail.lines.len(), 5);
        for line in &tail.lines {
            assert!(
                line.text.contains(REDACTED_FOR_TESTS),
                "{:?}",
                &line.text[line.text.len() - 30..]
            );
            assert!(!line.text.contains("api03"));
        }
    }

    const REDACTED_FOR_TESTS: &str = crate::redact::REDACTED;

    #[test]
    fn agent_lines_carry_their_kind() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = OutputLog::create(dir.path()).unwrap();
        log.write_agent(AgentKind::Tool, "Leer README.md");
        log.write_line(Stream::Stderr, b"diagnostico", 0);
        // Una línea `agent` sin tipo no se escribe; un tipo en otro origen se descarta.
        log.write_record(Stream::Agent, None, None, b"sin tipo", 0);
        log.write_record(Stream::System, Some(AgentKind::Message), Some(2), b"sys", 0);
        // Subagente 2; el coordinador (0) no se guarda.
        log.write_record(Stream::Agent, Some(AgentKind::Tool), Some(2), b"sub", 0);
        log.write_record(Stream::Agent, Some(AgentKind::Tool), Some(0), b"coord", 0);
        log.finish();
        let raw = std::fs::read_to_string(dir.path().join("output-1.jsonl")).unwrap();
        assert!(
            raw.contains("\"s\":\"agent\",\"l\":\"Leer README.md\",\"k\":\"tool\""),
            "{raw}"
        );
        let tail = read_tail(dir.path(), 10).unwrap();
        assert!(
            raw.contains("\"l\":\"sub\",\"k\":\"tool\",\"p\":2"),
            "{raw}"
        );
        assert_eq!(tail.lines.len(), 5);
        assert_eq!(tail.lines[0].participant, None);
        assert_eq!(tail.lines[2].participant, None);
        assert_eq!(tail.lines[3].participant, Some(2));
        assert_eq!(tail.lines[4].participant, None);
        assert_eq!(tail.lines[0].kind, Some(AgentKind::Tool));
        assert_eq!(tail.lines[1].kind, None);
        assert_eq!(tail.lines[2].stream, Stream::System);
        assert_eq!(tail.lines[2].kind, None);
    }

    #[test]
    fn conversation_is_per_participant_and_paginated_backwards() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            read_conversation(&dir.path().join("no-existe"), 0, None, 10).unwrap(),
            ConversationPage::default()
        );
        let mut log = OutputLog::create(dir.path()).unwrap();
        log.write_system("arranque");
        for n in 0..5 {
            log.write_agent(AgentKind::Message, &format!("coord {n}"));
            log.write_record(
                Stream::Agent,
                Some(AgentKind::Tool),
                Some(2),
                format!("sub {n}").as_bytes(),
                0,
            );
            log.write_agent(AgentKind::Usage, "uso");
            log.write_line(Stream::Stderr, b"ruido", 0);
        }
        log.finish();
        // Una línea ilegible al final no rompe nada.
        let mut raw = std::fs::read(dir.path().join("output-1.jsonl")).unwrap();
        raw.extend_from_slice(b"{a medias");
        std::fs::write(dir.path().join("output-1.jsonl"), raw).unwrap();

        let texts = |page: &ConversationPage| -> Vec<String> {
            page.entries.iter().map(|e| e.line.text.clone()).collect()
        };
        // Coordinador: solo sus mensajes (ni uso, ni stderr, ni la app, ni el subagente).
        let last = read_conversation(dir.path(), 0, None, 2).unwrap();
        assert_eq!(texts(&last), ["coord 3", "coord 4"]);
        assert!(last.has_older && !last.earlier_dropped);
        assert_eq!(last.skipped_corrupt, 1);
        let older = read_conversation(dir.path(), 0, Some(last.entries[0].position), 2).unwrap();
        assert_eq!(texts(&older), ["coord 1", "coord 2"]);
        assert!(older.has_older);
        let first = read_conversation(dir.path(), 0, Some(older.entries[0].position), 2).unwrap();
        assert_eq!(texts(&first), ["coord 0"]);
        assert!(!first.has_older);
        // Subagente 2, todo de una vez; otro participante, nada.
        let sub = read_conversation(dir.path(), 2, None, 1000).unwrap();
        assert_eq!(texts(&sub), ["sub 0", "sub 1", "sub 2", "sub 3", "sub 4"]);
        assert!(!sub.has_older);
        assert!(
            read_conversation(dir.path(), 3, None, 10)
                .unwrap()
                .entries
                .is_empty()
        );
        // Las posiciones son estables y crecientes.
        assert!(
            sub.entries
                .windows(2)
                .all(|w| w[0].position < w[1].position)
        );
    }

    #[test]
    fn conversation_spans_rotated_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = OutputLog::create(dir.path()).unwrap();
        log.write_agent(AgentKind::Message, "primero");
        log.finish();
        // Reabrir empieza otro archivo: la conversación sigue en orden a través de los dos.
        let mut log = OutputLog::create(dir.path()).unwrap();
        log.write_agent(AgentKind::Message, "segundo");
        log.write_agent(AgentKind::Message, "tercero");
        log.finish();
        let last = read_conversation(dir.path(), 0, None, 2).unwrap();
        assert_eq!(last.entries[0].line.text, "segundo");
        assert_eq!(
            last.entries[0].position,
            OutputPosition { file: 2, line: 0 }
        );
        assert!(last.has_older);
        let older = read_conversation(dir.path(), 0, Some(last.entries[0].position), 2).unwrap();
        assert_eq!(older.entries.len(), 1);
        assert_eq!(older.entries[0].line.text, "primero");
        assert!(!older.has_older);
    }

    #[test]
    fn reopening_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = OutputLog::create(dir.path()).unwrap();
        log.write_system("primero");
        log.finish();
        let mut log = OutputLog::create(dir.path()).unwrap();
        log.write_system("segundo");
        log.finish();
        let tail = read_tail(dir.path(), 10).unwrap();
        let texts: Vec<_> = tail.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["primero", "segundo"]);
    }
}
