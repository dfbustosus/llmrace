//! Thin HTTP-to-domain route handlers for `llmrace --ui`.

use super::http::{self, HttpRequest, HttpResponse};
use super::runner::{RaceLaunch, RaceRunner, StreamAttachment, UiEvent};
use super::{generate_random_hex, SessionToken};
use llmrace::bench::WarmupMode;
use llmrace::config::Config;
use llmrace::gates::SloPolicy;
use llmrace::history::HistoryRecord;
use llmrace::judge::{parse_judge_spec, validate_rubric, JudgeConfig};
use llmrace::provider::{PromptCache, ProviderSpec, ReasoningEffort, Sampling, Wire};
use llmrace::race::{Race, DEFAULT_PROMPT};
use llmrace::score::Weights;
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWrite;
use tokio::sync::{broadcast, watch, Semaphore};

/// Maximum providers in one Studio race request.
const MAX_PROVIDERS: usize = 16;
/// Maximum measured rounds per lane in Studio.
const MAX_RUNS: usize = 50;
/// Maximum warmup rounds per lane in Studio.
const MAX_WARMUP: usize = 10;
/// Maximum concurrent requests per lane in Studio.
const MAX_CONCURRENCY: usize = 16;
/// Maximum output tokens per request in Studio.
const MAX_OUTPUT_TOKENS: u64 = 8192;
/// Maximum thinking budget tokens in Studio (prevents surprise reasoning spend).
const MAX_THINKING_BUDGET: u64 = 8192;
/// Minimum per-request timeout in seconds.
const MIN_TIMEOUT_SECS: u64 = 5;
/// Maximum per-request timeout in seconds.
const MAX_TIMEOUT_SECS: u64 = 300;
/// Maximum retries per round in Studio.
const MAX_RETRIES: usize = 3;
/// Combined outbound request budget: `providers * (warmup + runs) * concurrency`.
const MAX_TOTAL_CALLS: usize = 512;
/// Maximum judge grading calls per Studio race (matches MCP DoS cap).
const MAX_JUDGE_CALLS: usize = 256;
/// Judge concurrency cap in Studio (matches MCP).
const STUDIO_JUDGE_CONCURRENCY: usize = 4;
/// Judge per-call timeout cap in Studio (matches MCP).
const STUDIO_JUDGE_TIMEOUT_SECS: u64 = 60;
/// Maximum prompt bytes accepted via Studio JSON.
const MAX_PROMPT_BYTES: usize = 64 * 1024;
/// Maximum system prompt bytes accepted via Studio JSON.
const MAX_SYSTEM_BYTES: usize = 32 * 1024;
/// Maximum model identifier length.
const MAX_MODEL_LEN: usize = 256;
/// Maximum provider identifier length.
const MAX_PROVIDER_ID_LEN: usize = 64;
/// Maximum JSONL history file size read by `GET /api/history` (16 MiB).
const MAX_HISTORY_FILE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum records fed into recommendation aggregation.
const MAX_HISTORY_ANALYSIS_RECORDS: usize = 5000;
/// Maximum records returned to the browser for charting.
const MAX_HISTORY_RESPONSE_RECORDS: usize = 500;
/// Timeout for each concurrent local-daemon loopback TCP probe.
const LOCAL_PROBE_TIMEOUT: Duration = Duration::from_millis(200);

const STUDIO_INDEX_HTML: &str = include_str!("assets/index.html");
const STUDIO_APP_JS: &str = include_str!("assets/app.js");
const STUDIO_APP_CSS: &str = include_str!("assets/app.css");
const STUDIO_FAVICON_SVG: &str = include_str!("assets/favicon.svg");

/// Shared immutable/synchronized context owned by the Studio server.
pub(crate) struct StudioContext {
    pub(crate) token: SessionToken,
    pub(crate) storage: String,
    pub(crate) config: Option<Config>,
    pub(crate) config_warning: Option<String>,
    pub(crate) runner: RaceRunner,
    pub(crate) sse_slots: Arc<Semaphore>,
    pub(crate) shutdown_rx: watch::Receiver<bool>,
}

/// Dispatches a validated HTTP request (writes either a normal response or SSE stream).
pub(crate) async fn dispatch<W: AsyncWrite + Unpin>(
    req: HttpRequest,
    ctx: &Arc<StudioContext>,
    writer: &mut W,
) -> std::io::Result<()> {
    // Handle SSE stream directly because it writes incremental frames.
    if let Some(race_id) = parse_race_subpath(&req.path, "/stream") {
        if req.method != "GET" {
            let resp = HttpResponse::error(405, "method not allowed");
            return http::write_response(writer, &resp).await;
        }
        return handle_race_stream(race_id, ctx, writer).await;
    }

    let resp = route_response(req, ctx).await;
    http::write_response(writer, &resp).await
}

