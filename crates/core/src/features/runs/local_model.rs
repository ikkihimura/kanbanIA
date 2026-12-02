//! Modelos locales (HU-037): Codex apuntado a un servicio compatible con la API de OpenAI
//! (`/v1/responses` y `/v1/models`) que corre en el equipo de la persona.
//!
//! El núcleo es la única autoridad sobre la URL y el nombre del modelo: los valida al guardarlos
//! ([`parse_local_model_base_url`], [`validate_local_model_name`]) y el supervisor solo recibe
//! el destino ya analizado ([`LocalModelEndpoint`]). Garantía de CA-3: la app solo habla con
//! `127.0.0.1`, `localhost` (que el runner conecta a `127.0.0.1`/`::1` sin resolver nombres) o
//! `[::1]`, por `http://` y con puerto explícito.
//!
//! La comprobación HTTP (`GET <url>/models`) la hace el runner (`kanbania_runner::local_model`):
//! el núcleo no enlaza un cliente HTTP. Aquí viven el contrato de su resultado para la UI
//! ([`LocalModelCheck`]) y la validación de lo que devuelve el servicio (dato no confiable).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};

use serde::Serialize;
use ts_rs::TS;

use crate::error::CoreError;

/// Longitud máxima de la URL base (también la impone la base).
pub const MAX_LOCAL_MODEL_URL_CHARS: usize = 200;
/// Longitud máxima del nombre del modelo (también la impone la base).
pub const MAX_LOCAL_MODEL_NAME_CHARS: usize = 100;
/// Modelos que se devuelven como mucho en [`LocalModelCheck`] (el resto se descarta).
pub const MAX_LISTED_LOCAL_MODELS: usize = 100;

/// Carpeta de Codex propia de los intentos con modelo local (`CODEX_HOME`), aparte de
/// `codex-home`: nunca contiene ni usa el `auth.json` de la cuenta de ChatGPT (así un intento
/// con modelo local no puede caer en la cuenta) y no mezcla historiales. La app escribe en ella
/// su `config.toml` (solo el proveedor y el modelo) antes de cada lanzamiento.
pub const CODEX_LOCAL_HOME_DIR: &str = "codex-local-home";

/// `<data_dir>/codex-local-home`.
pub fn codex_local_home(data_dir: &Path) -> PathBuf {
    data_dir.join(CODEX_LOCAL_HOME_DIR)
}

/// Host admitido en la URL del servicio local.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopbackHost {
    /// `127.0.0.1`.
    Ipv4,
    /// `localhost`: se conecta a `127.0.0.1` y, si no responde, a `::1`; nunca se resuelve.
    Localhost,
    /// `[::1]`.
    Ipv6,
}

impl LoopbackHost {
    fn text(self) -> &'static str {
        match self {
            Self::Ipv4 => "127.0.0.1",
            Self::Localhost => "localhost",
            Self::Ipv6 => "[::1]",
        }
    }
}

/// Destino ya validado del servicio local: lo que el runner necesita para conectar sin volver a
/// interpretar la URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalModelEndpoint {
    /// URL normalizada (sin barra final): la que se guarda y la que recibe Codex como
    /// `base_url`.
    pub base_url: String,
    pub host: LoopbackHost,
    pub port: u16,
    /// Ruta sin barra final (`""` o `/v1`, p. ej.).
    pub path: String,
}

impl LocalModelEndpoint {
    /// Direcciones a las que conectar, en orden. Siempre de loopback.
    pub fn socket_addrs(&self) -> Vec<SocketAddr> {
        let v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), self.port);
        let v6 = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), self.port);
        match self.host {
            LoopbackHost::Ipv4 => vec![v4],
            LoopbackHost::Ipv6 => vec![v6],
            LoopbackHost::Localhost => vec![v4, v6],
        }
    }

    /// Valor de la cabecera `Host`.
    pub fn host_header(&self) -> String {
        format!("{}:{}", self.host.text(), self.port)
    }

    /// Ruta de la lista de modelos (`<ruta>/models`).
    pub fn models_path(&self) -> String {
        format!("{}/models", self.path)
    }
}

/// Modelo local configurado y válido: destino del servicio y nombre del modelo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalModelTarget {
    pub endpoint: LocalModelEndpoint,
    pub name: String,
}

impl LocalModelTarget {
    /// Lo guardado en `run_settings`, si las dos partes están y son válidas.
    pub(super) fn from_saved(base_url: Option<&str>, name: Option<&str>) -> Option<Self> {
        let endpoint = parse_local_model_base_url(base_url?).ok()?;
        let name = validate_local_model_name(name?).ok()?;
        Some(Self { endpoint, name })
    }
}

