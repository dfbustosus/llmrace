//! Provider registry: identities, endpoints, defaults and availability
//! for every supported provider.

use crate::error::{Error, Result};
use std::sync::Arc;

/// Streaming wire protocol spoken by a provider endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    /// OpenAI `/v1/chat/completions` streaming (also Groq, OpenRouter, Ollama, vLLM…).
    OpenAiCompat,
    /// OpenAI `/v1/responses` streaming (`response.output_text.delta`).
    OpenAiResponses,
    /// Anthropic `/v1/messages` streaming.
    Anthropic,
    /// Google Gemini `streamGenerateContent` streaming.
    Gemini,
    /// Cohere `/v2/chat` streaming.
    Cohere,
    /// Amazon Bedrock `converse-stream` (binary event-stream).
    Bedrock,
    /// Google Vertex AI `streamGenerateContent` (SSE, Gemini shape).
    Vertex,
    /// Native Ollama `/api/chat` NDJSON streaming.
    Ollama,
    /// Built-in deterministic provider for tests and demos.
    Mock,
}

/// How the API key is presented to the endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthKind {
    /// `Authorization: Bearer <key>` (OpenAI-compatible default).
    #[default]
    Bearer,
    /// `api-key: <key>` (Azure OpenAI).
    ApiKeyHeader,
}

/// A fully-resolved provider description.
#[derive(Clone)]
pub struct ProviderSpec {
    /// Stable lowercase identifier used on the CLI (e.g. `openai`).
    pub id: Arc<str>,
    /// Name shown in the TUI and reports.
    pub display_name: Arc<str>,
    /// Absolute endpoint URL.
    pub endpoint: Arc<str>,
    /// Environment variable that holds the API key, if any.
    pub api_key_env: Option<Arc<str>>,
    /// Model used when `--model` is not given.
    pub default_model: Arc<str>,
    /// Wire protocol of the endpoint.
    pub wire: Wire,
    /// Authentication style for the API key.
    pub auth: AuthKind,
    /// Opt-in local daemons are excluded from env-var auto-detect: they
    /// would otherwise join every bare `llmrace` run with an error lane
    /// whenever the daemon is not running.
    pub opt_in: bool,
    /// Experimental providers: implemented and vector-tested, but the
    /// end-to-end path is not yet live-verified against the real service.
    pub experimental: bool,
    /// Additional static HTTP headers attached to every request for this provider.
    pub headers: Vec<(String, String)>,
    /// Additional HTTP headers whose values are loaded lazily from environment variables.
    pub header_envs: Vec<(String, String)>,
}

struct RedactedHeaders<'a>(&'a [(String, String)]);

impl std::fmt::Debug for RedactedHeaders<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(|(name, _)| (name.as_str(), "[REDACTED]")))
            .finish()
    }
}

impl std::fmt::Debug for ProviderSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderSpec")
            .field("id", &self.id)
            .field("display_name", &self.display_name)
            .field("endpoint", &self.endpoint)
            .field("api_key_env", &self.api_key_env)
            .field("default_model", &self.default_model)
            .field("wire", &self.wire)
            .field("auth", &self.auth)
            .field("opt_in", &self.opt_in)
            .field("experimental", &self.experimental)
            .field("headers", &RedactedHeaders(&self.headers))
            .field("header_envs", &self.header_envs)
            .finish()
    }
}

impl ProviderSpec {
    /// OpenAI official API.
    pub fn openai() -> Self {
        spec(
            "openai",
            "https://api.openai.com/v1/chat/completions",
            Some("OPENAI_API_KEY"),
            "gpt-6-luna",
            Wire::OpenAiCompat,
        )
    }

    /// OpenAI Responses API (`/v1/responses`).
    ///
    /// Opt-in: it shares `OPENAI_API_KEY` with `openai`, so it only races
    /// when named explicitly — a bare `llmrace` must not race OpenAI twice.
    pub fn openai_responses() -> Self {
        let mut p = spec(
            "openai-responses",
            "https://api.openai.com/v1/responses",
            Some("OPENAI_API_KEY"),
            "gpt-6-luna",
            Wire::OpenAiResponses,
        );
        p.opt_in = true;
        p
    }

    /// Anthropic official API.
    pub fn anthropic() -> Self {
        spec(
            "anthropic",
            "https://api.anthropic.com/v1/messages",
            Some("ANTHROPIC_API_KEY"),
            "claude-haiku-5-5",
            Wire::Anthropic,
        )
    }

    /// Groq ultra-low-latency inference.
    pub fn groq() -> Self {
        spec(
            "groq",
            "https://api.groq.com/openai/v1/chat/completions",
            Some("GROQ_API_KEY"),
            "openai/gpt-oss-120b",
            Wire::OpenAiCompat,
        )
    }

    /// OpenRouter multi-provider gateway.
    pub fn openrouter() -> Self {
        spec(
            "openrouter",
            "https://openrouter.ai/api/v1/chat/completions",
            Some("OPENROUTER_API_KEY"),
            "openai/gpt-6-luna",
            Wire::OpenAiCompat,
        )
    }

