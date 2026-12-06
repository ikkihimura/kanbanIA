//! Uso y coste que informa el agente (HU-038). Datos reportados, no verificados:
//!
//! - coste: `usage_update.cost = {amount, currency}`, total **acumulado y estimado** de la
//!   sesión (Claude Code: `total_cost_usd` del SDK, «an estimate, not a billing statement»;
//!   Codex 2.5.0 no lo informa). Solo se acepta `currency == "USD"` exacto y un `amount` finito
//!   ≥ 0; se guarda en millonésimas de dólar redondeadas;
//! - tokens: `usage` de la respuesta a `session/prompt` (`inputTokens` sin la caché,
//!   `outputTokens`, `cachedReadTokens`, `cachedWriteTokens`), enteros ≥ 0; lo inválido se
//!   ignora campo a campo.
//!
//! Ningún adaptador distingue el uso por subagente: es siempre del intento.

use serde_json::Value;

/// Totales que informó el agente en la sesión. `None` = no informado (nunca 0 por defecto).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReportedUsage {
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    /// Lectura + escritura de la caché (si viene alguna de las dos).
    pub cached_input_tokens: Option<i64>,
    /// Coste estimado acumulado en millonésimas de dólar.
    pub cost_usd_micros: Option<i64>,
}

impl ReportedUsage {
    /// Anota un coste informado. El coste vigilado **nunca baja** durante la sesión: se guarda
    /// el mayor de los vistos (el SDK de Claude Code informa un total acumulado, pero un
    /// resultado de error puede traer ceros y `/clear` reinicia su cuenta; un agente tampoco
    /// puede «rebajar» su gasto para esquivar el tope). Devuelve si cambió.
    pub(crate) fn raise_cost(&mut self, micros: i64) -> bool {
        match self.cost_usd_micros {
            Some(current) if micros <= current => false,
            _ => {
                self.cost_usd_micros = Some(micros);
                true
            }
        }
    }
}

/// Coste leído de un `usage_update`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CostReading {
    /// Sin coste (o con una forma que no se reconoce).
    Absent,
    /// En dólares, en millonésimas.
    Usd(i64),
    /// En otra moneda: se ignora (no se convierte).
    OtherCurrency,
    /// En dólares, finito, pero por encima de [`MAX_REPORTED_USD`]: no se registra (no es un
    /// dato creíble y guardar un máximo inventado lo haría pasar por real), pero cuenta como
    /// por encima de cualquier tope (falla cerrado: el turno se detiene si el intento tiene
    /// tope).
    Excessive,
}

/// Mayor importe que se registra (en dólares); el mayor tope admitido es 1 000 USD.
const MAX_REPORTED_USD: f64 = 1.0e9;

/// Coste de un `usage_update` (el campo `update`).
pub(crate) fn cost_of_update(update: &Value) -> CostReading {
    let Some(cost) = update.get("cost").filter(|c| c.is_object()) else {
        return CostReading::Absent;
    };
    let Some(amount) = cost.get("amount").and_then(Value::as_f64) else {
        return CostReading::Absent;
    };
    if cost.get("currency").and_then(Value::as_str) != Some("USD") {
        return CostReading::OtherCurrency;
    }
    if !amount.is_finite() || amount < 0.0 {
        return CostReading::Absent;
    }
    if amount > MAX_REPORTED_USD {
        return CostReading::Excessive;
    }
    // Acotado arriba: cabe en i64 sin pérdida relevante.
    let micros = (amount * 1_000_000.0).round() as i64;
    CostReading::Usd(micros)
}

/// Tokens de la respuesta a `session/prompt` (el `result`). `None` en lo que no viene o no es
/// un entero ≥ 0.
pub(crate) fn tokens_of_prompt_result(result: &Value) -> ReportedUsage {
    let usage = result.get("usage");
    let count = |key: &str| {
        usage
            .and_then(|u| u.get(key))
            .and_then(Value::as_u64)
            .and_then(|n| i64::try_from(n).ok())
    };
    let (read, write) = (count("cachedReadTokens"), count("cachedWriteTokens"));
    let cached = match (read, write) {
        (None, None) => None,
        (read, write) => read.unwrap_or(0).checked_add(write.unwrap_or(0)),
    };
    ReportedUsage {
        input_tokens: count("inputTokens"),
        output_tokens: count("outputTokens"),
        cached_input_tokens: cached,
        cost_usd_micros: None,
    }
}

