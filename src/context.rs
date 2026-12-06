//! Long-context prefill and KV-cache scaling sweep generator (`--context-tokens`).
//!
//! Generates deterministic, reproducible synthetic engineering reference
//! prompts at target token budgets (e.g. `1k,4k,16k`) so teams can benchmark
//! how TTFT, prefill speed, and `--prompt-cache` cold-vs-warm latency scale
//! across context lengths without needing external fixture files.

use crate::error::{Error, Result};

/// Maximum single context size accepted by [`parse_sizes`] (256,000 tokens).
pub const MAX_CONTEXT_TOKENS: usize = 256_000;

/// Maximum number of context sizes allowed in one sweep.
pub const MAX_CONTEXT_LEVELS: usize = 16;

/// Default question appended to synthetic context blocks when the caller does
/// not supply a custom `-p` prompt.
pub const DEFAULT_CONTEXT_QUESTION: &str = "Using only the reference telemetry above, state the exact CONTEXT_TARGET_TOKENS value and summarize the latency SLO in one concise sentence.";

const APPROX_CHARS_PER_TOKEN: usize = 4;

/// Parses a comma-separated list of target token counts (e.g. `"1k,4k,16k"` or
/// `"512,2000,8000"`).
///
/// Suffixes `k` / `K` multiply by `1000` (matching cloud LLM context and
/// billing units). Rejects empty lists, zero, duplicates, values above
/// [`MAX_CONTEXT_TOKENS`], and sweeps exceeding [`MAX_CONTEXT_LEVELS`].
pub fn parse_sizes(spec: &str) -> Result<Vec<usize>> {
    let mut out = Vec::new();
    for raw in spec.split(',') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }
        let (digits, mult) = if let Some(prefix) = token.strip_suffix(['k', 'K']) {
            (prefix.trim(), 1_000usize)
        } else {
            (token, 1usize)
        };
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            return Err(Error::Config(format!(
                "invalid --context-tokens entry '{token}' (expected positive integer with optional 'k' suffix, e.g. 1k,4k,16k)"
            )));
        }
        let base: usize = digits.parse().map_err(|_| {
            Error::Config(format!(
                "invalid --context-tokens entry '{token}': integer overflow"
            ))
        })?;
        let size = base.checked_mul(mult).ok_or_else(|| {
            Error::Config(format!(
                "invalid --context-tokens entry '{token}': size overflow"
            ))
        })?;
        if size == 0 || size > MAX_CONTEXT_TOKENS {
            return Err(Error::Config(format!(
                "--context-tokens value {size} out of range (expected 1..={MAX_CONTEXT_TOKENS})"
            )));
        }
        if out.contains(&size) {
            return Err(Error::Config(format!(
                "duplicate --context-tokens level {size}"
            )));
        }
        out.push(size);
        if out.len() > MAX_CONTEXT_LEVELS {
            return Err(Error::Config(format!(
                "--context-tokens accepts at most {MAX_CONTEXT_LEVELS} levels"
            )));
        }
    }
    if out.is_empty() {
        return Err(Error::Config(
            "empty --context-tokens list (expected e.g. 1k,4k,16k)".into(),
        ));
    }
    Ok(out)
}

/// Formats a token budget into a compact, stable variant label (e.g. `4000` →
/// `"ctx-4k"`, `512` → `"ctx-512"`).
#[must_use]
#[allow(clippy::manual_is_multiple_of)] // MSRV 1.88 compatibility
pub fn format_size_label(tokens: usize) -> String {
    if tokens >= 1_000 && tokens % 1_000 == 0 {
        format!("ctx-{}k", tokens / 1_000)
    } else {
        format!("ctx-{tokens}")
    }
}