    /// Google Gemini via `streamGenerateContent`.
    pub fn gemini() -> Self {
        spec(
            "gemini",
            "https://generativelanguage.googleapis.com/v1beta/models/{model}:streamGenerateContent?alt=sse",
            Some("GEMINI_API_KEY"),
            "gemini-3.5-flash-lite",
            Wire::Gemini,
        )
    }

    /// xAI Grok official API.
    pub fn xai() -> Self {
        spec(
            "xai",
            "https://api.x.ai/v1/chat/completions",
            Some("XAI_API_KEY"),
            "grok-4.20-0309-non-reasoning",
            Wire::OpenAiCompat,
        )
    }

    /// Perplexity Sonar API.
    pub fn perplexity() -> Self {
        spec(
            "perplexity",
            "https://api.perplexity.ai/chat/completions",
            Some("PERPLEXITY_API_KEY"),
            "sonar",
            Wire::OpenAiCompat,
        )
    }

    /// Cohere official API (v2 chat streaming).
    pub fn cohere() -> Self {
        spec(
            "cohere",
            "https://api.cohere.com/v2/chat",
            Some("CO_API_KEY"),
            "command-a-03-2025",
            Wire::Cohere,
        )
    }

    /// DeepSeek official API.
    pub fn deepseek() -> Self {
        spec(
            "deepseek",
            "https://api.deepseek.com/v1/chat/completions",
            Some("DEEPSEEK_API_KEY"),
            "deepseek-flash",
            Wire::OpenAiCompat,
        )
    }

    /// Mistral official API.
    pub fn mistral() -> Self {
        spec(
            "mistral",
            "https://api.mistral.ai/v1/chat/completions",
            Some("MISTRAL_API_KEY"),
            "mistral-small-latest",
            Wire::OpenAiCompat,
        )
    }

    /// Together inference cloud.
    pub fn together() -> Self {
        spec(
            "together",
            "https://api.together.xyz/v1/chat/completions",
            Some("TOGETHER_API_KEY"),
            "MiniMaxAI/MiniMax-M3.1-Flash",
            Wire::OpenAiCompat,
        )
    }

    /// Fireworks inference cloud.
    pub fn fireworks() -> Self {
        spec(
            "fireworks",
            "https://api.fireworks.ai/inference/v1/chat/completions",
            Some("FIREWORKS_API_KEY"),
            "accounts/fireworks/models/llama-v3p3-70b-instruct",
            Wire::OpenAiCompat,
        )
    }

    /// Cerebras wafer-scale inference.
    pub fn cerebras() -> Self {
        spec(
            "cerebras",
            "https://api.cerebras.ai/v1/chat/completions",
            Some("CEREBRAS_API_KEY"),
            "gpt-oss-120b",
            Wire::OpenAiCompat,
        )
    }

    /// SambaNova Cloud inference.
    pub fn sambanova() -> Self {
        spec(
            "sambanova",
            "https://api.sambanova.ai/v1/chat/completions",
            Some("SAMBANOVA_API_KEY"),
            "gpt-oss-120b",
            Wire::OpenAiCompat,
        )
    }

    /// Local Ollama daemon.
    pub fn ollama() -> Self {
        spec(
            "ollama",
            "http://localhost:11434/v1/chat/completions",
            None,
            "llama3.2",
            Wire::OpenAiCompat,
        )
    }

    /// Local Ollama daemon via the native `/api/chat` NDJSON wire.
    ///
    /// Opt-in: avoids duplicating `ollama` during auto-detect and gives
    /// native `prompt_eval_count`, `eval_count`, `total_duration`, and
    /// `message.thinking` reporting.
    pub fn ollama_native() -> Self {
        let mut p = spec(
            "ollama-native",
            "http://localhost:11434/api/chat",
            None,
            "llama3.2",
            Wire::Ollama,
        );
        p.opt_in = true;
        p
    }

    /// DeepInfra inference cloud.
    pub fn deepinfra() -> Self {
        spec(
            "deepinfra",
            "https://api.deepinfra.com/v1/openai/chat/completions",
            Some("DEEPINFRA_API_KEY"),
            "meta-llama/Meta-Llama-3.1-8B-Instruct-Turbo",
            Wire::OpenAiCompat,
        )
    }

    /// Hyperbolic inference cloud.
    pub fn hyperbolic() -> Self {
        spec(
            "hyperbolic",
            "https://api.hyperbolic.xyz/v1/chat/completions",
            Some("HYPERBOLIC_API_KEY"),
            "meta-llama/Meta-Llama-3.1-70B-Instruct",
            Wire::OpenAiCompat,
        )
    }

    /// Local LM Studio server (default port 1234).
    pub fn lmstudio() -> Self {
        let mut p = spec(
            "lmstudio",
            "http://localhost:1234/v1/chat/completions",
            None,
            "openai/gpt-4o-mini",
            Wire::OpenAiCompat,
        );
        p.opt_in = true;
        p
    }

    /// Local llama.cpp `llama-server` (default port 8080).
    pub fn llamacpp() -> Self {
        let mut p = spec(
            "llamacpp",
            "http://localhost:8080/v1/chat/completions",
            None,
            "local-model",
            Wire::OpenAiCompat,
        );
        p.opt_in = true;
        p
    }

