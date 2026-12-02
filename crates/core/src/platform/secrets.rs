//! Almacén de secretos (HU-039): claves de API de proveedores, **nunca** en SQLite, en la
//! salida de los intentos, en las instantáneas ni en las copias.
//!
//! El núcleo solo define el contrato ([`SecretStore`]) y una implementación en memoria para
//! pruebas ([`MemorySecretStore`]). La real, con el llavero del sistema (Keychain de macOS,
//! Credential Manager de Windows), vive en el host: así el núcleo no enlaza dependencias del
//! sistema operativo.
//!
//! - Las operaciones son **bloqueantes** (un llavero puede tardar o pedir desbloqueo): llámalas
//!   fuera del runtime asíncrono (`spawn_blocking`) y con límite de tiempo.
//! - [`SecretValue`] no revela su contenido en `Debug` y se borra de la memoria al soltarse
//!   (`zeroize`). No implementa `Display`, `Serialize` ni `Clone` implícito por `Debug`.
//! - [`SecretStoreError`] no lleva detalle: los errores del llavero pueden contener el propio
//!   secreto (p. ej. bytes que no son UTF-8), así que la implementación los descarta.

use std::collections::HashMap;
use std::sync::Mutex;

use zeroize::Zeroizing;

/// Valor secreto en memoria. Se borra al soltarse; `Debug` siempre dice `SecretValue(…)`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(Zeroizing<String>);

impl SecretValue {
    pub fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    /// El texto en claro. Úsalo solo para entregarlo a su destino (el llavero o el entorno del
    /// proceso del agente): nunca para mensajes, registros ni eventos.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

/// Se deserializa directamente en memoria que se borra al soltarse (entrada de la UI). Nunca se
/// serializa.
impl<'de> serde::Deserialize<'de> for SecretValue {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::new)
    }
}

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretValue(…)")
    }
}

/// Fallo del almacén de secretos, sin detalle (ver la documentación del módulo).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SecretStoreError {
    /// El llavero no está disponible en esta plataforma o no se pudo abrir.
    #[error("llavero no disponible")]
    Unavailable,
    /// El llavero rechazó la operación (bloqueado, acceso denegado, datos ilegibles…).
    #[error("el llavero rechazó la operación")]
    Failed,
}

/// Almacén de secretos con nombre de cuenta (`account`). Operaciones bloqueantes.
pub trait SecretStore: Send + Sync {
    /// El secreto de la cuenta, o `None` si no hay ninguno.
    fn get(&self, account: &str) -> Result<Option<SecretValue>, SecretStoreError>;
    /// Crea o sustituye el secreto de la cuenta.
    fn set(&self, account: &str, value: &SecretValue) -> Result<(), SecretStoreError>;
    /// Borra el secreto de la cuenta. Borrar uno que no existe no es un error.
    fn delete(&self, account: &str) -> Result<(), SecretStoreError>;
    /// `true` si la cuenta tiene un secreto (sin devolverlo).
    fn exists(&self, account: &str) -> Result<bool, SecretStoreError> {
        self.get(account).map(|value| value.is_some())
    }
}

/// Almacén en memoria para pruebas: nunca toca el llavero real. [`MemorySecretStore::failing`]
/// simula un llavero que falla en todo.
#[derive(Default)]
pub struct MemorySecretStore {
    entries: Mutex<HashMap<String, SecretValue>>,
    failing: bool,
}

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Un almacén cuyas operaciones fallan siempre con [`SecretStoreError::Failed`].
    pub fn failing() -> Self {
        Self {
            entries: Mutex::default(),
            failing: true,
        }
    }

    fn entries(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, HashMap<String, SecretValue>>, SecretStoreError> {
        if self.failing {
            return Err(SecretStoreError::Failed);
        }
        self.entries.lock().map_err(|_| SecretStoreError::Failed)
    }
}

impl std::fmt::Debug for MemorySecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MemorySecretStore")
    }
}

impl SecretStore for MemorySecretStore {
    fn get(&self, account: &str) -> Result<Option<SecretValue>, SecretStoreError> {
        Ok(self.entries()?.get(account).cloned())
    }

    fn set(&self, account: &str, value: &SecretValue) -> Result<(), SecretStoreError> {
        self.entries()?.insert(account.to_owned(), value.clone());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), SecretStoreError> {
        self.entries()?.remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_value_never_shows_in_debug() {
        let value = SecretValue::new("sk-ant-api03-secreto".into());
        assert_eq!(format!("{value:?}"), "SecretValue(…)");
        assert_eq!(value.expose(), "sk-ant-api03-secreto");
    }

    #[test]
    fn the_memory_store_sets_replaces_and_deletes() {
        let store = MemorySecretStore::new();
        assert_eq!(store.get("a").unwrap(), None);
        assert!(!store.exists("a").unwrap());
        store.set("a", &SecretValue::new("uno".into())).unwrap();
        store.set("a", &SecretValue::new("dos".into())).unwrap();
        assert_eq!(store.get("a").unwrap().unwrap().expose(), "dos");
        assert!(!store.exists("b").unwrap());
        store.delete("a").unwrap();
        store.delete("a").unwrap();
        assert!(!store.exists("a").unwrap());
        let failing = MemorySecretStore::failing();
        assert_eq!(failing.exists("a"), Err(SecretStoreError::Failed));
    }
}
