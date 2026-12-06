//! Curated, deterministic, versioned built-in benchmark presets (`--preset`).
//!
//! Each preset is an embedded JSONL workload parsed through
//! [`crate::workload::parse`] so built-in benchmarks pass the exact same schema,
//! regex DFA, and multi-tool validation as user-supplied `--workload` files and
//! produce stable `request_sha256` hashes for `--baseline` CI gates.

use crate::error::{Error, Result};
use crate::workload::{self, WorkloadPrompt};

/// Metadata describing one built-in benchmark preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresetInfo {
    /// Stable CLI identifier (e.g. `"coding"`, `"tool-use"`).
    pub id: &'static str,
    /// Monotonic preset version; prompt IDs embed this version so baseline
    /// gates detect preset revisions via `request_sha256`.
    pub version: u32,
    /// Number of prompts in the preset workload.
    pub prompt_count: usize,
    /// Short one-line description shown by `--list-presets`.
    pub description: &'static str,
}

const CODING_JSONL: &str = concat!(
    r#"{"id":"coding-v1-sql-cte","system":"Reply with code or the exact requested value only. No markdown fences or commentary.","prompt":"Write a single PostgreSQL query using a CTE named active_users that selects id from users where active = true, then selects count(*) from active_users.","expect":"(?is)\\bWITH\\s+active_users\\s+AS\\s*\\(.*\\bSELECT\\s+id\\s+FROM\\s+users\\b.*\\bSELECT\\s+count\\s*\\(\\s*\\*\\s*\\)\\s+FROM\\s+active_users\\b","match":"regex"}"#,
    "\n",
    r#"{"id":"coding-v1-http-429","system":"Reply with digits only.","prompt":"What HTTP status code indicates Too Many Requests (rate limited)?","expect":"429","match":"exact"}"#,
    "\n",
    r#"{"id":"coding-v1-bigo-bsearch","system":"Reply with the Big-O notation only, e.g. O(n).","prompt":"What is the worst-case time complexity of binary search on a sorted array of n elements?","expect":"O(log n)","match":"contains"}"#,
    "\n",
    r#"{"id":"coding-v1-rust-mut","system":"Reply with a single lowercase Rust keyword only.","prompt":"Which Rust keyword marks a variable binding as mutable?","expect":"mut","match":"exact"}"#,
    "\n",
);

const REASONING_JSONL: &str = concat!(
    r#"{"id":"reasoning-v1-bat-ball","system":"Solve carefully and reply with the final dollar amount only (e.g. $0.05).","prompt":"A bat and a ball cost $1.10 in total. The bat costs $1.00 more than the ball. How much does the ball cost?","expect":"0.05","match":"contains"}"#,
    "\n",
    r#"{"id":"reasoning-v1-widgets","system":"Solve carefully and reply with the integer number of minutes only.","prompt":"If it takes 5 machines 5 minutes to make 5 widgets, how many minutes would it take 100 machines to make 100 widgets?","expect":"5","match":"exact"}"#,
    "\n",
    r#"{"id":"reasoning-v1-lily-pad","system":"Solve carefully and reply with the integer day number only.","prompt":"In a lake, there is a patch of lily pads. Every day, the patch doubles in size. If it takes 48 days for the patch to cover the entire lake, on what day does it cover half the lake?","expect":"47","match":"exact"}"#,
    "\n",
    r#"{"id":"reasoning-v1-order","system":"Solve carefully and reply with the single name only.","prompt":"Alice is taller than Bob. Charlie is shorter than Bob. Dana is taller than Alice. Who is the shortest?","expect":"Charlie","match":"exact"}"#,
    "\n",
);

