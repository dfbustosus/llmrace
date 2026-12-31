//! The offline `llmrace --demo` race: simulated lanes with scripted answers.
//!
//! The lanes answer the real `json-strict` preset through the mock provider,
//! so the demo runs the same timing, grading, scoring, and report code as a
//! live race. Only the answers and their pacing are scripted. `demo-fast` has
//! the best raw speed and breaks the requested JSON Schema on half the
//! prompts, which is the case a speed-only benchmark gets wrong.

use crate::provider::ProviderSpec;
use std::time::Duration;

/// Built-in preset the demo lanes answer.
pub const PRESET: &str = "json-strict";

/// Measured rounds per lane: the four preset prompts, three times each.
pub const RUNS: usize = 12;

/// Label stamped on demo reports so they cannot pass for a real result.
pub const TAG: &str = "Simulated demo, not real providers";

/// Characters per simulated token.
const CHARS_PER_TOKEN: usize = 4;

struct Lane {
    model: &'static str,
    first_token_ms: u64,
    token_gap_ms: u64,
    follows_schema: bool,
}

const LANES: &[Lane] = &[
    Lane {
        model: "demo-fast",
        first_token_ms: 120,
        token_gap_ms: 9,
        follows_schema: false,
    },
    Lane {
        model: "demo-balanced",
        first_token_ms: 140,
        token_gap_ms: 10,
        follows_schema: true,
    },
    Lane {
        model: "demo-slow",
        first_token_ms: 320,
        token_gap_ms: 18,
        follows_schema: true,
    },
];

/// Marker in a preset prompt, the valid answer, and the `demo-fast` answer.
const ANSWERS: &[(&str, &str, &str)] = &[
    (
        "Service payments",
        r#"{"service":"payments","port":8443,"tls":true}"#,
        r#"{"service":"payments","port":8443,"tls":true}"#,
    ),
    (
        "Classify this alert",
        r#"{"severity":"critical","retryable":false}"#,
        // "urgent" is not in the schema's enum.
        r#"{"severity":"urgent","retryable":false}"#,
    ),
    (
        "programming language",
        r#"{"tags":["rust","python","go"]}"#,
        r#"{"tags":["rust","python","go"]}"#,
    ),
    (
        "Invoice total",
        r#"{"currency":"USD","amount_cents":4250}"#,
        // A string where the schema asks for an integer.
        r#"{"currency":"USD","amount_cents":"42.50"}"#,
    ),
];

/// One scripted answer and its pacing.
pub(crate) struct Reply {
    pub(crate) first_token: Duration,
    pub(crate) token_gap: Duration,
    pub(crate) tokens: Vec<String>,
}

/// The simulated lanes, as mock-provider specs.
#[must_use]
pub fn lanes() -> Vec<ProviderSpec> {
    LANES
        .iter()
        .map(|lane| {
            let mut spec = ProviderSpec::mock();
            spec.default_model = lane.model.into();
            spec
        })
        .collect()
}

/// Scripted reply for a demo model. `None` for every other mock model and for
/// prompts outside [`PRESET`], which keep the plain mock stream.
pub(crate) fn reply(model: &str, prompt: &str) -> Option<Reply> {
    let lane = LANES.iter().find(|lane| lane.model == model)?;
    let (_, valid, broken) = ANSWERS
        .iter()
        .find(|(marker, _, _)| prompt.contains(marker))?;
    let text = if lane.follows_schema { valid } else { broken };
    let chars: Vec<char> = text.chars().collect();
    Some(Reply {
        first_token: Duration::from_millis(lane.first_token_ms),
        token_gap: Duration::from_millis(lane.token_gap_ms),
        tokens: chars
            .chunks(CHARS_PER_TOKEN)
            .map(|chunk| chunk.iter().collect())
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_prompt_has_a_script_for_every_lane() {
        let prompts = crate::presets::load(PRESET).expect("demo preset");
        for spec in lanes() {
            for prompt in &prompts {
                assert!(
                    reply(&spec.default_model, &prompt.prompt).is_some(),
                    "{} has no answer for {}",
                    spec.default_model,
                    prompt.id
                );
            }
        }
    }

    #[test]
    fn other_mock_models_and_prompts_keep_the_plain_stream() {
        assert!(reply("mock-1", "Service payments listens").is_none());
        assert!(reply("demo-fast", "Write about a lighthouse").is_none());
    }

    #[test]
    fn tag_is_a_valid_report_label() {
        assert_eq!(crate::report::normalize_tag(TAG).as_deref(), Ok(TAG));
    }
}