async fn route_response(req: HttpRequest, ctx: &Arc<StudioContext>) -> HttpResponse {
    if req.path == "/" || req.path == "/index.html" {
        if req.method != "GET" {
            return HttpResponse::error(405, "method not allowed");
        }
        return handle_index(ctx);
    }

    if req.path == "/app.js" {
        if req.method != "GET" {
            return HttpResponse::error(405, "method not allowed");
        }
        return HttpResponse::static_asset("text/javascript; charset=utf-8", STUDIO_APP_JS);
    }

    if req.path == "/app.css" {
        if req.method != "GET" {
            return HttpResponse::error(405, "method not allowed");
        }
        return HttpResponse::static_asset("text/css; charset=utf-8", STUDIO_APP_CSS);
    }

    if req.path == "/favicon.svg" {
        if req.method != "GET" {
            return HttpResponse::error(405, "method not allowed");
        }
        return HttpResponse::static_svg_icon(STUDIO_FAVICON_SVG);
    }

    if req.path == "/favicon.ico" {
        if req.method != "GET" {
            return HttpResponse::error(405, "method not allowed");
        }
        return HttpResponse::no_content();
    }

    if req.path == "/api/meta" {
        if req.method != "GET" {
            return HttpResponse::error(405, "method not allowed");
        }
        return handle_meta(ctx).await;
    }

    if req.path == "/api/races" {
        if req.method != "POST" {
            return HttpResponse::error(405, "method not allowed");
        }
        return handle_start_race(&req.body, ctx);
    }

    if req.path == "/api/history" {
        if req.method != "GET" {
            return HttpResponse::error(405, "method not allowed");
        }
        return handle_history(ctx).await;
    }

    if req.path == "/api/export/card" {
        if req.method != "POST" {
            return HttpResponse::error(405, "method not allowed");
        }
        return handle_export_card(&req.body, ctx);
    }

    if let Some(race_id) = parse_race_subpath(&req.path, "/cancel") {
        if req.method != "POST" {
            return HttpResponse::error(405, "method not allowed");
        }
        return handle_cancel_race(race_id, ctx);
    }

    if let Some(race_id) = parse_race_id_only(&req.path) {
        if req.method != "GET" {
            return HttpResponse::error(405, "method not allowed");
        }
        return handle_get_race(race_id, ctx);
    }

    HttpResponse::error(404, "not found")
}

fn parse_race_subpath<'a>(path: &'a str, suffix: &str) -> Option<&'a str> {
    let rest = path.strip_prefix("/api/races/")?;
    let id = rest.strip_suffix(suffix)?;
    if id.contains('/') {
        return None;
    }
    Some(id)
}

fn parse_race_id_only(path: &str) -> Option<&str> {
    let id = path.strip_prefix("/api/races/")?;
    if id.is_empty() || id.contains('/') {
        return None;
    }
    Some(id)
}

fn handle_index(ctx: &StudioContext) -> HttpResponse {
    let html = STUDIO_INDEX_HTML.replace("{{CSRF_TOKEN}}", ctx.token.as_str());
    HttpResponse::html(html)
}