const TOOL_USE_JSONL: &str = concat!(
    r#"{"id":"tool-use-v1-weather","prompt":"What is the current weather in Tokyo in celsius? Call the right tool.","expect_tool":"get_weather","tools":[{"name":"get_weather","description":"Fetch current weather for a city.","parameters":{"type":"object","properties":{"city":{"type":"string","minLength":1},"units":{"type":"string","enum":["celsius","fahrenheit"]}},"required":["city"]}},{"name":"calculate","description":"Evaluate a math expression.","parameters":{"type":"object","properties":{"expression":{"type":"string","minLength":1}},"required":["expression"]}},{"name":"search_docs","description":"Search internal engineering documentation.","parameters":{"type":"object","properties":{"query":{"type":"string","minLength":1}},"required":["query"]}}]}"#,
    "\n",
    r#"{"id":"tool-use-v1-calc","prompt":"Compute 1847 * 29 using the calculator tool.","expect_tool":"calculate","tools":[{"name":"get_weather","description":"Fetch current weather for a city.","parameters":{"type":"object","properties":{"city":{"type":"string","minLength":1}},"required":["city"]}},{"name":"calculate","description":"Evaluate a math expression.","parameters":{"type":"object","properties":{"expression":{"type":"string","minLength":1}},"required":["expression"]}},{"name":"search_docs","description":"Search internal engineering documentation.","parameters":{"type":"object","properties":{"query":{"type":"string","minLength":1}},"required":["query"]}}]}"#,
    "\n",
    r#"{"id":"tool-use-v1-docs","prompt":"Look up our runbook for Postgres connection pool exhaustion.","expect_tool":"search_docs","tools":[{"name":"get_weather","description":"Fetch current weather for a city.","parameters":{"type":"object","properties":{"city":{"type":"string","minLength":1}},"required":["city"]}},{"name":"calculate","description":"Evaluate a math expression.","parameters":{"type":"object","properties":{"expression":{"type":"string","minLength":1}},"required":["expression"]}},{"name":"search_docs","description":"Search internal engineering documentation.","parameters":{"type":"object","properties":{"query":{"type":"string","minLength":1}},"required":["query"]}}]}"#,
    "\n",
    r#"{"id":"tool-use-v1-ticket","prompt":"Open a high-priority incident ticket titled API 502 spike in eu-west-1.","expect_tool":"create_ticket","tools":[{"name":"search_docs","description":"Search internal engineering documentation.","parameters":{"type":"object","properties":{"query":{"type":"string","minLength":1}},"required":["query"]}},{"name":"create_ticket","description":"Create an incident or support ticket.","parameters":{"type":"object","properties":{"title":{"type":"string","minLength":1},"priority":{"type":"string","enum":["low","medium","high","critical"]}},"required":["title","priority"]}}]}"#,
    "\n",
);

const JSON_STRICT_JSONL: &str = concat!(
    r#"{"id":"json-strict-v1-service","system":"Return ONLY a raw JSON object with no markdown fences or extra text.","prompt":"Extract a JSON object with keys service (string), port (integer), and tls (boolean) from: Service payments listens on port 8443 with TLS enabled.","match":"json_schema","expect":"{\"type\":\"object\",\"properties\":{\"service\":{\"type\":\"string\",\"minLength\":1},\"port\":{\"type\":\"integer\",\"minimum\":1,\"maximum\":65535},\"tls\":{\"type\":\"boolean\"}},\"required\":[\"service\",\"port\",\"tls\"],\"additionalProperties\":false}"}"#,
    "\n",
    r#"{"id":"json-strict-v1-severity","system":"Return ONLY a raw JSON object with no markdown fences or extra text.","prompt":"Classify this alert into JSON with keys severity (one of low, medium, high, critical) and retryable (boolean): Primary database disk at 99% full.","match":"json_schema","expect":"{\"type\":\"object\",\"properties\":{\"severity\":{\"type\":\"string\",\"enum\":[\"low\",\"medium\",\"high\",\"critical\"]},\"retryable\":{\"type\":\"boolean\"}},\"required\":[\"severity\",\"retryable\"],\"additionalProperties\":false}"}"#,
    "\n",
    r#"{"id":"json-strict-v1-tags","system":"Return ONLY a raw JSON object with no markdown fences or extra text.","prompt":"Return JSON with key tags containing an array of exactly 3 lowercase programming language strings.","match":"json_schema","expect":"{\"type\":\"object\",\"properties\":{\"tags\":{\"type\":\"array\",\"items\":{\"type\":\"string\",\"minLength\":1},\"minItems\":3,\"maxItems\":3}},\"required\":[\"tags\"],\"additionalProperties\":false}"}"#,
    "\n",
    r#"{"id":"json-strict-v1-invoice","system":"Return ONLY a raw JSON object with no markdown fences or extra text.","prompt":"Extract JSON with keys currency (3-letter uppercase code) and amount_cents (integer >= 0) from: Invoice total is USD 42.50.","match":"json_schema","expect":"{\"type\":\"object\",\"properties\":{\"currency\":{\"type\":\"string\",\"const\":\"USD\"},\"amount_cents\":{\"type\":\"integer\",\"minimum\":0}},\"required\":[\"currency\",\"amount_cents\"],\"additionalProperties\":false}"}"#,
    "\n",
);

