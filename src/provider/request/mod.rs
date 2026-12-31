//! Request building and dispatch: turns a [`CompletionRequest`] into a
//! wire-specific HTTP call and hands back the decoded event stream.

mod body;
mod models;

use super::spec::{
    self, AuthKind, ProviderSpec, Wire, MAX_HEADER_VALUE_BYTES, MAX_TOTAL_CUSTOM_HEADER_BYTES,
};
use super::stream::{BedrockStream, EventStream, MockStream, SseStream};
use crate::error::{Error, Result};
use body::{build_body, is_adaptive_claude, requires_completion_tokens};
use std::time::Duration;

pub use models::list_models;

const MAX_RESPONSE_SCHEMA_BYTES: usize = 256 * 1024;
const MAX_RETRY_AFTER_SECS: u64 = 30;
const MAX_RETRY_AFTER_SECS_F64: f64 = 30.0;
const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;
const ANTHROPIC_EXTENDED_CACHE_BETA: &str = "extended-cache-ttl-2025-04-11";

/// Response-format enforcement requested for the race.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonOutput {
    /// Any valid JSON value (`json_object`, `responseMimeType`, or Ollama's
    /// `format: "json"`).
    Object,
    /// A JSON Schema the answer must follow (`json_schema` strict on
    /// OpenAI wires, `output_config.format` on Anthropic, `response_format`
    /// with `json_object` + `schema` on Cohere, `format: <schema>` on
    /// native Ollama, and `responseSchema` on Gemini/Vertex wires).
    Schema(serde_json::Value),
}

/// Reasoning effort level for models that support configurable thinking.
///
/// Leaving [`Sampling::reasoning_effort`] unset (`None`) omits reasoning
/// controls so the provider default applies. Setting `Some(Self::Off)`
/// explicitly disables reasoning where supported, which is distinct from
/// omitting the control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReasoningEffort {
    /// Explicitly disable reasoning / thinking (`"off"`).
    Off,
    /// Minimal reasoning effort (`"minimal"`).
    Minimal,
    /// Low reasoning effort (`"low"`).
    Low,
    /// Medium reasoning effort (`"medium"`).
    Medium,
    /// High reasoning effort (`"high"`).
    High,
}

impl ReasoningEffort {
    /// Canonical lowercase wire and report name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// Parses a reasoning effort level (`off`, `minimal`, `low`, `medium`,
    /// `high`) ASCII case-insensitively.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("off") {
            Some(Self::Off)
        } else if s.eq_ignore_ascii_case("minimal") {
            Some(Self::Minimal)
        } else if s.eq_ignore_ascii_case("low") {
            Some(Self::Low)
        } else if s.eq_ignore_ascii_case("medium") {
            Some(Self::Medium)
        } else if s.eq_ignore_ascii_case("high") {
            Some(Self::High)
        } else {
            None
        }
    }

    /// `true` when this effort level contradicts `budget` — disabling
    /// reasoning (`Off`) with a positive token budget, or enabling reasoning
    /// (`Minimal`..=`High`) with a zero token budget.
    #[must_use]
    pub const fn conflicts_with_budget(self, budget: u64) -> bool {
        (matches!(self, Self::Off) && budget > 0) || (!matches!(self, Self::Off) && budget == 0)
    }
}

impl std::fmt::Display for ReasoningEffort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for ReasoningEffort {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Self::parse(s).ok_or_else(|| {
            format!(
                "invalid reasoning effort '{s}': expected one of off, minimal, low, medium, high"
            )
        })
    }
}

/// Prompt-caching breakpoint mode requested for the race.
///
/// Leaving [`Sampling::prompt_cache`] unset (`None`) omits cache breakpoints
/// and cache routing keys so default runs match earlier versions. Setting
/// `Some(Self::Ephemeral5m)` or `Some(Self::Ephemeral1h)` attaches native
/// cache controls where supported: Anthropic `cache_control` blocks (plus
/// the `extended-cache-ttl-2025-04-11` beta header for `1h`), Bedrock
/// Converse `cachePoint` blocks (with `ttl: "1h"` on Claude models), and
/// OpenAI deterministic `prompt_cache_key` routing hashes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PromptCache {
    /// Ephemeral 5-minute TTL prompt cache (`"5m"`).
    Ephemeral5m,
    /// Extended 1-hour TTL prompt cache (`"1h"`).
    Ephemeral1h,
}

impl PromptCache {
    /// Canonical lowercase wire and report name (`"5m"` or `"1h"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ephemeral5m => "5m",
            Self::Ephemeral1h => "1h",
        }
    }

    /// Parses a prompt-cache mode (`5m`, `1h`) ASCII case-insensitively.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("5m") {
            Some(Self::Ephemeral5m)
        } else if s.eq_ignore_ascii_case("1h") {
            Some(Self::Ephemeral1h)
        } else {
            None
        }
    }
}

impl std::fmt::Display for PromptCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for PromptCache {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        Self::parse(s)
            .ok_or_else(|| format!("invalid prompt cache mode '{s}': expected one of 5m, 1h"))
    }
}

/// Optional sampling controls shared by every wire.
///
/// Unset fields are omitted from the request, so a race that does not pass
/// them measures the provider default — the same request earlier versions
/// sent. Set fields are encoded per wire (`top_p` vs Cohere's `p` vs native
/// Ollama's `options`, a system message vs Anthropic's `system` field vs
/// Gemini's `systemInstruction`, and per-wire reasoning/thinking controls).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sampling {
    /// Passed through as `temperature` where the wire has one.
    pub temperature: Option<f64>,
    /// Nucleus sampling (`top_p`, or Cohere's `p`).
    pub top_p: Option<f64>,
    /// Deterministic seed. Sent only on wires that document one
    /// (OpenAI-compatible, Gemini/Vertex, and native Ollama's `options.seed`).
    /// Other wires ignore it instead of rejecting the request.
    pub seed: Option<u64>,
    /// System prompt, encoded in the wire's native slot.
    pub system: Option<String>,
    /// Response-format enforcement. Encoded on the OpenAI chat, OpenAI
    /// Responses, Cohere (`response_format` with `json_object` + optional
    /// `schema`), Gemini/Vertex, native Ollama (`format: "json"` or
    /// `format: <schema>`), and Anthropic (`output_config.format` for
    /// schemas; Anthropic has no schema-less `json_object` mode) wires;
    /// Bedrock and Mock ignore it.
    pub json_output: Option<JsonOutput>,
    /// Reasoning effort level (`off`, `minimal`, `low`, `medium`, `high`).
    /// Encoded natively on OpenAI Chat, OpenAI Responses, Anthropic, Gemini,
    /// Vertex, Bedrock (Claude), and native Ollama; ignored by Cohere and Mock.
    pub reasoning_effort: Option<ReasoningEffort>,
    /// Explicit thinking token budget (`0` disables thinking where supported).
    /// Encoded natively on Anthropic, Bedrock (Claude), Gemini, and Vertex;
    /// mapped to disable (`0`) or boolean enable on Ollama, and disable (`0`)
    /// on OpenAI wires.
    pub thinking_budget: Option<u64>,
    /// Native prompt-caching breakpoint mode (`5m` or `1h`). Encoded on
    /// Anthropic (`cache_control` plus the `anthropic-beta` header for `1h`),
    /// Bedrock Converse (`cachePoint`), and OpenAI (`prompt_cache_key`);
    /// ignored by Gemini, Vertex, Cohere, Ollama, and Mock.
    pub prompt_cache: Option<PromptCache>,
}

