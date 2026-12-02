//! Comprobación del servicio del modelo local (HU-037, CA-2): `GET <ruta>/models` por loopback
//! antes de despachar un intento con modelo local y en «Comprobar servicio local».
//!
//! - Solo conecta a direcciones de loopback (las recibe ya analizadas del núcleo; aun así se
//!   rechaza cualquier otra) y nunca resuelve nombres: `localhost` es `127.0.0.1` y después
//!   `::1`.
//! - Cliente HTTP/1.1 de `hyper` sobre un `TcpStream` propio: sin proxy (no lee `HTTP_PROXY`),
//!   sin redirecciones (un 3xx es respuesta no válida), sin TLS, sin cabeceras de autenticación.
//! - Límite de tiempo total ([`PROBE_TIMEOUT`]) y cuerpo ≤ [`MAX_MODELS_BODY_BYTES`].
//! - La respuesta es dato no confiable: solo se extraen los `data[].id` de texto (como mucho
//!   [`MAX_RAW_MODELS`], cada uno ≤ [`MAX_RAW_MODEL_BYTES`]); los valida el núcleo. El cuerpo
//!   nunca se muestra ni se registra.

use std::net::SocketAddr;
use std::time::Duration;

use http_body_util::{BodyExt, Empty, Limited};
use hyper::body::Bytes;
use hyper::{Request, header};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;

/// Tiempo máximo de la comprobación completa (conectar, pedir y leer).
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Tamaño máximo del cuerpo de la lista de modelos.
pub const MAX_MODELS_BODY_BYTES: usize = 1024 * 1024;
/// Identificadores que se extraen como mucho de la lista (el núcleo devuelve menos).
pub const MAX_RAW_MODELS: usize = 1000;
/// Longitud máxima de un identificador extraído (los más largos se descartan).
pub const MAX_RAW_MODEL_BYTES: usize = 256;

/// Lo que se observó al pedir la lista de modelos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelsProbe {
    /// Respuesta 2xx con JSON `{"data":[{"id":"…"}, …]}`: los `id` de texto, sin validar.
    Listed(Vec<String>),
    /// No se pudo conectar a ninguna dirección, o no respondió a tiempo.
    NotResponding,
    /// Respondió, pero no con una lista válida (estado no 2xx, redirección, cuerpo demasiado
    /// grande o cortado, JSON sin `data` de objetos).
    InvalidResponse,
}

/// Pide `path` (p. ej. `/v1/models`) a la primera dirección de `addrs` que acepte la conexión,
/// con la cabecera `Host` indicada, en [`PROBE_TIMEOUT`] como mucho.
pub async fn probe_models(addrs: &[SocketAddr], host_header: &str, path: &str) -> ModelsProbe {
    probe_models_with_timeout(addrs, host_header, path, PROBE_TIMEOUT).await
}

/// Igual que [`probe_models`] con otro límite (pruebas).
pub async fn probe_models_with_timeout(
    addrs: &[SocketAddr],
    host_header: &str,
    path: &str,
    timeout: Duration,
) -> ModelsProbe {
    // Defensa en profundidad: el núcleo ya solo da loopback.
    if addrs.is_empty() || addrs.iter().any(|addr| !addr.ip().is_loopback()) {
        return ModelsProbe::NotResponding;
    }
    if !path.starts_with('/') || path.bytes().any(|b| !b.is_ascii_graphic()) {
        return ModelsProbe::InvalidResponse;
    }
    tokio::time::timeout(timeout, request(addrs, host_header, path))
        .await
        .unwrap_or(ModelsProbe::NotResponding)
}

async fn request(addrs: &[SocketAddr], host_header: &str, path: &str) -> ModelsProbe {
    let mut stream = None;
    for addr in addrs {
        if let Ok(connected) = TcpStream::connect(addr).await {
            stream = Some(connected);
            break;
        }
    }
    let Some(stream) = stream else {
        return ModelsProbe::NotResponding;
    };
    let Ok((mut sender, connection)) =
        hyper::client::conn::http1::handshake::<_, Empty<Bytes>>(TokioIo::new(stream)).await
    else {
        return ModelsProbe::NotResponding;
    };
    // La conexión se suelta con la tarea al terminar la petición o al vencer el límite.
    let driver = tokio::spawn(async move {
        let _ = connection.await;
    });
    let result = send(&mut sender, host_header, path).await;
    driver.abort();
    result
}

async fn send(
    sender: &mut hyper::client::conn::http1::SendRequest<Empty<Bytes>>,
    host_header: &str,
    path: &str,
) -> ModelsProbe {
    let Ok(request) = Request::get(path)
        .header(header::HOST, host_header)
        .header(header::ACCEPT, "application/json")
        .body(Empty::new())
    else {
        return ModelsProbe::InvalidResponse;
    };
    let Ok(response) = sender.send_request(request).await else {
        // Aceptó la conexión pero la cerró sin responder HTTP.
        return ModelsProbe::InvalidResponse;
    };
    if !response.status().is_success() {
        return ModelsProbe::InvalidResponse;
    }
    let Ok(body) = Limited::new(response.into_body(), MAX_MODELS_BODY_BYTES)
        .collect()
        .await
    else {
        return ModelsProbe::InvalidResponse;
    };
    parse_models(&body.to_bytes())
}

/// Extrae los `data[].id` de una lista de modelos al estilo de OpenAI.
pub fn parse_models(body: &[u8]) -> ModelsProbe {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
        return ModelsProbe::InvalidResponse;
    };
    let Some(data) = value.get("data").and_then(serde_json::Value::as_array) else {
        return ModelsProbe::InvalidResponse;
    };
    if data.iter().any(|entry| !entry.is_object()) {
        return ModelsProbe::InvalidResponse;
    }
    ModelsProbe::Listed(
        data.iter()
            .filter_map(|entry| entry.get("id").and_then(serde_json::Value::as_str))
            .filter(|id| id.len() <= MAX_RAW_MODEL_BYTES)
            .take(MAX_RAW_MODELS)
            .map(str::to_owned)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_lists_are_parsed_defensively() {
        assert_eq!(
            parse_models(br#"{"object":"list","data":[{"id":"qwen3:0.6b"},{"id":7},{"x":1}]}"#),
            ModelsProbe::Listed(vec!["qwen3:0.6b".into()])
        );
        assert_eq!(
            parse_models(br#"{"data":[]}"#),
            ModelsProbe::Listed(Vec::new())
        );
        for body in [
            &b"no es json"[..],
            br#"{"models":[]}"#,
            br#"{"data":{"id":"x"}}"#,
            br#"{"data":["x"]}"#,
            br#"[]"#,
        ] {
            assert_eq!(parse_models(body), ModelsProbe::InvalidResponse);
        }
        let long = format!(
            r#"{{"data":[{{"id":"{}"}},{{"id":"ok"}}]}}"#,
            "a".repeat(300)
        );
        assert_eq!(
            parse_models(long.as_bytes()),
            ModelsProbe::Listed(vec!["ok".into()])
        );
    }

    #[tokio::test]
    async fn only_loopback_addresses_are_contacted() {
        let remote: SocketAddr = "192.0.2.1:80".parse().unwrap();
        assert_eq!(
            probe_models(&[remote], "192.0.2.1:80", "/v1/models").await,
            ModelsProbe::NotResponding
        );
        assert_eq!(
            probe_models(&[], "x", "/v1/models").await,
            ModelsProbe::NotResponding
        );
    }
}