async fn handle_meta(ctx: &StudioContext) -> HttpResponse {
    let registry = ProviderSpec::registry();
    let local_status = probe_local_daemons(&registry).await;

    let mut providers: Vec<serde_json::Value> = registry
        .iter()
        .map(|spec| {
            let is_local = spec.api_key_env.is_none() && *spec.id != *"mock";
            let local_running = if is_local {
                endpoint_loopback_key(&spec.endpoint)
                    .and_then(|key| local_status.get(&key).copied())
                    .unwrap_or(false)
            } else {
                false
            };
            let available = if *spec.id == *"mock" {
                true
            } else if is_local {
                local_running
            } else {
                spec.is_available()
            };
            serde_json::json!({
                "id": spec.id.as_ref(),
                "display_name": spec.display_name.as_ref(),
                "default_model": spec.default_model.as_ref(),
                "wire": wire_name(spec.wire),
                "available": available,
                "opt_in": spec.opt_in,
                "experimental": spec.experimental,
                "custom": false,
                "local": is_local,
                "local_running": local_running,
                "api_key_env": spec.api_key_env.as_deref(),
            })
        })
        .collect();

    // Project custom `[providers.<name>]` from startup-discovered `llmrace.toml`
    // into a strict allowlisted DTO — never exposing static headers or raw URLs.
    if let Some(cfg) = &ctx.config {
        let mut custom_names: Vec<&String> = cfg.providers.keys().collect();
        custom_names.sort();
        for name in custom_names {
            if let Ok(Some(spec)) = cfg.provider_spec(name) {
                providers.push(serde_json::json!({
                    "id": spec.id.as_ref(),
                    "display_name": spec.display_name.as_ref(),
                    "default_model": spec.default_model.as_ref(),
                    "wire": wire_name(spec.wire),
                    "available": spec.is_available(),
                    "opt_in": true,
                    "experimental": false,
                    "custom": true,
                    "local": false,
                    "local_running": false,
                    "api_key_env": spec.api_key_env.as_deref(),
                }));
            }
        }
    }

    let presets: Vec<serde_json::Value> = llmrace::presets::list()
        .iter()
        .map(|p| {
            serde_json::json!({
                "id": p.id,
                "version": p.version,
                "prompt_count": p.prompt_count,
                "description": p.description,
            })
        })
        .collect();

    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let hardware = format!(
        "{} {} · {} cores",
        std::env::consts::OS,
        std::env::consts::ARCH,
        cpus
    );

    HttpResponse::json(
        200,
        &serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "hardware": hardware,
            "storage": ctx.storage,
            "default_prompt": DEFAULT_PROMPT,
            "providers": providers,
            "presets": presets,
            "config_warning": ctx.config_warning,
            "limits": {
                "max_providers": MAX_PROVIDERS,
                "max_runs": MAX_RUNS,
                "max_warmup": MAX_WARMUP,
                "max_concurrency": MAX_CONCURRENCY,
                "max_tokens": MAX_OUTPUT_TOKENS,
                "max_thinking_budget": MAX_THINKING_BUDGET,
                "max_total_calls": MAX_TOTAL_CALLS,
            },
        }),
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LaneInput {
    provider: String,
    #[serde(default)]
    model: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StartRaceRequest {
    providers: Vec<LaneInput>,
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    system: Option<String>,
    #[serde(default = "default_runs")]
    runs: usize,
    #[serde(default = "default_warmup")]
    warmup: usize,
    #[serde(default)]
    warmup_mode: Option<String>,
    #[serde(default = "default_concurrency")]
    concurrency: usize,
    #[serde(default = "default_max_tokens")]
    max_tokens: u64,
    #[serde(default = "default_timeout_secs")]
    timeout_secs: u64,
    #[serde(default)]
    retries: usize,
    #[serde(default)]
    reproducible: bool,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default)]
    thinking_budget: Option<u64>,
    #[serde(default)]
    prompt_cache: Option<String>,
    #[serde(default)]
    slo: Option<SloPolicy>,
    #[serde(default)]
    judge: Option<String>,
    #[serde(default)]
    rubric: Option<String>,
    #[serde(default)]
    record: bool,
}

fn default_runs() -> usize {
    3
}
fn default_warmup() -> usize {
    1
}
fn default_concurrency() -> usize {
    1
}
fn default_max_tokens() -> u64 {
    256
}
fn default_timeout_secs() -> u64 {
    120
}

fn handle_start_race(body: &[u8], ctx: &StudioContext) -> HttpResponse {
    let req: StartRaceRequest = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => return HttpResponse::error(400, format!("invalid race request JSON: {e}")),
    };

    match validate_and_build_launch(req, ctx) {
        Ok(launch) => {
            let lanes_meta: Vec<serde_json::Value> = launch
                .lanes
                .iter()
                .map(|(p, m)| serde_json::json!({ "provider": p, "model": m }))
                .collect();
            match ctx.runner.start(launch, ctx.shutdown_rx.clone()) {
                Ok(id) => HttpResponse::json(
                    202,
                    &serde_json::json!({
                        "id": id,
                        "status": "running",
                        "lanes": lanes_meta,
                    }),
                ),
                Err((status, msg)) => HttpResponse::error(status, msg),
            }
        }
        Err((status, msg)) => HttpResponse::error(status, msg),
    }
}