/// Tope de gasto en dólares para `maxBudgetUsd` de Claude Code.
pub(crate) fn usd_of_micros(micros: i64) -> f64 {
    // Los topes están acotados (≤ 1 000 USD): la conversión es exacta a efectos prácticos.
    micros as f64 / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_watched_cost_never_goes_down() {
        let mut usage = ReportedUsage::default();
        assert!(usage.raise_cost(800_000));
        assert!(!usage.raise_cost(300_000));
        assert!(!usage.raise_cost(0));
        assert_eq!(usage.cost_usd_micros, Some(800_000));
        assert!(!usage.raise_cost(800_000));
        assert!(usage.raise_cost(1_200_000));
        assert_eq!(usage.cost_usd_micros, Some(1_200_000));
        // El primer valor se guarda aunque sea 0.
        let mut fresh = ReportedUsage::default();
        assert!(fresh.raise_cost(0));
        assert_eq!(fresh.cost_usd_micros, Some(0));
    }

    #[test]
    fn only_finite_non_negative_usd_is_a_cost() {
        let cost = |c: Value| cost_of_update(&json!({"sessionUpdate":"usage_update","cost":c}));
        assert_eq!(
            cost(json!({"amount":0.25,"currency":"USD"})),
            CostReading::Usd(250_000)
        );
        assert_eq!(
            cost(json!({"amount":1.0000004,"currency":"USD"})),
            CostReading::Usd(1_000_000)
        );
        assert_eq!(
            cost(json!({"amount":0,"currency":"USD"})),
            CostReading::Usd(0)
        );
        assert_eq!(
            cost(json!({"amount":0.25,"currency":"EUR"})),
            CostReading::OtherCurrency
        );
        assert_eq!(
            cost(json!({"amount":0.25,"currency":"usd"})),
            CostReading::OtherCurrency
        );
        assert_eq!(cost(json!({"amount":0.25})), CostReading::OtherCurrency);
        assert_eq!(
            cost(json!({"amount":-1,"currency":"USD"})),
            CostReading::Absent
        );
        assert_eq!(
            cost(json!({"amount":"1","currency":"USD"})),
            CostReading::Absent
        );
        // Por encima del máximo creíble: no se registra, pero supera cualquier tope.
        assert_eq!(
            cost(json!({"amount":1e300,"currency":"USD"})),
            CostReading::Excessive
        );
        assert_eq!(
            cost(json!({"amount":1_000_000_001.0,"currency":"USD"})),
            CostReading::Excessive
        );
        assert_eq!(
            cost(json!({"amount":1e9,"currency":"USD"})),
            CostReading::Usd(1_000_000_000_000_000)
        );
        assert_eq!(cost(Value::Null), CostReading::Absent);
        assert_eq!(
            cost_of_update(&json!({"sessionUpdate":"usage_update","used":1,"size":2})),
            CostReading::Absent
        );
    }

    #[test]
    fn tokens_come_from_the_prompt_response() {
        let usage = tokens_of_prompt_result(&json!({"stopReason":"end_turn","usage":{
            "inputTokens":120,"outputTokens":45,"cachedReadTokens":1000,"cachedWriteTokens":30,
            "totalTokens":1195}}));
        assert_eq!(
            usage,
            ReportedUsage {
                input_tokens: Some(120),
                output_tokens: Some(45),
                cached_input_tokens: Some(1030),
                cost_usd_micros: None,
            }
        );
        let partial = tokens_of_prompt_result(&json!({"usage":{
            "inputTokens":-3,"outputTokens":"x","cachedReadTokens":7}}));
        assert_eq!(
            partial,
            ReportedUsage {
                cached_input_tokens: Some(7),
                ..ReportedUsage::default()
            }
        );
        assert_eq!(
            tokens_of_prompt_result(&json!({"stopReason":"end_turn"})),
            ReportedUsage::default()
        );
    }

    #[test]
    fn limits_become_dollars() {
        assert!((usd_of_micros(10_000) - 0.01).abs() < f64::EPSILON);
        assert!((usd_of_micros(1_000_000_000) - 1000.0).abs() < f64::EPSILON);
    }
}