impl Sampling {
    /// Upper bound accepted for [`Self::thinking_budget`].
    pub const MAX_THINKING_BUDGET: u64 = 1_000_000;

    /// `true` when every control is unset or the system prompt is blank.
    #[must_use]
    pub fn is_unset(&self) -> bool {
        self.temperature.is_none()
            && self.top_p.is_none()
            && self.seed.is_none()
            && self.system.as_deref().is_none_or(str::is_empty)
            && self.json_output.is_none()
            && self.reasoning_effort.is_none()
            && self.thinking_budget.is_none()
            && self.prompt_cache.is_none()
    }

    /// Rejects values no major provider will accept.
    ///
    /// Temperature uses the OpenAI/Gemini range `0.0..=2.0`. Anthropic's
    /// tighter `0..=1` is left to the provider, which answers HTTP 400
    /// with its own message. `top_p` is `0.0..=1.0`. `thinking_budget` is
    /// capped at [`Self::MAX_THINKING_BUDGET`] and must not contradict
    /// `reasoning_effort`.
    pub fn checked(self) -> std::result::Result<Self, String> {
        if let Some(t) = self.temperature {
            if !t.is_finite() || !(0.0..=2.0).contains(&t) {
                return Err(format!(
                    "temperature must be within 0.0..=2.0 (Anthropic only accepts 0..=1), got {t}"
                ));
            }
        }
        if let Some(p) = self.top_p {
            if !p.is_finite() || !(0.0..=1.0).contains(&p) {
                return Err(format!("top_p must be within 0.0..=1.0, got {p}"));
            }
        }
        if let Some(sys) = &self.system {
            if sys.trim().is_empty() {
                return Err("system prompt is empty".into());
            }
            if sys.chars().count() > 100_000 {
                return Err("system prompt exceeds 100000 characters".into());
            }
        }
        if let Some(JsonOutput::Schema(schema)) = &self.json_output {
            if !schema.is_object() {
                return Err("response schema must be a JSON object".into());
            }
            if serde_json::to_vec(schema)
                .map(|b| b.len())
                .unwrap_or(usize::MAX)
                > MAX_RESPONSE_SCHEMA_BYTES
            {
                return Err(format!(
                    "response schema exceeds {MAX_RESPONSE_SCHEMA_BYTES} bytes"
                ));
            }
        }
        if let Some(budget) = self.thinking_budget {
            if budget > Self::MAX_THINKING_BUDGET {
                return Err(format!(
                    "thinking_budget exceeds maximum of {} tokens, got {budget}",
                    Self::MAX_THINKING_BUDGET
                ));
            }
        }
        if let (Some(effort), Some(budget)) = (self.reasoning_effort, self.thinking_budget) {
            if effort.conflicts_with_budget(budget) {
                return Err(format!(
                    "reasoning_effort '{effort}' conflicts with thinking_budget {budget}"
                ));
            }
        }
        Ok(self)
    }
}

/// Parameters of a single completion request.
#[derive(Debug, Clone)]
pub struct CompletionRequest<'a> {
    /// Model identifier sent to the provider.
    pub model: &'a str,
    /// User prompt.
    pub prompt: &'a str,
    /// Sampling cap passed as `max_tokens`.
    pub max_tokens: u64,
    /// Enable the tool-calling task and attach tool schemas.
    pub tools: bool,
    /// Which tool task to attach (`crate::tools::registry` name).
    pub tool_task: Option<&'a str>,
    /// Sampling controls. Use [`Sampling::default`] to omit all of them.
    pub sampling: Sampling,
    /// Conversation turns. Empty sends [`Self::prompt`] as one user turn.
    pub messages: &'a [crate::workload::WorkloadMessage],
    /// Multimodal image attachments sent on the user turn (or final user
    /// turn when [`Self::messages`] is non-empty).
    pub images: &'a [crate::image::ImageAttachment],
    /// A workload-defined tool. Wins over [`Self::tool_task`] when set.
    pub tool: Option<&'a crate::tools::ToolDefinition>,
    /// Workload-defined tool list (one or more tools). Wins over [`Self::tool`]
    /// and [`Self::tool_task`] when non-empty.
    pub tool_definitions: &'a [crate::tools::ToolDefinition],
}

/// How a built wire request authenticates.
#[derive(Clone)]
enum RequestAuth {
    /// No key required (local daemons, mock).
    None,
    /// `Authorization: Bearer <key>`.
    Bearer(String),
    /// Extra headers carrying the key (e.g. `x-api-key`, `x-goog-api-key`).
    Headers(Vec<(&'static str, String)>),
}

impl std::fmt::Debug for RequestAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RequestAuth::None => f.write_str("None"),
            RequestAuth::Bearer(_) => f.write_str("Bearer(<redacted>)"),
            RequestAuth::Headers(headers) => {
                let mut list = f.debug_list();
                for (name, _) in headers {
                    list.entry(&(name, "<redacted>"));
                }
                list.finish()
            }
        }
    }
}

/// A wire-specific request, ready to send: URL, JSON body and auth.
struct WireRequest {
    url: String,
    body: serde_json::Value,
    auth: RequestAuth,
    prompt_cache: Option<PromptCache>,
}

