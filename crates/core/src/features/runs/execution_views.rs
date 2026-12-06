//! Tipos de lectura y aviso de la ejecución supervisada (HU-018) para la app. Solo contrato: la
//! salida y el estado del worktree los lee el host del disco con `crates/runner`; aquí viven
//! porque solo `kanbania-core --lib` genera los tipos TS. Nada de esto se expone a agentes.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Carpeta de la salida de los intentos dentro del directorio de datos:
/// `<data_dir>/runs/<run_id>/output-<n>.jsonl`.
pub const RUN_OUTPUT_DIR: &str = "runs";

/// Origen de una línea de salida.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RunOutputStream {
    Stdout,
    Stderr,
    /// Mensaje del supervisor (no del proceso), p. ej. el detalle de un error de Git.
    System,
    /// Reportado por el agente vía ACP (HU-019): lo que el agente **dice**, no algo observado
    /// por la app. El tipo va en `RunOutputLine.kind`.
    Agent,
    /// Indicación de la persona entregada al agente (HU-048). El texto de la línea puede estar
    /// recortado; el completo está en `RunDetail.instructions` y en la conversación.
    User,
}

/// Tipo de una línea `agent` (HU-019). Siempre `null` en los demás orígenes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RunOutputKind {
    /// Texto de un mensaje del agente (agrupado por mensaje o en trozos de hasta 4 KiB).
    Message,
    /// El agente estuvo «pensando»: solo la longitud, nunca el contenido.
    Thought,
    /// Llamada a una herramienta: título, tipo y estado (sin entrada ni contenido).
    Tool,
    /// Plan del agente: una entrada por línea de texto con su estado.
    Plan,
    /// Uso de contexto y coste tal como lo informa el agente.
    Usage,
    /// Permiso que pidió el agente y cómo lo respondió la app.
    Permission,
    /// Indicación de la persona al coordinador (HU-048). Solo en la conversación
    /// ([`RunConversationEntry`]): no la reporta el agente, la escribió la persona («tú»).
    Instruction,
}

/// Una línea de salida. `text` es dato no confiable: se muestra como texto plano, nunca como
/// Markdown ni HTML.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunOutputLine {
    /// Hora de recepción en ms Unix (reloj del sistema; informativa).
    #[ts(type = "number")]
    pub at_ms: i64,
    pub stream: RunOutputStream,
    pub text: String,
    /// La línea superaba 4 KiB y se cortó.
    pub cut: bool,
    /// Tipo de una línea `agent`; `null` en los demás orígenes.
    pub kind: Option<RunOutputKind>,
    /// Subagente que produjo una línea `agent` (HU-030): su `index` en
    /// [`RunParticipantsView`]. `null` = el coordinador (y toda salida anterior a HU-030).
    pub participant: Option<u32>,
}

/// Estado de un participante según lo que reporta el agente (HU-030).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RunParticipantState {
    Working,
    /// Tiene una petición de permiso sin responder.
    WaitingPermission,
    /// Solo el coordinador (HU-048): terminó su turno y la sesión sigue abierta esperando una
    /// indicación de la persona. No trabaja; sus subagentes figuran terminados.
    WaitingInstruction,
    /// Terminó, o el intento ya no está en marcha.
    Finished,
}

/// De dónde sale la línea de actividad de un participante.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RunActivityKind {
    /// Título de la herramienta en curso.
    Tool,
    /// Primera línea del mensaje que está escribiendo.
    Message,
    /// Informó de que razona; el contenido nunca se guarda.
    Thought,
}