const RAG_SHARED_SYSTEM: &str = concat!(
    "Answer strictly from the reference operations manual below. Reply with the exact requested value only.\\n\\n",
    "=== MERIDIAN PLATFORM OPERATIONS MANUAL (REV 4.2) ===\\n",
    "1. SERVICE LEVEL OBJECTIVES: The Meridian Inference Gateway commits to 99.95% monthly availability across active regions (us-east-1, eu-central-1, sa-east-1). ",
    "Streaming Time-To-First-Token (TTFT) p95 must remain below 450 ms for cached-prefix requests and below 1200 ms for uncached requests up to 32k context tokens. ",
    "Inter-token latency (ITL) p99 must remain below 85 ms during steady-state generation. Error budgets burn alerts trigger at 2% over 1 hour (page) and 5% over 6 hours (escalate).\\n",
    "2. RATE LIMITS & RETRIES: Standard tenant tiers receive 600 requests per minute and 2,500,000 input tokens per minute per region. ",
    "Burst tokens refill continuously via a leaky bucket with 15-second burst capacity. Clients encountering HTTP 429 or 503 MUST honor the Retry-After header up to a hard cap of 30 seconds, ",
    "using full-jitter exponential backoff starting at 250 ms. Permanent 4xx errors (400, 401, 403, 404, 422) MUST NOT be retried.\\n",
    "3. PROMPT PREFIX CACHING: Meridian supports ephemeral 5-minute (ttl=5m) and extended 1-hour (ttl=1h) KV-cache checkpoints. ",
    "Minimum cacheable prefix length is 1024 tokens for Haiku/Flash-class models and 2048 tokens for Frontier reasoning models. ",
    "Cache reads receive a 90% discount off base input token pricing; 5-minute cache writes carry a 25% write surcharge and 1-hour cache writes carry a 100% write surcharge. ",
    "Connection probes MUST omit cache breakpoints so health checks never pollute tenant KV memory.\\n",
    "4. SECURITY & DATA RETENTION: Zero-data-retention (ZDR) tenants disable prompt/completion disk persistence globally. ",
    "All gateway custom headers are marked sensitive in memory and redacted in diagnostic logs. File ingestion enforces O_NONBLOCK fstat regular-file checks with a 1 MiB parser buffer ceiling. ",
    "Incident escalation rotates weekly every Monday at 09:00 UTC; the primary on-call Slack channel is #meridian-sev1 and backup paging routes through PagerDuty service PD-MERIDIAN-7741.\\n",
    "5. RELEASE & DEPLOYMENT POLICY: Canary rollouts begin at 5% traffic in eu-central-1 for 20 minutes, followed by 25% for 30 minutes, before global promotion. ",
    "Automatic rollback fires if p95 TTFT regresses by more than 15% with Welch p < 0.05 or if 5xx error rate exceeds 0.5% over any rolling 5-minute window."
);

fn rag_cache_jsonl() -> String {
    format!(
        concat!(
            "{{\"id\":\"rag-cache-v1-ttft-slo\",\"system\":\"{sys}\",\"prompt\":\"What is the p95 TTFT SLO in milliseconds for cached-prefix requests? Reply with digits only.\",\"expect\":\"450\",\"match\":\"exact\"}}\n",
            "{{\"id\":\"rag-cache-v1-retry-cap\",\"system\":\"{sys}\",\"prompt\":\"What is the hard cap in seconds for honoring the Retry-After header? Reply with digits only.\",\"expect\":\"30\",\"match\":\"exact\"}}\n",
            "{{\"id\":\"rag-cache-v1-pagerduty\",\"system\":\"{sys}\",\"prompt\":\"What is the exact PagerDuty service ID for backup paging?\",\"expect\":\"PD-MERIDIAN-7741\",\"match\":\"exact\"}}\n",
            "{{\"id\":\"rag-cache-v1-canary\",\"system\":\"{sys}\",\"prompt\":\"Which AWS-style region receives the initial 5% canary rollout?\",\"expect\":\"eu-central-1\",\"match\":\"exact\"}}\n",
        ),
        sys = RAG_SHARED_SYSTEM
    )
}