/// Percent-encodes a model id for use as a single URL path segment.
///
/// Unreserved characters (RFC 3986) pass through. Everything else,
/// including the `:` in Bedrock model ids, is encoded so the path cannot
/// be split by a reserved character.
fn encode_model_id(model: &str) -> String {
    let mut out = String::with_capacity(model.len());
    for b in model.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn expand_endpoint(endpoint: &str, model: &str) -> String {
    endpoint.replace("{model}", &encode_model_id(model))
}

fn is_sensitive_header(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "authorization"
            | "proxy-authorization"
            | "cookie"
            | "x-api-key"
            | "x-goog-api-key"
            | "api-key"
            | "x-amz-security-token"
    ) || [
        "auth", "key", "token", "secret", "pass", "cred", "cookie", "sig", "session",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn header_value(name: &str, value: &str) -> Result<reqwest::header::HeaderValue> {
    let mut hv = reqwest::header::HeaderValue::from_str(value)
        .map_err(|_| Error::Config(format!("invalid header value for {name}")))?;
    if is_sensitive_header(name) {
        hv.set_sensitive(true);
    }
    Ok(hv)
}

fn check_wire_header_collision(
    spec: &ProviderSpec,
    header_name: &reqwest::header::HeaderName,
) -> Result<()> {
    let lower = header_name.as_str();
    match spec.wire {
        Wire::Bedrock => {
            if lower == "authorization" || lower == "accept" || lower.starts_with("x-amz-") {
                return Err(Error::Config(format!(
                    "{}: custom header '{lower}' conflicts with Bedrock signing/wire headers",
                    spec.id
                )));
            }
        }
        Wire::Vertex => {
            if lower == "authorization" {
                return Err(Error::Config(format!(
                    "{}: custom header '{lower}' conflicts with Vertex OAuth authorization",
                    spec.id
                )));
            }
        }
        Wire::OpenAiCompat | Wire::OpenAiResponses | Wire::Ollama => {
            if spec.api_key_env.is_some() {
                let auth_header = match spec.auth {
                    AuthKind::Bearer => "authorization",
                    AuthKind::ApiKeyHeader => "api-key",
                };
                if lower == auth_header {
                    return Err(Error::Config(format!(
                        "{}: custom header '{lower}' conflicts with configured api_key_env auth header",
                        spec.id
                    )));
                }
            }
        }
        Wire::Cohere => {
            if spec.api_key_env.is_some() && lower == "authorization" {
                return Err(Error::Config(format!(
                    "{}: custom header '{lower}' conflicts with configured api_key_env auth header",
                    spec.id
                )));
            }
        }
        Wire::Anthropic => {
            if spec.api_key_env.is_some() && lower == "x-api-key" {
                return Err(Error::Config(format!(
                    "{}: custom header '{lower}' conflicts with configured api_key_env auth header",
                    spec.id
                )));
            }
        }
        Wire::Gemini => {
            if spec.api_key_env.is_some() && lower == "x-goog-api-key" {
                return Err(Error::Config(format!(
                    "{}: custom header '{lower}' conflicts with configured api_key_env auth header",
                    spec.id
                )));
            }
        }
        Wire::Mock => {}
    }
    Ok(())
}

/// Checks that none of `spec`'s static or environment-backed custom header
/// names collide with wire-level auth or signing headers.
pub(crate) fn check_spec_header_collisions(spec: &ProviderSpec) -> Result<()> {
    for (name, _) in spec.headers.iter().chain(spec.header_envs.iter()) {
        let header_name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| Error::Config(format!("invalid custom header name '{name}'")))?;
        check_wire_header_collision(spec, &header_name)?;
    }
    Ok(())
}

/// Validates and resolves all static and environment-backed custom headers for
/// `spec`, checking wire/auth collisions and marking every value sensitive.
fn resolve_custom_headers(spec: &ProviderSpec) -> Result<reqwest::header::HeaderMap> {
    spec::validate_custom_headers(&spec.headers, &spec.header_envs)?;
    let mut map = reqwest::header::HeaderMap::new();
    let mut total_bytes: usize = 0;

    for (name, value) in &spec.headers {
        let header_name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| Error::Config(format!("{}: invalid custom header name", spec.id)))?;
        check_wire_header_collision(spec, &header_name)?;
        total_bytes = total_bytes
            .saturating_add(name.len())
            .saturating_add(value.len());
        if total_bytes > MAX_TOTAL_CUSTOM_HEADER_BYTES {
            return Err(Error::Config(format!(
                "{}: custom headers exceed {MAX_TOTAL_CUSTOM_HEADER_BYTES} total bytes",
                spec.id
            )));
        }
        let mut hv = reqwest::header::HeaderValue::from_str(value).map_err(|_| {
            Error::Config(format!(
                "{}: invalid value for custom header '{}'",
                spec.id,
                header_name.as_str()
            ))
        })?;
        hv.set_sensitive(true);
        map.insert(header_name, hv);
    }

    for (name, env_var) in &spec.header_envs {
        let header_name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| Error::Config(format!("{}: invalid custom header name", spec.id)))?;
        check_wire_header_collision(spec, &header_name)?;
        let value = std::env::var(env_var).map_err(|_| {
            Error::Config(format!(
                "{}: missing or non-UTF-8 env var {env_var} for header {name}",
                spec.id
            ))
        })?;
        if value.len() > MAX_HEADER_VALUE_BYTES {
            return Err(Error::Config(format!(
                "{}: value from env var {env_var} for header '{}' exceeds {MAX_HEADER_VALUE_BYTES} bytes",
                spec.id,
                header_name.as_str()
            )));
        }
        total_bytes = total_bytes
            .saturating_add(name.len())
            .saturating_add(value.len());
        if total_bytes > MAX_TOTAL_CUSTOM_HEADER_BYTES {
            return Err(Error::Config(format!(
                "{}: custom headers exceed {MAX_TOTAL_CUSTOM_HEADER_BYTES} total bytes",
                spec.id
            )));
        }
        let mut hv = reqwest::header::HeaderValue::from_str(&value).map_err(|_| {
            Error::Config(format!(
                "{}: invalid header value from env var {env_var} for header '{}'",
                spec.id,
                header_name.as_str()
            ))
        })?;
        hv.set_sensitive(true);
        map.insert(header_name, hv);
    }

    Ok(map)
}

fn auth_headers(auth: &RequestAuth) -> Result<reqwest::header::HeaderMap> {
    let mut headers = reqwest::header::HeaderMap::new();
    match auth {
        RequestAuth::None => {}
        RequestAuth::Bearer(key) => {
            let hv = header_value("authorization", &format!("Bearer {key}"))?;
            headers.insert(reqwest::header::AUTHORIZATION, hv);
        }
        RequestAuth::Headers(pairs) => {
            for (name, value) in pairs {
                let hn = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_| Error::Config(format!("invalid header name '{name}'")))?;
                let hv = header_value(name, value)?;
                headers.insert(hn, hv);
            }
        }
    }
    Ok(headers)
}

fn merge_header_maps(
    mut base: reqwest::header::HeaderMap,
    extra: reqwest::header::HeaderMap,
) -> reqwest::header::HeaderMap {
    for (name, value) in extra {
        if let Some(name) = name {
            base.insert(name, value);
        }
    }
    base
}

