//! Participantes de una sesión ACP (HU-030): quién produce cada actualización y qué hace ahora.
//!
//! El coordinador es la sesión; un subagente nace con la llamada a la herramienta que lo lanza
//! y se cierra cuando esa llamada termina. Con Claude Code (`claude-agent-acp` 0.107.0,
//! comprobado en real, ver `docs/DECISION-SUBAGENTES.md`): la llamada trae
//! `_meta.claudeCode.toolName = "Agent"` y todo lo que hace el subagente llega en la sesión
//! del coordinador con `_meta.claudeCode.parentToolUseId` = el `toolCallId` de esa llamada.
//! Sin atribución (otros agentes) solo existe el coordinador.
//!
//! Todo es dato reportado por el agente: el tipo se valida como nombre corto, y la
//! descripción y la línea de actividad se redactan como el stderr del adaptador, se pasan a
//! una línea sin formato invisible y se recortan.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

use super::normalize::single_line;
use crate::output::{now_ms, truncate_at_char};
use crate::roster::{
    Activity, ActivityKind, MAX_ACTIVITY_CHARS, MAX_SUBAGENTS, Participant, ParticipantState,
    ROSTER_VERSION, Roster, type_name,
};

/// Índice del coordinador.
pub(crate) const COORDINATOR: u32 = 0;
/// Bytes máximos de un identificador de herramienta (igual que el normalizador).
const MAX_TOOL_ID_BYTES: usize = 256;

/// Herramientas en curso que se recuerdan por participante (para saber cuál sigue al terminar
/// otra). Con más, se olvida la más antigua.
const MAX_RUNNING_TOOLS: usize = 32;
/// Pausa mínima entre dos fotos que solo cambian la actividad. Los cambios de participantes o
/// de estado se publican en el acto: un agente que emite miles de actualizaciones por segundo
/// no provoca miles de escrituras ni de avisos a la ventana.
pub(crate) const MIN_PUBLISH_INTERVAL: Duration = Duration::from_millis(250);

struct Entry {
    participant: Participant,
    /// Herramientas en curso, de la más antigua a la más reciente: (id, línea de actividad).
    running: Vec<(String, String)>,
    /// Lo último fue un mensaje o un pensamiento (no una herramienta): es la actividad.
    speech: Option<Activity>,
    waiting: bool,
}

impl Entry {
    fn new(index: u32) -> Self {
        Self {
            participant: Participant {
                index,
                declared_type: None,
                description: None,
                state: ParticipantState::Working,
                activity: None,
                started_ms: now_ms(),
                ended_ms: None,
            },
            running: Vec::new(),
            speech: None,
            waiting: false,
        }
    }

    /// Lo último que dijo o, si después empezó una herramienta, la más reciente en curso.
    fn activity(&self) -> Option<Activity> {
        self.speech.clone().or_else(|| {
            self.running.last().map(|(_, line)| Activity {
                kind: ActivityKind::Tool,
                line: line.clone(),
            })
        })
    }

    fn state(&self) -> ParticipantState {
        if self.participant.ended_ms.is_some() {
            ParticipantState::Finished
        } else if self.waiting {
            ParticipantState::WaitingPermission
        } else {
            ParticipantState::Working
        }
    }
}

/// Qué hacer con la foto tras un cambio.
pub(crate) enum Publish {
    /// Nada nuevo.
    Unchanged,
    /// Guardar esta foto (JSON).
    Now(Vec<u8>),
    /// Hay cambios de actividad, pero la última foto es muy reciente: volver a preguntar a
    /// partir de este momento.
    Later(Instant),
}

/// Resultado de buscar a quién pertenece una actualización.
pub(crate) enum Owner {
    Known(u32),
    /// Trae un padre que no es un subagente conocido: va al coordinador y se anota.
    Unknown,
}

#[derive(Default)]
pub(crate) struct Tracker {
    /// El agente atribuye la actividad de sus subagentes (perfil de Claude Code).
    attribution: bool,
    entries: Vec<Entry>,
    /// `toolCallId` de la llamada que lanzó a cada subagente.
    by_tool: HashMap<String, u32>,
    overflow: bool,
    /// Última foto publicada, su forma (participantes y estados) y cuándo.
    published: Option<Vec<u8>>,
    published_shape: Vec<(u32, ParticipantState)>,
    published_at: Option<Instant>,
}

impl Tracker {
    pub(crate) fn set_attribution(&mut self, enabled: bool) {
        self.attribution = enabled;
    }