    /// Local vLLM OpenAI-compatible server (default port 8000).
    pub fn vllm() -> Self {
        let mut p = spec(
            "vllm",
            "http://localhost:8000/v1/chat/completions",
            None,
            "default",
            Wire::OpenAiCompat,
        );
        p.opt_in = true;
        p
    }

    /// Local SGLang OpenAI-compatible server (default port 30000).
    pub fn sglang() -> Self {
        let mut p = spec(
            "sglang",
            "http://localhost:30000/v1/chat/completions",
            None,
            "default",
            Wire::OpenAiCompat,
        );
        p.opt_in = true;
        p
    }

    /// Local Apple Silicon `mlx_lm.server` OpenAI-compatible server (default port 8080).
    pub fn mlx() -> Self {
        let mut p = spec(
            "mlx",
            "http://localhost:8080/v1/chat/completions",
            None,
            "default_model",
            Wire::OpenAiCompat,
        );
        p.opt_in = true;
        p
    }

    /// Amazon Bedrock Converse Stream.
    ///
    /// **Experimental**: the SigV4 signer and binary event-stream decoder
    /// are unit-tested against published AWS vectors, and the request body
    /// is the model-agnostic Converse document, but the end-to-end path
    /// has not been verified against a live Bedrock account — see issue
    /// #126. Credentials: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`
    /// (optional `AWS_SESSION_TOKEN`) and `AWS_REGION`.
    pub fn bedrock() -> Self {
        let region = safe_env_segment("AWS_REGION", "us-east-1");
        let endpoint = format!(
            "https://bedrock-runtime.{region}.amazonaws.com/model/{{model}}/converse-stream"
        );
        let mut p = spec(
            "bedrock",
            &endpoint,
            Some("AWS_ACCESS_KEY_ID"),
            "anthropic.claude-3-5-haiku-20241022-v1:0",
            Wire::Bedrock,
        );
        p.experimental = true;
        p
    }

    /// Google Vertex AI (service-account OAuth2, Gemini wire).
    ///
    /// **Experimental**: the JWT construction and RS256 signing are
    /// structurally tested, but the token exchange and streaming path have
    /// not been verified against a live GCP project — see issue #127.
    /// Credentials: `GOOGLE_APPLICATION_CREDENTIALS` (service-account
    /// JSON), `GOOGLE_CLOUD_PROJECT`, `GOOGLE_CLOUD_REGION`.
    pub fn vertex() -> Self {
        let project = safe_env_segment("GOOGLE_CLOUD_PROJECT", "YOUR_PROJECT");
        let region = safe_env_segment("GOOGLE_CLOUD_REGION", "us-central1");
        let endpoint = format!(
            "https://{region}-aiplatform.googleapis.com/v1/projects/{project}/locations/{region}/publishers/google/models/{{model}}:streamGenerateContent?alt=sse",
        );
        let mut p = spec(
            "vertex",
            &endpoint,
            Some("GOOGLE_APPLICATION_CREDENTIALS"),
            "gemini-3.5-flash-lite",
            Wire::Vertex,
        );
        p.experimental = true;
        p
    }

    /// Deterministic in-process provider for tests and demos.
    pub fn mock() -> Self {
        spec("mock", "", None, "mock-1", Wire::Mock)
    }

    /// Builds a custom provider against any OpenAI-compatible endpoint
    /// (vLLM, LiteLLM proxy, Together, Fireworks…).
    pub fn custom(name: &str, endpoint: &str, key_env: Option<&str>, model: &str) -> Self {
        spec(name, endpoint, key_env, model, Wire::OpenAiCompat)
    }

    /// Builds an Azure OpenAI provider for a resource + deployment.
    ///
    /// Reads the key from `AZURE_OPENAI_API_KEY` and authenticates with the
    /// `api-key` header instead of a bearer token. If `resource` or
    /// `deployment` contains characters outside `[A-Za-z0-9._-]` (or is
    /// empty / `.` / `..`), the endpoint is left empty so request dispatch
    /// fails safely instead of interpolating untrusted URL syntax.
    pub fn azure_openai(resource: &str, deployment: &str) -> Self {
        let endpoint = if is_safe_url_segment(resource) && is_safe_url_segment(deployment) {
            format!(
                "https://{resource}.openai.azure.com/openai/deployments/{deployment}/chat/completions?api-version=2024-08-01-preview"
            )
        } else {
            String::new()
        };
        let mut p = spec(
            "azure",
            &endpoint,
            Some("AZURE_OPENAI_API_KEY"),
            deployment,
            Wire::OpenAiCompat,
        );
        p.auth = AuthKind::ApiKeyHeader;
        p
    }

    /// All built-in providers.
    pub fn registry() -> Vec<ProviderSpec> {
        vec![
            ProviderSpec::openai(),
            ProviderSpec::openai_responses(),
            ProviderSpec::anthropic(),
            ProviderSpec::gemini(),
            ProviderSpec::groq(),
            ProviderSpec::xai(),
            ProviderSpec::perplexity(),
            ProviderSpec::cohere(),
            ProviderSpec::deepseek(),
            ProviderSpec::mistral(),
            ProviderSpec::together(),
            ProviderSpec::fireworks(),
            ProviderSpec::cerebras(),
            ProviderSpec::sambanova(),
            ProviderSpec::deepinfra(),
            ProviderSpec::hyperbolic(),
            ProviderSpec::openrouter(),
            ProviderSpec::ollama(),
            ProviderSpec::bedrock(),
            ProviderSpec::vertex(),
            ProviderSpec::ollama_native(),
            ProviderSpec::lmstudio(),
            ProviderSpec::llamacpp(),
            ProviderSpec::vllm(),
            ProviderSpec::sglang(),
            ProviderSpec::mlx(),
            ProviderSpec::mock(),
        ]
    }

