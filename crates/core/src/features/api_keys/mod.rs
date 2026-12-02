//! Slice `api_keys` (HU-039): la clave de API de Anthropic con la que trabaja «Claude Code con
//! clave de API». Decisiones del propietario (2026-12-02): solo Anthropic, guardada en el
//! llavero del sistema (nunca en SQLite, salida, instantáneas ni copias) y solo para el proceso
//! del agente que la necesita.
//!
//! - Entrada del llavero: servicio [`KEYRING_SERVICE`], cuenta [`anthropic_account`] (una por
//!   perfil de datos).
//! - Crear, sustituir y borrar exigen `Actor::Human`. **Sin `requestId`**: un recibo de
//!   idempotencia guardaría la clave en claro (mismo criterio que las credenciales de HU-012).
//! - Nunca se devuelve: el estado solo dice si hay una configurada ([`ApiKeyStatus`]).
//! - Las operaciones del llavero son bloqueantes: aquí van en `spawn_blocking` con límite de
//!   tiempo. Un fallo → `secret_store_unavailable`, sin detalle.
//! - Nada de esto se expone a agentes (servicio local o MCP).

mod key;
mod manage;

pub use key::{AnthropicApiKey, MAX_API_KEY_CHARS, MIN_API_KEY_CHARS};
pub use manage::{
    ANTHROPIC_ACCOUNT_PREFIX, ApiKeyStatus, KEYRING_SERVICE, SECRET_STORE_TIMEOUT,
    SetAnthropicApiKeyInput, anthropic_account, delete_anthropic_api_key, get_api_key_status,
    read_anthropic_api_key, set_anthropic_api_key, set_anthropic_api_key_within,
};
