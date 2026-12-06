//! Edificio de proyectos (HU-034): una sola lectura del núcleo que cruza todos los proyectos,
//! más —solo para los intentos en ejecución— quiénes figuran trabajando como subagentes según
//! la foto de participantes de cada intento (HU-030/031). Solo para la app: cruza proyectos y
//! no recibe actor, así que nunca se expone por el servicio local ni MCP.

use kanbania_core::error::ErrorPayload;
use kanbania_core::features::building::{self, BuildingOverview};
use kanbania_core::features::runs::{
    self, RunParticipant, RunParticipantState, RunState, SnapshotSubagent,
};
use kanbania_runner::supervisor::{ParticipantsPhase, read_run_participants};
use tauri::State;

use crate::storage::StorageSlot;

#[tauri::command]
pub async fn get_building(slot: State<'_, StorageSlot>) -> Result<BuildingOverview, ErrorPayload> {
    let store = slot.store().await?;
    let mut overview = building::get_building(&store)
        .await
        .map_err(|e| e.to_payload(None))?;
    let data_dir = slot.data_dir().to_path_buf();
    for floor in &mut overview.floors {
        for run in &mut floor.runs {
            // Solo hay participantes con el agente ya en su turno (esperando una indicación,
            // HU-048, nadie trabaja: se salta también). Los intentos en marcha son
            // pocos (los limita la concurrencia): una lectura ligera de la instantánea y una
            // de la foto por cada uno.
            if !matches!(run.state, RunState::Running | RunState::WaitingApproval) {
                continue;
            }
            // Si algo no se puede leer, el intento se muestra sin subagentes (nunca se
            // inventan) y queda constancia en stderr, sin rutas.
            let defined = match runs::run_snapshot_subagents(&store, &run.run_id).await {
                Ok(defined) => defined,
                Err(error) => {
                    eprintln!(
                        "[building] subagentes de un intento no disponibles: {:?}",
                        error.code()
                    );
                    continue;
                }
            };
            let dir = data_dir.clone();
            let run_id = run.run_id.clone();
            let view = tauri::async_runtime::spawn_blocking(move || {
                read_run_participants(&dir, &run_id, ParticipantsPhase::Active)
            })
            .await;
            let Ok(Ok(view)) = view else {
                eprintln!("[building] participantes de un intento no disponibles");
                continue;
            };
            let (agent_ids, generic) = working_subagents(&defined, &view.participants);
            run.working_subagent_ids = agent_ids;
            run.working_generic_subagents = generic;
        }
    }
    Ok(overview)
}

/// Quiénes figuran trabajando ahora como subagentes: los agentes del Equipo (sin repetir, en
/// orden de aparición) cuyo nombre definido en la instantánea coincide **exactamente** con el
/// tipo que declara el subagente, y cuántos no se pueden asociar a nadie (genéricos). El
/// coordinador (índice 0) y los que ya terminaron no cuentan.
fn working_subagents(
    defined: &[SnapshotSubagent],
    participants: &[RunParticipant],
) -> (Vec<String>, u32) {
    let mut agent_ids: Vec<String> = Vec::new();
    let mut generic = 0;
    for participant in participants
        .iter()
        .filter(|p| p.index > 0 && p.state != RunParticipantState::Finished)
    {
        match runs::subagent_agent_id_among(defined, participant.declared_type.as_deref()) {
            Some(agent_id) => {
                if !agent_ids.contains(&agent_id) {
                    agent_ids.push(agent_id);
                }
            }
            None => generic += 1,
        }
    }
    (agent_ids, generic)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defined(agent_id: &str, handle: &str) -> SnapshotSubagent {
        SnapshotSubagent {
            agent_id: agent_id.into(),
            number: 1,
            name: "Nombre".into(),
            handle: handle.into(),
            specialty: String::new(),
            description: "Rol.".into(),
            prompt: "Instrucciones.".into(),
        }
    }

    fn participant(
        index: u32,
        declared: Option<&str>,
        state: RunParticipantState,
    ) -> RunParticipant {
        RunParticipant {
            index,
            declared_type: declared.map(str::to_owned),
            description: None,
            state,
            activity: None,
            activity_kind: None,
            started_at_ms: 0,
            ended_at_ms: None,
            agent_id: None,
        }
    }

    #[test]
    fn only_working_subagents_matched_exactly_count() {
        use RunParticipantState::{Finished, WaitingPermission, Working};
        let team = [
            defined("agente-lia", "lia-a2"),
            defined("agente-teo", "teo-a3"),
        ];
        let (ids, generic) = working_subagents(
            &team,
            &[
                // El coordinador nunca cuenta, declare lo que declare.
                participant(0, Some("lia-a2"), Working),
                participant(1, Some("lia-a2"), Working),
                // Dos instancias del mismo agente: una sola identidad.
                participant(2, Some("lia-a2"), WaitingPermission),
                // Terminado: ya no trabaja.
                participant(3, Some("teo-a3"), Finished),
                // Incorporado, parecido o sin tipo: genéricos, nunca la identidad de otro.
                participant(4, Some("Explore"), Working),
                participant(5, Some("LIA-A2"), Working),
                participant(6, None, Working),
                participant(7, Some("Explore"), Finished),
            ],
        );
        assert_eq!(ids, ["agente-lia"]);
        assert_eq!(generic, 3);

        // Sin definiciones, todos los que trabajan son genéricos; sin foto, nadie.
        assert_eq!(
            working_subagents(&[], &[participant(1, Some("lia-a2"), Working)]),
            (Vec::new(), 1)
        );
        assert_eq!(working_subagents(&team, &[]), (Vec::new(), 0));
    }
}