fn invalid_url(reason: impl Into<String>) -> CoreError {
    CoreError::Validation {
        field: "localModelBaseUrl",
        reason: reason.into(),
    }
}

/// Valida y normaliza la URL base del servicio local:
/// - exactamente `http://` (sin TLS: es loopback);
/// - host exactamente `127.0.0.1`, `localhost` o `[::1]` (ni otras direcciones de loopback, ni
///   IPv4 mapeada en IPv6, ni nombres que empiecen igual);
/// - puerto explícito (1..65535, sin ceros a la izquierda);
/// - ruta opcional de segmentos `[A-Za-z0-9._~-]` sin `.`/`..` ni segmentos vacíos (se quita una
///   barra final);
/// - sin usuario, contraseña, consulta ni fragmento; ≤ 200 caracteres.
///
/// Errores → `validation` en `localModelBaseUrl`.
pub fn parse_local_model_base_url(text: &str) -> Result<LocalModelEndpoint, CoreError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(invalid_url("Indica la URL del servicio del modelo local."));
    }
    if text.chars().count() > MAX_LOCAL_MODEL_URL_CHARS {
        return Err(invalid_url(format!(
            "La URL admite hasta {MAX_LOCAL_MODEL_URL_CHARS} caracteres."
        )));
    }
    let format_hint = "Usa una URL de este equipo con puerto, p. ej. http://127.0.0.1:11434/v1.";
    let Some(rest) = text.strip_prefix("http://") else {
        return Err(invalid_url(format!(
            "La URL debe empezar por http:// (el servicio corre en este equipo). {format_hint}"
        )));
    };
    if rest.contains(['@', '?', '#']) {
        return Err(invalid_url(format!(
            "La URL no puede llevar usuario, contraseña, consulta ni fragmento. {format_hint}"
        )));
    }
    let (authority, path) = match rest.find('/') {
        Some(index) => rest.split_at(index),
        None => (rest, ""),
    };
    let (host, port) = if let Some(after) = authority.strip_prefix("[::1]") {
        (LoopbackHost::Ipv6, after)
    } else if let Some(after) = authority.strip_prefix("127.0.0.1") {
        (LoopbackHost::Ipv4, after)
    } else if let Some(after) = authority.strip_prefix("localhost") {
        (LoopbackHost::Localhost, after)
    } else {
        return Err(invalid_url(format!(
            "La app solo habla con servicios de este equipo: el host debe ser 127.0.0.1, \
             localhost o [::1]. {format_hint}"
        )));
    };
    // Tras el host solo puede venir `:<puerto>` (así `localhost.evil.com` o `127.0.0.10` no
    // pasan).
    let Some(port) = port.strip_prefix(':') else {
        return Err(invalid_url(if port.is_empty() {
            format!("Indica el puerto del servicio. {format_hint}")
        } else {
            format!(
                "La app solo habla con servicios de este equipo: el host debe ser 127.0.0.1, \
                 localhost o [::1]. {format_hint}"
            )
        }));
    };
    let port = parse_port(port).ok_or_else(|| {
        invalid_url(format!(
            "El puerto debe ser un número de 1 a 65535. {format_hint}"
        ))
    })?;
    let path = path.strip_suffix('/').unwrap_or(path);
    if !path.is_empty() {
        let valid = path.strip_prefix('/').is_some_and(|segments| {
            segments.split('/').all(|segment| {
                !segment.is_empty()
                    && segment != "."
                    && segment != ".."
                    && segment.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-')
                    })
            })
        });
        if !valid {
            return Err(invalid_url(format!(
                "La ruta de la URL solo admite letras, números y «. _ ~ -» entre barras. \
                 {format_hint}"
            )));
        }
    }
    Ok(LocalModelEndpoint {
        base_url: format!("http://{}:{port}{path}", host.text()),
        host,
        port,
        path: path.to_owned(),
    })
}

fn parse_port(text: &str) -> Option<u16> {
    let digits = !text.is_empty()
        && text.len() <= 5
        && text.bytes().all(|b| b.is_ascii_digit())
        && !text.starts_with('0');
    digits.then(|| text.parse::<u16>().ok()).flatten()
}

/// `true` si `name` es un nombre de modelo admitido: `[A-Za-z0-9._:/-]`, de 1 a 100.
pub fn is_valid_local_model_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_LOCAL_MODEL_NAME_CHARS
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'/' | b'-'))
}

/// Valida el nombre del modelo (recortado). Errores → `validation` en `localModelName`.
pub fn validate_local_model_name(text: &str) -> Result<String, CoreError> {
    let name = text.trim();
    if is_valid_local_model_name(name) {
        Ok(name.to_owned())
    } else {
        Err(CoreError::Validation {
            field: "localModelName",
            reason: format!(
                "El nombre del modelo admite de 1 a {MAX_LOCAL_MODEL_NAME_CHARS} letras, números \
                 y «. _ : / -» (p. ej. qwen3:0.6b)."
            ),
        })
    }
}

