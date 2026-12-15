use super::Api;
use crate::embedding::openai_compat::LlmClient;
use axum::http::StatusCode;
use serde::Serialize;

pub(super) const DEFAULT_INPUT_BUDGET: u64 = 250_000;
pub(super) const DEFAULT_PROFILE_BUDGET: u64 = 400_000;

pub(super) fn input_budget(form: Option<u64>, default: u64) -> Api<u64> {
    match form.unwrap_or(default) {
        0 => Err((
            StatusCode::BAD_REQUEST,
            "Input token budget must be a positive integer",
        )),
        limit => Ok(limit),
    }
}

#[derive(Default, Serialize)]
pub(super) struct Estimate {
    pub sessions: usize,
    pub skipped: usize,
    pub requests_min: u64,
    pub requests_max: u64,
    pub chunks: Option<u64>,
    pub estimated_input_tokens_min: u64,
    pub estimated_input_tokens_max: u64,
    pub repeated_prefix_tokens: Option<u64>,
}

#[derive(Serialize)]
struct Price {
    currency: &'static str,
    minimum: f64,
    maximum: f64,
    source: Option<&'static str>,
}

#[derive(Serialize)]
pub(super) struct Preview {
    #[serde(flatten)]
    estimate: Estimate,
    model: String,
    max_input_tokens_budget: u64,
    price: Option<Price>,
}

impl Estimate {
    pub fn preview(self, model: &LlmClient, max_input_tokens_budget: u64) -> Preview {
        let config = model.configuration();
        let endpoint = reqwest::Url::parse(&config.base_url).ok();
        let price = if crate::embedding::openai_compat::is_ollama_url(&config.base_url) {
            Some(Price {
                currency: "USD",
                minimum: 0.0,
                maximum: 0.0,
                source: None,
            })
        } else if endpoint.as_ref().is_some_and(|url| {
            url.scheme() == "https" && url.host_str() == Some("api.deepseek.com")
        }) {
            // Official USD rates per million tokens, observed 2026-12-09.
            let rates = match config.model.as_str() {
                "deepseek-flash" | "deepseek-v4-flash" | "deepseek-v4-flash-vision-exp" => {
                    Some((0.15, 0.30, 1.20))
                }
                "deepseek-v4-pro" => Some((0.66, 1.32, 3.96)),
                _ => None,
            };
            rates.map(|(input_floor, input_peak, output_peak)| Price {
                currency: "USD",
                minimum: self.estimated_input_tokens_min as f64 * input_floor / 1_000_000.0,
                maximum: (self.estimated_input_tokens_max as f64 * input_peak
                    + self.requests_max as f64 * config.max_tokens.max(3000) as f64 * output_peak)
                    / 1_000_000.0,
                source: Some("https://api-docs.deepseek.com/quick_start/pricing/"),
            })
        } else {
            None
        };
        Preview {
            estimate: self,
            model: config.model.clone(),
            max_input_tokens_budget,
            price,
        }
    }
}