const PRESETS: &[PresetInfo] = &[
    PresetInfo {
        id: "coding",
        version: 1,
        prompt_count: 4,
        description: "SQL CTE, HTTP codes, Big-O, and Rust syntax (exact/contains/regex)",
    },
    PresetInfo {
        id: "reasoning",
        version: 1,
        prompt_count: 4,
        description: "Multi-step math and logic puzzles exposing thinking-time trade-offs",
    },
    PresetInfo {
        id: "tool-use",
        version: 1,
        prompt_count: 4,
        description: "Multi-tool selection and strict JSON Schema argument validation",
    },
    PresetInfo {
        id: "json-strict",
        version: 1,
        prompt_count: 4,
        description: "Strict structured JSON extraction graded against JSON Schemas",
    },
    PresetInfo {
        id: "rag-cache",
        version: 1,
        prompt_count: 4,
        description: "Shared operations-manual system prefix for --prompt-cache cold/warm TTFT",
    },
];

/// Returns metadata for all built-in benchmark presets.
#[must_use]
pub fn list() -> &'static [PresetInfo] {
    PRESETS
}

/// Looks up metadata for a built-in preset by name (case-insensitive).
#[must_use]
pub fn find(name: &str) -> Option<&'static PresetInfo> {
    let key = name.trim().to_ascii_lowercase();
    PRESETS.iter().find(|p| p.id == key)
}

/// Loads and validates a built-in benchmark preset into [`WorkloadPrompt`]s.
///
/// Unknown preset names fail with [`Error::Config`] listing available presets.
pub fn load(name: &str) -> Result<Vec<WorkloadPrompt>> {
    let key = name.trim().to_ascii_lowercase();
    let raw = match key.as_str() {
        "coding" => CODING_JSONL.to_string(),
        "reasoning" => REASONING_JSONL.to_string(),
        "tool-use" => TOOL_USE_JSONL.to_string(),
        "json-strict" => JSON_STRICT_JSONL.to_string(),
        "rag-cache" => rag_cache_jsonl(),
        _ => {
            let names = PRESETS.iter().map(|p| p.id).collect::<Vec<_>>().join(", ");
            return Err(Error::Config(format!(
                "unknown preset '{name}' (available: {names})"
            )));
        }
    };
    workload::parse(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_builtin_preset_loads_validates_and_matches_metadata() {
        let mut seen_ids = BTreeSet::new();
        for info in list() {
            assert!(find(info.id).is_some(), "find({}) should succeed", info.id);
            assert!(
                find(&info.id.to_ascii_uppercase()).is_some(),
                "find should be case-insensitive"
            );
            let prompts =
                load(info.id).unwrap_or_else(|e| panic!("preset {} failed: {e}", info.id));
            assert_eq!(
                prompts.len(),
                info.prompt_count,
                "preset {} prompt_count metadata mismatch",
                info.id
            );
            for p in &prompts {
                assert!(
                    seen_ids.insert(p.id.clone()),
                    "duplicate prompt id across presets: {}",
                    p.id
                );
                assert!(
                    p.id.starts_with(&format!("{}-v{}-", info.id, info.version)),
                    "prompt id '{}' should embed preset id + version",
                    p.id
                );
            }
        }
    }

    #[test]
    fn unknown_preset_returns_helpful_config_error() {
        let err = load("nonexistent")
            .expect_err("unknown preset should fail")
            .to_string();
        assert!(err.contains("unknown preset"), "{err}");
        assert!(err.contains("coding"), "{err}");
        assert!(err.contains("rag-cache"), "{err}");
    }

    #[test]
    fn preset_request_hash_is_deterministic_and_distinct_per_preset() {
        let coding = load("coding").expect("coding preset");
        let reasoning = load("reasoning").expect("reasoning preset");
        let sampling = crate::provider::Sampling::default();
        let h1 = crate::report::request_sha256("", &coding, &sampling, 128, None);
        let h2 = crate::report::request_sha256("", &coding, &sampling, 128, None);
        let h3 = crate::report::request_sha256("", &reasoning, &sampling, 128, None);
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
    }
}