    /// Looks up a built-in provider by CLI name.
    pub fn find(name: &str) -> Option<ProviderSpec> {
        ProviderSpec::registry()
            .into_iter()
            .find(|p| *p.id == *name)
    }

    /// Parses one CLI provider argument: `id` or `id=model`.
    ///
    /// `None` when the id is not in the registry — callers name their own
    /// error context (`--list`, `llmrace_list`).
    #[must_use]
    pub fn parse(arg: &str) -> Option<ProviderSpec> {
        let (id, model) = match arg.split_once('=') {
            Some((id, m)) if !id.is_empty() && !m.is_empty() => (id, Some(m)),
            _ => (arg, None),
        };
        let mut spec = Self::find(id)?;
        if let Some(model) = model {
            spec.default_model = Arc::from(model);
        }
        Some(spec)
    }

    /// Attaches a static custom HTTP header to every request for this provider.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Attaches a custom HTTP header whose value is loaded lazily from `env_var`.
    #[must_use]
    pub fn with_header_env(mut self, name: impl Into<String>, env_var: impl Into<String>) -> Self {
        self.header_envs.push((name.into(), env_var.into()));
        self
    }

    /// `true` when the required API key and all configured header environment
    /// variables are present in the environment.
    pub fn is_available(&self) -> bool {
        let key_ok = self
            .api_key_env
            .as_ref()
            .map(|env| std::env::var(env.as_ref()).is_ok())
            .unwrap_or(true);
        key_ok
            && self
                .header_envs
                .iter()
                .all(|(_, env_var)| std::env::var(env_var).is_ok())
    }

    pub(super) fn api_key(&self) -> Result<Option<String>> {
        match &self.api_key_env {
            Some(env) => std::env::var(env.as_ref())
                .ok()
                .map(Some)
                .ok_or_else(|| Error::Config(format!("missing env var {}", env))),
            None => Ok(None),
        }
    }
}

/// Maximum number of custom HTTP headers (`headers` + `header_envs`) per provider.
pub(crate) const MAX_CUSTOM_HEADERS: usize = 32;
pub(super) const MAX_HEADER_NAME_BYTES: usize = 128;
pub(super) const MAX_HEADER_VALUE_BYTES: usize = 8 * 1024;
pub(super) const MAX_TOTAL_CUSTOM_HEADER_BYTES: usize = 32 * 1024;
const MAX_ENDPOINT_URL_BYTES: usize = 2048;

const FORBIDDEN_CUSTOM_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "te",
    "upgrade",
    "proxy-connection",
    "proxy-authenticate",
    "proxy-authorization",
    "trailer",
    "content-type",
];

/// Validates a provider endpoint URL before storing or dispatching it.
///
/// Requires an `http` or `https` URL with a non-empty host containing no
/// template braces (`{`/`}`), no embedded userinfo, no ASCII control
/// characters, and a length at most 2048 bytes. Never echoes the raw URL in
/// error messages.
pub(crate) fn validate_endpoint_url(url: &str) -> Result<()> {
    if url.is_empty() {
        return Err(Error::Config("endpoint URL must not be empty".into()));
    }
    if url.len() > MAX_ENDPOINT_URL_BYTES {
        return Err(Error::Config(format!(
            "endpoint URL exceeds {MAX_ENDPOINT_URL_BYTES} bytes"
        )));
    }
    if url.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(Error::Config(
            "endpoint URL must not contain control characters".into(),
        ));
    }
    let parsed =
        reqwest::Url::parse(url).map_err(|_| Error::Config("invalid endpoint URL".into()))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(Error::Config(format!(
            "endpoint URL must use http or https scheme (got {})",
            crate::util::redact_url(url)
        )));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(Error::Config(format!(
            "endpoint URL must not contain embedded credentials ({})",
            crate::util::redact_url(url)
        )));
    }
    match parsed.host_str() {
        Some(host) if !host.is_empty() && !host.contains('{') && !host.contains('}') => Ok(()),
        _ => Err(Error::Config(
            "endpoint URL must have a valid host without template placeholders".into(),
        )),
    }
}

fn validate_header_name(name: &str) -> Result<reqwest::header::HeaderName> {
    if name.is_empty() {
        return Err(Error::Config("custom header name must not be empty".into()));
    }
    if name.len() > MAX_HEADER_NAME_BYTES {
        return Err(Error::Config(format!(
            "custom header name exceeds {MAX_HEADER_NAME_BYTES} bytes"
        )));
    }
    if name.chars().any(char::is_whitespace) {
        return Err(Error::Config(
            "custom header name must not contain whitespace".into(),
        ));
    }
    let header_name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| Error::Config("invalid custom header name".into()))?;
    let lower = header_name.as_str();
    if FORBIDDEN_CUSTOM_HEADERS.contains(&lower) {
        return Err(Error::Config(format!(
            "custom header '{lower}' is forbidden (framing/hop-by-hop header)"
        )));
    }
    Ok(header_name)
}