fn validate_budget(req: &StartRaceRequest) -> Result<usize, (u16, String)> {
    if req.providers.is_empty() || req.providers.len() > MAX_PROVIDERS {
        return Err((
            400,
            format!("providers count must be within 1..={MAX_PROVIDERS}"),
        ));
    }
    if req.runs == 0 || req.runs > MAX_RUNS {
        return Err((400, format!("runs must be within 1..={MAX_RUNS}")));
    }
    if req.warmup > MAX_WARMUP {
        return Err((400, format!("warmup must be within 0..={MAX_WARMUP}")));
    }
    if req.concurrency == 0 || req.concurrency > MAX_CONCURRENCY {
        return Err((
            400,
            format!("concurrency must be within 1..={MAX_CONCURRENCY}"),
        ));
    }
    if req.max_tokens == 0 || req.max_tokens > MAX_OUTPUT_TOKENS {
        return Err((
            400,
            format!("max_tokens must be within 1..={MAX_OUTPUT_TOKENS}"),
        ));
    }
    if req.timeout_secs < MIN_TIMEOUT_SECS || req.timeout_secs > MAX_TIMEOUT_SECS {
        return Err((
            400,
            format!("timeout_secs must be within {MIN_TIMEOUT_SECS}..={MAX_TIMEOUT_SECS}"),
        ));
    }
    if req.retries > MAX_RETRIES {
        return Err((400, format!("retries must be within 0..={MAX_RETRIES}")));
    }

    let total_rounds = req
        .warmup
        .checked_add(req.runs)
        .ok_or_else(|| (400, "round count overflow".to_string()))?;
    let total_calls = req
        .providers
        .len()
        .checked_mul(total_rounds)
        .and_then(|v| v.checked_mul(req.concurrency))
        .ok_or_else(|| (400, "call budget overflow".to_string()))?;
    if total_calls > MAX_TOTAL_CALLS {
        return Err((
            400,
            format!(
                "request exceeds Studio call budget ({total_calls} > {MAX_TOTAL_CALLS}); reduce providers, rounds, or concurrency"
            ),
        ));
    }
    Ok(total_rounds)
}

struct ResolvedLanes {
    specs: Vec<ProviderSpec>,
    lane_pairs: Vec<(String, String)>,
}

fn resolve_lanes(
    inputs: &[LaneInput],
    config: Option<&Config>,
) -> Result<ResolvedLanes, (u16, String)> {
    let mut specs = Vec::with_capacity(inputs.len());
    let mut lane_pairs = Vec::with_capacity(inputs.len());
    let mut seen_lanes: BTreeSet<(String, String)> = BTreeSet::new();

    for entry in inputs {
        let prov = entry.provider.trim();
        if prov.is_empty()
            || prov.len() > MAX_PROVIDER_ID_LEN
            || prov.contains('=')
            || prov.chars().any(char::is_control)
        {
            return Err((400, "invalid provider identifier".into()));
        }
        let arg = match entry
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
        {
            Some(model) => {
                if model.len() > MAX_MODEL_LEN || model.chars().any(char::is_control) {
                    return Err((
                        400,
                        format!("invalid model name (max {MAX_MODEL_LEN} chars, no control chars)"),
                    ));
                }
                format!("{prov}={model}")
            }
            None => prov.to_string(),
        };
        let spec = crate::resolve_provider_arg(&arg, config)
            .map_err(|e| (400, llmrace::util::sanitize_control_chars(&e.to_string())))?;
        let key = (spec.id.to_string(), spec.default_model.to_string());
        if !seen_lanes.insert(key.clone()) {
            return Err((
                400,
                format!(
                    "duplicate lane '{}/{}' — give each lane a distinct model override",
                    key.0, key.1
                ),
            ));
        }
        lane_pairs.push(key);
        specs.push(spec);
    }

    crate::check_provider_credentials(&specs)
        .map_err(|e| (400, llmrace::util::sanitize_control_chars(&e.to_string())))?;
    Ok(ResolvedLanes { specs, lane_pairs })
}

fn resolve_judge(
    raw_judge: &str,
    lane_count: usize,
    runs: usize,
    concurrency: usize,
) -> Result<JudgeConfig, (u16, String)> {
    let judge_calls = lane_count.saturating_mul(runs).saturating_mul(concurrency);
    if judge_calls > MAX_JUDGE_CALLS {
        return Err((
            400,
            format!("judge workload ({judge_calls} calls) exceeds Studio cap of {MAX_JUDGE_CALLS}"),
        ));
    }
    let (prov, model_opt) = parse_judge_spec(raw_judge).map_err(|msg| (400, msg))?;
    let normalized = match model_opt {
        Some(m) => {
            if m.len() > MAX_MODEL_LEN || m.chars().any(char::is_control) {
                return Err((400, "invalid judge model name".into()));
            }
            format!("{prov}={m}")
        }
        None => prov.to_string(),
    };
    // Built-in providers only for judge (SSRF boundary matching MCP).
    let spec = ProviderSpec::parse(&normalized)
        .ok_or_else(|| (400, format!("unknown built-in judge provider '{prov}'")))?;
    let model = spec.default_model.to_string();
    let mut judge = JudgeConfig::new(spec, model);
    judge.concurrency = STUDIO_JUDGE_CONCURRENCY;
    judge.timeout_secs = STUDIO_JUDGE_TIMEOUT_SECS;
    judge
        .validate()
        .map_err(|e| (400, llmrace::util::sanitize_control_chars(&e.to_string())))?;
    judge
        .check_available()
        .map_err(|e| (400, llmrace::util::sanitize_control_chars(&e.to_string())))?;
    Ok(judge)
}

