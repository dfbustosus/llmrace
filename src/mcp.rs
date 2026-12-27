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

mod args;
mod schema;

use args::*;
use schema::*;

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
mod tests;