fn validate_header_value(header_name: &reqwest::header::HeaderName, value: &str) -> Result<()> {
    if value.len() > MAX_HEADER_VALUE_BYTES {
        return Err(Error::Config(format!(
            "value for custom header '{}' exceeds {MAX_HEADER_VALUE_BYTES} bytes",
            header_name.as_str()
        )));
    }
    reqwest::header::HeaderValue::from_str(value).map_err(|_| {
        Error::Config(format!(
            "invalid value for custom header '{}'",
            header_name.as_str()
        ))
    })?;
    Ok(())
}

fn validate_env_var_name(header_name: &reqwest::header::HeaderName, env_var: &str) -> Result<()> {
    if env_var.is_empty() {
        return Err(Error::Config(format!(
            "env var name for custom header '{}' must not be empty",
            header_name.as_str()
        )));
    }
    if env_var.len() > MAX_HEADER_NAME_BYTES {
        return Err(Error::Config(format!(
            "env var name for custom header '{}' exceeds {MAX_HEADER_NAME_BYTES} bytes",
            header_name.as_str()
        )));
    }
    if env_var.contains('=') || env_var.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Error::Config(format!(
            "invalid env var name for custom header '{}'",
            header_name.as_str()
        )));
    }
    Ok(())
}

/// Parses one CLI `--header` argument in `Name: Value` form.
///
/// Splits on the first `:`, trims spaces/tabs around the header name and
/// leading spaces/tabs from the value, and validates both name and value
/// without ever echoing header values in error messages.
pub(crate) fn parse_cli_header(raw: &str) -> Result<(String, String)> {
    let (raw_name, raw_value) = raw
        .split_once(':')
        .ok_or_else(|| Error::Config("invalid header format: expected 'Name: Value'".into()))?;
    let name = raw_name.trim_matches([' ', '\t']);
    let value = raw_value.trim_start_matches([' ', '\t']);
    let header_name = validate_header_name(name)?;
    validate_header_value(&header_name, value)?;
    Ok((name.to_string(), value.to_string()))
}

/// Validates static custom headers and environment-backed custom headers.
///
/// Enforces count, per-field length, total size, RFC 9110 header name/value
/// syntax, forbidden framing/hop-by-hop headers, env var name syntax, and
/// case-insensitive uniqueness across both lists. Never echoes header values
/// in error messages.
pub(crate) fn validate_custom_headers(
    headers: &[(String, String)],
    header_envs: &[(String, String)],
) -> Result<()> {
    if headers.len().saturating_add(header_envs.len()) > MAX_CUSTOM_HEADERS {
        return Err(Error::Config(format!(
            "too many custom headers (max {MAX_CUSTOM_HEADERS})"
        )));
    }
    let mut seen = std::collections::HashSet::with_capacity(headers.len() + header_envs.len());
    let mut total_bytes: usize = 0;

    for (name, value) in headers {
        let header_name = validate_header_name(name)?;
        validate_header_value(&header_name, value)?;
        if !seen.insert(header_name.clone()) {
            return Err(Error::Config(format!(
                "duplicate custom header '{}'",
                header_name.as_str()
            )));
        }
        total_bytes = total_bytes
            .saturating_add(name.len())
            .saturating_add(value.len());
        if total_bytes > MAX_TOTAL_CUSTOM_HEADER_BYTES {
            return Err(Error::Config(format!(
                "custom headers exceed {MAX_TOTAL_CUSTOM_HEADER_BYTES} total bytes"
            )));
        }
    }

    for (name, env_var) in header_envs {
        let header_name = validate_header_name(name)?;
        validate_env_var_name(&header_name, env_var)?;
        if !seen.insert(header_name.clone()) {
            return Err(Error::Config(format!(
                "duplicate custom header '{}'",
                header_name.as_str()
            )));
        }
        total_bytes = total_bytes.saturating_add(name.len());
        if total_bytes > MAX_TOTAL_CUSTOM_HEADER_BYTES {
            return Err(Error::Config(format!(
                "custom headers exceed {MAX_TOTAL_CUSTOM_HEADER_BYTES} total bytes"
            )));
        }
    }

    Ok(())
}