/// Builds a deterministic synthetic prompt sized to approximately
/// `target_tokens` tokens (using ~4 UTF-8 bytes per token) ending with
/// `question`.
///
/// Varied deterministic service-telemetry records prevent tokenizer repetition
/// collapse while remaining 100% reproducible across runs and platforms for
/// stable `experiment_sha256` and `--baseline` gating.
#[must_use]
pub fn build_prompt(target_tokens: usize, question: &str) -> String {
    let clamped_tokens = target_tokens.clamp(1, MAX_CONTEXT_TOKENS);
    let target_bytes = clamped_tokens.saturating_mul(APPROX_CHARS_PER_TOKEN);
    let q = if question.trim().is_empty() {
        DEFAULT_CONTEXT_QUESTION
    } else {
        question.trim()
    };

    let header = format!(
        "=== LLMRACE SYNTHETIC CONTEXT BENCHMARK ===\nCONTEXT_TARGET_TOKENS={clamped_tokens}\nPRIMARY_LATENCY_SLO: Keep streaming TTFT p95 under 500 ms and ITL p99 under 80 ms across all active inference regions.\n\n"
    );
    let footer = format!("\n=== QUESTION ===\n{q}");
    let overhead = header.len().saturating_add(footer.len());

    let mut out = String::with_capacity(target_bytes.max(overhead));
    out.push_str(&header);

    if target_bytes > overhead {
        let regions = [
            "us-east-1",
            "us-west-2",
            "eu-central-1",
            "eu-west-1",
            "ap-northeast-1",
            "sa-east-1",
        ];
        let services = [
            "gateway-router",
            "kv-prefix-cache",
            "batch-scheduler",
            "token-streamer",
            "slo-evaluator",
            "metrics-collector",
        ];
        let statuses = ["nominal", "elevated-queue", "warm-cache", "cold-prefill"];

        let mut state: u64 = (clamped_tokens as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5;
        let mut seq: usize = 1;
        while out.len().saturating_add(footer.len()) < target_bytes {
            state = splitmix64(state);
            let region = regions[(state as usize) % regions.len()];
            let service = services[((state >> 8) as usize) % services.len()];
            let status = statuses[((state >> 16) as usize) % statuses.len()];
            let ttfb = 90 + ((state >> 24) % 900);
            let tps = 40 + ((state >> 36) % 240);
            let err_bp = (state >> 48) % 25;
            let line = format!(
                "record-{seq:05} region={region} service={service} state={status} ttfb_p95_ms={ttfb} goodput_tps={tps} err_bps={err_bp} note=\"synthetic telemetry entry {seq} for reproducible prefill scaling\"\n"
            );
            let remaining = target_bytes.saturating_sub(out.len().saturating_add(footer.len()));
            if line.len() <= remaining {
                out.push_str(&line);
            } else {
                // Trim cleanly on UTF-8 char boundary to match target byte budget closely.
                let prefix = crate::util::truncate_utf8_bytes(&line, remaining);
                out.push_str(prefix);
                break;
            }
            seq += 1;
        }
    }

    out.push_str(&footer);
    out
}

/// Builds `(variant_name, prompt)` pairs for every context length in `sizes`.
#[must_use]
pub fn build_variants(sizes: &[usize], question: &str) -> Vec<(String, String)> {
    sizes
        .iter()
        .map(|&size| (format_size_label(size), build_prompt(size, question)))
        .collect()
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sizes_accepts_k_suffixes_and_rejects_invalid_specs() {
        assert_eq!(
            parse_sizes("512, 1k, 4K, 16k").expect("valid"),
            vec![512, 1000, 4000, 16000]
        );
        for bad in [
            "",
            "0",
            "1k,1k",
            "-4k",
            "abc",
            "300k",
            "1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17",
        ] {
            assert!(parse_sizes(bad).is_err(), "must reject '{bad}'");
        }
    }

    #[test]
    fn format_size_label_and_build_prompt_scale_deterministically() {
        assert_eq!(format_size_label(4000), "ctx-4k");
        assert_eq!(format_size_label(512), "ctx-512");

        let p1 = build_prompt(500, "Summarize.");
        let p2 = build_prompt(500, "Summarize.");
        let p_big = build_prompt(2000, "Summarize.");
        assert_eq!(p1, p2);
        assert!(p1.contains("CONTEXT_TARGET_TOKENS=500"));
        assert!(p1.ends_with("Summarize."));
        assert!(p_big.len() > p1.len() * 3);
        assert!((p_big.len() as isize - 8_000).abs() < 64);
    }
}