    /// Empieza el turno: desde aquí existe el coordinador.
    pub(crate) fn begin(&mut self) {
        if self.entries.is_empty() {
            self.entries.push(Entry::new(COORDINATOR));
        }
    }

    /// Empieza otro turno de la misma sesión (HU-048): el coordinador vuelve a trabajar. Los
    /// subagentes de turnos anteriores siguen terminados (los nuevos nacen con su herramienta).
    pub(crate) fn begin_turn(&mut self) {
        self.begin();
        if let Some(coordinator) = self.entry(COORDINATOR) {
            coordinator.participant.ended_ms = None;
        }
    }

    /// A quién pertenece algo que trae este `_meta` (de una actualización o de la herramienta
    /// de un permiso).
    pub(crate) fn owner(&self, meta: Option<&Value>) -> Owner {
        if !self.attribution {
            return Owner::Known(COORDINATOR);
        }
        match claude_meta(meta, "parentToolUseId") {
            None => Owner::Known(COORDINATOR),
            Some(parent) => self
                .by_tool
                .get(truncate_at_char(parent, MAX_TOOL_ID_BYTES).0)
                .map_or(Owner::Unknown, |index| Owner::Known(*index)),
        }
    }

    /// Subagente lanzado por la herramienta `tool_id`, si lo hay.
    pub(crate) fn launched_by(&self, tool_id: &str) -> Option<u32> {
        self.by_tool.get(tool_id).copied()
    }

    /// `true` si esta actualización de herramienta es el lanzamiento de un subagente.
    pub(crate) fn is_launch(&self, update: &Value) -> bool {
        self.attribution && claude_meta(update.get("_meta"), "toolName") == Some("Agent")
    }

    /// Abre un subagente para la llamada `tool_id`. `None` si ya hay [`MAX_SUBAGENTS`]: su
    /// actividad llegará con un padre desconocido y se atribuirá al coordinador.
    pub(crate) fn open(&mut self, tool_id: &str) -> Option<u32> {
        self.begin();
        if self.by_tool.len() >= MAX_SUBAGENTS {
            self.overflow = true;
            return None;
        }
        let index = u32::try_from(self.entries.len()).ok()?;
        self.entries.push(Entry::new(index));
        self.by_tool.insert(tool_id.to_owned(), index);
        Some(index)
    }

    /// Tipo y descripción que declara la llamada que lanza al subagente (`rawInput`). Vale el
    /// primer valor válido de cada uno: lo que la persona ve como encargo no cambia después.
    pub(crate) fn describe(&mut self, index: u32, raw_input: Option<&Value>) {
        let Some(entry) = self.entry(index) else {
            return;
        };
        let text = |key: &str| raw_input.and_then(|i| i.get(key)).and_then(Value::as_str);
        if entry.participant.declared_type.is_none()
            && let Some(kind) = text("subagent_type").and_then(type_name)
        {
            entry.participant.declared_type = Some(kind);
        }
        if entry.participant.description.is_none()
            && let Some(description) = text("description").map(activity_line)
            && !description.is_empty()
        {
            entry.participant.description = Some(description);
        }
    }

    /// La llamada que lo lanzó terminó: el subagente ya no trabaja.
    pub(crate) fn close(&mut self, index: u32) {
        if let Some(entry) = self.entry(index)
            && entry.participant.ended_ms.is_none()
        {
            entry.participant.ended_ms = Some(now_ms());
            entry.running.clear();
            entry.speech = None;
        }
    }

    /// Una herramienta de `index` cambió. `Some(true)` = el agente dice que está en curso: si
    /// es nueva, pasa a ser su actividad; si ya lo estaba, solo se actualiza su título.
    /// `Some(false)` = terminó: la actividad vuelve a la más reciente que siga en curso.
    /// `None` = la actualización no dice el estado: solo cambia el título de una ya en curso.
    pub(crate) fn tool(&mut self, index: u32, tool_id: &str, title: &str, running: Option<bool>) {
        let Some(entry) = self.open_entry(index) else {
            return;
        };
        let known = entry.running.iter().position(|(id, _)| id == tool_id);
        match (running, known) {
            (Some(false), Some(position)) => {
                entry.running.remove(position);
            }
            (Some(false) | None, None) => {}
            (Some(true) | None, Some(position)) => {
                if let Some(tool) = entry.running.get_mut(position) {
                    tool.1 = activity_line(title);
                }
            }
            (Some(true), None) => {
                if entry.running.len() >= MAX_RUNNING_TOOLS {
                    entry.running.remove(0);
                }
                entry
                    .running
                    .push((tool_id.to_owned(), activity_line(title)));
                entry.speech = None;
            }
        }
    }

