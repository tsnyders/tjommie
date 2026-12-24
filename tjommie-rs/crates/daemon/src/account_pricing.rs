//! `account-pricing.ts`: local token prices for API-key accounts.

use protocol::model::Provider;

use crate::providers::TokenUsage;

pub const PRICING_REVISION: &str = "openai-standard-text-2026-10-22";
pub const PRICING_SOURCE: &str = "https://developers.openai.com/api/docs/pricing";

/// USD per million text tokens.
struct Rate {
    input: f64,
    cached_input: f64,
    output: f64,
    long_context: bool,
}

/// Checked against the official model pages on 2026-10-22. Exact IDs only: a future alias or model must not silently
/// inherit an older price.
fn rate(model: &str) -> Option<Rate> {
    let (input, cached_input, output, long_context) = match model {
        "gpt-6.1-sol" => (2.0, 0.1, 10.0, true),
        "gpt-6-luna" => (0.1, 0.01, 0.5, true),
        "gpt-6-astra" => (10.0, 1.0, 50.0, true),
        "gpt-5.4" => (2.5, 0.25, 15.0, true),
        "gpt-5.3-codex" => (1.75, 0.175, 14.0, false),
        _ => return None,
    };
    Some(Rate {
        input,
        cached_input,
        output,
        long_context,
    })
}

pub const GEMINI_PRICING_REVISION: &str = "gemini-api-standard-text-2026-12-24";
pub const GEMINI_PRICING_SOURCE: &str = "https://ai.google.dev/gemini-api/docs/pricing";

/// The Antigravity models a key account may run, checked on 2026-12-24 (standard paid tier; no long-context tier is
/// published). Exact IDs only, as above. From 2027-01-12 Google bills Gemini 4 cache writes at 1.25x input.
pub const GEMINI_MODELS: [(&str, &str, f64, f64, f64); 4] = [
    ("gemini-4-neon", "Gemini Neon", 3.0, 0.15, 15.0),
    ("gemini-4-carbon", "Gemini Carbon", 4.0, 0.2, 20.0),
    ("gemini-helium", "Gemini Helium", 1.5, 0.075, 7.5),
    ("gemini-4-hydrogen", "Gemini Hydrogen", 1.5, 0.075, 7.5),
];

fn gemini_rate(model: &str) -> Option<Rate> {
    GEMINI_MODELS.iter().find(|(id, ..)| *id == model).map(
        |&(_, _, input, cached_input, output)| Rate {
            input,
            cached_input,
            output,
            long_context: false,
        },
    )
}

fn rate_of(provider: Provider, model: &str) -> Option<(Rate, &'static str)> {
    match provider {
        Provider::Codex => rate(model).map(|rate| (rate, PRICING_REVISION)),
        Provider::Antigravity => gemini_rate(model).map(|rate| (rate, GEMINI_PRICING_REVISION)),
        // Claude, OpenCode and OpenRouter report USD themselves.
        Provider::Claude | Provider::Opencode | Provider::Openrouter | Provider::Unknown => None,
    }
}

pub fn has_pricing(provider: Provider, model: &str) -> bool {
    rate_of(provider, model).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PricedUsage {
    pub cost_usd: f64,
    pub pricing_revision: &'static str,
}

fn safe_count(value: f64) -> bool {
    value.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&value)
}

/// A local text-token estimate, never an invoice or a guaranteed billing ceiling. CLI turn totals lack request-level
/// context, cache-write duration, service tier, regional premiums and tool fees. The long-context tier is conservative
/// when a turn aggregates several short requests. Additional provider charges may remain.
pub fn price_usage(provider: Provider, model: &str, usage: TokenUsage) -> Option<PricedUsage> {
    let (rate, pricing_revision) = rate_of(provider, model)?;
    if ![
        usage.input,
        usage.cached_input,
        usage.output,
        usage.reasoning,
    ]
    .into_iter()
    .all(safe_count)
    {
        return None;
    }
    let long = rate.long_context && usage.input + usage.cached_input > 272_000.0;
    let (input_factor, output_factor) = if long { (2.0, 1.5) } else { (1.0, 1.0) };
    // input is already uncached. Reasoning is a subset of output, not an extra charge.
    let cost_usd = ((usage.input * rate.input + usage.cached_input * rate.cached_input)
        * input_factor
        + usage.output * rate.output * output_factor)
        / 1_000_000.0;
    cost_usd.is_finite().then_some(PricedUsage {
        cost_usd,
        pricing_revision,
    })
}
