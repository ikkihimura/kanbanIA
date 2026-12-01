//! Slice `building`: el «Edificio» (HU-034), la pantalla de inicio donde cada planta es un
//! proyecto. Una sola consulta de solo lectura que cruza todos los proyectos.
//!
//! - No es para agentes: cruza proyectos, así que nunca se expone por el servicio local ni
//!   por MCP (una credencial liga un agente a un solo proyecto).
//! - No define reglas propias: reutiliza las de los slices dueños
//!   (`runs::waiting_approval!`, `agent_work::pending_delivery!`).
//! - Solo hechos del núcleo: una planta sin intentos en marcha queda vacía; nada se simula.

mod overview;

pub use overview::{BuildingFloor, BuildingOverview, FloorRun, MAX_FLOOR_RUNS, get_building};
