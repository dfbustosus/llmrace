//! MCP tool JSON Schemas.

use super::*;

pub(crate) fn tools_list() -> Value {
    json!({"tools": [
        {
            "name": "llmrace_race",
            "description": "Race LLM providers head-to-head and return the markdown report or structured JSON (`format: \"json\"`), with optional multi-metric `slo` gating. Providers are CLI ids like \"openai\" or \"openai=gpt-4o-mini\"; \"mock\" races offline.",
            "inputSchema": race_schema(),
        },
        {
            "name": "llmrace_gate",
            "description": "Race providers against a saved baseline report and return the regression verdict. Fails (isError) when the gate fails.",
            "inputSchema": gate_schema(),
        },
        {
            "name": "llmrace_doctor",
            "description": "Which providers are configured (API key present) and which are experimental. No key values are returned.",
            "inputSchema": {"type": "object", "properties": {}},
        },
        {
            "name": "llmrace_list",
            "description": "The provider registry: ids, default models, wire protocols, opt-in and experimental flags.",
            "inputSchema": {"type": "object", "properties": {}},
        },
    ]})
}

pub(crate) fn shared_race_properties() -> serde_json::Map<String, Value> {
    let mut props = serde_json::Map::new();
    props.insert(
        "providers".into(),
        json!({"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 64}),
    );
    props.insert("prompt".into(), json!({"type": "string"}));
    props.insert(
        "images".into(),
        json!({
            "type": "array",
            "items": {"type": "string"},
            "maxItems": llmrace::image::MAX_IMAGES_PER_PROMPT,
            "description": "Inline base64 data URIs (data:image/<png|jpeg|webp|gif>;base64,...; max 8 images, 5 MiB each, 20 MiB total within the 1 MiB MCP JSON-RPC request-line budget; mutually exclusive with workload and preset; file paths are not allowed)"
        }),
    );
    props.insert(
        "workload".into(),
        json!({"type": "string", "description": "Path to a JSONL workload file (mutually exclusive with preset)"}),
    );
    props.insert(
        "preset".into(),
        json!({
            "type": "string",
            "enum": ["coding", "reasoning", "tool-use", "json-strict", "rag-cache"],
            "description": "Curated built-in benchmark preset (mutually exclusive with workload)"
        }),
    );
    props.insert(
        "runs".into(),
        json!({"type": "integer", "minimum": 1, "maximum": 1000}),
    );
    props.insert(
        "warmup".into(),
        json!({"type": "integer", "minimum": 0, "maximum": 100}),
    );
    props.insert(
        "warmup_mode".into(),
        json!({
            "type": "string",
            "enum": ["same-prompt", "probe"],
            "description": "Warmup request mode: same-prompt (default) or probe"
        }),
    );
    props.insert(
        "max_tokens".into(),
        json!({"type": "integer", "minimum": 1, "maximum": 131_072}),
    );
    props.insert(
        "concurrency".into(),
        json!({"type": "integer", "minimum": 1, "maximum": 128}),
    );
    props.insert(
        "rps".into(),
        json!({
            "type": "number",
            "minimum": ArrivalMode::MIN_RPS,
            "maximum": MCP_MAX_RPS,
            "description": "Open-loop arrival rate in requests/sec (0.01..=100; mutually exclusive with concurrency > 1)"
        }),
    );
    props.insert(
        "arrival".into(),
        json!({
            "type": "string",
            "enum": ["constant", "poisson"],
            "description": "Open-loop arrival distribution (constant or poisson; requires rps)"
        }),
    );
    props.insert(
        "max_in_flight".into(),
        json!({
            "type": "integer",
            "minimum": 1,
            "maximum": MCP_MAX_IN_FLIGHT,
            "description": "Maximum concurrent in-flight requests per lane in open-loop mode (1..=64; requires rps)"
        }),
    );
    props.insert(
        "retries".into(),
        json!({"type": "integer", "minimum": 0, "maximum": 10}),
    );
    props.insert(
        "timeout_secs".into(),
        json!({"type": "integer", "minimum": 1, "maximum": 600}),
    );
    props.insert(
        "reproducible".into(),
        json!({"type": "boolean", "description": "Pin temperature=0, top_p=1, seed=0"}),
    );
    props.insert(
        "system".into(),
        json!({"type": "string", "description": "System prompt sent with every request"}),
    );
    props.insert(
        "tools".into(),
        json!({"type": "boolean", "description": "Enable built-in tool-calling benchmark (weather task)"}),
    );
    props.insert(
        "json_output".into(),
        json!({"type": "boolean", "description": "Require JSON object output where supported"}),
    );
    props.insert(
        "response_schema".into(),
        json!({
            "type": "object",
            "description": "Inline JSON Schema object to enforce structured output (mutually exclusive with json_output: true)"
        }),
    );
    props.insert(
        "reasoning_effort".into(),
        json!({
            "type": "string",
            "enum": ["off", "minimal", "low", "medium", "high"],
            "description": "Unified reasoning effort tier mapped per wire (off, minimal, low, medium, high)"
        }),
    );
    props.insert(
        "thinking_budget".into(),
        json!({
            "type": "integer",
            "minimum": 0,
            "maximum": Sampling::MAX_THINKING_BUDGET,
            "description": "Explicit thinking token budget (0 disables thinking where supported)"
        }),
    );
    props.insert(
        "prompt_cache".into(),
        json!({
            "type": "string",
            "enum": ["5m", "1h"],
            "description": "Prompt prefix caching breakpoint TTL (5m or 1h)"
        }),
    );
    props.insert(
        "judge".into(),
        json!({
            "type": "string",
            "description": "Built-in LLM judge provider or provider=model (e.g. \"openai=gpt-4o-mini\" or \"mock\"). Requires rubric or workload rubrics."
        }),
    );
    props.insert(
        "rubric".into(),
        json!({
            "type": "string",
            "maxLength": llmrace::workload::MAX_RUBRIC_BYTES,
            "description": "Grading rubric evaluated by judge (max 8192 bytes)"
        }),
    );
    props.insert(
        "format".into(),
        json!({
            "type": "string",
            "enum": ["markdown", "json"],
            "description": "Output format: markdown (default) or structured json (sets structuredContent)"
        }),
    );
    props.insert(
        "slo".into(),
        json!({
            "type": "object",
            "additionalProperties": false,
            "description": "Multi-metric SLO thresholds evaluated as a gate (breaches set isError: true)",
            "properties": {
                "max_ttfb_p95_ms": {"type": "number", "minimum": 0},
                "max_total_p95_ms": {"type": "number", "minimum": 0},
                "max_itl_p95_ms": {"type": "number", "minimum": 0},
                "min_goodput_tps": {"type": "number", "minimum": 0},
                "max_error_rate": {"type": "number", "minimum": 0, "maximum": 1},
                "min_task_pass_rate": {"type": "number", "minimum": 0, "maximum": 1},
                "max_cost_per_run_usd": {"type": "number", "minimum": 0},
                "max_cost_per_pass_usd": {"type": "number", "minimum": 0},
            }
        }),
    );
    props
}

pub(crate) fn race_schema() -> Value {
    let mut props = shared_race_properties();
    props.insert(
        "winner".into(),
        json!({"type": "boolean", "description": "Include the weighted podium"}),
    );
    json!({
        "type": "object",
        "required": ["providers"],
        "properties": Value::Object(props),
    })
}

pub(crate) fn gate_schema() -> Value {
    let mut props = shared_race_properties();
    props.insert(
        "baseline".into(),
        json!({"type": "string", "description": "Path to a race.json baseline report"}),
    );
    props.insert(
        "max_regression".into(),
        json!({"type": "number", "minimum": 0, "description": "Threshold in percent (default 15)"}),
    );
    props.insert(
        "require_significance".into(),
        json!({"type": "boolean", "description": "Latency/throughput breaches must be significant (default true)"}),
    );
    props.insert(
        "fail_on_inconclusive".into(),
        json!({"type": "boolean", "description": "Fail breached metrics with no usable significance test (default false)"}),
    );
    json!({
        "type": "object",
        "required": ["providers", "baseline"],
        "properties": Value::Object(props),
    })
}
