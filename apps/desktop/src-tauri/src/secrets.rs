//! Llavero del sistema para la clave de API (HU-039): la implementación real de
//! `kanbania_core::platform::secrets::SecretStore`, fuera del núcleo para no enlazar ahí
//! dependencias del sistema operativo.
//!
//! - macOS: Keychain de inicio de sesión (`apple-native-keyring-store`, feature `keychain`).
//! - Windows: Credential Manager (`windows-native-keyring-store`).
//! - Otras plataformas: no hay llavero; todas las operaciones fallan con «no disponible».
//!
//! Entrada: servicio `KEYRING_SERVICE` y cuenta `api_keys::anthropic_account(data_dir)`. Los
//! errores del llavero se descartan sin formatearlos (algunos contienen los bytes del secreto).
//! Operaciones bloqueantes: el núcleo las llama en `spawn_blocking`.

use std::sync::Arc;

use kanbania_core::platform::secrets::{SecretStore, SecretStoreError, SecretValue};

/// Almacén de secretos gestionado por Tauri: el comando y el supervisor leen este. Las pruebas
/// gestionan uno en memoria ([`SecretStoreState::memory`]) y nunca tocan el llavero real.
#[derive(Clone)]
pub struct SecretStoreState(pub Arc<dyn SecretStore>);

impl std::fmt::Debug for SecretStoreState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretStoreState")
    }
}

impl SecretStoreState {
    /// El llavero del sistema (o uno que siempre dice «no disponible» si no se puede abrir).
    pub fn system() -> Self {
        Self(system_store())
    }

    /// En memoria (pruebas).
    pub fn memory() -> Self {
        Self(Arc::new(
            kanbania_core::platform::secrets::MemorySecretStore::new(),
        ))
    }
}

/// Llavero que no existe en esta plataforma o que no se pudo abrir.
struct UnavailableStore;

impl SecretStore for UnavailableStore {
    fn get(&self, _account: &str) -> Result<Option<SecretValue>, SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }

    fn set(&self, _account: &str, _value: &SecretValue) -> Result<(), SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }

    fn delete(&self, _account: &str) -> Result<(), SecretStoreError> {
        Err(SecretStoreError::Unavailable)
    }
}

#[cfg(any(target_os = "macos", windows))]
mod keyring {
    use std::sync::Arc;

    use kanbania_core::features::api_keys::KEYRING_SERVICE;
    use kanbania_core::platform::secrets::{SecretStore, SecretStoreError, SecretValue};
    use keyring_core::{CredentialStore, Entry, Error};

    /// Llavero del sistema con `keyring-core` (sin almacén global: el suyo propio).
    ///
    /// `exists` usa la implementación por defecto (lee el secreto y lo suelta, que se borra de
    /// la memoria): `keyring-core` 1.1.0 no tiene una consulta de existencia sin leerlo. En
    /// macOS, `get_credential` y `get_attributes` también llaman a `find_generic_password`
    /// (leen la contraseña); en Windows, `CredReadW` devuelve el blob con los atributos.
    pub(super) struct KeyringStore(pub(super) Arc<CredentialStore>);

    impl KeyringStore {
        fn entry(&self, account: &str) -> Result<Entry, SecretStoreError> {
            Entry::new_in_store(&self.0, KEYRING_SERVICE, account)
                .map_err(|_| SecretStoreError::Failed)
        }
    }

    impl SecretStore for KeyringStore {
        fn get(&self, account: &str) -> Result<Option<SecretValue>, SecretStoreError> {
            match self.entry(account)?.get_password() {
                Ok(password) => Ok(Some(SecretValue::new(password))),
                Err(Error::NoEntry) => Ok(None),
                // Sin formatear: `BadEncoding` lleva los bytes del secreto.
                Err(_) => Err(SecretStoreError::Failed),
            }
        }

        fn set(&self, account: &str, value: &SecretValue) -> Result<(), SecretStoreError> {
            self.entry(account)?
                .set_password(value.expose())
                .map_err(|_| SecretStoreError::Failed)
        }

        fn delete(&self, account: &str) -> Result<(), SecretStoreError> {
            match self.entry(account)?.delete_credential() {
                Ok(()) | Err(Error::NoEntry) => Ok(()),
                Err(_) => Err(SecretStoreError::Failed),
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn system_store() -> Arc<dyn SecretStore> {
    match apple_native_keyring_store::keychain::Store::new() {
        Ok(store) => Arc::new(keyring::KeyringStore(store)),
        Err(_) => {
            eprintln!("[secretos] no se pudo abrir el llavero del sistema");
            Arc::new(UnavailableStore)
        }
    }
}

#[cfg(windows)]
fn system_store() -> Arc<dyn SecretStore> {
    match windows_native_keyring_store::Store::new() {
        Ok(store) => Arc::new(keyring::KeyringStore(store)),
        Err(_) => {
            eprintln!("[secretos] no se pudo abrir el llavero del sistema");
            Arc::new(UnavailableStore)
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn system_store() -> Arc<dyn SecretStore> {
    Arc::new(UnavailableStore)
}
