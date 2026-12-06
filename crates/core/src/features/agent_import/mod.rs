//! Slice `agent_import` (HU-047): proponer para el Equipo los agentes definidos en un
//! repositorio vinculado (`.claude/agents/*.md`) e importar los que elija una persona.
//!
//! - El contenido del repositorio es **dato no confiable**: solo se leen archivos normales, con
//!   límites de número, tamaño y tiempo, sin seguir enlaces y sin ejecutar nada (nunca `git`).
//! - La ruta sale siempre de `repository_links`, nunca del cliente.
//! - Importar es una **copia**: no se guarda ningún vínculo al archivo, y los intentos siguen
//!   sin leer definiciones del repositorio (HU-019/031).
//! - De la cabecera solo se usan `name` y `description`; `tools`, `model`, etc. nunca se importan.
//! - `.codex` solo se detecta y se informa; nunca se lee.
//! - Ambas operaciones exigen persona y nunca se exponen por el servicio local ni MCP.

mod candidate;
mod disk;
mod import;
mod parse;
mod scan;

pub use candidate::{AgentCandidate, CandidateStatus, IMPORTED_AGENT_PROVIDER};
pub use disk::{MAX_IMPORT_DIR_ENTRIES, MAX_IMPORT_FILE_BYTES, MAX_IMPORT_FILES};
pub use import::{
    AgentImportSelection, ImportAgentsResult, ImportRepositoryAgentsInput, ImportSkipReason,
    SkippedAgentImport, import_repository_agents,
};
pub use scan::{RepositoryAgentScan, ScanRepositoryAgentsInput, scan_repository_agents};