/// Validates that `s` is safe to interpolate as a URL host label or path
/// segment without injecting delimiters (`/`, `@`, `:`, `?`, `#`, whitespace)
/// or path traversal (`"."`, `".."`).
pub(super) fn is_safe_url_segment(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Reads an environment variable for URL interpolation, falling back to
/// `default` when absent or containing unsafe URL characters.
pub(super) fn safe_env_segment(var: &str, default: &str) -> String {
    std::env::var(var)
        .ok()
        .filter(|v| is_safe_url_segment(v))
        .unwrap_or_else(|| default.to_string())
}

fn spec(id: &str, endpoint: &str, key_env: Option<&str>, model: &str, wire: Wire) -> ProviderSpec {
    ProviderSpec {
        id: Arc::from(id),
        display_name: Arc::from(id),
        endpoint: Arc::from(endpoint),
        api_key_env: key_env.map(Arc::from),
        default_model: Arc::from(model),
        wire,
        auth: AuthKind::default(),
        opt_in: false,
        experimental: false,
        headers: Vec::new(),
        header_envs: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_segment_allowlist_accepts_valid_and_rejects_injection() {
        for ok in ["us-east-1", "us-central1", "my-proj_1.0", "gpt-4o-mini"] {
            assert!(is_safe_url_segment(ok), "should accept {ok}");
        }
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a@evil.com",
            "a:8080",
            "a?x=1",
            "a#frag",
            "us east 1",
            "us-east-1\n",
        ] {
            assert!(!is_safe_url_segment(bad), "should reject {bad:?}");
        }
    }

    #[test]
    fn azure_openai_refuses_unsafe_resource_or_deployment() {
        let ok = ProviderSpec::azure_openai("my-resource", "gpt-4o-deploy");
        assert_eq!(
            ok.endpoint.as_ref(),
            "https://my-resource.openai.azure.com/openai/deployments/gpt-4o-deploy/chat/completions?api-version=2024-08-01-preview"
        );
        let bad_res = ProviderSpec::azure_openai("evil.com#", "deploy");
        assert!(bad_res.endpoint.is_empty(), "got {}", bad_res.endpoint);
        let bad_dep = ProviderSpec::azure_openai("res", "../admin");
        assert!(bad_dep.endpoint.is_empty(), "got {}", bad_dep.endpoint);
    }

    #[test]
    fn ollama_native_sambanova_and_vllm_specs_and_registry_lookup() {
        let ollama_native = ProviderSpec::ollama_native();
        assert_eq!(ollama_native.id.as_ref(), "ollama-native");
        assert_eq!(
            ollama_native.endpoint.as_ref(),
            "http://localhost:11434/api/chat"
        );
        assert!(ollama_native.api_key_env.is_none());
        assert_eq!(ollama_native.default_model.as_ref(), "llama3.2");
        assert_eq!(ollama_native.wire, Wire::Ollama);
        assert!(ollama_native.opt_in);
        assert!(!ollama_native.experimental);

        // Existing OpenAI-compatible ollama entry must remain untouched.
        let ollama_compat = ProviderSpec::ollama();
        assert_eq!(ollama_compat.id.as_ref(), "ollama");
        assert_eq!(
            ollama_compat.endpoint.as_ref(),
            "http://localhost:11434/v1/chat/completions"
        );
        assert_eq!(ollama_compat.wire, Wire::OpenAiCompat);
        assert!(!ollama_compat.opt_in);

        let sambanova = ProviderSpec::sambanova();
        assert_eq!(sambanova.id.as_ref(), "sambanova");
        assert_eq!(
            sambanova.endpoint.as_ref(),
            "https://api.sambanova.ai/v1/chat/completions"
        );
        assert_eq!(sambanova.api_key_env.as_deref(), Some("SAMBANOVA_API_KEY"));
        assert_eq!(sambanova.default_model.as_ref(), "gpt-oss-120b");
        assert_eq!(sambanova.wire, Wire::OpenAiCompat);
        assert!(!sambanova.opt_in);
        assert!(!sambanova.experimental);

        let vllm = ProviderSpec::vllm();
        assert_eq!(vllm.id.as_ref(), "vllm");
        assert_eq!(
            vllm.endpoint.as_ref(),
            "http://localhost:8000/v1/chat/completions"
        );
        assert!(vllm.api_key_env.is_none());
        assert_eq!(vllm.default_model.as_ref(), "default");
        assert_eq!(vllm.wire, Wire::OpenAiCompat);
        assert!(vllm.opt_in);
        assert!(!vllm.experimental);

        assert_eq!(
            ProviderSpec::find("ollama-native").map(|p| p.wire),
            Some(Wire::Ollama)
        );
        assert_eq!(
            ProviderSpec::find("sambanova").map(|p| p.wire),
            Some(Wire::OpenAiCompat)
        );
        assert_eq!(
            ProviderSpec::find("vllm").map(|p| p.wire),
            Some(Wire::OpenAiCompat)
        );

        let sglang = ProviderSpec::sglang();
        assert_eq!(sglang.id.as_ref(), "sglang");
        assert_eq!(
            sglang.endpoint.as_ref(),
            "http://localhost:30000/v1/chat/completions"
        );
        assert!(sglang.api_key_env.is_none());
        assert_eq!(sglang.default_model.as_ref(), "default");
        assert_eq!(sglang.wire, Wire::OpenAiCompat);
        assert!(sglang.opt_in);
        assert!(!sglang.experimental);
        assert_eq!(
            ProviderSpec::find("sglang").map(|p| p.wire),
            Some(Wire::OpenAiCompat)
        );
        let parsed_sglang = ProviderSpec::parse("sglang=Qwen/Qwen2.5-7B-Instruct").expect("sglang");
        assert_eq!(parsed_sglang.id.as_ref(), "sglang");
        assert_eq!(
            parsed_sglang.default_model.as_ref(),
            "Qwen/Qwen2.5-7B-Instruct"
        );

        let mlx = ProviderSpec::mlx();
        assert_eq!(mlx.id.as_ref(), "mlx");
        assert_eq!(
            mlx.endpoint.as_ref(),
            "http://localhost:8080/v1/chat/completions"
        );
        assert!(mlx.api_key_env.is_none());
        assert_eq!(mlx.default_model.as_ref(), "default_model");
        assert_eq!(mlx.wire, Wire::OpenAiCompat);
        assert!(mlx.opt_in);
        assert!(!mlx.experimental);
        assert_eq!(
            ProviderSpec::find("mlx").map(|p| p.wire),
            Some(Wire::OpenAiCompat)
        );
        let parsed_mlx =
            ProviderSpec::parse("mlx=mlx-community/Qwen2.5-7B-Instruct-4bit").expect("mlx");
        assert_eq!(parsed_mlx.id.as_ref(), "mlx");
        assert_eq!(
            parsed_mlx.default_model.as_ref(),
            "mlx-community/Qwen2.5-7B-Instruct-4bit"
        );

        let parsed_ollama = ProviderSpec::parse("ollama-native=qwen3:8b").expect("ollama-native");
        assert_eq!(parsed_ollama.wire, Wire::Ollama);
        assert_eq!(parsed_ollama.default_model.as_ref(), "qwen3:8b");

        let parsed_samba = ProviderSpec::parse("sambanova=DeepSeek-R1").expect("sambanova");
        assert_eq!(parsed_samba.id.as_ref(), "sambanova");
        assert_eq!(parsed_samba.default_model.as_ref(), "DeepSeek-R1");

        let parsed_vllm = ProviderSpec::parse("vllm=Qwen/Qwen2.5-7B-Instruct").expect("vllm");
        assert_eq!(parsed_vllm.id.as_ref(), "vllm");
        assert_eq!(
            parsed_vllm.default_model.as_ref(),
            "Qwen/Qwen2.5-7B-Instruct"
        );
    }

    #[test]
    fn provider_spec_debug_redacts_header_values_and_keeps_env_names() {
        let spec = ProviderSpec::openai()
            .with_header("X-Gateway-Secret", "super-secret-value-999")
            .with_header_env("X-Org-Token", "MY_ORG_TOKEN_ENV");
        let rendered = format!("{spec:?}");
        assert!(
            !rendered.contains("super-secret-value-999"),
            "Debug must never leak static header values: {rendered}"
        );
        assert!(rendered.contains("X-Gateway-Secret"), "{rendered}");
        assert!(rendered.contains("[REDACTED]"), "{rendered}");
        assert!(rendered.contains("X-Org-Token"), "{rendered}");
        assert!(rendered.contains("MY_ORG_TOKEN_ENV"), "{rendered}");
    }

    #[test]
    fn is_available_requires_all_header_envs_to_be_present() {
        let missing_env = "LLMRACE_TEST_UNSET_HEADER_ENV_4291";
        let spec = ProviderSpec::ollama().with_header_env("X-Tenant", missing_env);
        assert!(
            !spec.is_available(),
            "provider with missing header_env must not report available"
        );

        let present = ProviderSpec::ollama().with_header_env("X-Path", "PATH");
        assert!(
            present.is_available(),
            "keyless provider with present header_env must report available"
        );
    }

    #[test]
    fn validate_endpoint_url_accepts_valid_and_rejects_unsafe_urls() {
        for ok in [
            "https://api.openai.com/v1/chat/completions",
            "http://localhost:11434/v1/chat/completions",
            "http://127.0.0.1:8080/v1/chat/completions",
            "http://[::1]:8080/v1/chat/completions",
            "https://generativelanguage.googleapis.com/v1beta/models/{model}:streamGenerateContent?alt=sse",
            "https://bedrock-runtime.us-east-1.amazonaws.com/model/{model}/converse-stream",
        ] {
            assert!(
                validate_endpoint_url(ok).is_ok(),
                "expected valid endpoint URL: {ok}"
            );
        }

        let too_long = format!("https://example.com/{}", "a".repeat(2048));
        for bad in [
            "",
            too_long.as_str(),
            "file:///etc/passwd",
            "ftp://example.com/v1",
            "javascript:alert(1)",
            "https://user:supersecret@example.com/v1/chat/completions",
            "https://user@example.com/v1/chat/completions",
            "https://:secret@example.com/v1/chat/completions",
            "https://example.com/v1\r\nX-Injected: 1",
            "https://example.com/v1\0null",
            "https://example.com/v1\x7fdel",
            "https://{model}.example.com/v1/chat/completions",
            "https://api.{model}/v1",
            "not-a-url",
        ] {
            let err = validate_endpoint_url(bad)
                .expect_err(&format!("expected error for endpoint URL: {bad:?}"));
            let msg = err.to_string();
            assert!(
                !msg.contains("supersecret"),
                "error must not echo embedded credentials: {msg}"
            );
        }
    }

    #[test]
    fn parse_cli_header_parses_trims_and_never_echoes_values() {
        assert_eq!(
            parse_cli_header("X-Tenant-Id: acme").expect("simple"),
            ("X-Tenant-Id".to_string(), "acme".to_string())
        );
        assert_eq!(
            parse_cli_header("  X-Custom \t : \t  foo:bar:baz").expect("trimmed + colons"),
            ("X-Custom".to_string(), "foo:bar:baz".to_string())
        );
        assert_eq!(
            parse_cli_header("X-Empty:").expect("empty value"),
            ("X-Empty".to_string(), String::new())
        );

        for bad in [
            "no-colon-secret-123",
            ": secret-123",
            "   : secret-123",
            "Bad Name: secret-123",
            "X-Bad\r\n: secret-123",
            ":authority: secret-123",
            "Host: secret-123.evil.com",
            "Content-Type: secret-123",
            "X-Custom: secret-123\r\nEvil: 1",
            "X-Custom: secret-123\0",
        ] {
            let err = parse_cli_header(bad).expect_err(&format!("expected error for {bad:?}"));
            let msg = err.to_string();
            assert!(
                !msg.contains("secret-123"),
                "parse_cli_header error must never echo header value: {msg}"
            );
        }
    }

    #[test]
    fn validate_custom_headers_enforces_forbidden_duplicates_limits_and_env_names() {
        // Forbidden framing/hop-by-hop headers (case-insensitive)
        for forbidden in [
            "Host",
            "content-length",
            "Transfer-Encoding",
            "Connection",
            "Keep-Alive",
            "TE",
            "Upgrade",
            "Proxy-Connection",
            "Proxy-Authenticate",
            "Proxy-Authorization",
            "Trailer",
            "Content-Type",
        ] {
            assert!(
                validate_custom_headers(&[(forbidden.into(), "v".into())], &[]).is_err(),
                "should reject forbidden static header {forbidden}"
            );
            assert!(
                validate_custom_headers(&[], &[(forbidden.into(), "MY_ENV".into())]).is_err(),
                "should reject forbidden env header {forbidden}"
            );
        }

        // Case-insensitive duplicates within headers, within header_envs, and across both
        assert!(validate_custom_headers(
            &[
                ("X-Tenant".into(), "a".into()),
                ("x-tenant".into(), "b".into()),
            ],
            &[]
        )
        .is_err());
        assert!(validate_custom_headers(
            &[],
            &[
                ("X-Tenant".into(), "ENV_A".into()),
                ("x-tenant".into(), "ENV_B".into()),
            ]
        )
        .is_err());
        assert!(validate_custom_headers(
            &[("X-Tenant".into(), "a".into())],
            &[("x-tenant".into(), "ENV_B".into())]
        )
        .is_err());

        // Count cap (MAX_CUSTOM_HEADERS = 32)
        let ok_headers: Vec<(String, String)> = (0..MAX_CUSTOM_HEADERS)
            .map(|i| (format!("X-H-{i}"), "ok".into()))
            .collect();
        assert!(validate_custom_headers(&ok_headers, &[]).is_ok());
        assert!(
            validate_custom_headers(&ok_headers, &[("X-Extra".into(), "EXTRA_ENV".into())])
                .is_err()
        );

        // Name / value / total size caps
        assert!(validate_custom_headers(&[("x".repeat(129), "v".into())], &[]).is_err());
        let secret_big = format!("secret-marker-{}", "a".repeat(8 * 1024));
        let err = validate_custom_headers(&[("X-Big".into(), secret_big)], &[])
            .expect_err("oversized value");
        assert!(!err.to_string().contains("secret-marker"));

        // Total > 32 KiB across 5 headers of 7 KiB each
        let big_val = "v".repeat(7 * 1024);
        let many_big: Vec<(String, String)> = (0..5)
            .map(|i| (format!("X-Big-{i}"), big_val.clone()))
            .collect();
        assert!(validate_custom_headers(&many_big, &[]).is_err());

        // Invalid env var names
        for bad_env in [
            "",
            "BAD=NAME",
            "BAD NAME",
            "BAD\tNAME",
            "BAD\0NAME",
            "BAD\nNAME",
            &"A".repeat(129),
        ] {
            assert!(
                validate_custom_headers(&[], &[("X-Ok".into(), bad_env.into())]).is_err(),
                "should reject env var name {bad_env:?}"
            );
        }
    }

    /// Defaults that providers have shut down (or, for `gpt-4o-mini`, stop
    /// serving on 2027-01-14). A bare `llmrace <provider>` with one of these
    /// fails on every request, so none may come back as a default.
    #[test]
    fn no_default_model_is_retired() {
        const RETIRED: &[&str] = &[
            "claude-3-5-haiku-latest",
            "gpt-4o-mini",
            "llama-3.3-70b-versatile",
            "meta-llama/Llama-3.3-70B-Instruct-Turbo",
            "Meta-Llama-3.3-70B-Instruct",
            "llama-3.3-70b",
            "deepseek-chat",
            "grok-3-mini",
        ];
        for spec in ProviderSpec::registry() {
            assert!(
                !RETIRED.contains(&spec.default_model.as_ref()),
                "{} defaults to retired model {}",
                spec.id,
                spec.default_model
            );
        }
    }

    #[test]
    fn current_cloud_defaults_have_builtin_pricing() {
        for id in [
            "openai",
            "openai-responses",
            "anthropic",
            "groq",
            "deepseek",
            "together",
            "cerebras",
            "sambanova",
            "deepinfra",
            "xai",
            "openrouter",
        ] {
            let spec = ProviderSpec::find(id).expect("registered provider");
            assert!(
                crate::cost::pricing(&spec.id, &spec.default_model).is_some(),
                "{id}/{} has no built-in price",
                spec.default_model
            );
        }
    }
}
