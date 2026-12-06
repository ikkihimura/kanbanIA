use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use ts_rs::TS;

use super::avatar::AvatarSpec;
use super::validate_text;
use crate::error::CoreError;
use crate::platform::idempotency::MutationKey;
use crate::platform::storage::Store;
use crate::platform::text::{contains_secret_like, has_invisible_formatting};

pub(crate) const ENTITY: &str = "Agente";
const OPERATION: &str = "agents.create";
/// Caracteres máximos del rol de un agente.
pub const MAX_AGENT_ROLE_CHARS: usize = 60;
/// Caracteres máximos de la especialidad de un agente (HU-031).
pub const MAX_AGENT_SPECIALTY_CHARS: usize = 40;
/// Caracteres máximos de las instrucciones propias de un agente (HU-031).
pub const MAX_AGENT_INSTRUCTIONS_CHARS: usize = 4_000;

/// Qué puede hacer un agente (conjunto fijo). Es informativo hasta que existan sesiones (M2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Capability {
    Plan,
    Implement,
    Review,
    Test,
    Document,
}

/// Agente de IA del equipo. La identidad (id, número, nombre, avatar) no depende del modelo:
/// cambiar proveedor o modelo conserva al mismo agente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Agent {
    pub id: String,
    /// Se muestra como A-n.
    #[ts(type = "number")]
    pub number: i64,
    pub name: String,
    pub role: String,
    /// Texto informativo: no implica conexión con ningún proveedor.
    pub provider: String,
    pub model: String,
    pub capabilities: Vec<Capability>,
    pub avatar: AvatarSpec,
    /// Especialidad en una línea (p. ej. «frontend»); vacía = sin especialidad (HU-031).
    #[serde(default)]
    pub specialty: String,
    /// Instrucciones propias cuando actúa como subagente de un intento (HU-031); vacías = las
    /// genera el núcleo. Nunca se sirven a agentes (servicio local o MCP).
    #[serde(default)]
    pub instructions: String,
    /// Historias no archivadas asignadas. Asignar no implica actividad.
    #[ts(type = "number")]
    pub assigned_stories: i64,
    #[ts(type = "number")]
    pub revision: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AgentFields {
    pub name: String,
    pub role: String,
    pub provider: String,
    pub model: String,
    pub capabilities: Vec<Capability>,
    pub avatar: AvatarSpec,
    /// Especialidad en una línea, hasta 40 caracteres. Ausente o vacía = sin especialidad.
    // Vacía no se serializa: el hash de idempotencia de las peticiones anteriores a HU-031 no
    // cambia.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(as = "Option<String>", optional)]
    pub specialty: String,
    /// Instrucciones propias (varias líneas, hasta 4 000 caracteres). Ausentes o vacías = las
    /// genera el núcleo.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[ts(as = "Option<String>", optional)]
    pub instructions: String,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CreateAgentInput {
    pub request_id: String,
    #[serde(flatten)]
    #[ts(flatten)]
    pub fields: AgentFields,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UpdateAgentInput {
    pub id: String,
    #[ts(type = "number")]
    pub expected_revision: i64,
    #[serde(flatten)]
    #[ts(flatten)]
    pub fields: AgentFields,
}

/// Campos de un agente ya validados. Solo los construye [`validate_agent_fields`]: quien
/// inserta un agente (crear o importar, HU-047) pasa siempre por las mismas reglas.
pub(crate) struct ValidFields {
    name: String,
    name_key: String,
    role: String,
    provider: String,
    model: String,
    capabilities: String,
    avatar: String,
    specialty: String,
    instructions: String,
}

impl ValidFields {
    /// Clave de unicidad del nombre (sin distinguir mayúsculas).
    pub(crate) fn name_key(&self) -> &str {
        &self.name_key
    }
}

fn secret_like(field: &'static str, label: &str) -> CoreError {
    CoreError::Validation {
        field,
        reason: format!(
            "{label} contiene algo con forma de secreto (token, clave de API o clave privada). \
             Quítalo."
        ),
    }
}

/// Especialidad: una línea como los demás textos y, además, sin nada con forma de secreto (se
/// copia a la instantánea de los intentos, que es inmutable).
fn validate_specialty(raw: &str) -> Result<String, CoreError> {
    let specialty = validate_text(
        "specialty",
        raw,
        0,
        MAX_AGENT_SPECIALTY_CHARS,
        "La especialidad",
    )?;
    if has_invisible_formatting(&specialty) {
        return Err(CoreError::Validation {
            field: "specialty",
            reason: "La especialidad contiene caracteres de formato invisibles.".into(),
        });
    }
    if contains_secret_like(&specialty) {
        return Err(secret_like("specialty", "La especialidad"));
    }
    Ok(specialty)
}

/// Instrucciones: recortadas, finales de línea `\n`, sin controles salvo saltos y tabuladores,
/// sin formato invisible y sin nada con forma de secreto.
fn validate_instructions(raw: &str) -> Result<String, CoreError> {
    let text = raw.replace("\r\n", "\n");
    let text = text.trim();
    let invalid = |reason: String| CoreError::Validation {
        field: "instructions",
        reason,
    };
    if text.chars().count() > MAX_AGENT_INSTRUCTIONS_CHARS {
        return Err(invalid(
            "Las instrucciones admiten como máximo 4 000 caracteres.".into(),
        ));
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        || has_invisible_formatting(text)
    {
        return Err(invalid(
            "Las instrucciones contienen caracteres de control o de formato invisibles.".into(),
        ));
    }
    if contains_secret_like(text) {
        return Err(secret_like("instructions", "Las instrucciones"));
    }
    Ok(text.to_owned())
}

/// Valida los campos de un agente sin escribir nada (también para la importación de HU-047).
pub(crate) fn validate_agent_fields(fields: &AgentFields) -> Result<ValidFields, CoreError> {
    validate(fields)
}

fn validate(fields: &AgentFields) -> Result<ValidFields, CoreError> {
    let name = validate_text("name", &fields.name, 1, 40, "El nombre")?;
    let mut capabilities = fields.capabilities.clone();
    capabilities.sort_unstable();
    capabilities.dedup();
    Ok(ValidFields {
        name_key: name.to_lowercase(),
        name,
        role: validate_text("role", &fields.role, 0, MAX_AGENT_ROLE_CHARS, "El rol")?,
        provider: validate_text("provider", &fields.provider, 0, 60, "El proveedor")?,
        model: validate_text("model", &fields.model, 0, 80, "El modelo")?,
        capabilities: serde_json::to_string(&capabilities)?,
        avatar: fields.avatar.validate()?.to_json()?,
        specialty: validate_specialty(&fields.specialty)?,
        instructions: validate_instructions(&fields.instructions)?,
    })
}

#[derive(sqlx::FromRow)]
struct AgentRow {
    id: String,
    number: i64,
    name: String,
    role: String,
    provider: String,
    model: String,
    capabilities: String,
    avatar: String,
    specialty: String,
    instructions: String,
    assigned_stories: i64,
    revision: i64,
}

impl TryFrom<AgentRow> for Agent {
    type Error = CoreError;

    fn try_from(row: AgentRow) -> Result<Self, CoreError> {
        Ok(Self {
            capabilities: serde_json::from_str(&row.capabilities)?,
            avatar: AvatarSpec::from_json(&row.avatar)?,
            id: row.id,
            number: row.number,
            name: row.name,
            role: row.role,
            provider: row.provider,
            model: row.model,
            specialty: row.specialty,
            instructions: row.instructions,
            assigned_stories: row.assigned_stories,
            revision: row.revision,
        })
    }
}

macro_rules! select_agent {
    ($tail:literal) => {
        concat!(
            "SELECT a.id, a.number, a.name, a.role, a.provider, a.model, a.capabilities, \
             a.avatar, a.specialty, a.instructions, a.revision, \
             (SELECT COUNT(*) FROM story_agents sa JOIN stories s ON s.id = sa.story_id \
              WHERE sa.agent_id = a.id AND s.archived_at IS NULL) AS assigned_stories \
             FROM agents a ",
            $tail
        )
    };
}

pub(crate) async fn load_agent(
    conn: &mut SqliteConnection,
    id: &str,
) -> Result<Option<Agent>, CoreError> {
    let row: Option<AgentRow> = sqlx::query_as(select_agent!("WHERE a.id = ?"))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    row.map(Agent::try_from).transpose()
}

pub async fn list_agents(store: &Store) -> Result<Vec<Agent>, CoreError> {
    let mut conn = store.reader().acquire().await?;
    let rows: Vec<AgentRow> = sqlx::query_as(select_agent!("ORDER BY a.number"))
        .fetch_all(&mut *conn)
        .await?;
    rows.into_iter().map(Agent::try_from).collect()
}

async fn ensure_name_free(
    conn: &mut SqliteConnection,
    name_key: &str,
    except_id: &str,
) -> Result<(), CoreError> {
    let taken: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM agents WHERE name_key = ? AND id <> ?)")
            .bind(name_key)
            .bind(except_id)
            .fetch_one(&mut *conn)
            .await?;
    if taken {
        return Err(CoreError::AlreadyExists {
            entity: "Un agente con ese nombre",
            field: "name",
        });
    }
    Ok(())
}

/// Id del agente con ese nombre (clave sin distinguir mayúsculas), si existe.
pub(crate) async fn find_agent_id_by_name_key(
    conn: &mut SqliteConnection,
    name_key: &str,
) -> Result<Option<String>, CoreError> {
    Ok(
        sqlx::query_scalar("SELECT id FROM agents WHERE name_key = ?")
            .bind(name_key)
            .fetch_optional(&mut *conn)
            .await?,
    )
}

/// Inserta un agente dentro de la transacción de quien llama: nombre libre, número siguiente y
/// fila. Es la única vía de alta (crear e importar, HU-047).
pub(crate) async fn insert_agent(
    conn: &mut SqliteConnection,
    valid: &ValidFields,
) -> Result<Agent, CoreError> {
    let id = uuid::Uuid::now_v7().to_string();
    ensure_name_free(conn, &valid.name_key, &id).await?;
    let number: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(number), 0) + 1 FROM agents")
        .fetch_one(&mut *conn)
        .await?;
    sqlx::query(
        "INSERT INTO agents (id, number, name, name_key, role, provider, model, \
         capabilities, avatar, specialty, instructions) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(number)
    .bind(&valid.name)
    .bind(&valid.name_key)
    .bind(&valid.role)
    .bind(&valid.provider)
    .bind(&valid.model)
    .bind(&valid.capabilities)
    .bind(&valid.avatar)
    .bind(&valid.specialty)
    .bind(&valid.instructions)
    .execute(&mut *conn)
    .await?;
    load_agent(conn, &id)
        .await?
        .ok_or(CoreError::NotFound { entity: ENTITY })
}

pub async fn create_agent(
    store: &Store,
    actor: &str,
    input: &CreateAgentInput,
) -> Result<Agent, CoreError> {
    let key = MutationKey::new(actor, OPERATION, &input.request_id)?;
    let valid = validate(&input.fields)?;

    store
        .write_idempotent(&key, &input.fields, move |conn| {
            Box::pin(async move { insert_agent(conn, &valid).await })
        })
        .await
}

/// Edita el agente. El id, el número y el avatar (salvo que se cambie explícitamente) se
/// conservan: cambiar de modelo no crea otro agente.
pub async fn update_agent(store: &Store, input: &UpdateAgentInput) -> Result<Agent, CoreError> {
    let valid = validate(&input.fields)?;
    let id = input.id.clone();
    let expected = input.expected_revision;

    store
        .write(move |conn| {
            Box::pin(async move {
                let current = load_agent(conn, &id)
                    .await?
                    .ok_or(CoreError::NotFound { entity: ENTITY })?;
                if current.revision != expected {
                    return Err(CoreError::Conflict {
                        current: serde_json::to_value(&current)?,
                    });
                }
                ensure_name_free(conn, &valid.name_key, &id).await?;
                sqlx::query(
                    "UPDATE agents SET name = ?, name_key = ?, role = ?, provider = ?, model = ?, \
                     capabilities = ?, avatar = ?, specialty = ?, instructions = ?, \
                     revision = revision + 1, \
                     updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') \
                     WHERE id = ? AND revision = ?",
                )
                .bind(&valid.name)
                .bind(&valid.name_key)
                .bind(&valid.role)
                .bind(&valid.provider)
                .bind(&valid.model)
                .bind(&valid.capabilities)
                .bind(&valid.avatar)
                .bind(&valid.specialty)
                .bind(&valid.instructions)
                .bind(&id)
                .bind(expected)
                .execute(&mut *conn)
                .await?;
                load_agent(conn, &id)
                    .await?
                    .ok_or(CoreError::NotFound { entity: ENTITY })
            })
        })
        .await
}