fn merge_anthropic_beta_header(
    headers: &mut reqwest::header::HeaderMap,
    token: &str,
) -> Result<()> {
    let name = reqwest::header::HeaderName::from_static("anthropic-beta");
    if let Some(existing) = headers.get(&name) {
        let sensitive = existing.is_sensitive();
        let raw = existing.to_str().map_err(|_| {
            Error::Config("invalid non-ASCII value for anthropic-beta header".into())
        })?;
        let mut parts: Vec<&str> = raw
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        if parts.contains(&token) {
            return Ok(());
        }
        parts.push(token);
        let merged = parts.join(",");
        if merged.len() > MAX_HEADER_VALUE_BYTES {
            return Err(Error::Config(format!(
                "anthropic-beta header exceeds {MAX_HEADER_VALUE_BYTES} bytes"
            )));
        }
        let mut hv = reqwest::header::HeaderValue::from_str(&merged)
            .map_err(|_| Error::Config("invalid header value for anthropic-beta".into()))?;
        hv.set_sensitive(sensitive);
        headers.insert(name, hv);
    } else {
        let hv = reqwest::header::HeaderValue::from_str(token)
            .map_err(|_| Error::Config("invalid header value for anthropic-beta".into()))?;
        headers.insert(name, hv);
    }
    Ok(())
}

fn build_request_headers(
    spec: &ProviderSpec,
    auth: &RequestAuth,
) -> Result<reqwest::header::HeaderMap> {
    let base = auth_headers(auth)?;
    let custom = resolve_custom_headers(spec)?;
    Ok(merge_header_maps(base, custom))
}

fn build_completion_headers(
    spec: &ProviderSpec,
    auth: &RequestAuth,
    prompt_cache: Option<PromptCache>,
) -> Result<reqwest::header::HeaderMap> {
    let mut headers = build_request_headers(spec, auth)?;
    if spec.wire == Wire::Anthropic && prompt_cache == Some(PromptCache::Ephemeral1h) {
        merge_anthropic_beta_header(&mut headers, ANTHROPIC_EXTENDED_CACHE_BETA)?;
    }
    Ok(headers)
}

/// Formats a `reqwest::Error` without leaking URLs (which may contain query
/// tokens) and with a `"request timed out: "` prefix when `e.is_timeout()` so
/// [`crate::bench::FailureClass::of`] reliably classifies timeouts.
pub(in crate::provider) fn format_reqwest_error(prefix: Option<&str>, e: reqwest::Error) -> String {
    let timeout = e.is_timeout();
    let clean = e.without_url();
    match (prefix, timeout) {
        (Some(p), true) => format!("{p}: request timed out: {clean}"),
        (Some(p), false) => format!("{p}: {clean}"),
        (None, true) => format!("request timed out: {clean}"),
        (None, false) => clean.to_string(),
    }
}

fn openai_auth(spec: &ProviderSpec, key: Option<String>) -> RequestAuth {
    match (spec.auth, key) {
        (AuthKind::ApiKeyHeader, Some(k)) => RequestAuth::Headers(vec![("api-key", k)]),
        (AuthKind::ApiKeyHeader, None) => RequestAuth::None,
        (AuthKind::Bearer, Some(k)) => RequestAuth::Bearer(k),
        (AuthKind::Bearer, None) => RequestAuth::None,
    }
}

fn anthropic_auth(key: Option<String>) -> RequestAuth {
    let mut headers = Vec::with_capacity(2);
    if let Some(k) = key {
        headers.push(("x-api-key", k));
    }
    headers.push(("anthropic-version", "2023-06-01".to_string()));
    RequestAuth::Headers(headers)
}

fn gemini_auth(key: Option<String>) -> RequestAuth {
    match key {
        Some(k) => RequestAuth::Headers(vec![("x-goog-api-key", k)]),
        None => RequestAuth::None,
    }
}

fn bearer_or_none(key: Option<String>) -> RequestAuth {
    match key {
        Some(k) => RequestAuth::Bearer(k),
        None => RequestAuth::None,
    }
}

/// Builds the request for the given wire protocol; pure, no I/O.
fn build_wire_request(spec: &ProviderSpec, req: &CompletionRequest<'_>) -> Result<WireRequest> {
    let body = build_body(spec, req);
    let url = expand_endpoint(&spec.endpoint, req.model);
    if spec.wire == Wire::Bedrock || spec.wire == Wire::Vertex {
        // Bedrock signs at send time; Vertex fetches an OAuth token then.
        return Ok(WireRequest {
            url,
            body,
            auth: RequestAuth::None,
            prompt_cache: req.sampling.prompt_cache,
        });
    }
    let key = spec.api_key()?;
    let auth = match spec.wire {
        Wire::Mock => RequestAuth::None,
        Wire::OpenAiCompat | Wire::OpenAiResponses => openai_auth(spec, key),
        Wire::Anthropic => anthropic_auth(key),
        Wire::Gemini => gemini_auth(key),
        Wire::Cohere => bearer_or_none(key),
        Wire::Ollama => openai_auth(spec, key),
        Wire::Bedrock | Wire::Vertex => unreachable!("handled above"),
    };
    Ok(WireRequest {
        url,
        body,
        auth,
        prompt_cache: req.sampling.prompt_cache,
    })
}

/// Sends a built wire request and returns the decoded stream.
async fn send_wire_request(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    wire_req: WireRequest,
) -> Result<EventStream> {
    if spec.wire == Wire::Bedrock {
        return send_bedrock(client, spec, wire_req).await;
    }
    if spec.wire == Wire::Vertex {
        return send_vertex(client, spec, wire_req).await;
    }
    let headers = build_completion_headers(spec, &wire_req.auth, wire_req.prompt_cache)?;
    let request = client
        .post(&wire_req.url)
        .headers(headers)
        .json(&wire_req.body);
    drop(wire_req);
    let resp = request
        .send()
        .await
        .map_err(|e| Error::Stream(format_reqwest_error(None, e)))?;
    let resp = check_status(spec, resp).await?;
    match spec.wire {
        Wire::Ollama => Ok(EventStream::Ndjson(super::ndjson::NdjsonStream::new(resp))),
        Wire::OpenAiCompat
        | Wire::OpenAiResponses
        | Wire::Anthropic
        | Wire::Gemini
        | Wire::Cohere => Ok(EventStream::Http(SseStream::new(resp, spec.wire))),
        Wire::Bedrock | Wire::Vertex | Wire::Mock => unreachable!("handled above"),
    }
}

