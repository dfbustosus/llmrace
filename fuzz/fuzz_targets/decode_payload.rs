#![no_main]

use libfuzzer_sys::fuzz_target;
use llmrace::provider::{decode_payload, Wire};

fuzz_target!(|data: &[u8]| {
    // decode_payload parses untrusted provider JSON across every wire —
    // it must never panic regardless of input, and any emitted StreamEvent
    // must uphold non-empty delta and bounded server_total_ms invariants.
    if let Ok(text) = std::str::from_utf8(data) {
        for wire in [
            Wire::OpenAiCompat,
            Wire::OpenAiResponses,
            Wire::Anthropic,
            Wire::Gemini,
            Wire::Cohere,
            Wire::Vertex,
            Wire::Ollama,
        ] {
            if let Some(ev) = decode_payload(text, wire) {
                assert_ne!(ev.token.as_deref(), Some(""));
                assert_ne!(ev.tool_args.as_deref(), Some(""));
                assert_ne!(ev.tool_name.as_deref(), Some(""));
                assert!(ev
                    .tool_name
                    .as_deref()
                    .is_none_or(|n| n.len() <= llmrace::tools::MAX_TOOL_NAME_BYTES));
                if let Some(ms) = ev.server_total_ms {
                    assert!(ms.is_finite() && (0.0..=86_400_000.0).contains(&ms));
                }
            }
        }
    }
});