    /// Primera línea del mensaje que `index` está escribiendo.
    pub(crate) fn message(&mut self, index: u32, headline: &str) {
        let Some(entry) = self.open_entry(index) else {
            return;
        };
        let line = activity_line(headline);
        if !line.is_empty() {
            entry.speech = Some(Activity {
                kind: ActivityKind::Message,
                line,
            });
        }
    }

    /// `index` informa de que razona (el contenido nunca se guarda).
    pub(crate) fn thinking(&mut self, index: u32) {
        if let Some(entry) = self.open_entry(index) {
            entry.speech = Some(Activity {
                kind: ActivityKind::Thought,
                line: "Pensando…".to_owned(),
            });
        }
    }

    /// Participantes con una petición de permiso sin responder (sustituye a la lista anterior).
    pub(crate) fn set_waiting(&mut self, waiting: &[u32]) {
        for entry in &mut self.entries {
            entry.waiting = waiting.contains(&entry.participant.index);
        }
    }

    /// Fin del turno: nadie sigue trabajando.
    pub(crate) fn finish_all(&mut self) {
        let now = now_ms();
        for entry in &mut self.entries {
            if entry.participant.ended_ms.is_none() {
                entry.participant.ended_ms = Some(now);
            }
            entry.running.clear();
            entry.speech = None;
            entry.waiting = false;
        }
    }

    /// Foto actual en JSON si cambió desde la última publicada. Un cambio de participantes o
    /// de estado se publica siempre; uno que solo es de actividad, como mucho cada
    /// [`MIN_PUBLISH_INTERVAL`] (si no toca, dice cuándo volver a preguntar).
    pub(crate) fn snapshot(&mut self, now: Instant) -> Publish {
        if self.entries.is_empty() {
            return Publish::Unchanged;
        }
        let roster = Roster {
            v: ROSTER_VERSION,
            participants: self
                .entries
                .iter()
                .map(|entry| {
                    let mut participant = entry.participant.clone();
                    participant.state = entry.state();
                    participant.activity = entry.activity();
                    participant
                })
                .collect(),
            overflow: self.overflow,
        };
        let Ok(bytes) = serde_json::to_vec(&roster) else {
            return Publish::Unchanged;
        };
        if self.published.as_ref() == Some(&bytes) {
            return Publish::Unchanged;
        }
        let shape: Vec<(u32, ParticipantState)> = roster
            .participants
            .iter()
            .map(|p| (p.index, p.state))
            .collect();
        if shape == self.published_shape
            && let Some(at) = self.published_at
            && now < at + MIN_PUBLISH_INTERVAL
        {
            return Publish::Later(at + MIN_PUBLISH_INTERVAL);
        }
        self.published = Some(bytes.clone());
        self.published_shape = shape;
        self.published_at = Some(now);
        Publish::Now(bytes)
    }

    fn entry(&mut self, index: u32) -> Option<&mut Entry> {
        self.entries.get_mut(index as usize)
    }

    /// El participante, si existe y no ha terminado (lo que llegue después no lo reactiva).
    fn open_entry(&mut self, index: u32) -> Option<&mut Entry> {
        self.begin();
        self.entry(index)
            .filter(|entry| entry.participant.ended_ms.is_none())
    }
}

/// Texto de `_meta.claudeCode.<key>`.
fn claude_meta<'a>(meta: Option<&'a Value>, key: &str) -> Option<&'a str> {
    meta?
        .get("claudeCode")?
        .get(key)?
        .as_str()
        .filter(|text| !text.is_empty())
}