/// Starts a streaming completion against `spec` and returns a live event stream.
///
/// ```
/// use llmrace::provider::{stream_completion, CompletionRequest, ProviderSpec};
///
/// # tokio::runtime::Runtime::new().unwrap().block_on(async {
/// let client = reqwest::Client::new();
/// let spec = ProviderSpec::mock();
/// let req = CompletionRequest { model: "mock-1", prompt: "hi", max_tokens: 8, tools: false, tool_task: None, sampling: llmrace::provider::Sampling::default(), messages: &[], images: &[], tool: None, tool_definitions: &[] };
/// let mut stream = stream_completion(&client, &spec, &req).await.unwrap();
/// use futures_util::StreamExt;
/// let mut tokens = 0;
/// while let Some(ev) = stream.next().await {
///     if ev.unwrap().token.is_some() { tokens += 1; }
/// }
/// assert!(tokens > 0);
/// # });
/// ```
pub async fn stream_completion(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    req: &CompletionRequest<'_>,
) -> Result<EventStream> {
    if spec.wire == Wire::Mock {
        if let Some(reply) = crate::demo::reply(req.model, req.prompt) {
            return Ok(EventStream::Mock(MockStream::scripted(reply)));
        }
        return Ok(EventStream::Mock(MockStream::new(
            Duration::from_millis(12),
            24,
        )));
    }
    send_wire_request(client, spec, build_wire_request(spec, req)?).await
}

/// Splits a `--model` entry into a provider-specific override when written
/// as `provider=model`; plain entries (no `=`) are global and yield `None`.
pub fn split_model_override(entry: &str) -> Option<(String, String)> {
    let (provider, model) = entry.split_once('=')?;
    let provider = provider.trim();
    let model = model.trim();
    if provider.is_empty() || model.is_empty() {
        return None;
    }
    Some((provider.to_string(), model.to_string()))
}

/// `true` for OpenAI reasoning models (gpt-5 and later, o-series): they
/// think before the first visible token and reject `max_tokens` in favor of
/// `max_completion_tokens`.
#[must_use]
pub fn is_reasoning_model(model: &str) -> bool {
    requires_completion_tokens(model)
}

/// `true` for models that think by default, so hidden tokens count toward
/// the output cap: every [`is_reasoning_model`], gpt-oss, and Claude 5 and
/// later.
///
/// Broader than [`is_reasoning_model`], which also licenses inferring hidden
/// token counts from stream chunks. That inference is only valid for OpenAI.
#[must_use]
pub fn thinks_by_default(model: &str) -> bool {
    is_reasoning_model(model) || is_adaptive_claude(model) || model.contains("gpt-oss")
}

pub(in crate::provider) fn parse_retry_after(
    value: &reqwest::header::HeaderValue,
) -> Option<std::time::Duration> {
    let text = value.to_str().ok()?.trim();
    if let Ok(secs) = text.parse::<u64>() {
        return Some(std::time::Duration::from_secs(
            secs.min(MAX_RETRY_AFTER_SECS),
        ));
    }
    let secs: f64 = text.parse().ok()?;
    if secs.is_finite() && secs >= 0.0 {
        std::time::Duration::try_from_secs_f64(secs.min(MAX_RETRY_AFTER_SECS_F64)).ok()
    } else {
        None
    }
}

async fn check_status(spec: &ProviderSpec, resp: reqwest::Response) -> Result<reqwest::Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(parse_retry_after);
    let body = crate::util::read_body_capped(resp, MAX_ERROR_BODY_BYTES)
        .await
        .unwrap_or_default();
    let mut body = crate::util::truncate(&body, 300);
    if (*spec.id == *"ollama" || spec.wire == Wire::Ollama)
        && status.as_u16() == 404
        && body.contains("not found")
    {
        body.push_str(
            " — the model is not pulled; run `ollama pull <model>` or pass `-m <model>` with an already-pulled tag",
        );
    }
    // OpenAI-style model errors: point at live model discovery
    if body.contains("model_not_found")
        || (status.as_u16() == 404 && body.contains("does not exist"))
        || (status.as_u16() == 403 && body.contains("does not have access to model"))
    {
        body.push_str(&format!(
            " — list what this provider offers with `llmrace --models {}`",
            spec.id
        ));
    }
    if status.as_u16() == 400 && body.contains("budget_tokens") {
        body.push_str(
            " — Anthropic/Bedrock require --max-tokens > --thinking-budget (and budget >= 1024)",
        );
    }
    Err(Error::Http {
        provider: spec.id.to_string(),
        status: status.as_u16(),
        body,
        retry_after,
    })
}

fn signed_host(url: &reqwest::Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

/// Builds a SigV4-signed Bedrock HTTP request (shared by streaming and model discovery).
fn sign_bedrock_request(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    method: reqwest::Method,
    url: reqwest::Url,
    body: Vec<u8>,
    accept: &'static str,
) -> Result<reqwest::RequestBuilder> {
    use super::sigv4;

    // Validate and resolve custom headers before signing; Bedrock rejects
    // `authorization`, `accept`, `x-amz-*`, and framing headers, so merging
    // after signing cannot invalidate the SigV4 canonical headers.
    let custom = resolve_custom_headers(spec)?;
    let creds = sigv4::credentials_from_env().ok_or_else(sigv4::missing_credentials_error)?;
    let region = spec::safe_env_segment("AWS_REGION", "us-east-1");
    let host = signed_host(&url);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let signed = sigv4::sign(
        &creds,
        &region,
        &host,
        method.as_str(),
        url.path(),
        url.query().unwrap_or(""),
        &body,
        &sigv4::amz_date(now),
    );
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::HeaderName::from_static("x-amz-date"),
        header_value("x-amz-date", &signed.amz_date)?,
    );
    headers.insert(
        reqwest::header::HeaderName::from_static("x-amz-content-sha256"),
        header_value("x-amz-content-sha256", &signed.content_sha256)?,
    );
    headers.insert(
        reqwest::header::AUTHORIZATION,
        header_value("authorization", &signed.authorization)?,
    );
    headers.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static(accept),
    );
    if !body.is_empty() {
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            reqwest::header::HeaderValue::from_static("application/json"),
        );
    }
    if let Some(token) = &signed.session_token {
        headers.insert(
            reqwest::header::HeaderName::from_static("x-amz-security-token"),
            header_value("x-amz-security-token", token)?,
        );
    }
    let headers = merge_header_maps(headers, custom);
    let mut request = client.request(method, url).headers(headers);
    if !body.is_empty() {
        request = request.body(body);
    }
    Ok(request)
}