fn validate_and_build_launch(
    req: StartRaceRequest,
    ctx: &StudioContext,
) -> Result<RaceLaunch, (u16, String)> {
    let total_rounds = validate_budget(&req)?;
    let ResolvedLanes { specs, lane_pairs } = resolve_lanes(&req.providers, ctx.config.as_ref())?;

    if let Some(sys) = &req.system {
        if sys.len() > MAX_SYSTEM_BYTES || sys.contains('\0') {
            return Err((
                400,
                format!("system prompt must be <= {MAX_SYSTEM_BYTES} bytes without NUL"),
            ));
        }
    }

    let warmup_mode = match req.warmup_mode.as_deref() {
        None | Some("same-prompt") => WarmupMode::SamePrompt,
        Some("probe") => WarmupMode::ConnectionProbe,
        Some(other) => {
            return Err((
                400,
                format!("invalid warmup_mode '{other}' (expected same-prompt or probe)"),
            ))
        }
    };

    let reasoning_effort = match req.reasoning_effort.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => Some(ReasoningEffort::parse(raw).ok_or_else(|| {
            (
                400,
                format!(
                    "invalid reasoning_effort '{raw}' (expected off, minimal, low, medium, or high)"
                ),
            )
        })?),
    };

    if let Some(budget) = req.thinking_budget {
        if budget > MAX_THINKING_BUDGET {
            return Err((
                400,
                format!("thinking_budget {budget} exceeds Studio cap of {MAX_THINKING_BUDGET}"),
            ));
        }
    }

    let prompt_cache = match req.prompt_cache.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => Some(PromptCache::parse(raw).ok_or_else(|| {
            (
                400,
                format!("invalid prompt_cache '{raw}' (expected 5m or 1h)"),
            )
        })?),
    };

    let mut sampling = Sampling::default();
    if req.reproducible {
        sampling.temperature = Some(0.0);
        sampling.top_p = Some(1.0);
        sampling.seed = Some(0);
    }
    if let Some(sys) = req.system.filter(|s| !s.trim().is_empty()) {
        sampling.system = Some(sys);
    }
    sampling.reasoning_effort = reasoning_effort;
    sampling.thinking_budget = req.thinking_budget;
    sampling.prompt_cache = prompt_cache;
    let sampling = sampling
        .checked()
        .map_err(|e| (400, llmrace::util::sanitize_control_chars(&e.to_string())))?;

    let slo = req.slo.filter(|p| !p.is_empty());
    if let Some(policy) = &slo {
        policy
            .validate()
            .map_err(|e| (400, llmrace::util::sanitize_control_chars(&e.to_string())))?;
    }

    let mut race = Race::new(specs)
        .runs(req.runs)
        .warmup(req.warmup)
        .warmup_mode(warmup_mode)
        .concurrency(req.concurrency)
        .max_tokens(req.max_tokens)
        .timeout(req.timeout_secs)
        .retries(req.retries)
        .sampling(sampling.clone())
        .winner(Weights::default());

    let prompt_label: String;
    let preset_trimmed = req
        .preset
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let prompt_trimmed = req
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(preset_name) = preset_trimmed {
        if prompt_trimmed.is_some() {
            return Err((
                400,
                "preset and custom prompt are mutually exclusive".into(),
            ));
        }
        let workload = llmrace::presets::load(preset_name)
            .map_err(|e| (400, llmrace::util::sanitize_control_chars(&e.to_string())))?;
        prompt_label = format!("preset:{preset_name}");
        race = race.workload(workload);
    } else {
        let prompt_text = prompt_trimmed.unwrap_or(DEFAULT_PROMPT);
        if prompt_text.len() > MAX_PROMPT_BYTES || prompt_text.contains('\0') {
            return Err((
                400,
                format!("prompt must be <= {MAX_PROMPT_BYTES} bytes without NUL"),
            ));
        }
        prompt_label = prompt_text.to_string();
        race = race.prompt(prompt_text);
    }

    let has_judge = if let Some(raw_judge) = req
        .judge
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let judge = resolve_judge(raw_judge, lane_pairs.len(), req.runs, req.concurrency)?;
        race = race.judge_config(judge);
        true
    } else {
        false
    };

    if let Some(rubric) = req
        .rubric
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !has_judge {
            return Err((400, "rubric requires judge to be set".into()));
        }
        validate_rubric(rubric)
            .map_err(|e| (400, llmrace::util::sanitize_control_chars(&e.to_string())))?;
        race = race.rubric(rubric);
    }

    let id = generate_random_hex::<12>()
        .map_err(|e| (500, format!("failed generating race id: {e}")))?;

    Ok(RaceLaunch {
        id,
        race,
        lanes: lane_pairs,
        expected_rounds: total_rounds,
        prompt_label,
        max_tokens: req.max_tokens,
        sampling,
        slo,
        has_judge,
        record: req.record,
        storage: ctx.storage.clone(),
    })
}

