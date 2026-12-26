//! MCP server: llmrace as a tool set for any MCP-capable agent.
//!
//! `llmrace --mcp` speaks newline-delimited JSON-RPC 2.0 on stdio. Four
//! tools: `llmrace_race`, `llmrace_gate`, `llmrace_doctor`, `llmrace_list`.
//! API keys come from the environment; values never appear in responses.

use anyhow::Result;
use llmrace::bench::{ArrivalMode, WarmupMode};
use llmrace::gates::SloPolicy;
use llmrace::provider::{JsonOutput, PromptCache, ProviderSpec, ReasoningEffort, Sampling};
use llmrace::race::{GatePolicy, Race, RaceHandle, RaceOutcome, DEFAULT_PROMPT};
use llmrace::regression::BaselineReport;
use serde_json::{json, Value};
use std::collections::VecDeque;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

const PROTOCOL_VERSION: &str = "2024-11-05";
const MAX_LINE_BYTES: usize = 1024 * 1024;
const MAX_FILE_BYTES: usize = 10 * 1024 * 1024;
const MAX_PENDING_FRAMES: usize = 64;
const MAX_PENDING_BYTES: usize = 4 * 1024 * 1024;
const MCP_MAX_RPS: f64 = 100.0;
const MCP_MAX_IN_FLIGHT: usize = 64;
const MCP_MAX_SCHEDULE_SECS: f64 = 600.0;
const MCP_MAX_JUDGE_CALLS: usize = 256;
const MCP_MAX_JUDGE_CONCURRENCY: usize = 4;
const MCP_MAX_JUDGE_TIMEOUT_SECS: u64 = 60;

enum LineRead {
    Eof,
    Line(String),
    TooLong,
    InvalidUtf8,
}

/// Reads one newline-delimited frame from `reader`, capping buffered memory at
/// `max_bytes`. Oversized frames are drained to the next `\n` or EOF so the
/// server can report an error and keep serving subsequent frames without OOM.
async fn read_bounded_line<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> std::io::Result<LineRead> {
    let mut buf = Vec::new();
    let mut exceeded = false;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if exceeded {
                return Ok(LineRead::TooLong);
            }
            if buf.is_empty() {
                return Ok(LineRead::Eof);
            }
            break;
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if !exceeded {
                if buf.len().saturating_add(pos) > max_bytes {
                    exceeded = true;
                    buf.clear();
                } else {
                    buf.extend_from_slice(&available[..pos]);
                }
            }
            reader.consume(take);
            if exceeded {
                return Ok(LineRead::TooLong);
            }
            break;
        } else {
            let len = available.len();
            if !exceeded {
                if buf.len().saturating_add(len) > max_bytes {
                    exceeded = true;
                    buf.clear();
                } else {
                    buf.extend_from_slice(available);
                }
            }
            reader.consume(len);
        }
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    match String::from_utf8(buf) {
        Ok(line) => Ok(LineRead::Line(line)),
        Err(_) => Ok(LineRead::InvalidUtf8),
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct FrameQueue {
    rx: tokio::sync::mpsc::Receiver<std::result::Result<LineRead, String>>,
    pending: VecDeque<LineRead>,
    pending_bytes: usize,
    stdin_eof: bool,
    io_error: Option<String>,
}

impl FrameQueue {
    fn new(rx: tokio::sync::mpsc::Receiver<std::result::Result<LineRead, String>>) -> Self {
        Self {
            rx,
            pending: VecDeque::new(),
            pending_bytes: 0,
            stdin_eof: false,
            io_error: None,
        }
    }

    fn frame_bytes(frame: &LineRead) -> usize {
        match frame {
            LineRead::Line(s) => s.len(),
            LineRead::Eof | LineRead::TooLong | LineRead::InvalidUtf8 => 0,
        }
    }

    fn push_pending(&mut self, frame: LineRead) -> std::result::Result<(), LineRead> {
        let bytes = Self::frame_bytes(&frame);
        if self.pending.len() >= MAX_PENDING_FRAMES
            || self.pending_bytes.saturating_add(bytes) > MAX_PENDING_BYTES
        {
            return Err(frame);
        }
        self.pending_bytes = self.pending_bytes.saturating_add(bytes);
        self.pending.push_back(frame);
        Ok(())
    }

    fn cancel_queued(&mut self, target_id: &Value) -> bool {
        if target_id.is_null() {
            return false;
        }
        let Some(pos) = self.pending.iter().position(|frame| match frame {
            LineRead::Line(raw) => {
                serde_json::from_str::<Value>(raw.trim())
                    .ok()
                    .is_some_and(|v| {
                        v.get("method").and_then(Value::as_str) != Some("notifications/cancelled")
                            && v.get("id") == Some(target_id)
                    })
            }
            _ => false,
        }) else {
            return false;
        };
        if let Some(removed) = self.pending.remove(pos) {
            self.pending_bytes = self
                .pending_bytes
                .saturating_sub(Self::frame_bytes(&removed));
            return true;
        }
        false
    }

    async fn next_frame(&mut self) -> Result<LineRead> {
        if let Some(frame) = self.pending.pop_front() {
            self.pending_bytes = self.pending_bytes.saturating_sub(Self::frame_bytes(&frame));
            return Ok(frame);
        }
        if let Some(err) = self.io_error.take() {
            anyhow::bail!("reading stdin: {err}");
        }
        if self.stdin_eof {
            return Ok(LineRead::Eof);
        }
        match self.rx.recv().await {
            None | Some(Ok(LineRead::Eof)) => {
                self.stdin_eof = true;
                Ok(LineRead::Eof)
            }
            Some(Ok(frame)) => Ok(frame),
            Some(Err(err)) => {
                self.stdin_eof = true;
                anyhow::bail!("reading stdin: {err}");
            }
        }
    }
}

fn extract_cancelled_request_id(line: &str) -> Option<Value> {
    let msg: Value = serde_json::from_str(line.trim()).ok()?;
    if msg.get("method").and_then(Value::as_str) != Some("notifications/cancelled") {
        return None;
    }
    msg.get("params")?
        .get("requestId")
        .filter(|id| !id.is_null())
        .cloned()
}

/// Pricing overrides loaded once at MCP startup from local `llmrace.toml`
/// `[pricing]`. Custom `[providers]` from `llmrace.toml` are intentionally
/// never exposed to MCP callers to preserve MCP's built-in-only SSRF boundary.
#[derive(Clone)]
enum McpPricing {
    Ready(llmrace::cost::PriceBook),
    ConfigError,
}

/// Runs the server until stdin closes.
pub(crate) async fn serve() -> Result<()> {
    let pricing = match tokio::task::spawn_blocking(llmrace::config::Config::discover).await {
        Ok(Ok(cfg)) => match cfg.price_book() {
            Ok(book) => McpPricing::Ready(book),
            Err(e) => {
                eprintln!(
                    "warning: invalid llmrace.toml pricing configuration ({})",
                    llmrace::util::sanitize_control_chars(&e.to_string())
                );
                McpPricing::ConfigError
            }
        },
        Ok(Err(e)) => {
            eprintln!(
                "warning: failed to load llmrace.toml ({})",
                llmrace::util::sanitize_control_chars(&e.to_string())
            );
            McpPricing::ConfigError
        }
        Err(_) => McpPricing::ConfigError,
    };
    serve_io_with_pricing(
        BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
        pricing,
    )
    .await
}

#[cfg(test)]
async fn serve_io<R, W>(reader: R, out: W) -> Result<()>
where
    R: AsyncBufRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    serve_io_with_pricing(
        reader,
        out,
        McpPricing::Ready(llmrace::cost::PriceBook::new()),
    )
    .await
}

async fn serve_io_with_pricing<R, W>(mut reader: R, mut out: W, pricing: McpPricing) -> Result<()>
where
    R: AsyncBufRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    let (tx, rx) = tokio::sync::mpsc::channel::<std::result::Result<LineRead, String>>(64);
    let _reader_guard = AbortOnDrop(tokio::spawn(async move {
        loop {
            match read_bounded_line(&mut reader, MAX_LINE_BYTES).await {
                Ok(LineRead::Eof) => {
                    let _ = tx.send(Ok(LineRead::Eof)).await;
                    break;
                }
                Ok(frame) => {
                    if tx.send(Ok(frame)).await.is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e.to_string())).await;
                    break;
                }
            }
        }
    }));

    let mut queue = FrameQueue::new(rx);
    loop {
        let line = match queue.next_frame().await? {
            LineRead::Eof => break,
            LineRead::TooLong => {
                write(
                    &mut out,
                    error(Value::Null, -32600, "request line exceeds 1 MiB limit"),
                )
                .await?;
                continue;
            }
            LineRead::InvalidUtf8 => {
                write(
                    &mut out,
                    error(Value::Null, -32700, "parse error: invalid UTF-8"),
                )
                .await?;
                continue;
            }
            LineRead::Line(line) => line,
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                write(
                    &mut out,
                    error(Value::Null, -32700, &format!("parse error: {e}")),
                )
                .await?;
                continue;
            }
        };
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        match method {
            "initialize" => write(&mut out, result(id, initialize_result())).await?,
            "notifications/initialized" => {}
            "notifications/cancelled" => {
                if let Some(cancel_id) = msg
                    .get("params")
                    .and_then(|p| p.get("requestId"))
                    .filter(|v| !v.is_null())
                {
                    queue.cancel_queued(cancel_id);
                }
            }
            "ping" => write(&mut out, result(id, json!({}))).await?,
            "tools/list" => write(&mut out, result(id, tools_list())).await?,
            "tools/call" => {
                if let Some(response) = call_tool(id, &msg, &mut queue, &mut out, &pricing).await? {
                    write(&mut out, response).await?;
                }
            }
            _ => {
                if msg.get("id").is_some() {
                    write(
                        &mut out,
                        error(id, -32601, &format!("method not found: {method}")),
                    )
                    .await?;
                }
            }
        }
    }
    Ok(())
}

