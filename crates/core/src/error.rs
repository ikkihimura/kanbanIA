//! Errores tipados del núcleo y su forma serializable para los transportes.
//! El mensaje al usuario es fijo por código: nunca incluye detalles internos ni trazas.

use serde::Serialize;
use ts_rs::TS;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// `reason` es un texto en español apto para el usuario.
    #[error("{reason}")]
    Validation { field: &'static str, reason: String },

    /// La relación crearía un ciclo (subtareas o dependencias). `reason` es apto para el usuario.
    #[error("{reason}")]
    Cycle { field: &'static str, reason: String },

    /// Credencial ausente, mal formada, desconocida o revocada (servicio local).
    #[error("credencial no válida")]
    Unauthorized,

    /// La identidad no puede realizar esta acción (p. ej. un agente aceptando trabajo).
    #[error("{reason}")]
    Forbidden { reason: String },

    #[error("{entity} ya existe")]
    AlreadyExists {
        entity: &'static str,
        field: &'static str,
    },

    #[error("No se encontró: {entity}.")]
    NotFound { entity: &'static str },

    /// La revisión esperada no coincide; incluye el estado vigente para que el cliente decida.
    #[error("conflicto de revisión")]
    Conflict { current: serde_json::Value },

    #[error("request_id reutilizado con otra operación o payload")]
    IdempotencyConflict,

    /// La columna destino alcanzó su límite de trabajo en curso.
    #[error(
        "La columna «{column}» admite como máximo {limit} tarjetas y ya tiene {current}. \
         Mueve o termina alguna antes, o sube el límite."
    )]
    WipLimitExceeded {
        column: String,
        limit: i64,
        current: i64,
    },

    /// Completar trabajo (columna de categoría «hecho») exige aceptación humana explícita.
    #[error("Para mover una tarjeta a «{column}» hace falta aceptarla explícitamente.")]
    AcceptanceRequired { column: String },

    /// Otro agente tiene un reclamo vigente sobre la historia (HU-014).
    #[error("Otro agente ya reclamó esta historia.")]
    Claimed,

    /// Una persona intenta preparar un intento mientras otro agente tiene un reclamo vigente
    /// sobre la historia (HU-017). Mismo código que `Claimed`, mensaje para la persona.
    #[error(
        "Otro agente tiene un reclamo vigente sobre esta historia. Libera el reclamo (o espera \
         a que venza) antes de preparar un intento."
    )]
    ClaimedForRun,

    /// La historia no cumple la regla de «lista» para este agente.
    #[error(
        "La historia no está lista para reclamarse (columna, bloqueo, prerequisitos, \
         aceptación o asignación)."
    )]
    NotReady,

    /// El agente ya tiene el máximo de reclamos vigentes en el proyecto.
    #[error(
        "Ya tienes {limit} historias reclamadas en este proyecto. Entrega alguna, o deja de \
         renovarla y espera a que venza, antes de reclamar otra."
    )]
    ClaimLimit { limit: i64 },

    /// El reclamo ya no está vigente: venció, se entregó, lo liberó una persona, se revocó su
    /// credencial o la historia se archivó o aceptó.
    #[error("{}", if *.expired {
        "El reclamo venció. Si la historia sigue lista, reclámala de nuevo."
    } else {
        "El reclamo ya no está vigente: ya entregaste, una persona lo liberó o reasignó la \
         historia, se archivó o aceptó, o se revocó la credencial. Deja de trabajar en ella."
    })]
    ClaimEnded { expired: bool },

    /// La historia ya tiene un intento activo (HU-017): solo uno a la vez.
    #[error(
        "La historia ya tiene un intento en curso (Intento #{number}). Espera a que termine o \
         cancélalo antes de preparar otro."
    )]
    RunActive { number: i64 },

    /// La petición de permiso de un agente ya no admite decisión (HU-020): ya se decidió,
    /// caducó, la retiró el agente o el intento terminó o se está cancelando. `reason` es apto
    /// para el usuario.
    #[error("{reason}")]
    ApprovalClosed { reason: &'static str },

    /// El intento no admite ahora una indicación ni terminar su sesión (HU-048): no está
    /// esperando una indicación, ya hay una pendiente de entregar, o se pidió cancelarlo o
    /// terminar la sesión. `reason` es apto para el usuario.
    #[error("{reason}")]
    InstructionClosed { reason: &'static str },

    /// La máquina de estados de los intentos no admite el cambio. `from` y `to` son las
    /// etiquetas en español de los estados.
    #[error("Un intento «{from}» no puede pasar a «{to}».")]
    InvalidRunTransition {
        from: &'static str,
        to: &'static str,
    },

    #[error("los datos están abiertos por otra instancia")]
    StorageLocked,

    #[error("la base de datos tiene la migración {0}, desconocida para esta versión")]
    NewerSchema(i64),

    #[error("falló la migración de la base de datos")]
    MigrationFailed(#[source] sqlx::migrate::MigrateError),

    #[error("error de E/S en el almacenamiento")]
    StorageIo(#[source] std::io::Error),

    #[error("error de base de datos")]
    Database(#[from] sqlx::Error),

    #[error("error de serialización")]
    Serialization(#[from] serde_json::Error),

    /// El llavero del sistema no está disponible o rechazó la operación (HU-039). Sin detalle:
    /// los errores del llavero pueden contener el propio secreto.
    #[error("llavero del sistema no disponible")]
    SecretStoreUnavailable,

    /// Guardar o borrar en el llavero no terminó a tiempo (HU-039): no se sabe si se aplicó. La
    /// UI debe volver a leer el estado.
    #[error("el llavero no respondió a tiempo")]
    SecretStoreTimeout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ErrorCode {
    Validation,
    NotFound,
    AlreadyExists,
    Cycle,
    Unauthorized,
    Forbidden,
    Conflict,
    IdempotencyConflict,
    WipLimitExceeded,
    AcceptanceRequired,
    Claimed,
    NotReady,
    ClaimLimit,
    ClaimEnded,
    RunActive,
    ApprovalClosed,
    InstructionClosed,
    InvalidRunTransition,
    StorageLocked,
    StorageNewerSchema,
    StorageMigrationFailed,
    StorageUnavailable,
    SecretStoreUnavailable,
    SecretStoreTimeout,
    Internal,
}

/// Error estructurado que cruza la frontera hacia UI, servicio local o MCP.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ErrorPayload {
    pub code: ErrorCode,
    pub message: String,
    /// El usuario puede resolverlo (cerrar otra instancia, actualizar, reintentar).
    pub recoverable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub request_id: Option<String>,
    /// Campo de entrada al que se refiere el error, para mostrarlo junto al formulario.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub field: Option<String>,
    /// Estado vigente de la entidad en un conflicto de revisión.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub current: Option<serde_json::Value>,
}

impl CoreError {
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Validation { .. } => ErrorCode::Validation,
            Self::NotFound { .. } => ErrorCode::NotFound,
            Self::AlreadyExists { .. } => ErrorCode::AlreadyExists,
            Self::Cycle { .. } => ErrorCode::Cycle,
            Self::Unauthorized => ErrorCode::Unauthorized,
            Self::Forbidden { .. } => ErrorCode::Forbidden,
            Self::Conflict { .. } => ErrorCode::Conflict,
            Self::IdempotencyConflict => ErrorCode::IdempotencyConflict,
            Self::WipLimitExceeded { .. } => ErrorCode::WipLimitExceeded,
            Self::AcceptanceRequired { .. } => ErrorCode::AcceptanceRequired,
            Self::Claimed | Self::ClaimedForRun => ErrorCode::Claimed,
            Self::NotReady => ErrorCode::NotReady,
            Self::ClaimLimit { .. } => ErrorCode::ClaimLimit,
            Self::ClaimEnded { .. } => ErrorCode::ClaimEnded,
            Self::RunActive { .. } => ErrorCode::RunActive,
            Self::ApprovalClosed { .. } => ErrorCode::ApprovalClosed,
            Self::InstructionClosed { .. } => ErrorCode::InstructionClosed,
            Self::InvalidRunTransition { .. } => ErrorCode::InvalidRunTransition,
            Self::StorageLocked => ErrorCode::StorageLocked,
            Self::NewerSchema(_) => ErrorCode::StorageNewerSchema,
            Self::MigrationFailed(_) => ErrorCode::StorageMigrationFailed,
            Self::StorageIo(_) | Self::Database(_) => ErrorCode::StorageUnavailable,
            Self::Serialization(_) => ErrorCode::Internal,
            Self::SecretStoreUnavailable => ErrorCode::SecretStoreUnavailable,
            Self::SecretStoreTimeout => ErrorCode::SecretStoreTimeout,
        }
    }

    pub fn to_payload(&self, request_id: Option<&str>) -> ErrorPayload {
        let (message, recoverable) = match self {
            // Describen datos del propio usuario (nombres, límites): es seguro mostrarlos.
            Self::Validation { .. }
            | Self::NotFound { .. }
            | Self::AlreadyExists { .. }
            | Self::Cycle { .. }
            | Self::WipLimitExceeded { .. }
            | Self::AcceptanceRequired { .. }
            | Self::RunActive { .. }
            | Self::ClaimedForRun => (self.to_string(), true),
            // La persona puede volver a intentarlo cuando el agente termine su turno o reciba la
            // indicación pendiente.
            Self::InstructionClosed { .. } => (self.to_string(), true),
            // El intento ya cambió de estado: reintentar lo mismo no sirve.
            Self::InvalidRunTransition { .. } | Self::ApprovalClosed { .. } => {
                (self.to_string(), false)
            }
            // Reintentar lo mismo no sirve: el agente debe cambiar de historia o reclamar.
            Self::Claimed | Self::NotReady | Self::ClaimLimit { .. } | Self::ClaimEnded { .. } => {
                (self.to_string(), false)
            }
            Self::Conflict { .. } => (
                "Otra edición cambió estos datos. Revisa el estado actual y vuelve a intentarlo."
                    .into(),
                true,
            ),
            Self::Unauthorized => (
                "Credencial no válida o revocada. Crea una nueva en Kanban IA.".into(),
                false,
            ),
            Self::Forbidden { reason } => (reason.clone(), false),
            Self::IdempotencyConflict => (
                "Este identificador de petición ya se usó para otra operación.".into(),
                false,
            ),
            Self::StorageLocked => (
                "Kanban IA ya está abierto con estos datos en otra ventana o proceso. \
                 Ciérralo y vuelve a intentarlo."
                    .into(),
                true,
            ),
            Self::NewerSchema(_) => (
                "Los datos fueron creados por una versión más reciente de Kanban IA. \
                 Actualiza la aplicación; no se modificó nada."
                    .into(),
                true,
            ),
            Self::MigrationFailed(_) => (
                "No se pudo actualizar la base de datos. Los datos anteriores se conservaron \
                 sin cambios."
                    .into(),
                true,
            ),
            Self::StorageIo(_) | Self::Database(_) => {
                ("No se pudo acceder al almacenamiento local.".into(), true)
            }
            Self::Serialization(_) => ("Error interno inesperado.".into(), false),
            Self::SecretStoreUnavailable => (
                "No se pudo usar el llavero del sistema (no está disponible, está bloqueado o \
                 se denegó el acceso). Vuelve a intentarlo."
                    .into(),
                true,
            ),
            Self::SecretStoreTimeout => (
                "El llavero del sistema no respondió a tiempo: no se sabe si se aplicó el cambio. \
                 Comprueba el estado de la clave antes de repetirlo."
                    .into(),
                true,
            ),
        };

        ErrorPayload {
            code: self.code(),
            message,
            recoverable,
            request_id: request_id.map(str::to_owned),
            field: match self {
                Self::Validation { field, .. }
                | Self::AlreadyExists { field, .. }
                | Self::Cycle { field, .. } => Some((*field).to_owned()),
                _ => None,
            },
            current: match self {
                Self::Conflict { current } => Some(current.clone()),
                _ => None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_details_never_reach_the_payload() {
        let error = CoreError::Database(sqlx::Error::Protocol(
            "secret table name at /Users/someone/path".into(),
        ));
        let payload = error.to_payload(Some("req-1"));

        assert_eq!(payload.code, ErrorCode::StorageUnavailable);
        assert!(!payload.message.contains("secret"));
        assert!(!payload.message.contains("/Users"));
        assert_eq!(payload.request_id.as_deref(), Some("req-1"));
    }

    #[test]
    fn conflict_carries_current_state() {
        let error = CoreError::Conflict {
            current: serde_json::json!({ "revision": 3 }),
        };
        let json = serde_json::to_value(error.to_payload(None)).unwrap();

        assert_eq!(json["code"], "conflict");
        assert_eq!(json["current"]["revision"], 3);
        assert!(json.get("requestId").is_none());
    }
}