/// Resultado de comprobar el servicio local.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum LocalModelStatus {
    /// Responde con una lista de modelos válida (y, si se indicó un modelo, lo incluye).
    Ready,
    /// No se pudo conectar o no respondió a tiempo (5 s).
    NotResponding,
    /// Responde, pero su lista no incluye el modelo indicado.
    ModelMissing,
    /// Responde, pero no con una lista de modelos compatible (`{"data":[{"id":…}]}`, 2xx, sin
    /// redirecciones, ≤ 1 MiB).
    InvalidResponse,
}

/// «Comprobar servicio local» para «Sistema → Ejecuciones» (HU-037). Solo para la persona.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LocalModelCheck {
    pub status: LocalModelStatus,
    /// URL comprobada, normalizada.
    pub base_url: String,
    /// Modelo buscado; `null` = solo se pidió la lista.
    pub model: Option<String>,
    /// Modelos que declara el servicio (dato no confiable): solo nombres válidos, sin repetir y
    /// como mucho [`MAX_LISTED_LOCAL_MODELS`]. Vacía si no responde o la respuesta no es válida.
    pub models: Vec<String>,
}

/// Lo que observó el runner al pedir la lista de modelos (sin validar).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalModelProbe {
    /// Lista recibida: los `data[].id` tal cual.
    Listed(Vec<String>),
    NotResponding,
    InvalidResponse,
}