/// Un participante de un intento (HU-030): el coordinador (la sesión del agente, `index` 0) o
/// un subagente que lanzó (`index` ≥ 1, en orden de lanzamiento). Todo es lo que el agente
/// **reporta**: `declaredType`, `description` y `activity` son datos no confiables y se
/// muestran como texto plano. Nunca se expone a agentes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunParticipant {
    pub index: u32,
    /// Tipo de subagente declarado; `null` en el coordinador o si no declaró uno válido.
    pub declared_type: Option<String>,
    /// Encargo que declaró quien lo lanzó.
    pub description: Option<String>,
    pub state: RunParticipantState,
    /// Actividad actual en una línea; `null` si no hay ninguna en curso o ya terminó.
    pub activity: Option<String>,
    pub activity_kind: Option<RunActivityKind>,
    /// Horas del reloj del sistema (informativas).
    #[ts(type = "number")]
    pub started_at_ms: i64,
    #[ts(type = "number | null")]
    pub ended_at_ms: Option<i64>,
    /// Agente del Equipo al que corresponde (HU-031): solo si `declaredType` coincide
    /// exactamente con el `handle` de un subagente de la instantánea del intento
    /// (`runs::subagent_agent_id`). `null` = genérico (y toda foto anterior a HU-031).
    #[serde(default)]
    pub agent_id: Option<String>,
}

/// Participantes de un intento. Vacío si el intento no abrió una sesión de agente (proceso de
/// prueba, fallo previo) o si su salida ya se limpió.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunParticipantsView {
    pub participants: Vec<RunParticipant>,
    /// El agente lanzó más subagentes de los que la app distingue: la actividad del resto está
    /// atribuida al coordinador.
    pub overflow: bool,
}

/// Una línea de la conversación de un participante (HU-033): lo que el agente **reporta**, dato
/// no confiable (texto plano o Markdown sin HTML en la UI). Las de tipo `instruction` (HU-048)
/// son las indicaciones de la persona al coordinador, con su texto completo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunConversationEntry {
    /// Posición estable en la salida guardada: identifica la línea y sirve de cursor.
    pub cursor: String,
    #[ts(type = "number")]
    pub at_ms: i64,
    /// `message`, `thought`, `tool`, `plan`, `permission` o `instruction` (nunca `usage`).
    pub kind: RunOutputKind,
    pub text: String,
    /// La línea superaba 4 KiB y se cortó.
    pub cut: bool,
    /// Número de la indicación en las entradas `instruction` (HU-048); `null` en las demás.
    #[serde(default)]
    #[ts(type = "number | null")]
    pub instruction: Option<i64>,
}

/// Página de la conversación de un participante de un intento, de la línea más vieja a la más
/// nueva. Solo lectura; nunca se expone a agentes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunConversationPage {
    pub entries: Vec<RunConversationEntry>,
    /// Cursor para pedir las anteriores (`before`); `null` si no hay más.
    pub older_cursor: Option<String>,
    /// La rotación ya borró salida anterior a la que se conserva.
    pub earlier_dropped: bool,
}

impl RunConversationPage {
    /// Deja las entradas `instruction` (HU-048) con el texto completo de la base. En la salida
    /// guardada la línea puede estar recortada (4 KiB) y es un archivo en disco: cada entrada se
    /// une por su número a una indicación **entregada** de ese intento (`instructions`), toma
    /// su texto y deja de estar cortada; la que no corresponde a ninguna se descarta (nunca se
    /// muestra como «tú» algo que la persona no escribió). Las demás entradas no cambian.
    pub fn restore_instruction_texts(&mut self, instructions: &[super::RunInstruction]) {
        self.entries.retain_mut(|entry| {
            if entry.kind != RunOutputKind::Instruction {
                return true;
            }
            let stored = instructions.iter().find(|instruction| {
                Some(instruction.number) == entry.instruction && instruction.delivered_at.is_some()
            });
            match stored {
                Some(instruction) => {
                    entry.text.clone_from(&instruction.text);
                    entry.cut = false;
                    true
                }
                None => false,
            }
        });
    }
}

/// Aviso `run-activity` del host: cambió la actividad de los participantes de un intento
/// (HU-030). Solo sirve para volver a leer; no lleva la actividad.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunActivityChange {
    pub run_id: String,
    pub story_id: String,
}

