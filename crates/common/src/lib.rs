//! Shared VaniFinOps types and the per-call cost model.
//!
//! This is the one place the rate model lives, so the seeder and (later) the
//! live gateway attribute cost identically. Rates are the project's working
//! assumptions in INR, not quoted provider prices — verify before external use.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stack {
    Us,
    India,
}

impl Stack {
    pub fn as_str(&self) -> &'static str {
        match self {
            Stack::Us => "us",
            Stack::India => "india",
        }
    }
}

/// Per-leg rate card for one stack.
#[derive(Debug, Clone, Copy)]
pub struct RateCard {
    pub telephony_per_min: f64,
    pub stt_per_min: f64,
    pub llm_in_per_1k: f64,
    pub llm_out_per_1k: f64,
    pub tts_per_1k_char: f64,
    pub telephony_provider: &'static str,
    pub stt_provider: &'static str,
    pub llm_provider: &'static str,
    pub tts_provider: &'static str,
}

pub const US: RateCard = RateCard {
    telephony_per_min: 1.20,
    stt_per_min: 1.00,
    llm_in_per_1k: 8.00,
    llm_out_per_1k: 12.00,
    tts_per_1k_char: 8.00,
    telephony_provider: "Twilio",
    stt_provider: "Deepgram",
    llm_provider: "Frontier-LLM",
    tts_provider: "ElevenLabs",
};

pub const INDIA: RateCard = RateCard {
    telephony_per_min: 0.60,
    stt_per_min: 0.50,
    llm_in_per_1k: 1.20,
    llm_out_per_1k: 2.10,
    tts_per_1k_char: 1.43,
    telephony_provider: "Plivo",
    stt_provider: "Sarvam-Saaras",
    llm_provider: "DeepSeek-Flash",
    tts_provider: "Sarvam-Bulbul",
};

pub fn rate_card(stack: Stack) -> RateCard {
    match stack {
        Stack::Us => US,
        Stack::India => INDIA,
    }
}

/// Raw usage for one call. The gateway fills this from provider callbacks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallUsage {
    pub duration_sec: u32,
    pub llm_input_tokens: u32,
    pub llm_output_tokens: u32,
    pub tts_chars: u32,
}

/// Attributed cost in INR, per leg.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CostBreakdown {
    pub telephony_inr: f64,
    pub stt_inr: f64,
    pub llm_inr: f64,
    pub tts_inr: f64,
}

impl CostBreakdown {
    pub fn total(&self) -> f64 {
        self.telephony_inr + self.stt_inr + self.llm_inr + self.tts_inr
    }
}

/// The core cost model. Deterministic: same usage + stack => same cost.
pub fn attribute_cost(stack: Stack, u: &CallUsage) -> CostBreakdown {
    let r = rate_card(stack);
    let minutes = u.duration_sec as f64 / 60.0;
    CostBreakdown {
        telephony_inr: r.telephony_per_min * minutes,
        stt_inr: r.stt_per_min * minutes,
        llm_inr: (u.llm_input_tokens as f64 / 1000.0) * r.llm_in_per_1k
            + (u.llm_output_tokens as f64 / 1000.0) * r.llm_out_per_1k,
        tts_inr: (u.tts_chars as f64 / 1000.0) * r.tts_per_1k_char,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn india_is_cheaper_than_us_for_same_usage() {
        let u = CallUsage {
            duration_sec: 120,
            llm_input_tokens: 800,
            llm_output_tokens: 400,
            tts_chars: 700,
        };
        let us = attribute_cost(Stack::Us, &u).total();
        let india = attribute_cost(Stack::India, &u).total();
        assert!(india < us, "india {india} should be < us {us}");
    }

    #[test]
    fn total_is_sum_of_legs() {
        let u = CallUsage {
            duration_sec: 60,
            llm_input_tokens: 400,
            llm_output_tokens: 200,
            tts_chars: 350,
        };
        let c = attribute_cost(Stack::India, &u);
        let expected = c.telephony_inr + c.stt_inr + c.llm_inr + c.tts_inr;
        assert!((c.total() - expected).abs() < 1e-9);
    }
}