impl LocalModelCheck {
    /// Construye el resultado con lo que observó el runner: valida los nombres que declara el
    /// servicio (descarta los que no cumplen [`is_valid_local_model_name`]), quita repetidos y
    /// recorta a [`MAX_LISTED_LOCAL_MODELS`]. El modelo se busca por coincidencia exacta en
    /// toda la lista válida, antes de recortar.
    pub fn from_probe(
        endpoint: &LocalModelEndpoint,
        model: Option<&str>,
        probe: LocalModelProbe,
    ) -> Self {
        let (status, models) = match probe {
            LocalModelProbe::NotResponding => (LocalModelStatus::NotResponding, Vec::new()),
            LocalModelProbe::InvalidResponse => (LocalModelStatus::InvalidResponse, Vec::new()),
            LocalModelProbe::Listed(ids) => {
                let mut valid: Vec<String> = Vec::new();
                let mut found = false;
                for id in ids {
                    if !is_valid_local_model_name(&id) || valid.contains(&id) {
                        continue;
                    }
                    found |= model == Some(id.as_str());
                    valid.push(id);
                }
                valid.truncate(MAX_LISTED_LOCAL_MODELS);
                let status = if model.is_none() || found {
                    LocalModelStatus::Ready
                } else {
                    LocalModelStatus::ModelMissing
                };
                (status, valid)
            }
        };
        Self {
            status,
            base_url: endpoint.base_url.clone(),
            model: model.map(str::to_owned),
            models,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_urls_are_normalized() {
        let cases = [
            (
                "http://127.0.0.1:11434/v1",
                "http://127.0.0.1:11434/v1",
                LoopbackHost::Ipv4,
            ),
            (
                "  http://127.0.0.1:11434/v1/ ",
                "http://127.0.0.1:11434/v1",
                LoopbackHost::Ipv4,
            ),
            (
                "http://localhost:8080",
                "http://localhost:8080",
                LoopbackHost::Localhost,
            ),
            (
                "http://localhost:8080/",
                "http://localhost:8080",
                LoopbackHost::Localhost,
            ),
            (
                "http://[::1]:1/api/v1",
                "http://[::1]:1/api/v1",
                LoopbackHost::Ipv6,
            ),
            (
                "http://127.0.0.1:65535/a-b_c.d~e",
                "http://127.0.0.1:65535/a-b_c.d~e",
                LoopbackHost::Ipv4,
            ),
        ];
        for (text, normalized, host) in cases {
            let endpoint = parse_local_model_base_url(text).unwrap();
            assert_eq!(endpoint.base_url, normalized, "{text}");
            assert_eq!(endpoint.host, host, "{text}");
        }
        let endpoint = parse_local_model_base_url("http://localhost:11434/v1").unwrap();
        assert_eq!(endpoint.port, 11434);
        assert_eq!(endpoint.models_path(), "/v1/models");
        assert_eq!(endpoint.host_header(), "localhost:11434");
        assert!(endpoint.socket_addrs().iter().all(|a| a.ip().is_loopback()));
        assert_eq!(endpoint.socket_addrs().len(), 2);
        let bare = parse_local_model_base_url("http://127.0.0.1:9").unwrap();
        assert_eq!(bare.models_path(), "/models");
    }

    #[test]
    fn anything_that_is_not_loopback_http_with_a_port_is_rejected() {
        let long = format!("http://127.0.0.1:1/{}", "a".repeat(200));
        for text in [
            "",
            "   ",
            "http://example.com",
            "http://example.com:80",
            "https://127.0.0.1:11434/v1",
            "HTTP://127.0.0.1:1",
            "ftp://127.0.0.1:1",
            "127.0.0.1:11434",
            "http://127.0.0.1",
            "http://127.0.0.1/v1",
            "http://127.0.0.1:",
            "http://127.0.0.1:0",
            "http://127.0.0.1:65536",
            "http://127.0.0.1:011434",
            "http://127.0.0.1:+1",
            "http://127.0.0.1:1a",
            "http://user@127.0.0.1:1",
            "http://user:pass@127.0.0.1:1",
            "http://127.0.0.1:1@example.com:80",
            "http://127.0.0.2:1",
            "http://127.0.0.10:1",
            "http://127.1:1",
            "http://0.0.0.0:1",
            "http://localhost.evil.com:1",
            "http://localhost:1.evil.com",
            "http://LOCALHOST:1",
            "http://[::ffff:127.0.0.1]:1",
            "http://[::1]",
            "http://[0:0:0:0:0:0:0:1]:1",
            "http://127.0.0.1:1/v1?x=1",
            "http://127.0.0.1:1/v1#x",
            "http://127.0.0.1:1//v1",
            "http://127.0.0.1:1/v1//",
            "http://127.0.0.1:1/../v1",
            "http://127.0.0.1:1/./v1",
            "http://127.0.0.1:1/v 1",
            "http://127.0.0.1:1/v1%2F",
            "http://127.0.0.1:1/v\"1",
            "http://127.0.0.1:1/v\\1",
            "http://127.0.0.1:1/ñ",
            "http://127.0.0.1:1\n/v1",
            long.as_str(),
        ] {
            match parse_local_model_base_url(text) {
                Err(CoreError::Validation { field, .. }) => {
                    assert_eq!(field, "localModelBaseUrl", "{text}");
                }
                other => panic!("{text:?} → {other:?}"),
            }
        }
    }

    #[test]
    fn model_names_are_restricted() {
        for name in [
            "qwen3:0.6b",
            "llama3.2",
            "org/model-1_b",
            "a",
            &"m".repeat(100),
        ] {
            assert_eq!(validate_local_model_name(name).unwrap(), name);
        }
        assert_eq!(
            validate_local_model_name("  qwen3:0.6b ").unwrap(),
            "qwen3:0.6b"
        );
        for name in [
            "",
            " ",
            "qwen 3",
            "qwen\"3",
            "qwen\n3",
            "modelo-ñ",
            "a\\b",
            "x=y",
            &"m".repeat(101),
        ] {
            assert!(
                matches!(
                    validate_local_model_name(name),
                    Err(CoreError::Validation {
                        field: "localModelName",
                        ..
                    })
                ),
                "{name:?}"
            );
        }
    }

    #[test]
    fn listed_models_are_validated_deduplicated_and_bounded() {
        let endpoint = parse_local_model_base_url("http://127.0.0.1:11434/v1").unwrap();
        let mut ids: Vec<String> = vec![
            "qwen3:0.6b".into(),
            "qwen3:0.6b".into(),
            "con espacio".into(),
            "\u{202e}oculto".into(),
        ];
        ids.extend((0..150).map(|n| format!("m{n}")));
        ids.push("al-final".into());
        let check = LocalModelCheck::from_probe(
            &endpoint,
            Some("al-final"),
            LocalModelProbe::Listed(ids.clone()),
        );
        // Se busca en toda la lista válida, antes de recortar.
        assert_eq!(check.status, LocalModelStatus::Ready);
        assert_eq!(check.models.len(), MAX_LISTED_LOCAL_MODELS);
        assert_eq!(check.models[0], "qwen3:0.6b");
        assert_eq!(check.models[1], "m0");
        let missing =
            LocalModelCheck::from_probe(&endpoint, Some("otro"), LocalModelProbe::Listed(ids));
        assert_eq!(missing.status, LocalModelStatus::ModelMissing);
        let listed = LocalModelCheck::from_probe(&endpoint, None, LocalModelProbe::Listed(vec![]));
        assert_eq!(listed.status, LocalModelStatus::Ready);
        let down =
            LocalModelCheck::from_probe(&endpoint, Some("x"), LocalModelProbe::NotResponding);
        assert_eq!(down.status, LocalModelStatus::NotResponding);
        assert!(down.models.is_empty());
    }
}