async fn write<W: AsyncWrite + Unpin>(out: &mut W, msg: Value) -> Result<()> {
    out.write_all(msg.to_string().as_bytes()).await?;
    out.write_all(b"\n").await?;
    out.flush().await?;
    Ok(())
}

fn result(id: Value, value: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": value})
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn initialize_result() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {"tools": {}},
        "serverInfo": {"name": "llmrace", "version": env!("CARGO_PKG_VERSION")},
    })
}

struct ToolOutput {
    text: String,
    structured: Option<Value>,
    is_error: bool,
}

fn render_tool_output(out: ToolOutput) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert(
        "content".into(),
        json!([{"type": "text", "text": out.text}]),
    );
    if let Some(structured) = out.structured {
        obj.insert("structuredContent".into(), structured);
    }
    obj.insert("isError".into(), Value::Bool(out.is_error));
    Value::Object(obj)
}

fn error_result(text: String) -> Value {
    render_tool_output(ToolOutput {
        text,
        structured: None,
        is_error: true,
    })
}

fn tools_list() -> Value {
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

fn shared_race_properties() -> serde_json::Map<String, Value> {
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

fn race_schema() -> Value {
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

fn gate_schema() -> Value {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Markdown,
    Json,
}

fn opt_format(args: &Value) -> std::result::Result<OutputFormat, String> {
    match opt_str(args, "format")? {
        None | Some("markdown") => Ok(OutputFormat::Markdown),
        Some("json") => Ok(OutputFormat::Json),
        Some(other) => Err(format!(
            "invalid format '{other}' (expected 'markdown' or 'json')"
        )),
    }
}

fn opt_slo(args: &Value) -> std::result::Result<Option<SloPolicy>, String> {
    let Some(obj) = opt_object(args, "slo")? else {
        return Ok(None);
    };
    let policy: SloPolicy =
        serde_json::from_value(obj).map_err(|e| format!("invalid 'slo': {e}"))?;
    policy
        .validate()
        .map_err(|e| format!("invalid 'slo': {e}"))?;
    if policy.is_empty() {
        return Ok(None);
    }
    Ok(Some(policy))
}

async fn await_race_cancellable<W: AsyncWrite + Unpin>(
    handle: RaceHandle,
    active_id: &Value,
    queue: &mut FrameQueue,
    out: &mut W,
) -> Result<Option<std::result::Result<RaceOutcome, String>>> {
    let mut finish_fut = Box::pin(handle.finish());
    loop {
        tokio::select! {
            res = &mut finish_fut => {
                return Ok(Some(res.map_err(|e| e.to_string())));
            }
            maybe = queue.rx.recv(), if !queue.stdin_eof => {
                match maybe {
                    None | Some(Ok(LineRead::Eof)) => {
                        queue.stdin_eof = true;
                    }
                    Some(Err(err)) => {
                        queue.io_error = Some(err);
                        queue.stdin_eof = true;
                    }
                    Some(Ok(frame)) => {
                        if let LineRead::Line(ref raw) = frame {
                            if let Some(cancel_id) = extract_cancelled_request_id(raw) {
                                if !active_id.is_null() && cancel_id == *active_id {
                                    drop(finish_fut);
                                    return Ok(None);
                                }
                                queue.cancel_queued(&cancel_id);
                                continue;
                            }
                        }
                        if let Err(LineRead::Line(raw)) = queue.push_pending(frame) {
                            if let Ok(v) = serde_json::from_str::<Value>(raw.trim()) {
                                if let Some(req_id) = v.get("id").filter(|id| !id.is_null()) {
                                    write(
                                        out,
                                        error(
                                            req_id.clone(),
                                            -32000,
                                            "server busy: pending request queue full",
                                        ),
                                    )
                                    .await?;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

async fn call_tool<W: AsyncWrite + Unpin>(
    id: Value,
    msg: &Value,
    queue: &mut FrameQueue,
    out: &mut W,
    pricing: &McpPricing,
) -> Result<Option<Value>> {
    let params = &msg["params"];
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(v) if v.is_object() => v.clone(),
        Some(_) => {
            return Ok(Some(result(
                id,
                error_result("'arguments' must be a JSON object".into()),
            )));
        }
    };
    let outcome = match name {
        "llmrace_race" => match tool_race_cancellable(&args, &id, queue, out, pricing).await? {
            Some(res) => res,
            None => return Ok(None),
        },
        "llmrace_gate" => match tool_gate_cancellable(&args, &id, queue, out, pricing).await? {
            Some(res) => res,
            None => return Ok(None),
        },
        "llmrace_doctor" => tool_doctor().map(|text| ToolOutput {
            text,
            structured: None,
            is_error: false,
        }),
        "llmrace_list" => tool_list().map(|text| ToolOutput {
            text,
            structured: None,
            is_error: false,
        }),
        other => Err(format!("unknown tool '{other}'")),
    };
    match outcome {
        Ok(tool_out) => Ok(Some(result(id, render_tool_output(tool_out)))),
        Err(message) => Ok(Some(result(id, error_result(message)))),
    }
}

fn opt_usize_in_range(
    args: &Value,
    key: &str,
    min: usize,
    max: usize,
) -> Result<Option<usize>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let Some(raw) = value.as_u64() else {
        return Err(format!("'{key}' must be an integer in {min}..={max}"));
    };
    let parsed =
        usize::try_from(raw).map_err(|_| format!("'{key}' must be an integer in {min}..={max}"))?;
    if !(min..=max).contains(&parsed) {
        return Err(format!(
            "'{key}' must be an integer in {min}..={max}, got {parsed}"
        ));
    }
    Ok(Some(parsed))
}

fn opt_u64_in_range(args: &Value, key: &str, min: u64, max: u64) -> Result<Option<u64>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let Some(parsed) = value.as_u64() else {
        return Err(format!("'{key}' must be an integer in {min}..={max}"));
    };
    if !(min..=max).contains(&parsed) {
        return Err(format!(
            "'{key}' must be an integer in {min}..={max}, got {parsed}"
        ));
    }
    Ok(Some(parsed))
}

fn opt_f64_non_neg(args: &Value, key: &str) -> Result<Option<f64>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let Some(parsed) = value.as_f64() else {
        return Err(format!("'{key}' must be a finite nonnegative number"));
    };
    if !parsed.is_finite() || parsed < 0.0 {
        return Err(format!("'{key}' must be finite and nonnegative"));
    }
    Ok(Some(parsed))
}

fn opt_f64_in_range(args: &Value, key: &str, min: f64, max: f64) -> Result<Option<f64>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let Some(parsed) = value.as_f64() else {
        return Err(format!("'{key}' must be a finite number in {min}..={max}"));
    };
    if !parsed.is_finite() || !(min..=max).contains(&parsed) {
        return Err(format!(
            "'{key}' must be a finite number in {min}..={max}, got {parsed}"
        ));
    }
    Ok(Some(parsed))
}

fn opt_bool(args: &Value, key: &str) -> Result<Option<bool>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    value
        .as_bool()
        .map(Some)
        .ok_or_else(|| format!("'{key}' must be a boolean"))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    value
        .as_str()
        .map(Some)
        .ok_or_else(|| format!("'{key}' must be a string"))
}

fn opt_object(args: &Value, key: &str) -> Result<Option<Value>, String> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    if !value.is_object() {
        return Err(format!("'{key}' must be a JSON object"));
    }
    Ok(Some(value.clone()))
}

fn opt_images(args: &Value) -> Result<Vec<llmrace::image::ImageAttachment>, String> {
    let Some(value) = args.get("images") else {
        return Ok(Vec::new());
    };
    let Some(arr) = value.as_array() else {
        return Err("'images' must be an array of base64 data URI strings".into());
    };
    if arr.len() > llmrace::image::MAX_IMAGES_PER_PROMPT {
        return Err(format!(
            "'images' exceeds maximum of {} entries",
            llmrace::image::MAX_IMAGES_PER_PROMPT
        ));
    }
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(uri) = item.as_str() else {
            return Err(format!(
                "'images[{idx}]' must be a 'data:image/<png|jpeg|webp|gif>;base64,...' string"
            ));
        };
        if !uri
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:"))
        {
            return Err(format!(
                "'images[{idx}]' must be an inline 'data:image/<png|jpeg|webp|gif>;base64,...' URI (filesystem paths and remote URLs are not permitted over MCP)"
            ));
        }
        let parsed = llmrace::image::ImageAttachment::from_data_uri(uri)
            .map_err(|e| format!("'images[{idx}]': {e}"))?;
        out.push(parsed);
    }
    llmrace::image::validate_prompt_images(&out).map_err(|e| e.to_string())?;
    Ok(out)
}

async fn read_regular_file_bounded(path: &str, label: &'static str) -> Result<String, String> {
    read_regular_file_with_limit(path, label, MAX_FILE_BYTES).await
}

async fn read_regular_file_with_limit(
    path: &str,
    label: &'static str,
    max_bytes: usize,
) -> Result<String, String> {
    let path_owned = std::path::PathBuf::from(path);
    tokio::task::spawn_blocking(move || {
        llmrace::util::read_regular_file_bounded(&path_owned, max_bytes, label)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("reading {label} {path}: task failed: {e}"))?
}

const MAX_PROVIDERS: usize = 64;

fn resolve_providers(args: &Value) -> Result<Vec<ProviderSpec>, String> {
    let names = args
        .get("providers")
        .and_then(Value::as_array)
        .ok_or("'providers' must be an array of provider ids")?;
    if names.is_empty() {
        return Err("'providers' must not be empty".to_string());
    }
    if names.len() > MAX_PROVIDERS {
        return Err(format!(
            "'providers' exceeds maximum of {MAX_PROVIDERS} entries"
        ));
    }
    let mut specs = Vec::with_capacity(names.len());
    for name in names {
        let name = name
            .as_str()
            .ok_or("each provider must be a string".to_string())?;
        specs.push(
            ProviderSpec::parse(name)
                .ok_or_else(|| format!("unknown provider '{name}' (try llmrace_list)"))?,
        );
    }
    Ok(specs)
}

fn resolve_mcp_judge(raw: &str) -> Result<llmrace::judge::JudgeConfig, String> {
    let (provider_id, model_override) = llmrace::judge::parse_judge_spec(raw)?;
    // Restrict MCP judges strictly to built-in registry providers (including "mock")
    // so untrusted MCP callers cannot inject arbitrary URLs or custom headers (SSRF).
    let spec = ProviderSpec::find(provider_id).ok_or_else(|| {
        format!(
            "unknown judge provider '{provider_id}' (only built-in providers are allowed; try llmrace_list)"
        )
    })?;
    let model = model_override
        .map(str::to_string)
        .unwrap_or_else(|| spec.default_model.to_string());
    let mut cfg = llmrace::judge::JudgeConfig::new(spec, model);
    cfg.concurrency = MCP_MAX_JUDGE_CONCURRENCY;
    cfg.timeout_secs = MCP_MAX_JUDGE_TIMEOUT_SECS;
    cfg.validate().map_err(|e| e.to_string())?;
    Ok(cfg)
}

#[cfg(test)]
async fn build_race(args: &Value) -> Result<Race, String> {
    build_race_with_pricing(args, &McpPricing::Ready(llmrace::cost::PriceBook::new())).await
}

async fn build_race_with_pricing(args: &Value, pricing: &McpPricing) -> Result<Race, String> {
    let price_book = match pricing {
        McpPricing::Ready(book) => book.clone(),
        McpPricing::ConfigError => {
            return Err(
                "failed to load local llmrace.toml configuration; run 'llmrace --doctor' locally"
                    .into(),
            );
        }
    };
    let specs = resolve_providers(args)?;
    let providers_len = specs.len();
    let prompt = opt_str(args, "prompt")?;
    let images = opt_images(args)?;
    let workload_path = opt_str(args, "workload")?;
    let preset_name = opt_str(args, "preset")?;
    if workload_path.is_some() && preset_name.is_some() {
        return Err("'preset' and 'workload' are mutually exclusive".into());
    }
    if !images.is_empty() && (workload_path.is_some() || preset_name.is_some()) {
        return Err("'images' cannot be combined with 'workload' or 'preset'".into());
    }
    let runs = opt_usize_in_range(args, "runs", 1, 1000)?;
    let warmup = opt_usize_in_range(args, "warmup", 0, 100)?;
    let max_tokens = opt_u64_in_range(args, "max_tokens", 1, 131_072)?;
    let concurrency = opt_usize_in_range(args, "concurrency", 1, 128)?;
    let rps = opt_f64_in_range(args, "rps", ArrivalMode::MIN_RPS, MCP_MAX_RPS)?;
    let arrival = opt_str(args, "arrival")?;
    let max_in_flight = opt_usize_in_range(args, "max_in_flight", 1, MCP_MAX_IN_FLIGHT)?;
    let arrival_mode = if let Some(rate) = rps {
        if concurrency.is_some_and(|c| c > 1) {
            return Err("'rps' cannot be combined with 'concurrency' > 1".into());
        }
        let effective_runs = runs.unwrap_or(3);
        let estimated_secs = (effective_runs as f64) / rate;
        if !estimated_secs.is_finite() || estimated_secs > MCP_MAX_SCHEDULE_SECS {
            return Err(format!(
                "open-loop schedule ({effective_runs} runs at {rate} rps \u{2248} {estimated_secs:.1}s) exceeds the {MCP_MAX_SCHEDULE_SECS:.0}s MCP budget"
            ));
        }
        ArrivalMode::from_kind_and_rps(arrival, rate)?
    } else {
        if arrival.is_some() {
            return Err("'arrival' requires 'rps'".into());
        }
        if max_in_flight.is_some() {
            return Err("'max_in_flight' requires 'rps'".into());
        }
        ArrivalMode::ClosedLoop
    };
    let retries = opt_usize_in_range(args, "retries", 0, 10)?;
    let timeout_secs = opt_u64_in_range(args, "timeout_secs", 1, 600)?;
    let warmup_mode = match opt_str(args, "warmup_mode")? {
        None => None,
        Some("same-prompt") => Some(WarmupMode::SamePrompt),
        Some("probe") => Some(WarmupMode::ConnectionProbe),
        Some(other) => {
            return Err(format!(
                "invalid warmup_mode '{other}' (expected 'same-prompt' or 'probe')"
            ))
        }
    };
    let reproducible = opt_bool(args, "reproducible")?;
    let system = opt_str(args, "system")?.map(str::to_string);
    let tools = opt_bool(args, "tools")?;
    let json_output = opt_bool(args, "json_output")?;
    let response_schema = opt_object(args, "response_schema")?;
    if json_output == Some(true) && response_schema.is_some() {
        return Err("'json_output' and 'response_schema' cannot both be set".into());
    }
    let reasoning_effort = match opt_str(args, "reasoning_effort")? {
        None => None,
        Some(raw) => Some(ReasoningEffort::parse(raw).ok_or_else(|| {
            format!(
                "invalid reasoning_effort '{raw}' (expected off, minimal, low, medium, or high)"
            )
        })?),
    };
    let thinking_budget =
        opt_u64_in_range(args, "thinking_budget", 0, Sampling::MAX_THINKING_BUDGET)?;
    let prompt_cache = match opt_str(args, "prompt_cache")? {
        None => None,
        Some(raw) => Some(
            PromptCache::parse(raw)
                .ok_or_else(|| format!("invalid prompt_cache '{raw}' (expected 5m or 1h)"))?,
        ),
    };
    let judge_cfg = match opt_str(args, "judge")? {
        None => None,
        Some(raw) => Some(resolve_mcp_judge(raw)?),
    };
    let rubric = opt_str(args, "rubric")?;
    if let Some(r) = rubric {
        llmrace::judge::validate_rubric(r)?;
    }
    let winner = opt_bool(args, "winner")?;

    let mut race = Race::new(specs)
        .prompt(DEFAULT_PROMPT)
        .price_book(price_book);
    if tools == Some(true) {
        race = race.tools("weather");
    }
    if let Some(prompt) = prompt {
        race = race.prompt(prompt);
    }
    if !images.is_empty() {
        race = race.images(images);
    }
    let mut workload_has_rubric = false;
    if let Some(path) = workload_path {
        let raw = read_regular_file_bounded(path, "workload").await?;
        let workload =
            llmrace::workload::parse(&raw).map_err(|e| format!("loading workload {path}: {e}"))?;
        workload_has_rubric = workload.iter().any(|w| w.rubric.is_some());
        race = race.workload(workload);
    } else if let Some(preset) = preset_name {
        let workload =
            llmrace::presets::load(preset).map_err(|e| format!("loading preset {preset}: {e}"))?;
        workload_has_rubric = workload.iter().any(|w| w.rubric.is_some());
        race = race.workload(workload);
    }
    let any_rubric = rubric.is_some() || workload_has_rubric;
    if any_rubric && judge_cfg.is_none() {
        return Err("'rubric' requires 'judge'".into());
    }
    if judge_cfg.is_some() && !any_rubric {
        return Err("'judge' requires 'rubric' or a workload with per-prompt rubrics".into());
    }
    if let Some(cfg) = judge_cfg {
        let effective_runs = runs.unwrap_or(3);
        let effective_concurrency = concurrency.unwrap_or(1);
        let total_judged_calls = providers_len
            .saturating_mul(effective_runs)
            .saturating_mul(effective_concurrency);
        if total_judged_calls > MCP_MAX_JUDGE_CALLS {
            return Err(format!(
                "judged call budget ({total_judged_calls} = {providers_len} providers * {effective_runs} runs * {effective_concurrency} concurrency) exceeds the {MCP_MAX_JUDGE_CALLS} MCP cap"
            ));
        }
        race = race.judge_config(cfg);
    }
    if let Some(r) = rubric {
        race = race.rubric(r);
    }
    if let Some(runs) = runs {
        race = race.runs(runs);
    }
    if let Some(warmup) = warmup {
        race = race.warmup(warmup);
    }
    if let Some(warmup_mode) = warmup_mode {
        race = race.warmup_mode(warmup_mode);
    }
    if let Some(max_tokens) = max_tokens {
        race = race.max_tokens(max_tokens);
    }
    if let Some(concurrency) = concurrency {
        race = race.concurrency(concurrency);
    }
    if arrival_mode.is_open_loop() {
        race = race
            .arrival_mode(arrival_mode)
            .max_in_flight(max_in_flight.unwrap_or(MCP_MAX_IN_FLIGHT));
    }
    if let Some(retries) = retries {
        race = race.retries(retries);
    }
    if let Some(timeout_secs) = timeout_secs {
        race = race.timeout(timeout_secs);
    }
    let json_output = match response_schema {
        Some(schema) => Some(JsonOutput::Schema(schema)),
        None => (json_output == Some(true)).then_some(JsonOutput::Object),
    };
    let sampling = Sampling {
        system,
        json_output,
        reasoning_effort,
        thinking_budget,
        prompt_cache,
        ..Sampling::default()
    }
    .checked()?;
    if !sampling.is_unset() {
        race = race.sampling(sampling);
    }
    if reproducible == Some(true) {
        race = race.reproducible();
    }
    if winner == Some(true) {
        race = race.winner(llmrace::score::Weights::default());
    }
    Ok(race)
}

fn format_race_output(
    outcome: &RaceOutcome,
    format: OutputFormat,
    slo: Option<&SloPolicy>,
) -> std::result::Result<ToolOutput, String> {
    let slo_breaches = slo.map(|policy| outcome.slo_breaches(policy));
    let any_slo_breach = slo_breaches.as_ref().is_some_and(|b| !b.is_empty());
    let all_failed = llmrace::gates::all_lanes_failed(&outcome.summaries);
    let is_error = all_failed || any_slo_breach;

    match format {
        OutputFormat::Json => {
            let raw_json = match slo_breaches.as_deref() {
                Some(breaches) => outcome.json_with_slo(breaches),
                None => outcome.json(),
            };
            let json_val: Value = serde_json::from_str(&raw_json).map_err(|e| e.to_string())?;
            let text = serde_json::to_string_pretty(&json_val).map_err(|e| e.to_string())?;
            Ok(ToolOutput {
                text,
                structured: Some(json_val),
                is_error,
            })
        }
        OutputFormat::Markdown => {
            let mut md = outcome.markdown();
            if let Some(breaches) = slo_breaches.as_deref() {
                let verdict = llmrace::gates::render_slo_verdict(breaches, false);
                if !verdict.message().is_empty() {
                    md.push('\n');
                    md.push_str(verdict.message());
                    md.push('\n');
                }
            }
            Ok(ToolOutput {
                text: md,
                structured: None,
                is_error,
            })
        }
    }
}

async fn tool_race_cancellable<W: AsyncWrite + Unpin>(
    args: &Value,
    active_id: &Value,
    queue: &mut FrameQueue,
    out: &mut W,
    pricing: &McpPricing,
) -> Result<Option<std::result::Result<ToolOutput, String>>> {
    let format = match opt_format(args) {
        Ok(f) => f,
        Err(e) => return Ok(Some(Err(e))),
    };
    let slo = match opt_slo(args) {
        Ok(s) => s,
        Err(e) => return Ok(Some(Err(e))),
    };
    let race = match build_race_with_pricing(args, pricing).await {
        Ok(r) => r,
        Err(e) => return Ok(Some(Err(e))),
    };
    let handle = match race.spawn() {
        Ok(h) => h,
        Err(e) => return Ok(Some(Err(e.to_string()))),
    };
    let Some(res) = await_race_cancellable(handle, active_id, queue, out).await? else {
        return Ok(None);
    };
    let outcome = match res {
        Ok(o) => o,
        Err(e) => return Ok(Some(Err(e))),
    };
    Ok(Some(format_race_output(&outcome, format, slo.as_ref())))
}

fn format_gate_output(
    outcome: &RaceOutcome,
    baseline: &BaselineReport,
    policy: GatePolicy,
    format: OutputFormat,
    slo: Option<&SloPolicy>,
) -> std::result::Result<ToolOutput, String> {
    let gate = outcome.gate(baseline, policy);
    let gate_failed = policy.failed(&gate);
    let slo_breaches = slo.map(|p| outcome.slo_breaches(p));
    let any_slo_breach = slo_breaches.as_ref().is_some_and(|b| !b.is_empty());
    let all_failed = llmrace::gates::all_lanes_failed(&outcome.summaries);
    let is_error = gate_failed || all_failed || any_slo_breach;
    let verdict_json = gate.verdict_json_with_policy(
        policy.max_regression_pct,
        policy.require_significance,
        policy.fail_on_inconclusive,
    );

    match format {
        OutputFormat::Json => {
            let raw_report = match slo_breaches.as_deref() {
                Some(breaches) => outcome.json_with_slo(breaches),
                None => outcome.json(),
            };
            let report_val: Value = serde_json::from_str(&raw_report).map_err(|e| e.to_string())?;
            let gate_val = json!({
                "ok": !is_error,
                "verdict": verdict_json,
            });
            let breaches_val = serde_json::to_value(slo_breaches.as_deref().unwrap_or(&[]))
                .map_err(|e| e.to_string())?;
            let payload = json!({
                "report": report_val,
                "gate": gate_val,
                "slo_breaches": breaches_val,
            });
            let text = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
            Ok(ToolOutput {
                text,
                structured: Some(payload),
                is_error,
            })
        }
        OutputFormat::Markdown => {
            let body = serde_json::json!({
                "ok": !is_error,
                "verdict": verdict_json,
            });
            let mut text = serde_json::to_string_pretty(&body).map_err(|e| e.to_string())?;
            text.push_str(
                &gate.markdown_section(policy.max_regression_pct, policy.require_significance),
            );
            if policy.fail_on_inconclusive && gate.inconclusive(policy.require_significance) {
                text.push_str(
                    "\nThe gate fails because fail_on_inconclusive requires usable evidence.\n",
                );
            }
            if let Some(breaches) = slo_breaches.as_deref() {
                let verdict = llmrace::gates::render_slo_verdict(breaches, false);
                if !verdict.message().is_empty() {
                    text.push('\n');
                    text.push_str(verdict.message());
                    text.push('\n');
                }
            }
            Ok(ToolOutput {
                text,
                structured: None,
                is_error,
            })
        }
    }
}

async fn tool_gate_cancellable<W: AsyncWrite + Unpin>(
    args: &Value,
    active_id: &Value,
    queue: &mut FrameQueue,
    out: &mut W,
    pricing: &McpPricing,
) -> Result<Option<std::result::Result<ToolOutput, String>>> {
    let format = match opt_format(args) {
        Ok(f) => f,
        Err(e) => return Ok(Some(Err(e))),
    };
    let slo = match opt_slo(args) {
        Ok(s) => s,
        Err(e) => return Ok(Some(Err(e))),
    };
    let baseline_path = match opt_str(args, "baseline") {
        Ok(Some(p)) => p,
        Ok(None) => {
            return Ok(Some(Err(
                "'baseline' (path to a race.json report) is required".to_string(),
            )))
        }
        Err(e) => return Ok(Some(Err(e))),
    };
    let threshold = match opt_f64_non_neg(args, "max_regression") {
        Ok(v) => v.unwrap_or(15.0),
        Err(e) => return Ok(Some(Err(e))),
    };
    let require_significance = match opt_bool(args, "require_significance") {
        Ok(v) => v.unwrap_or(true),
        Err(e) => return Ok(Some(Err(e))),
    };
    let fail_on_inconclusive = match opt_bool(args, "fail_on_inconclusive") {
        Ok(v) => v.unwrap_or(false),
        Err(e) => return Ok(Some(Err(e))),
    };
    let raw = match read_regular_file_bounded(baseline_path, "baseline").await {
        Ok(r) => r,
        Err(e) => return Ok(Some(Err(e))),
    };
    let baseline = match BaselineReport::from_json_str(&raw) {
        Ok(b) => b,
        Err(e) => return Ok(Some(Err(format!("parsing baseline {baseline_path}: {e}")))),
    };
    let race = match build_race_with_pricing(args, pricing).await {
        Ok(r) => r,
        Err(e) => return Ok(Some(Err(e))),
    };
    let handle = match race.spawn() {
        Ok(h) => h,
        Err(e) => return Ok(Some(Err(e.to_string()))),
    };
    let Some(res) = await_race_cancellable(handle, active_id, queue, out).await? else {
        return Ok(None);
    };
    let outcome = match res {
        Ok(o) => o,
        Err(e) => return Ok(Some(Err(e))),
    };
    let policy = GatePolicy {
        max_regression_pct: threshold,
        require_significance,
        fail_on_inconclusive,
    };
    Ok(Some(format_gate_output(
        &outcome,
        &baseline,
        policy,
        format,
        slo.as_ref(),
    )))
}

fn tool_doctor() -> Result<String, String> {
    let checks: Vec<Value> = ProviderSpec::registry()
        .iter()
        .map(|p| {
            json!({
                "id": p.id.as_ref(),
                "default_model": p.default_model.as_ref(),
                "available": p.is_available(),
                "experimental": p.experimental,
                "opt_in": p.opt_in,
            })
        })
        .collect();
    serde_json::to_string_pretty(&checks).map_err(|e| e.to_string())
}

fn tool_list() -> Result<String, String> {
    let providers: Vec<Value> = ProviderSpec::registry()
        .iter()
        .map(|p| {
            json!({
                "id": p.id.as_ref(),
                "default_model": p.default_model.as_ref(),
                "wire": format!("{:?}", p.wire),
                "experimental": p.experimental,
                "opt_in": p.opt_in,
                "api_key_env": p.api_key_env.as_deref(),
            })
        })
        .collect();
    serde_json::to_string_pretty(&providers).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bounded_line_reader_handles_oversized_frames_and_recovers() {
        let mut input = Vec::new();
        input.extend_from_slice(b"first\r\n");
        input.extend_from_slice(&[b'x'; 20]);
        input.push(b'\n');
        input.extend_from_slice(b"after\n");
        input.extend_from_slice(&[0xff, 0xfe, b'\n']);
        input.extend_from_slice(b"tail");

        let mut reader = BufReader::with_capacity(4, input.as_slice());
        assert!(matches!(
            read_bounded_line(&mut reader, 10).await.unwrap(),
            LineRead::Line(ref s) if s == "first"
        ));
        assert!(matches!(
            read_bounded_line(&mut reader, 10).await.unwrap(),
            LineRead::TooLong
        ));
        assert!(matches!(
            read_bounded_line(&mut reader, 10).await.unwrap(),
            LineRead::Line(ref s) if s == "after"
        ));
        assert!(matches!(
            read_bounded_line(&mut reader, 10).await.unwrap(),
            LineRead::InvalidUtf8
        ));
        assert!(matches!(
            read_bounded_line(&mut reader, 10).await.unwrap(),
            LineRead::Line(ref s) if s == "tail"
        ));
        assert!(matches!(
            read_bounded_line(&mut reader, 10).await.unwrap(),
            LineRead::Eof
        ));
    }

    #[test]
    fn parameter_extractors_reject_wrong_types_and_out_of_range() {
        assert!(opt_usize_in_range(&json!({"runs": -1}), "runs", 1, 1000).is_err());
        assert!(opt_usize_in_range(&json!({"runs": "abc"}), "runs", 1, 1000).is_err());
        assert!(opt_usize_in_range(&json!({"runs": 0}), "runs", 1, 1000).is_err());
        assert!(opt_usize_in_range(&json!({"runs": 10_000_000}), "runs", 1, 1000).is_err());
        assert!(opt_usize_in_range(&json!({"runs": null}), "runs", 1, 1000).is_err());
        assert_eq!(
            opt_usize_in_range(&json!({"runs": 1000}), "runs", 1, 1000).unwrap(),
            Some(1000)
        );
        assert_eq!(
            opt_usize_in_range(&json!({}), "runs", 1, 1000).unwrap(),
            None
        );

        assert!(opt_u64_in_range(&json!({"max_tokens": 0}), "max_tokens", 1, 131_072).is_err());
        assert!(
            opt_u64_in_range(&json!({"max_tokens": 200_000}), "max_tokens", 1, 131_072).is_err()
        );
        assert_eq!(
            opt_u64_in_range(&json!({"max_tokens": 131_072}), "max_tokens", 1, 131_072).unwrap(),
            Some(131_072)
        );

        assert!(opt_f64_non_neg(&json!({"max_regression": "bad"}), "max_regression").is_err());
        assert!(opt_f64_non_neg(&json!({"max_regression": -0.1}), "max_regression").is_err());
        assert_eq!(
            opt_f64_non_neg(&json!({"max_regression": 0}), "max_regression").unwrap(),
            Some(0.0)
        );

        assert!(opt_bool(&json!({"tools": "yes"}), "tools").is_err());
        assert_eq!(
            opt_bool(&json!({"tools": true}), "tools").unwrap(),
            Some(true)
        );

        assert!(opt_str(&json!({"system": 42}), "system").is_err());
        assert_eq!(
            opt_str(&json!({"system": "ok"}), "system").unwrap(),
            Some("ok")
        );
    }

    #[tokio::test]
    async fn bounded_file_reader_rejects_directories_and_oversized_files() {
        let dir = std::env::temp_dir().join(format!("llmrace-mcp-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let dir_err = read_regular_file_with_limit(dir.to_str().unwrap(), "baseline", 64)
            .await
            .unwrap_err();
        assert!(dir_err.contains("regular file"), "{dir_err}");

        let file = dir.join("sample.txt");
        std::fs::write(&file, "a".repeat(100)).unwrap();
        let big_err = read_regular_file_with_limit(file.to_str().unwrap(), "baseline", 64)
            .await
            .unwrap_err();
        assert!(
            big_err.contains("exceeds maximum size of 64 bytes"),
            "{big_err}"
        );

        let ok = read_regular_file_with_limit(file.to_str().unwrap(), "baseline", 100)
            .await
            .unwrap();
        assert_eq!(ok.len(), 100);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn build_race_wires_all_parity_options_and_validates_warmup_mode() {
        let bad = build_race(&json!({
            "providers": ["mock"],
            "warmup_mode": "invalid"
        }))
        .await;
        assert!(bad.is_err());

        let race = build_race(&json!({
            "providers": ["mock"],
            "runs": 1,
            "warmup": 1,
            "warmup_mode": "probe",
            "max_tokens": 64,
            "concurrency": 2,
            "retries": 1,
            "timeout_secs": 30,
            "reproducible": true,
            "system": "Be concise.",
            "tools": true,
            "json_output": true
        }))
        .await
        .unwrap();
        let outcome = race.run().await.unwrap();
        let report: Value = serde_json::from_str(&outcome.json()).unwrap();
        assert_eq!(report["experiment"]["warmup_mode"], "probe");
        assert_eq!(report["experiment"]["concurrency"], 2);
        assert_eq!(report["experiment"]["retries"], 1);
        assert_eq!(report["experiment"]["timeout_secs"], 30);
        assert_eq!(report["sampling"]["temperature"], 0.0);
        assert_eq!(report["sampling"]["top_p"], 1.0);
        assert_eq!(report["sampling"]["seed"], 0);
        assert_eq!(report["sampling"]["system"], "Be concise.");
        assert_eq!(report["sampling"]["json_output"], "object");
    }

    #[test]
    fn resolve_providers_caps_array_length() {
        let too_many: Vec<Value> = (0..=MAX_PROVIDERS).map(|_| json!("mock")).collect();
        let err = resolve_providers(&json!({"providers": too_many})).unwrap_err();
        assert!(err.contains("exceeds maximum"), "{err}");
    }

    #[tokio::test]
    async fn build_race_response_schema_stamps_schema_and_enforces_constraints() {
        let schema = json!({
            "type": "object",
            "properties": {"answer": {"type": "string"}},
            "required": ["answer"],
            "additionalProperties": false
        });

        // response_schema alone stamps report["sampling"]["json_output"] == "schema"
        let race = build_race(&json!({
            "providers": ["mock"],
            "runs": 1,
            "warmup": 0,
            "response_schema": schema
        }))
        .await
        .unwrap();
        let outcome = race.run().await.unwrap();
        let report: Value = serde_json::from_str(&outcome.json()).unwrap();
        assert_eq!(report["sampling"]["json_output"], "schema");

        // json_output: false + response_schema is accepted cleanly
        let race_false = build_race(&json!({
            "providers": ["mock"],
            "runs": 1,
            "warmup": 0,
            "json_output": false,
            "response_schema": schema
        }))
        .await
        .unwrap();
        let outcome_false = race_false.run().await.unwrap();
        let report_false: Value = serde_json::from_str(&outcome_false.json()).unwrap();
        assert_eq!(report_false["sampling"]["json_output"], "schema");

        // json_output: true + response_schema is rejected
        let both_err = build_race(&json!({
            "providers": ["mock"],
            "json_output": true,
            "response_schema": schema
        }))
        .await
        .err()
        .unwrap();
        assert!(
            both_err.contains("json_output") && both_err.contains("response_schema"),
            "{both_err}"
        );

        // Non-object response_schema (filesystem path string or array) is rejected
        for invalid in [
            json!("/etc/passwd"),
            json!(["not", "an", "object"]),
            json!(null),
        ] {
            let err = build_race(&json!({
                "providers": ["mock"],
                "response_schema": invalid
            }))
            .await
            .err()
            .unwrap();
            assert!(err.contains("must be a JSON object"), "{err}");
        }

        // Oversized (> 256 KiB) inline response_schema is rejected via Sampling::checked()
        let huge = json!({
            "type": "object",
            "description": "x".repeat(256 * 1024 + 64)
        });
        let oversized_err = build_race(&json!({
            "providers": ["mock"],
            "response_schema": huge
        }))
        .await
        .err()
        .unwrap();
        assert!(
            oversized_err.contains("256")
                || oversized_err.contains("262144")
                || oversized_err.to_ascii_lowercase().contains("schema"),
            "{oversized_err}"
        );

        // Tool schemas expose response_schema as an inline JSON object
        let list = tools_list();
        let tools = list["tools"].as_array().unwrap();
        for tool_name in ["llmrace_race", "llmrace_gate"] {
            let tool = tools
                .iter()
                .find(|t| t["name"] == tool_name)
                .expect("tool listed");
            assert_eq!(
                tool["inputSchema"]["properties"]["response_schema"]["type"],
                "object"
            );
        }
    }

    #[tokio::test]
    async fn build_race_reasoning_controls_stamp_sampling_and_validate() {
        let race = build_race(&json!({
            "providers": ["mock"],
            "runs": 1,
            "warmup": 0,
            "reasoning_effort": "low",
            "thinking_budget": 2048
        }))
        .await
        .unwrap();
        let outcome = race.run().await.unwrap();
        let report: Value = serde_json::from_str(&outcome.json()).unwrap();
        assert_eq!(report["sampling"]["reasoning_effort"], "low");
        assert_eq!(report["sampling"]["thinking_budget"], 2048);

        // Compatible disabled pair: off + 0
        let disabled = build_race(&json!({
            "providers": ["mock"],
            "runs": 1,
            "warmup": 0,
            "reasoning_effort": "off",
            "thinking_budget": 0
        }))
        .await
        .unwrap();
        let disabled_report: Value =
            serde_json::from_str(&disabled.run().await.unwrap().json()).unwrap();
        assert_eq!(disabled_report["sampling"]["reasoning_effort"], "off");
        assert_eq!(disabled_report["sampling"]["thinking_budget"], 0);

        // Invalid reasoning_effort string and wrong type
        let bad_effort = build_race(&json!({
            "providers": ["mock"],
            "reasoning_effort": "turbo"
        }))
        .await
        .err()
        .unwrap();
        assert!(
            bad_effort.contains("invalid reasoning_effort"),
            "{bad_effort}"
        );
        assert!(build_race(&json!({
            "providers": ["mock"],
            "reasoning_effort": 42
        }))
        .await
        .is_err());

        // Over-cap and negative thinking_budget
        assert!(build_race(&json!({
            "providers": ["mock"],
            "thinking_budget": Sampling::MAX_THINKING_BUDGET + 1
        }))
        .await
        .is_err());
        assert!(build_race(&json!({
            "providers": ["mock"],
            "thinking_budget": -1
        }))
        .await
        .is_err());

        // Contradictory combinations fail cleanly via Sampling::checked()
        assert!(build_race(&json!({
            "providers": ["mock"],
            "reasoning_effort": "off",
            "thinking_budget": 1024
        }))
        .await
        .is_err());
        assert!(build_race(&json!({
            "providers": ["mock"],
            "reasoning_effort": "high",
            "thinking_budget": 0
        }))
        .await
        .is_err());

        // Tool schemas expose reasoning_effort and thinking_budget on both race and gate
        let list = tools_list();
        let tools = list["tools"].as_array().unwrap();
        for tool_name in ["llmrace_race", "llmrace_gate"] {
            let tool = tools
                .iter()
                .find(|t| t["name"] == tool_name)
                .expect("tool listed");
            let props = &tool["inputSchema"]["properties"];
            assert_eq!(
                props["reasoning_effort"]["enum"],
                json!(["off", "minimal", "low", "medium", "high"])
            );
            assert_eq!(props["thinking_budget"]["type"], "integer");
            assert_eq!(props["thinking_budget"]["minimum"], 0);
            assert_eq!(
                props["thinking_budget"]["maximum"],
                Sampling::MAX_THINKING_BUDGET
            );
        }
    }

    #[tokio::test]
    async fn build_race_prompt_cache_stamps_sampling_and_validates() {
        for ttl in ["5m", "1h"] {
            let race = build_race(&json!({
                "providers": ["mock"],
                "runs": 1,
                "warmup": 0,
                "prompt_cache": ttl
            }))
            .await
            .unwrap();
            let outcome = race.run().await.unwrap();
            let report: Value = serde_json::from_str(&outcome.json()).unwrap();
            assert_eq!(report["sampling"]["prompt_cache"], ttl);
        }

        let bad_ttl = build_race(&json!({
            "providers": ["mock"],
            "prompt_cache": "24h"
        }))
        .await
        .err()
        .unwrap();
        assert!(bad_ttl.contains("invalid prompt_cache"), "{bad_ttl}");

        assert!(build_race(&json!({
            "providers": ["mock"],
            "prompt_cache": 300
        }))
        .await
        .is_err());

        let list = tools_list();
        let tools = list["tools"].as_array().unwrap();
        for tool_name in ["llmrace_race", "llmrace_gate"] {
            let tool = tools
                .iter()
                .find(|t| t["name"] == tool_name)
                .expect("tool listed");
            let props = &tool["inputSchema"]["properties"];
            assert_eq!(props["prompt_cache"]["type"], "string");
            assert_eq!(props["prompt_cache"]["enum"], json!(["5m", "1h"]));
        }
    }

    #[tokio::test]
    async fn build_race_open_loop_validates_bounds_caps_and_schema() {
        // Valid open-loop constant and poisson calls with mock succeed.
        let race = build_race(&json!({
            "providers": ["mock"],
            "runs": 2,
            "warmup": 0,
            "rps": 50.0,
            "arrival": "poisson",
            "max_in_flight": 8,
            "concurrency": 1
        }))
        .await
        .unwrap();
        let outcome = race.run().await.unwrap();
        assert_eq!(outcome.summaries.len(), 1);
        assert!(outcome.summaries[0].successful());

        // rps bounds & type validation.
        for bad in [
            json!({"providers": ["mock"], "rps": 0.0}),
            json!({"providers": ["mock"], "rps": 0.009}),
            json!({"providers": ["mock"], "rps": 100.1}),
            json!({"providers": ["mock"], "rps": -5.0}),
            json!({"providers": ["mock"], "rps": "fast"}),
            json!({"providers": ["mock"], "rps": null}),
        ] {
            assert!(
                build_race(&bad).await.is_err(),
                "must reject invalid rps: {bad}"
            );
        }

        // Schedule-duration DoS cap: 1000 runs at 0.01 rps (~27.8h) must be rejected.
        let budget_err = build_race(&json!({
            "providers": ["mock"],
            "runs": 1000,
            "rps": 0.01
        }))
        .await
        .err()
        .unwrap();
        assert!(budget_err.contains("600s MCP budget"), "{budget_err}");

        // Boundary inside budget (6 runs at 0.01 rps == 600s) is accepted.
        assert!(build_race(&json!({
            "providers": ["mock"],
            "runs": 6,
            "rps": 0.01
        }))
        .await
        .is_ok());

        // max_in_flight > 64 or 0 rejected.
        assert!(build_race(&json!({
            "providers": ["mock"],
            "rps": 10.0,
            "max_in_flight": 65
        }))
        .await
        .is_err());
        assert!(build_race(&json!({
            "providers": ["mock"],
            "rps": 10.0,
            "max_in_flight": 0
        }))
        .await
        .is_err());

        // concurrency > 1 + rps rejected.
        let conc_err = build_race(&json!({
            "providers": ["mock"],
            "rps": 10.0,
            "concurrency": 2
        }))
        .await
        .err()
        .unwrap();
        assert!(conc_err.contains("concurrency"), "{conc_err}");

        // Orphan arrival / max_in_flight without rps rejected.
        let orphan_arrival = build_race(&json!({
            "providers": ["mock"],
            "arrival": "poisson"
        }))
        .await
        .err()
        .unwrap();
        assert!(
            orphan_arrival.contains("requires 'rps'"),
            "{orphan_arrival}"
        );

        let orphan_mif = build_race(&json!({
            "providers": ["mock"],
            "max_in_flight": 16
        }))
        .await
        .err()
        .unwrap();
        assert!(orphan_mif.contains("requires 'rps'"), "{orphan_mif}");

        // Invalid arrival string rejected.
        assert!(build_race(&json!({
            "providers": ["mock"],
            "rps": 10.0,
            "arrival": "burst"
        }))
        .await
        .is_err());

        // Tool schemas expose rps, arrival, max_in_flight on both race and gate.
        let list = tools_list();
        let tools = list["tools"].as_array().unwrap();
        for tool_name in ["llmrace_race", "llmrace_gate"] {
            let tool = tools
                .iter()
                .find(|t| t["name"] == tool_name)
                .expect("tool listed");
            let props = &tool["inputSchema"]["properties"];
            assert_eq!(props["rps"]["type"], "number");
            assert_eq!(props["rps"]["minimum"], ArrivalMode::MIN_RPS);
            assert_eq!(props["rps"]["maximum"], MCP_MAX_RPS);
            assert_eq!(props["arrival"]["enum"], json!(["constant", "poisson"]));
            assert_eq!(props["max_in_flight"]["minimum"], 1);
            assert_eq!(props["max_in_flight"]["maximum"], MCP_MAX_IN_FLIGHT);
        }
    }

    #[tokio::test]
    async fn build_race_judge_and_rubric_enforce_security_caps_and_schema() {
        // 1. Valid mock judge + rubric runs cleanly and grades responses.
        let race = build_race(&json!({
            "providers": ["mock"],
            "runs": 2,
            "warmup": 0,
            "judge": "mock",
            "rubric": "Response must be clear and concise."
        }))
        .await
        .unwrap();
        let outcome = race.run().await.unwrap();
        let report = outcome
            .judge_report()
            .expect("judge_report must be populated");
        assert_eq!(report.graded, 2);
        assert_eq!(report.passed, 2);
        assert_eq!(outcome.summaries[0].judge_pass_rate(), Some(1.0));

        // 2. mock=mock-fail model override works cleanly.
        let fail_race = build_race(&json!({
            "providers": ["mock"],
            "runs": 1,
            "warmup": 0,
            "judge": "mock=mock-fail",
            "rubric": "Strict rubric."
        }))
        .await
        .unwrap();
        let fail_outcome = fail_race.run().await.unwrap();
        let fail_report = fail_outcome.judge_report().expect("judge_report present");
        assert_eq!(fail_report.graded, 1);
        assert_eq!(fail_report.failed, 1);

        // 3. Mispaired judge without rubric and rubric without judge are rejected.
        let judge_only = build_race(&json!({
            "providers": ["mock"],
            "judge": "mock"
        }))
        .await
        .err()
        .unwrap();
        assert!(judge_only.contains("rubric"), "{judge_only}");

        let rubric_only = build_race(&json!({
            "providers": ["mock"],
            "rubric": "Must be concise."
        }))
        .await
        .err()
        .unwrap();
        assert!(rubric_only.contains("judge"), "{rubric_only}");

        // 4. SSRF guard: arbitrary URLs and unknown providers are rejected.
        for bad_judge in [
            "https://169.254.169.254/latest/meta-data",
            "http://127.0.0.1:8080/v1/chat/completions",
            "custom-unregistered",
            "openai=",
            "=gpt-4o-mini",
            "   ",
            "mock\n",
        ] {
            assert!(
                build_race(&json!({
                    "providers": ["mock"],
                    "judge": bad_judge,
                    "rubric": "Check quality."
                }))
                .await
                .is_err(),
                "must reject judge '{bad_judge}'"
            );
        }

        // 5. Invalid rubric (blank, NUL, oversized) rejected.
        for bad_rubric in [
            "   ".to_string(),
            "bad\0rubric".to_string(),
            "x".repeat(llmrace::workload::MAX_RUBRIC_BYTES + 1),
        ] {
            assert!(
                build_race(&json!({
                    "providers": ["mock"],
                    "judge": "mock",
                    "rubric": bad_rubric
                }))
                .await
                .is_err(),
                "must reject invalid rubric"
            );
        }

        // 6. Amplification cap: providers * runs * concurrency > 256 is rejected, == 256 accepted.
        let over_cap = build_race(&json!({
            "providers": ["mock", "mock"],
            "runs": 65,
            "concurrency": 2,
            "judge": "mock",
            "rubric": "Concise."
        }))
        .await
        .err()
        .unwrap();
        assert!(over_cap.contains("256 MCP cap"), "{over_cap}");

        assert!(build_race(&json!({
            "providers": ["mock", "mock"],
            "runs": 64,
            "concurrency": 2,
            "judge": "mock",
            "rubric": "Concise."
        }))
        .await
        .is_ok());

        // 7. Tool schemas expose judge and rubric on both llmrace_race and llmrace_gate.
        let list = tools_list();
        let tools = list["tools"].as_array().unwrap();
        for tool_name in ["llmrace_race", "llmrace_gate"] {
            let tool = tools
                .iter()
                .find(|t| t["name"] == tool_name)
                .expect("tool listed");
            let props = &tool["inputSchema"]["properties"];
            assert_eq!(props["judge"]["type"], "string");
            assert_eq!(props["rubric"]["type"], "string");
            assert_eq!(
                props["rubric"]["maxLength"],
                llmrace::workload::MAX_RUBRIC_BYTES
            );
        }
    }

    async fn run_mcp_frames(frames: &[Value]) -> Vec<Value> {
        let mut raw = String::new();
        for f in frames {
            raw.push_str(&f.to_string());
            raw.push('\n');
        }
        let (mut client_in, server_in) = tokio::io::duplex(64 * 1024);
        let (server_out, mut client_out) = tokio::io::duplex(64 * 1024);
        let server =
            tokio::spawn(async move { serve_io(BufReader::new(server_in), server_out).await });
        client_in.write_all(raw.as_bytes()).await.unwrap();
        drop(client_in);
        let mut resp_bytes = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut client_out, &mut resp_bytes)
            .await
            .unwrap();
        server.await.unwrap().unwrap();
        String::from_utf8(resp_bytes)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn mcp_format_json_and_slo_for_race_and_gate() {
        // Schema exposes format and slo on both llmrace_race and llmrace_gate.
        let list = tools_list();
        let tools = list["tools"].as_array().unwrap();
        for tool_name in ["llmrace_race", "llmrace_gate"] {
            let tool = tools
                .iter()
                .find(|t| t["name"] == tool_name)
                .expect("tool listed");
            let props = &tool["inputSchema"]["properties"];
            assert_eq!(props["format"]["enum"], json!(["markdown", "json"]));
            assert_eq!(props["slo"]["type"], "object");
            assert_eq!(props["slo"]["additionalProperties"], json!(false));
        }

        // Write a temporary passing baseline report.
        let dir = std::env::temp_dir().join(format!("llmrace-mcp-json-slo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let baseline_path = dir.join("baseline.json");
        let base_outcome = Race::new([ProviderSpec::mock()])
            .prompt(DEFAULT_PROMPT)
            .runs(1)
            .warmup(0)
            .run()
            .await
            .unwrap();
        std::fs::write(&baseline_path, base_outcome.json()).unwrap();

        let responses = run_mcp_frames(&[
            // 1. llmrace_race with format: "json" + loose passing SLO
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "llmrace_race", "arguments": {
                    "providers": ["mock"], "runs": 1, "warmup": 0,
                    "format": "json",
                    "slo": {"max_ttfb_p95_ms": 60000, "max_error_rate": 0.5}
                }}
            }),
            // 2. llmrace_race with format: "json" + impossible SLO -> isError: true
            json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": "llmrace_race", "arguments": {
                    "providers": ["mock"], "runs": 1, "warmup": 0,
                    "format": "json",
                    "slo": {"min_goodput_tps": 1000000000.0}
                }}
            }),
            // 3. llmrace_race markdown with impossible SLO -> isError: true and no structuredContent
            json!({
                "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": {"name": "llmrace_race", "arguments": {
                    "providers": ["mock"], "runs": 1, "warmup": 0,
                    "slo": {"min_goodput_tps": 1000000000.0}
                }}
            }),
            // 4. llmrace_gate with format: "json" -> pure single JSON object + structuredContent
            json!({
                "jsonrpc": "2.0", "id": 4, "method": "tools/call",
                "params": {"name": "llmrace_gate", "arguments": {
                    "providers": ["mock"],
                    "baseline": baseline_path.to_str().unwrap(),
                    "runs": 1, "warmup": 0, "max_regression": 10000.0,
                    "format": "json",
                    "slo": {"max_ttfb_p95_ms": 60000}
                }}
            }),
            // 5. llmrace_gate with format: "json" + breached SLO -> isError: true
            json!({
                "jsonrpc": "2.0", "id": 5, "method": "tools/call",
                "params": {"name": "llmrace_gate", "arguments": {
                    "providers": ["mock"],
                    "baseline": baseline_path.to_str().unwrap(),
                    "runs": 1, "warmup": 0, "max_regression": 10000.0,
                    "format": "json",
                    "slo": {"min_goodput_tps": 1000000000.0}
                }}
            }),
            // 6. Invalid format & unknown SLO field rejected cleanly
            json!({
                "jsonrpc": "2.0", "id": 6, "method": "tools/call",
                "params": {"name": "llmrace_race", "arguments": {
                    "providers": ["mock"], "format": "yaml"
                }}
            }),
            json!({
                "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                "params": {"name": "llmrace_race", "arguments": {
                    "providers": ["mock"], "slo": {"unknown_metric": 1}
                }}
            }),
        ])
        .await;

        assert_eq!(responses.len(), 7);

        // 1: race json + passing slo
        let r1 = &responses[0]["result"];
        assert_eq!(r1["isError"], json!(false));
        let text1: Value =
            serde_json::from_str(r1["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(r1["structuredContent"], text1);
        assert!(text1["providers"].is_array());

        // 2: race json + breaching slo
        let r2 = &responses[1]["result"];
        assert_eq!(r2["isError"], json!(true));
        let text2: Value =
            serde_json::from_str(r2["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(r2["structuredContent"], text2);
        assert!(!text2["slo_breaches"].as_array().unwrap().is_empty());

        // 3: race markdown + breaching slo -> no structuredContent
        let r3 = &responses[2]["result"];
        assert_eq!(r3["isError"], json!(true));
        assert!(r3.get("structuredContent").is_none());
        assert!(r3["content"][0]["text"].as_str().unwrap().contains("SLO"));

        // 4: gate json pass -> single pure JSON object {report, gate, slo_breaches}
        let r4 = &responses[3]["result"];
        assert_eq!(r4["isError"], json!(false));
        let text4: Value =
            serde_json::from_str(r4["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(r4["structuredContent"], text4);
        assert!(text4["report"]["providers"].is_array());
        assert_eq!(text4["gate"]["ok"], json!(true));
        assert_eq!(text4["slo_breaches"], json!([]));

        // 5: gate json breach -> isError: true, gate.ok == false, slo_breaches non-empty
        let r5 = &responses[4]["result"];
        assert_eq!(r5["isError"], json!(true));
        let text5: Value =
            serde_json::from_str(r5["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text5["gate"]["ok"], json!(false));
        assert!(!text5["slo_breaches"].as_array().unwrap().is_empty());

        // 6 & 7: validation errors
        assert_eq!(responses[5]["result"]["isError"], json!(true));
        assert_eq!(responses[6]["result"]["isError"], json!(true));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mcp_cancellation_chunked_reads_fifo_and_batch_eof() {
        // Test 1: Live cancellation for integer AND string requestIds, chunked 2-byte reads,
        // queued FIFO requests, and cancellation of a queued request.
        let (mut client_in, server_in) = tokio::io::duplex(64 * 1024);
        let (server_out, client_out) = tokio::io::duplex(64 * 1024);
        let server =
            tokio::spawn(async move { serve_io(BufReader::new(server_in), server_out).await });
        let mut out_lines = BufReader::new(client_out).lines();

        async fn write_chunked(writer: &mut tokio::io::DuplexStream, msg: &Value) {
            let bytes = format!("{msg}\n").into_bytes();
            for chunk in bytes.chunks(2) {
                writer.write_all(chunk).await.unwrap();
                tokio::task::yield_now().await;
            }
            writer.flush().await.unwrap();
        }

        // Start slow open-loop race with integer id=10 (~9s schedule at 1 rps, 10 runs).
        write_chunked(
            &mut client_in,
            &json!({
                "jsonrpc": "2.0", "id": 10, "method": "tools/call",
                "params": {"name": "llmrace_race", "arguments": {
                    "providers": ["mock"], "runs": 10, "warmup": 0, "rps": 1.0
                }}
            }),
        )
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;

        // Enqueue ping id=11, ping id=12, cancel queued id=11, then cancel active id=10!
        write_chunked(
            &mut client_in,
            &json!({"jsonrpc": "2.0", "id": 11, "method": "ping"}),
        )
        .await;
        write_chunked(
            &mut client_in,
            &json!({"jsonrpc": "2.0", "id": 12, "method": "ping"}),
        )
        .await;
        write_chunked(
            &mut client_in,
            &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 11}}),
        )
        .await;
        write_chunked(
            &mut client_in,
            &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 10}}),
        )
        .await;

        // Expect ONLY id=12 (id=10 cancelled in-flight -> no response; id=11 cancelled in queue -> no response).
        let line1 = tokio::time::timeout(std::time::Duration::from_secs(2), out_lines.next_line())
            .await
            .expect("cancel must abort slow race promptly")
            .unwrap()
            .unwrap();
        let resp1: Value = serde_json::from_str(&line1).unwrap();
        assert_eq!(resp1["id"], json!(12));

        // Now test string requestId cancellation ("req-str-1") + follow-up ping ("req-str-2").
        write_chunked(
            &mut client_in,
            &json!({
                "jsonrpc": "2.0", "id": "req-str-1", "method": "tools/call",
                "params": {"name": "llmrace_race", "arguments": {
                    "providers": ["mock"], "runs": 10, "warmup": 0, "rps": 1.0
                }}
            }),
        )
        .await;
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        write_chunked(
            &mut client_in,
            &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": "req-str-1"}}),
        )
        .await;
        write_chunked(
            &mut client_in,
            &json!({"jsonrpc": "2.0", "id": "req-str-2", "method": "ping"}),
        )
        .await;

        let line2 = tokio::time::timeout(std::time::Duration::from_secs(2), out_lines.next_line())
            .await
            .expect("string requestId cancel must abort promptly")
            .unwrap()
            .unwrap();
        let resp2: Value = serde_json::from_str(&line2).unwrap();
        assert_eq!(resp2["id"], json!("req-str-2"));

        // Close stdin and ensure server exits cleanly.
        drop(client_in);
        assert!(out_lines.next_line().await.unwrap().is_none());
        server.await.unwrap().unwrap();

        // Test 2: Batch EOF draining — pipe race + multiple follow-up pings and close immediately.
        let batch = run_mcp_frames(&[
            json!({
                "jsonrpc": "2.0", "id": 100, "method": "tools/call",
                "params": {"name": "llmrace_race", "arguments": {
                    "providers": ["mock"], "runs": 1, "warmup": 0
                }}
            }),
            json!({"jsonrpc": "2.0", "id": 101, "method": "ping"}),
            json!({"jsonrpc": "2.0", "id": 102, "method": "ping"}),
        ])
        .await;
        let ids: Vec<Value> = batch.iter().map(|r| r["id"].clone()).collect();
        assert_eq!(ids, vec![json!(100), json!(101), json!(102)]);
    }

    #[tokio::test]
    async fn mcp_preset_loads_builtin_workload_and_rejects_conflicts() {
        let race = build_race(&json!({
            "providers": ["mock"],
            "preset": "coding",
            "runs": 2,
            "warmup": 0
        }))
        .await
        .expect("preset coding should build");
        let outcome = race.run().await.expect("preset race runs on mock");
        assert!(outcome.json().contains("coding-v1-sql-cte"));

        assert!(
            build_race(&json!({
                "providers": ["mock"],
                "preset": "nonexistent"
            }))
            .await
            .is_err(),
            "unknown preset must be rejected"
        );
        assert!(
            build_race(&json!({
                "providers": ["mock"],
                "preset": "coding",
                "workload": "examples/workloads/short-answer.jsonl"
            }))
            .await
            .is_err(),
            "preset + workload must be mutually exclusive"
        );
    }

    #[tokio::test]
    async fn mcp_pricing_applies_scoped_book_and_fails_closed_without_leaking_config() {
        let mut book = llmrace::cost::PriceBook::new();
        book.insert(
            "mock/mock-1",
            llmrace::cost::TokenRates {
                input: 10.0,
                output: 20.0,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        let race = build_race_with_pricing(
            &json!({
                "providers": ["mock"],
                "runs": 2,
                "warmup": 0
            }),
            &McpPricing::Ready(book),
        )
        .await
        .expect("race builds with scoped PriceBook");
        let outcome = race.run().await.expect("mock race runs");
        let parsed: Value = serde_json::from_str(&outcome.json()).unwrap();
        let cost = parsed["providers"][0]["cost_per_run_usd"]
            .as_f64()
            .expect("scoped PriceBook must price mock lane");
        assert!(cost > 0.0, "expected positive cost, got {cost}");

        let err =
            build_race_with_pricing(&json!({"providers": ["mock"]}), &McpPricing::ConfigError)
                .await
                .expect_err("ConfigError must fail closed");
        assert!(err.contains("llmrace --doctor"), "{err}");
        assert!(!err.contains('/'), "must not leak filesystem paths: {err}");
    }

    #[tokio::test]
    async fn mcp_images_accept_data_uris_and_strictly_reject_filesystem_paths() {
        let png = llmrace::image::ImageAttachment::from_bytes(&[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00,
        ])
        .unwrap();
        let data_uri = png.to_data_uri();
        let b64_sentinel = png.base64().to_string();

        let text_race = build_race(&json!({
            "providers": ["mock"],
            "prompt": "Describe this image.",
            "runs": 1,
            "warmup": 0
        }))
        .await
        .unwrap();
        let text_out = text_race.run().await.unwrap();

        let img_race = build_race(&json!({
            "providers": ["mock"],
            "prompt": "Describe this image.",
            "images": [data_uri.clone()],
            "runs": 1,
            "warmup": 0
        }))
        .await
        .unwrap();
        let img_out = img_race.run().await.unwrap();

        assert_ne!(text_out.request_sha256, img_out.request_sha256);
        assert!(!img_out.json().contains(&b64_sentinel));
        assert!(!img_out.markdown().contains(&b64_sentinel));

        // Reject file paths, remote URLs, and secret sentinels without echoing them!
        let sentinel_path = "/etc/llmrace-sentinel-host-path.png";
        let path_err = build_race(&json!({
            "providers": ["mock"],
            "images": [sentinel_path]
        }))
        .await
        .err()
        .unwrap();
        assert!(
            path_err.contains("filesystem paths and remote URLs are not permitted over MCP"),
            "{path_err}"
        );
        assert!(
            !path_err.contains(sentinel_path),
            "must not echo rejected input: {path_err}"
        );

        // Reject images + preset / workload
        assert!(build_race(&json!({
            "providers": ["mock"],
            "images": [data_uri.clone()],
            "preset": "coding"
        }))
        .await
        .is_err());

        // Reject > 8 images
        let nine: Vec<String> = (0..9).map(|_| data_uri.clone()).collect();
        assert!(build_race(&json!({
            "providers": ["mock"],
            "images": nine
        }))
        .await
        .is_err());

        // Reject workload JSONL on disk that tries to use relative image file paths over MCP
        let dir = std::env::temp_dir().join(format!("llmrace-mcp-vision-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("local.png"), [0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
        let wl_file = dir.join("wl.jsonl");
        std::fs::write(
            &wl_file,
            r#"{"id":"p1","prompt":"Describe","images":["local.png"]}"#,
        )
        .unwrap();
        let wl_err = build_race(&json!({
            "providers": ["mock"],
            "workload": wl_file.to_str().unwrap()
        }))
        .await
        .err()
        .unwrap();
        assert!(
            wl_err.contains("relative image file paths require loading a workload file from disk"),
            "{wl_err}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
