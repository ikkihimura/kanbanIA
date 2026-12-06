pub mod access;
pub mod agent_activity;
pub mod agent_connection;
pub mod agent_import;
pub mod api_keys;
pub mod app_info;
pub mod backup;
pub mod building;
pub mod claims;
pub mod columns;
pub mod epics;
pub mod exit;
pub mod portability;
pub mod projects;
pub mod relations;
pub mod repositories;
pub mod retention;
pub mod review;
pub mod runs;
pub mod storage;
pub mod stories;
pub mod team;

/// Actor de las mutaciones que llegan desde la ventana de escritorio (recibos de idempotencia).
pub(crate) const UI_ACTOR: &str = "ui";