/// Últimas líneas de salida de un intento (como mucho 500), de la más vieja a la más nueva.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunOutputView {
    pub lines: Vec<RunOutputLine>,
    /// Líneas ilegibles que se saltaron.
    #[ts(type = "number")]
    pub skipped_corrupt: u64,
    /// La rotación ya borró salida anterior a la que se muestra.
    pub earlier_dropped: bool,
}

/// Cambios del worktree de un intento terminado según `git status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WorktreeChanges {
    /// La carpeta ya no existe (eliminarlo solo lo marcará como eliminado).
    pub missing: bool,
    /// Entradas con cambios (modificadas, borradas, renombradas, sin seguimiento…).
    #[ts(type = "number")]
    pub changes: u64,
    /// Archivos o carpetas ignorados (`.gitignore`): eliminar el worktree los borra siempre,
    /// también sin forzar. La UI debe avisarlo.
    #[ts(type = "number")]
    pub ignored: u64,
    /// `false` si la salida de Git superó el límite: los recuentos son entonces un mínimo.
    pub complete: bool,
    /// HEAD no está en la rama del intento o hay commits que no están en ninguna rama:
    /// eliminarlo sin forzar se rechaza (como con cambios).
    pub commits_at_risk: bool,
}

/// Eliminar el worktree de un intento terminado. `force` = «Descartar cambios y eliminar»:
/// solo con una acción explícita de la persona. La rama se conserva siempre.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoveRunWorktreeInput {
    pub project_id: String,
    pub run_id: String,
    pub force: bool,
}

/// Aviso `run-change` del host tras un cambio del supervisor (despachar, iniciar, terminar,
/// interrumpir…). Solo sirve para recargar: el núcleo sigue siendo la autoridad.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RunChange {
    pub run_ids: Vec<String>,
    pub story_ids: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::{RunConversationEntry, RunConversationPage, RunOutputKind};
    use crate::features::runs::RunInstruction;

    fn entry(kind: RunOutputKind, text: &str, instruction: Option<i64>) -> RunConversationEntry {
        RunConversationEntry {
            cursor: "1-0".into(),
            at_ms: 1,
            kind,
            text: text.into(),
            cut: instruction.is_some(),
            instruction,
        }
    }

    fn instruction(number: i64, text: &str, delivered: bool) -> RunInstruction {
        RunInstruction {
            id: format!("i{number}"),
            run_id: "r".into(),
            number,
            text: text.into(),
            created_at: "2026-12-05T00:00:00.000Z".into(),
            delivered_at: delivered.then(|| "2026-12-05T00:00:01.000Z".into()),
        }
    }

    #[test]
    fn instruction_entries_take_the_stored_text_or_are_dropped() {
        let mut page = RunConversationPage {
            entries: vec![
                entry(RunOutputKind::Message, "Hecho.", None),
                entry(RunOutputKind::Instruction, "recortada…", Some(1)),
                // Sin entregar, de un número que no existe y sin número: no son de la persona.
                entry(RunOutputKind::Instruction, "pendiente", Some(2)),
                entry(RunOutputKind::Instruction, "inventada", Some(9)),
                entry(RunOutputKind::Instruction, "sin número", None),
                entry(RunOutputKind::Tool, "Leer", None),
            ],
            older_cursor: None,
            earlier_dropped: false,
        };
        page.restore_instruction_texts(&[
            instruction(1, "Texto completo de la persona", true),
            instruction(2, "pendiente", false),
        ]);
        let shown: Vec<(RunOutputKind, &str, bool)> = page
            .entries
            .iter()
            .map(|e| (e.kind, e.text.as_str(), e.cut))
            .collect();
        assert_eq!(
            shown,
            [
                (RunOutputKind::Message, "Hecho.", false),
                (
                    RunOutputKind::Instruction,
                    "Texto completo de la persona",
                    false
                ),
                (RunOutputKind::Tool, "Leer", false),
            ]
        );
    }
}