/// Sends a SigV4-signed Bedrock request and returns the event-stream.
async fn send_bedrock(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    wire_req: WireRequest,
) -> Result<EventStream> {
    let WireRequest {
        url: raw_url,
        body: json_body,
        ..
    } = wire_req;
    let url = reqwest::Url::parse(&raw_url)
        .map_err(|e| Error::Config(format!("invalid bedrock endpoint: {e}")))?;
    let body = serde_json::to_vec(&json_body)
        .map_err(|e| Error::Config(format!("bedrock body encode: {e}")))?;
    drop(json_body);
    let request = sign_bedrock_request(
        client,
        spec,
        reqwest::Method::POST,
        url,
        body,
        "application/vnd.amazon.eventstream",
    )?;
    let resp = request
        .send()
        .await
        .map_err(|e| Error::Stream(format_reqwest_error(Some(&spec.id), e)))?;
    let resp = check_status(spec, resp).await?;
    Ok(EventStream::Bedrock(BedrockStream::new(resp)))
}

async fn vertex_bearer_token(client: &reqwest::Client) -> Result<String> {
    let account = super::gcp_oauth::load_service_account_async().await?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    super::gcp_oauth::token(client, &account, now).await
}

/// Fetches an OAuth2 token and sends the Vertex request (Gemini SSE wire).
async fn send_vertex(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    wire_req: WireRequest,
) -> Result<EventStream> {
    // Resolve custom headers first so invalid/colliding headers fail fast
    // without performing a GCP OAuth token exchange.
    let custom = resolve_custom_headers(spec)?;
    let token = vertex_bearer_token(client).await?;
    let base = auth_headers(&RequestAuth::Bearer(token))?;
    let headers = merge_header_maps(base, custom);
    let request = client
        .post(&wire_req.url)
        .headers(headers)
        .json(&wire_req.body);
    drop(wire_req);
    let resp = request
        .send()
        .await
        .map_err(|e| Error::Stream(format_reqwest_error(Some(&spec.id), e)))?;
    let resp = check_status(spec, resp).await?;
    Ok(EventStream::Http(SseStream::new(resp, spec.wire)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pinned() -> Sampling {
        Sampling {
            temperature: Some(0.0),
            top_p: Some(1.0),
            seed: Some(7),
            system: Some("Be brief.".into()),
            json_output: None,
            reasoning_effort: None,
            thinking_budget: None,
            prompt_cache: None,
        }
    }

    #[test]
    fn reasoning_effort_parse_display_from_str_and_budget_conflicts() {
        let cases = [
            (ReasoningEffort::Off, "off", "OFF"),
            (ReasoningEffort::Minimal, "minimal", "MiNiMaL"),
            (ReasoningEffort::Low, "low", "Low"),
            (ReasoningEffort::Medium, "medium", "MEDIUM"),
            (ReasoningEffort::High, "high", "HiGh"),
        ];
        for (variant, canonical, mixed) in cases {
            assert_eq!(variant.as_str(), canonical);
            assert_eq!(variant.to_string(), canonical);
            assert_eq!(ReasoningEffort::parse(canonical), Some(variant));
            assert_eq!(ReasoningEffort::parse(mixed), Some(variant));
            assert_eq!(mixed.parse::<ReasoningEffort>(), Ok(variant));
        }
        assert_eq!(ReasoningEffort::parse("none"), None);
        assert_eq!(ReasoningEffort::parse(""), None);
        assert!("ultra".parse::<ReasoningEffort>().is_err());

        // Conflicts: Off contradicts > 0; non-Off contradicts 0.
        assert!(!ReasoningEffort::Off.conflicts_with_budget(0));
        assert!(ReasoningEffort::Off.conflicts_with_budget(1));
        assert!(ReasoningEffort::Off.conflicts_with_budget(1024));
        for active in [
            ReasoningEffort::Minimal,
            ReasoningEffort::Low,
            ReasoningEffort::Medium,
            ReasoningEffort::High,
        ] {
            assert!(active.conflicts_with_budget(0));
            assert!(!active.conflicts_with_budget(1));
            assert!(!active.conflicts_with_budget(2048));
        }
    }

    #[test]
    fn sampling_is_unset_distinguishes_explicit_disable_from_unset() {
        assert!(Sampling::default().is_unset());
        let off = Sampling {
            reasoning_effort: Some(ReasoningEffort::Off),
            ..Sampling::default()
        };
        assert!(!off.is_unset(), "Some(Off) must not be treated as unset");

        let zero_budget = Sampling {
            thinking_budget: Some(0),
            ..Sampling::default()
        };
        assert!(
            !zero_budget.is_unset(),
            "Some(0) thinking_budget must not be treated as unset"
        );
    }

    #[test]
    fn sampling_checked_validates_thinking_budget_and_effort_conflicts() {
        let valid_off = Sampling {
            reasoning_effort: Some(ReasoningEffort::Off),
            thinking_budget: Some(0),
            ..Sampling::default()
        };
        assert!(valid_off.checked().is_ok());

        let valid_max = Sampling {
            reasoning_effort: Some(ReasoningEffort::High),
            thinking_budget: Some(Sampling::MAX_THINKING_BUDGET),
            ..Sampling::default()
        };
        assert!(valid_max.checked().is_ok());

        let over_max = Sampling {
            thinking_budget: Some(Sampling::MAX_THINKING_BUDGET + 1),
            ..Sampling::default()
        };
        let err = over_max.checked().expect_err("budget over cap must fail");
        assert!(err.contains("thinking_budget"), "{err}");

        let off_with_positive = Sampling {
            reasoning_effort: Some(ReasoningEffort::Off),
            thinking_budget: Some(1024),
            ..Sampling::default()
        };
        assert!(off_with_positive.checked().is_err());

        for active in [
            ReasoningEffort::Minimal,
            ReasoningEffort::Low,
            ReasoningEffort::Medium,
            ReasoningEffort::High,
        ] {
            let active_with_zero = Sampling {
                reasoning_effort: Some(active),
                thinking_budget: Some(0),
                ..Sampling::default()
            };
            assert!(
                active_with_zero.checked().is_err(),
                "{active:?} + budget 0 must fail"
            );
        }
    }

    #[test]
    fn sampling_checked_rejects_oversized_response_schema() {
        let provider_schema = Sampling {
            json_output: Some(JsonOutput::Schema(json!({
                "type": "object",
                "$defs": {"item": {"anyOf": [{"type": "string"}, {"type": "null"}]}},
                "properties": {"x": {"$ref": "#/$defs/item"}}
            }))),
            ..Sampling::default()
        };
        assert!(provider_schema.checked().is_ok());

        let oversized = Sampling {
            json_output: Some(JsonOutput::Schema(json!({
                "type": "object",
                "description": "x".repeat(MAX_RESPONSE_SCHEMA_BYTES),
            }))),
            ..Sampling::default()
        };
        assert!(oversized.checked().is_err());
    }

    #[test]
    fn sampling_checked_rejects_out_of_range_values() {
        let hot = Sampling {
            temperature: Some(2.5),
            ..Sampling::default()
        };
        assert!(hot.checked().is_err());
        let top = Sampling {
            top_p: Some(1.1),
            ..Sampling::default()
        };
        assert!(top.checked().is_err());
        let blank = Sampling {
            system: Some("   ".into()),
            ..Sampling::default()
        };
        assert!(blank.checked().is_err());
        assert!(pinned().checked().is_ok());
    }

    #[test]
    fn retry_after_parses_delay_seconds_only() {
        let secs = reqwest::header::HeaderValue::from_static("3");
        assert_eq!(
            parse_retry_after(&secs),
            Some(std::time::Duration::from_secs(3))
        );
        let frac = reqwest::header::HeaderValue::from_static("1.5");
        assert_eq!(
            parse_retry_after(&frac),
            Some(std::time::Duration::from_secs_f64(1.5))
        );
        let two_five = reqwest::header::HeaderValue::from_static("2.5");
        assert_eq!(
            parse_retry_after(&two_five),
            Some(std::time::Duration::from_secs_f64(2.5))
        );
        let date = reqwest::header::HeaderValue::from_static("Wed, 21 Oct 2015 07:28:00 GMT");
        assert!(parse_retry_after(&date).is_none());
    }

    #[test]
    fn retry_after_handles_hostile_and_overflow_values_without_panic() {
        let huge_float = reqwest::header::HeaderValue::from_static("1e300");
        assert_eq!(
            parse_retry_after(&huge_float),
            Some(std::time::Duration::from_secs(30))
        );
        let nan = reqwest::header::HeaderValue::from_static("NaN");
        assert!(parse_retry_after(&nan).is_none());
        let neg = reqwest::header::HeaderValue::from_static("-1");
        assert!(parse_retry_after(&neg).is_none());
        let max_u64 = reqwest::header::HeaderValue::from_str(&u64::MAX.to_string()).expect("hv");
        assert_eq!(
            parse_retry_after(&max_u64),
            Some(std::time::Duration::from_secs(30))
        );
    }

    #[test]
    fn request_auth_debug_redacts_secrets() {
        let bearer = RequestAuth::Bearer("sk-super-secret-123".into());
        let rendered = format!("{bearer:?}");
        assert!(!rendered.contains("sk-super-secret-123"), "{rendered}");
        assert!(rendered.contains("redacted"), "{rendered}");

        let headers = RequestAuth::Headers(vec![("x-api-key", "ant-secret-456".into())]);
        let rendered = format!("{headers:?}");
        assert!(!rendered.contains("ant-secret-456"), "{rendered}");
        assert!(rendered.contains("x-api-key"), "{rendered}");
    }

    #[test]
    fn signed_host_includes_non_default_port_only() {
        let default_https =
            reqwest::Url::parse("https://bedrock-runtime.us-east-1.amazonaws.com/x").expect("url");
        assert_eq!(
            signed_host(&default_https),
            "bedrock-runtime.us-east-1.amazonaws.com"
        );
        let custom_port =
            reqwest::Url::parse("http://127.0.0.1:8443/model/m/converse-stream").expect("url");
        assert_eq!(signed_host(&custom_port), "127.0.0.1:8443");
    }

    #[test]
    fn is_sensitive_header_detects_auth_cookies_and_secret_substrings() {
        for sensitive in [
            "Authorization",
            "Proxy-Authorization",
            "Cookie",
            "x-api-key",
            "x-goog-api-key",
            "api-key",
            "x-amz-security-token",
            "X-Custom-Auth",
            "X-Gateway-Key",
            "X-Access-Token",
            "CF-Access-Client-Secret",
            "X-User-Password",
            "X-Service-Credential",
            "X-Session-Id",
            "X-Request-Signature",
            "Set-Cookie",
        ] {
            assert!(
                is_sensitive_header(sensitive),
                "expected sensitive header: {sensitive}"
            );
        }

        for public in [
            "x-request-id",
            "anthropic-version",
            "x-tenant-id",
            "x-trace-id",
            "accept",
        ] {
            assert!(
                !is_sensitive_header(public),
                "expected non-sensitive header: {public}"
            );
        }
    }

    #[test]
    fn bedrock_rejects_sigv4_and_accept_collisions_but_allows_custom_headers() {
        for blocked in [
            "Authorization",
            "Accept",
            "X-Amz-Date",
            "x-amz-security-token",
            "X-AMZ-TARGET",
        ] {
            let spec = ProviderSpec::bedrock().with_header(blocked, "v");
            assert!(
                resolve_custom_headers(&spec).is_err(),
                "Bedrock must reject custom header {blocked}"
            );
        }

        let ok = ProviderSpec::bedrock().with_header("X-Tenant-Id", "acme");
        let map = resolve_custom_headers(&ok).expect("non-SigV4 custom header allowed");
        let hv = map.get("x-tenant-id").expect("header present");
        assert_eq!(hv.to_str().ok(), Some("acme"));
        assert!(
            hv.is_sensitive(),
            "all custom headers must be marked sensitive"
        );
    }

    #[test]
    fn vertex_rejects_authorization_collision_but_allows_other_headers() {
        let bad = ProviderSpec::vertex().with_header("Authorization", "Bearer nope");
        assert!(resolve_custom_headers(&bad).is_err());

        let ok = ProviderSpec::vertex().with_header("X-Goog-User-Project", "proj-1");
        let map = resolve_custom_headers(&ok).expect("non-auth Vertex header allowed");
        let hv = map.get("x-goog-user-project").expect("header present");
        assert!(hv.is_sensitive());
    }

    #[test]
    fn api_key_env_auth_collisions_are_rejected_and_keyless_custom_auth_is_allowed() {
        // Bearer wire with api_key_env rejects Authorization
        assert!(resolve_custom_headers(
            &ProviderSpec::openai().with_header("Authorization", "Bearer dup")
        )
        .is_err());
        assert!(resolve_custom_headers(
            &ProviderSpec::cohere().with_header("authorization", "Bearer dup")
        )
        .is_err());

        // ApiKeyHeader wire with api_key_env rejects api-key
        let azure = ProviderSpec::azure_openai("res", "dep").with_header("Api-Key", "dup");
        assert!(resolve_custom_headers(&azure).is_err());
        // Non-colliding header on Azure is allowed
        let azure_ok = ProviderSpec::azure_openai("res", "dep").with_header("X-Tenant", "t1");
        assert!(resolve_custom_headers(&azure_ok).is_ok());

        // Anthropic with api_key_env rejects x-api-key, allows anthropic-version override
        assert!(
            resolve_custom_headers(&ProviderSpec::anthropic().with_header("X-Api-Key", "dup"))
                .is_err()
        );
        let anth_ver = ProviderSpec::anthropic().with_header("anthropic-version", "2024-01-01");
        let merged = build_request_headers(&anth_ver, &anthropic_auth(Some("k".into())))
            .expect("anthropic-version override");
        let versions: Vec<&str> = merged
            .get_all("anthropic-version")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect();
        assert_eq!(
            versions,
            vec!["2024-01-01"],
            "custom header must overwrite wire default without duplicating"
        );

        // Gemini with api_key_env rejects x-goog-api-key
        assert!(resolve_custom_headers(
            &ProviderSpec::gemini().with_header("X-Goog-Api-Key", "dup")
        )
        .is_err());

        // Keyless providers (api_key_env == None) allow custom auth headers
        let keyless_bearer =
            ProviderSpec::ollama().with_header("Authorization", "Bearer custom-proxy-token");
        let map = resolve_custom_headers(&keyless_bearer).expect("keyless bearer allowed");
        assert!(map.get("authorization").is_some_and(|v| v.is_sensitive()));

        let mut keyless_anth = ProviderSpec::anthropic();
        keyless_anth.api_key_env = None;
        keyless_anth = keyless_anth.with_header("x-api-key", "proxy-key");
        assert!(resolve_custom_headers(&keyless_anth).is_ok());

        let mut keyless_gemini = ProviderSpec::gemini();
        keyless_gemini.api_key_env = None;
        keyless_gemini = keyless_gemini.with_header("x-goog-api-key", "proxy-key");
        assert!(resolve_custom_headers(&keyless_gemini).is_ok());
    }

    #[test]
    fn header_envs_resolves_present_env_and_redacts_missing_env_errors() {
        let missing_var = "LLMRACE_MISSING_HEADER_ENV_TEST_8312";
        let spec = ProviderSpec::ollama().with_header_env("X-Secret-Token", missing_var);
        let err = resolve_custom_headers(&spec).expect_err("missing env var must fail");
        let msg = err.to_string();
        assert!(
            msg.contains("ollama: missing or non-UTF-8 env var LLMRACE_MISSING_HEADER_ENV_TEST_8312 for header X-Secret-Token"),
            "unexpected error message: {msg}"
        );

        // CARGO_PKG_NAME is always set by Cargo during test execution.
        let present = ProviderSpec::ollama().with_header_env("X-Pkg", "CARGO_PKG_NAME");
        let map = resolve_custom_headers(&present).expect("present env var resolves");
        let hv = map.get("x-pkg").expect("resolved header");
        assert_eq!(hv.to_str().ok(), Some("llmrace"));
        assert!(
            hv.is_sensitive(),
            "env-backed headers must be marked sensitive"
        );
    }

    #[test]
    fn prompt_cache_parse_display_from_str_and_is_unset() {
        for (variant, canonical, mixed) in [
            (PromptCache::Ephemeral5m, "5m", " 5M "),
            (PromptCache::Ephemeral1h, "1h", "1H"),
        ] {
            assert_eq!(variant.as_str(), canonical);
            assert_eq!(variant.to_string(), canonical);
            assert_eq!(PromptCache::parse(canonical), Some(variant));
            assert_eq!(PromptCache::parse(mixed), Some(variant));
            assert_eq!(mixed.parse::<PromptCache>(), Ok(variant));
            let s = Sampling {
                prompt_cache: Some(variant),
                ..Sampling::default()
            };
            assert!(!s.is_unset(), "{variant:?} must not be treated as unset");
        }
        assert_eq!(PromptCache::parse("15m"), None);
        assert_eq!(PromptCache::parse(""), None);
        assert!("off".parse::<PromptCache>().is_err());
    }

    #[test]
    fn anthropic_prompt_cache_beta_header_policy() {
        let anth = ProviderSpec::anthropic();
        let auth = anthropic_auth(Some("k".into()));

        // None and Ephemeral5m MUST NOT emit anthropic-beta
        let none_headers = build_completion_headers(&anth, &auth, None).expect("none");
        assert!(none_headers.get("anthropic-beta").is_none());
        let five_headers =
            build_completion_headers(&anth, &auth, Some(PromptCache::Ephemeral5m)).expect("5m");
        assert!(five_headers.get("anthropic-beta").is_none());

        // Ephemeral1h alone inserts extended-cache-ttl-2025-04-11
        let hour_headers =
            build_completion_headers(&anth, &auth, Some(PromptCache::Ephemeral1h)).expect("1h");
        assert_eq!(
            hour_headers
                .get("anthropic-beta")
                .and_then(|v| v.to_str().ok()),
            Some(ANTHROPIC_EXTENDED_CACHE_BETA)
        );

        // Non-Anthropic wire ignores Ephemeral1h header injection
        let openai_headers = build_completion_headers(
            &ProviderSpec::openai(),
            &RequestAuth::Bearer("k".into()),
            Some(PromptCache::Ephemeral1h),
        )
        .expect("openai");
        assert!(openai_headers.get("anthropic-beta").is_none());

        // Ephemeral1h + custom anthropic-beta merges and preserves is_sensitive() == true
        let anth_custom = ProviderSpec::anthropic()
            .with_header("anthropic-beta", "interleaved-thinking-2025-05-14");
        let merged = build_completion_headers(&anth_custom, &auth, Some(PromptCache::Ephemeral1h))
            .expect("merged");
        let hv = merged.get("anthropic-beta").expect("beta present");
        assert_eq!(
            hv.to_str().ok(),
            Some("interleaved-thinking-2025-05-14,extended-cache-ttl-2025-04-11")
        );
        assert!(
            hv.is_sensitive(),
            "merged custom anthropic-beta must preserve sensitivity"
        );

        // Deduplication when user already passed extended-cache-ttl-2025-04-11
        let anth_dup = ProviderSpec::anthropic().with_header(
            "anthropic-beta",
            "prompt-caching-2024-07-31, extended-cache-ttl-2025-04-11",
        );
        let dedup = build_completion_headers(&anth_dup, &auth, Some(PromptCache::Ephemeral1h))
            .expect("dedup");
        let hv = dedup.get("anthropic-beta").expect("beta present");
        assert_eq!(
            hv.to_str().ok(),
            Some("prompt-caching-2024-07-31, extended-cache-ttl-2025-04-11")
        );
        assert!(hv.is_sensitive());

        // Over MAX_HEADER_VALUE_BYTES fails cleanly
        let long_beta = "a".repeat(MAX_HEADER_VALUE_BYTES - 5);
        let anth_long = ProviderSpec::anthropic().with_header("anthropic-beta", long_beta);
        assert!(
            build_completion_headers(&anth_long, &auth, Some(PromptCache::Ephemeral1h)).is_err(),
            "merged anthropic-beta exceeding MAX_HEADER_VALUE_BYTES must fail"
        );
    }
}
