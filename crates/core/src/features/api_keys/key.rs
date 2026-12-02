use crate::error::CoreError;
use crate::platform::secrets::SecretValue;

/// Longitud mínima y máxima de una clave de API de Anthropic (en caracteres ASCII).
pub const MIN_API_KEY_CHARS: usize = 20;
pub const MAX_API_KEY_CHARS: usize = 300;
const PREFIX: &str = "sk-ant-";

/// Clave de API de Anthropic validada: `sk-ant-` seguido solo de `[A-Za-z0-9_-]`, de 20 a 300
/// caracteres en total. Se borra de la memoria al soltarse y nunca se muestra en `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct AnthropicApiKey(SecretValue);

impl AnthropicApiKey {
    /// Valida el texto escrito por la persona (recorta solo los espacios de los extremos).
    /// Errores → `validation` en `key`, con un mensaje que nunca incluye la clave.
    pub fn parse(text: &str) -> Result<Self, CoreError> {
        let key = text.trim();
        let invalid = |reason: &str| CoreError::Validation {
            field: "key",
            reason: reason.to_owned(),
        };
        if key.is_empty() {
            return Err(invalid("Pega la clave de API de Anthropic."));
        }
        if !key.starts_with(PREFIX) {
            return Err(invalid(
                "Una clave de API de Anthropic empieza por «sk-ant-» (la creas en la consola de \
                 Anthropic).",
            ));
        }
        if !key[PREFIX.len()..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(invalid(
                "La clave contiene espacios o caracteres no válidos: cópiala de nuevo.",
            ));
        }
        if !(MIN_API_KEY_CHARS..=MAX_API_KEY_CHARS).contains(&key.len()) {
            return Err(invalid(&format!(
                "La clave debe tener entre {MIN_API_KEY_CHARS} y {MAX_API_KEY_CHARS} caracteres."
            )));
        }
        Ok(Self(SecretValue::new(key.to_owned())))
    }

    pub fn secret(&self) -> &SecretValue {
        &self.0
    }

    /// El texto en claro: solo para el llavero o el entorno del proceso del agente.
    pub fn expose(&self) -> &str {
        self.0.expose()
    }
}

impl std::fmt::Debug for AnthropicApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AnthropicApiKey(…)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_validated_without_echoing_them() {
        let good = format!("sk-ant-api03-{}", "A1_b-".repeat(10));
        let key = AnthropicApiKey::parse(&format!("  {good}\n")).unwrap();
        assert_eq!(key.expose(), good);
        assert_eq!(format!("{key:?}"), "AnthropicApiKey(…)");
        for bad in [
            String::new(),
            "   ".into(),
            "sk-proj-abcdefghijklmnopqrstuvwxyz".into(),
            "sk-ant-corta".into(),
            format!("sk-ant-{}", "a".repeat(300)),
            "sk-ant-api03-con espacio-abcdefghij".into(),
            "sk-ant-api03-ñandú-abcdefghijklmnop".into(),
            "sk-ant-api03-tab\tabcdefghijklmnop".into(),
            "sk-ant-api03-punto.abcdefghijklmnop".into(),
            "sk-ant-api03-barra/abcdefghijklmnop".into(),
            "sk-ant-api03-igual=abcdefghijklmnop".into(),
            "sk-ant-api03-comilla\"abcdefghijklm".into(),
        ] {
            match AnthropicApiKey::parse(&bad) {
                Err(CoreError::Validation {
                    field: "key",
                    reason,
                }) => {
                    assert!(
                        bad.trim().is_empty() || !reason.contains(bad.trim()),
                        "{reason}"
                    );
                }
                other => panic!("{bad:?} → {other:?}"),
            }
        }
        assert!(AnthropicApiKey::parse(&format!("sk-ant-{}", "a".repeat(13))).is_ok());
        assert!(AnthropicApiKey::parse(&format!("sk-ant-{}", "a".repeat(293))).is_ok());
    }
}