async fn handle_race_stream<W: AsyncWrite + Unpin>(
    race_id: &str,
    ctx: &Arc<StudioContext>,
    writer: &mut W,
) -> std::io::Result<()> {
    if !http::is_valid_id(race_id) {
        let resp = HttpResponse::error(400, "invalid race id");
        return http::write_response(writer, &resp).await;
    }

    let Ok(_sse_permit) = Arc::clone(&ctx.sse_slots).try_acquire_owned() else {
        let resp = HttpResponse::error(429, "too many active SSE streams");
        return http::write_response(writer, &resp).await;
    };

    let attachment = ctx.runner.subscribe(race_id);
    match attachment {
        StreamAttachment::NotFound => {
            let resp = HttpResponse::error(404, "race not found");
            http::write_response(writer, &resp).await
        }
        StreamAttachment::Completed(snapshot) => {
            http::write_sse_headers(writer).await?;
            http::write_sse_event(writer, "complete", &snapshot.to_envelope_value()).await
        }
        StreamAttachment::Terminated { status, message } => {
            http::write_sse_headers(writer).await?;
            let event_name = if status == "cancelled" {
                "cancelled"
            } else {
                "error"
            };
            http::write_sse_event(
                writer,
                event_name,
                &serde_json::json!({ "id": race_id, "message": message }),
            )
            .await
        }
        StreamAttachment::Live {
            lanes,
            phase,
            mut rx,
        } => {
            http::write_sse_headers(writer).await?;
            http::write_sse_event(
                writer,
                "snapshot",
                &serde_json::json!({
                    "id": race_id,
                    "phase": phase,
                    "lanes": lanes,
                }),
            )
            .await?;

            let mut shutdown = ctx.shutdown_rx.clone();
            let mut heartbeat = tokio::time::interval(http::SSE_HEARTBEAT_INTERVAL);
            heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // Skip immediate first tick.
            heartbeat.tick().await;

            loop {
                tokio::select! {
                    biased;
                    _ = super::wait_shutdown(&mut shutdown) => {
                        break;
                    }
                    msg = rx.recv() => {
                        match msg {
                            Ok(UiEvent::Update(val)) => {
                                if http::write_sse_event(writer, "update", &val).await.is_err() {
                                    break;
                                }
                            }
                            Ok(UiEvent::Phase(phase)) => {
                                if http::write_sse_event(
                                    writer,
                                    "phase",
                                    &serde_json::json!({ "id": race_id, "phase": phase }),
                                ).await.is_err() {
                                    break;
                                }
                            }
                            Ok(UiEvent::Complete(snapshot)) => {
                                let _ = http::write_sse_event(
                                    writer,
                                    "complete",
                                    &snapshot.to_envelope_value(),
                                ).await;
                                break;
                            }
                            Ok(UiEvent::Cancelled { id }) => {
                                let _ = http::write_sse_event(
                                    writer,
                                    "cancelled",
                                    &serde_json::json!({ "id": id, "message": "race cancelled" }),
                                ).await;
                                break;
                            }
                            Ok(UiEvent::Error { id, message }) => {
                                let _ = http::write_sse_event(
                                    writer,
                                    "error",
                                    &serde_json::json!({ "id": id, "message": message }),
                                ).await;
                                break;
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => {
                                if let Some((cur_phase, cur_lanes)) = ctx.runner.current_live_lanes(race_id) {
                                    if http::write_sse_event(
                                        writer,
                                        "snapshot",
                                        &serde_json::json!({
                                            "id": race_id,
                                            "phase": cur_phase,
                                            "lanes": cur_lanes,
                                        }),
                                    ).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            Err(broadcast::error::RecvError::Closed) => {
                                // Channel closed right as race finalized; flush terminal state if present.
                                if let Some(snap) = ctx.runner.get_completed(race_id) {
                                    let _ = http::write_sse_event(
                                        writer,
                                        "complete",
                                        &snap.to_envelope_value(),
                                    )
                                    .await;
                                } else if let Some((status, message)) =
                                    ctx.runner.get_terminated(race_id)
                                {
                                    let event_name = if status == "cancelled" {
                                        "cancelled"
                                    } else {
                                        "error"
                                    };
                                    let _ = http::write_sse_event(
                                        writer,
                                        event_name,
                                        &serde_json::json!({ "id": race_id, "message": message }),
                                    )
                                    .await;
                                }
                                break;
                            }
                        }
                    }
                    _ = heartbeat.tick() => {
                        if http::write_sse_heartbeat(writer).await.is_err() {
                            break;
                        }
                    }
                }
            }
            Ok(())
        }
    }
}

fn handle_cancel_race(race_id: &str, ctx: &StudioContext) -> HttpResponse {
    if !http::is_valid_id(race_id) {
        return HttpResponse::error(400, "invalid race id");
    }
    let cancelled = ctx.runner.cancel(race_id);
    HttpResponse::json(
        200,
        &serde_json::json!({
            "id": race_id,
            "cancelled": cancelled,
        }),
    )
}

fn handle_get_race(race_id: &str, ctx: &StudioContext) -> HttpResponse {
    if !http::is_valid_id(race_id) {
        return HttpResponse::error(400, "invalid race id");
    }
    match ctx.runner.get_completed(race_id) {
        Some(snap) => {
            let body = serde_json::to_string(&snap.to_envelope_value())
                .unwrap_or_else(|_| "{}".to_string());
            HttpResponse::json_raw(200, body)
        }
        None => HttpResponse::error(404, "race not found"),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WeightsInput {
    #[serde(default)]
    ttfb: f64,
    #[serde(default)]
    tps: f64,
    #[serde(default)]
    p95: f64,
    #[serde(default)]
    cost: f64,
    #[serde(default)]
    task: f64,
    #[serde(default)]
    cost_per_pass: f64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportCardRequest {
    race_id: String,
    #[serde(default)]
    weights: Option<WeightsInput>,
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    monthly_requests: Option<u64>,
}

fn handle_export_card(body: &[u8], ctx: &StudioContext) -> HttpResponse {
    let req: ExportCardRequest = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => return HttpResponse::error(400, format!("invalid export request: {e}")),
    };
    if !http::is_valid_id(&req.race_id) {
        return HttpResponse::error(400, "invalid race_id");
    }
    let clean_tag = match req.tag.as_deref() {
        Some(raw) if !raw.trim().is_empty() => match llmrace::report::normalize_tag(raw) {
            Ok(t) => Some(t),
            Err(msg) => return HttpResponse::error(400, format!("invalid tag: {msg}")),
        },
        _ => None,
    };
    if let Some(vol) = req.monthly_requests {
        if vol == 0 || vol > llmrace::report::MAX_MONTHLY_REQUESTS {
            return HttpResponse::error(
                400,
                format!(
                    "monthly_requests must be within 1..={}",
                    llmrace::report::MAX_MONTHLY_REQUESTS
                ),
            );
        }
    }
    let weights = match req.weights {
        Some(w) => {
            let vals = [w.ttfb, w.tps, w.p95, w.cost, w.task, w.cost_per_pass];
            if vals.iter().any(|v| !v.is_finite() || *v < 0.0) {
                return HttpResponse::error(400, "weights must be finite non-negative numbers");
            }
            let sum: f64 = vals.iter().sum();
            if !sum.is_finite() || sum <= 0.0 {
                return HttpResponse::error(400, "at least one weight must be positive");
            }
            Weights {
                ttfb: w.ttfb,
                tps: w.tps,
                p95: w.p95,
                cost: w.cost,
                task: w.task,
                cost_per_pass: w.cost_per_pass,
            }
        }
        None => Weights::default(),
    };
    let Some(snap) = ctx.runner.get_completed(&req.race_id) else {
        return HttpResponse::error(404, "race not found");
    };
    let svg = snap.render_svg_card(&weights, clean_tag.as_deref(), req.monthly_requests);
    HttpResponse::svg_attachment(svg, &format!("llmrace-{}.svg", req.race_id))
}

async fn handle_history(ctx: &StudioContext) -> HttpResponse {
    let storage = ctx.storage.clone();
    let res = tokio::task::spawn_blocking(move || load_bounded_history(&storage)).await;
    match res {
        Ok(Ok((total_count, records))) => {
            let analysis_slice = if records.len() > MAX_HISTORY_ANALYSIS_RECORDS {
                &records[records.len() - MAX_HISTORY_ANALYSIS_RECORDS..]
            } else {
                &records[..]
            };
            let profiles = llmrace::recommend::build_profiles(analysis_slice);
            let litellm_yaml = llmrace::recommend::render_litellm_config(&profiles);
            let response_records = if records.len() > MAX_HISTORY_RESPONSE_RECORDS {
                &records[records.len() - MAX_HISTORY_RESPONSE_RECORDS..]
            } else {
                &records[..]
            };
            let profiles_json: Vec<serde_json::Value> = profiles
                .iter()
                .map(|p| {
                    serde_json::json!({
                        "provider": p.name,
                        "model": p.current_model,
                        "races": p.races,
                        "median_latency_ms": p.median_latency_ms,
                        "median_ttfb_ms": p.median_ttfb_ms,
                        "median_tokens_per_sec": p.median_tokens_per_sec,
                        "median_goodput": p.median_goodput,
                        "latency_cv": p.latency_cv,
                        "cost_per_run_usd": p.cost_per_run_usd,
                        "median_failure_rate": p.median_failure_rate,
                        "median_task_pass": p.median_task_pass,
                    })
                })
                .collect();
            HttpResponse::json(
                200,
                &serde_json::json!({
                    "storage": ctx.storage,
                    "total_count": total_count,
                    "records": response_records,
                    "profiles": profiles_json,
                    "litellm_yaml": litellm_yaml,
                }),
            )
        }
        Ok(Err(e)) => HttpResponse::error(500, llmrace::util::sanitize_control_chars(&e)),
        Err(e) => HttpResponse::error(500, format!("history reader failed: {e}")),
    }
}

fn load_bounded_history(storage: &str) -> Result<(usize, Vec<HistoryRecord>), String> {
    match storage {
        "jsonl" => {
            let path = llmrace::history::history_path();
            let raw = match llmrace::util::read_regular_file_bounded(
                &path,
                MAX_HISTORY_FILE_BYTES,
                "history file",
            ) {
                Ok(text) => text,
                Err(llmrace::error::Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Ok((0, Vec::new()));
                }
                Err(e) => return Err(e.to_string()),
            };
            let records: Vec<HistoryRecord> = raw
                .lines()
                .filter_map(|line| serde_json::from_str::<HistoryRecord>(line).ok())
                .collect();
            let total = records.len();
            Ok((total, records))
        }
        #[cfg(feature = "sqlite")]
        "sqlite" => {
            let path = llmrace::history::sqlite_history_path();
            llmrace::sqlite::load_recent_readonly(&path, MAX_HISTORY_ANALYSIS_RECORDS)
                .map_err(|e| e.to_string())
        }
        #[cfg(not(feature = "sqlite"))]
        "sqlite" => Err("sqlite backend requires rebuilding with --features sqlite".into()),
        other => Err(format!(
            "unknown storage backend '{other}' (expected jsonl or sqlite)"
        )),
    }
}

fn wire_name(wire: Wire) -> &'static str {
    match wire {
        Wire::OpenAiCompat => "openai-chat",
        Wire::OpenAiResponses => "openai-responses",
        Wire::Anthropic => "anthropic",
        Wire::Gemini => "gemini",
        Wire::Cohere => "cohere",
        Wire::Bedrock => "bedrock",
        Wire::Vertex => "vertex",
        Wire::Ollama => "ollama",
        Wire::Mock => "mock",
    }
}

/// Extracts `(host, port)` strictly for loopback endpoints (never triggers external DNS/SSRF).
fn endpoint_loopback_key(endpoint: &str) -> Option<(String, u16)> {
    let url = reqwest::Url::parse(endpoint).ok()?;
    let host = url.host_str()?;
    let port = url.port_or_known_default()?;
    let is_loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if !is_loopback {
        return None;
    }
    Some((host.to_ascii_lowercase(), port))
}

/// Concurrently probes unique loopback `(host, port)` endpoints from `ProviderSpec::registry()`.
async fn probe_local_daemons(registry: &[ProviderSpec]) -> HashMap<(String, u16), bool> {
    let mut unique: BTreeSet<(String, u16)> = BTreeSet::new();
    for spec in registry {
        if spec.api_key_env.is_none() && *spec.id != *"mock" {
            if let Some(key) = endpoint_loopback_key(&spec.endpoint) {
                unique.insert(key);
            }
        }
    }

    let mut set = tokio::task::JoinSet::new();
    for (host, port) in unique {
        set.spawn(async move {
            let listening = probe_loopback_port(&host, port).await;
            ((host, port), listening)
        });
    }

    let mut results = HashMap::new();
    while let Some(res) = set.join_next().await {
        if let Ok((key, listening)) = res {
            results.insert(key, listening);
        }
    }
    results
}

async fn probe_loopback_port(host: &str, port: u16) -> bool {
    let addrs: Vec<SocketAddr> = if host == "localhost" {
        vec![
            SocketAddr::from(([127, 0, 0, 1], port)),
            SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], port)),
        ]
    } else if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        if !ip.is_loopback() {
            return false;
        }
        vec![SocketAddr::new(ip, port)]
    } else {
        return false;
    };

    for addr in addrs {
        if tokio::time::timeout(LOCAL_PROBE_TIMEOUT, tokio::net::TcpStream::connect(addr))
            .await
            .is_ok_and(|r| r.is_ok())
        {
            return true;
        }
    }
    false
}