/// Línea de actividad: en una línea sin formato invisible, redactada (correos y prefijos de
/// secreto) y recortada. Se limpia antes de redactar: un prefijo partido por un carácter
/// invisible no se reconocería.
fn activity_line(text: &str) -> String {
    // Solo el principio: un título puede ser un comando entero.
    let head = truncate_at_char(text, MAX_ACTIVITY_CHARS * 8).0;
    let cleaned = single_line(head, MAX_ACTIVITY_CHARS * 8);
    let redacted = crate::redact::redact_line(cleaned.as_bytes());
    single_line(&String::from_utf8_lossy(&redacted), MAX_ACTIVITY_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Foto con el reloj ya pasado de la pausa mínima.
    fn roster(tracker: &mut Tracker) -> Roster {
        let later = tracker
            .published_at
            .map_or_else(Instant::now, |at| at + MIN_PUBLISH_INTERVAL);
        match tracker.snapshot(later) {
            Publish::Now(bytes) => serde_json::from_slice(&bytes).unwrap(),
            _ => panic!("sin foto nueva"),
        }
    }

    fn unchanged(tracker: &mut Tracker) -> bool {
        matches!(
            tracker.snapshot(Instant::now() + Duration::from_secs(60)),
            Publish::Unchanged
        )
    }

    fn child(parent: &str) -> Value {
        json!({ "claudeCode": { "parentToolUseId": parent } })
    }

    #[test]
    fn without_attribution_everything_is_the_coordinator() {
        let mut tracker = Tracker::default();
        tracker.begin();
        assert!(matches!(
            tracker.owner(Some(&child("t1"))),
            Owner::Known(COORDINATOR)
        ));
        assert!(!tracker.is_launch(&json!({"_meta":{"claudeCode":{"toolName":"Agent"}}})));
        assert_eq!(roster(&mut tracker).participants.len(), 1);
    }

    #[test]
    fn subagents_open_describe_work_and_close() {
        let mut tracker = Tracker::default();
        tracker.set_attribution(true);
        tracker.begin();
        assert!(tracker.is_launch(&json!({"_meta":{"claudeCode":{"toolName":"Agent"}}})));
        let a = tracker.open("t-a").unwrap();
        let b = tracker.open("t-b").unwrap();
        assert_eq!((a, b), (1, 2));
        tracker.describe(
            a,
            Some(&json!({"subagent_type":"lector","description":"Leer a.txt de ana@example.com"})),
        );
        tracker.describe(
            b,
            Some(&json!({"subagent_type":"no válido","description":7})),
        );
        assert!(matches!(
            tracker.owner(Some(&child("t-a"))),
            Owner::Known(1)
        ));
        assert!(matches!(
            tracker.owner(Some(&child("otro"))),
            Owner::Unknown
        ));
        assert!(matches!(tracker.owner(None), Owner::Known(COORDINATOR)));

        tracker.tool(a, "r1", "Read a.txt", Some(true));
        tracker.message(b, "Voy a leer b.txt");
        tracker.thinking(COORDINATOR);
        tracker.set_waiting(&[b]);
        let now = roster(&mut tracker);
        assert_eq!(now.participants[1].declared_type.as_deref(), Some("lector"));
        assert_eq!(
            now.participants[1].description.as_deref(),
            Some("Leer a.txt de [oculto]")
        );
        assert_eq!(now.participants[2].declared_type, None);
        assert_eq!(now.participants[2].description, None);
        assert_eq!(
            now.participants[1].activity,
            Some(Activity {
                kind: ActivityKind::Tool,
                line: "Read a.txt".into()
            })
        );
        assert_eq!(
            now.participants[2].state,
            ParticipantState::WaitingPermission
        );
        assert_eq!(
            now.participants[0].activity.as_ref().unwrap().kind,
            ActivityKind::Thought
        );
        // Sin cambios no hay foto nueva.
        assert!(unchanged(&mut tracker));
        // El tipo y el encargo no cambian después.
        tracker.describe(
            a,
            Some(&json!({"subagent_type":"otro","description":"Otro encargo"})),
        );
        assert!(unchanged(&mut tracker));

        // La herramienta termina: deja de ser la actividad. Otra herramienta que termina no la quita.
        tracker.tool(a, "r2", "Read otro", Some(true));
        tracker.tool(a, "r1", "Read a.txt", Some(false));
        assert_eq!(
            roster(&mut tracker).participants[1]
                .activity
                .as_ref()
                .unwrap()
                .line,
            "Read otro"
        );
        tracker.tool(a, "r2", "Read otro", Some(false));
        assert_eq!(roster(&mut tracker).participants[1].activity, None);

        tracker.close(a);
        // Lo que llegue después de cerrar no lo reactiva.
        tracker.tool(a, "r3", "Tardía", Some(true));
        let closed = roster(&mut tracker);
        assert_eq!(closed.participants[1].state, ParticipantState::Finished);
        assert_eq!(closed.participants[1].activity, None);
        assert_eq!(
            closed.participants[2].state,
            ParticipantState::WaitingPermission
        );

        tracker.finish_all();
        let end = roster(&mut tracker);
        assert!(
            end.participants
                .iter()
                .all(|p| p.state == ParticipantState::Finished && p.activity.is_none())
        );
    }

    #[test]
    fn parallel_tools_fall_back_to_the_one_still_running() {
        let mut tracker = Tracker::default();
        tracker.begin();
        let line = |tracker: &mut Tracker| {
            roster(tracker).participants[0]
                .activity
                .as_ref()
                .map(|a| a.line.clone())
        };
        tracker.tool(COORDINATOR, "a", "Encargo A", Some(true));
        tracker.tool(COORDINATOR, "b", "Encargo B", Some(true));
        assert_eq!(line(&mut tracker).as_deref(), Some("Encargo B"));
        // Una actualización de la antigua solo cambia su título: no pasa delante.
        tracker.tool(COORDINATOR, "a", "Encargo A (bis)", None);
        tracker.tool(COORDINATOR, "a", "Encargo A (bis)", Some(true));
        assert!(unchanged(&mut tracker));
        // Termina la reciente: sigue la antigua.
        tracker.tool(COORDINATOR, "b", "Encargo B", Some(false));
        assert_eq!(line(&mut tracker).as_deref(), Some("Encargo A (bis)"));
        // Un mensaje pasa a ser la actividad hasta que empiece otra herramienta.
        tracker.message(COORDINATOR, "Espero al otro.");
        assert_eq!(line(&mut tracker).as_deref(), Some("Espero al otro."));
        tracker.tool(COORDINATOR, "c", "Encargo C", Some(true));
        assert_eq!(line(&mut tracker).as_deref(), Some("Encargo C"));
        tracker.tool(COORDINATOR, "c", "Encargo C", Some(false));
        tracker.tool(COORDINATOR, "a", "Encargo A (bis)", Some(false));
        // Una herramienta desconocida sin estado nunca se da por en curso.
        tracker.tool(COORDINATOR, "z", "(herramienta sin título)", None);
        assert_eq!(line(&mut tracker), None);
    }

    #[test]
    fn activity_only_changes_are_rate_limited_but_state_changes_are_not() {
        let mut tracker = Tracker::default();
        tracker.set_attribution(true);
        tracker.begin();
        let start = Instant::now();
        assert!(matches!(tracker.snapshot(start), Publish::Now(_)));
        // Solo actividad, en seguida: se aplaza.
        tracker.thinking(COORDINATOR);
        let Publish::Later(due) = tracker.snapshot(start + Duration::from_millis(10)) else {
            panic!("debía aplazarse")
        };
        assert_eq!(due, start + MIN_PUBLISH_INTERVAL);
        // Un participante nuevo o un cambio de estado: en el acto.
        tracker.open("t-a").unwrap();
        assert!(matches!(
            tracker.snapshot(start + Duration::from_millis(20)),
            Publish::Now(_)
        ));
        tracker.set_waiting(&[1]);
        assert!(matches!(
            tracker.snapshot(start + Duration::from_millis(30)),
            Publish::Now(_)
        ));
        // Lo aplazado sale al cumplirse la pausa.
        tracker.message(COORDINATOR, "Hola");
        assert!(matches!(
            tracker.snapshot(start + Duration::from_millis(40)),
            Publish::Later(_)
        ));
        assert!(matches!(
            tracker.snapshot(start + Duration::from_millis(30) + MIN_PUBLISH_INTERVAL),
            Publish::Now(_)
        ));
    }

    #[test]
    fn subagents_are_capped() {
        let mut tracker = Tracker::default();
        tracker.set_attribution(true);
        for n in 0..MAX_SUBAGENTS {
            assert!(tracker.open(&format!("t{n}")).is_some());
        }
        assert!(tracker.open("uno-más").is_none());
        assert!(matches!(
            tracker.owner(Some(&child("uno-más"))),
            Owner::Unknown
        ));
        let roster = roster(&mut tracker);
        assert_eq!(roster.participants.len(), MAX_SUBAGENTS + 1);
        assert!(roster.overflow);
    }

    #[test]
    fn activity_is_one_short_redacted_line() {
        let long = format!("echo sk-ant-secreto\n{}", "x".repeat(2000));
        let line = activity_line(&long);
        assert!(line.starts_with("echo [oculto] x"), "{line}");
        assert_eq!(activity_line("a\u{200B}b ana@example.com"), "a b [oculto]");
        assert_eq!(line.chars().count(), MAX_ACTIVITY_CHARS + 1);
    }
}
