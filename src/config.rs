//! Named benchmark profiles and custom providers loaded from `llmrace.toml`.
//!
//! Lookup order: `./llmrace.toml`, then `$XDG_CONFIG_HOME/llmrace/config.toml`
//! (falling back to `~/.config/llmrace/config.toml`, and on Windows
//! `%APPDATA%\llmrace\config.toml` / `%USERPROFILE%\.config\llmrace\config.toml`).
//! Profile values are merged with CLI flags: explicit CLI flags win over the
//! profile, and the profile wins over built-in defaults.

use crate::error::{Error, Result};
use crate::provider::{AuthKind, ProviderSpec, Wire};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;

const MAX_CONFIG_BYTES: usize = 1024 * 1024;
const MAX_CUSTOM_PROVIDERS: usize = 64;

/// One custom provider entry inside the config file's `[providers.<name>]` table.
///
/// Static `headers` values are redacted in [`std::fmt::Debug`] output. Prefer
/// `header_envs` for credentials so secrets stay out of `llmrace.toml`.
#[derive(Clone, Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CustomProviderConfig {
    /// Absolute `http` or `https` endpoint URL.
    pub endpoint: String,
    /// Default model when none is supplied via `name=model` or `--model`.
    #[serde(default)]
    pub model: Option<String>,
    /// Environment variable holding the API key, if required.
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// Streaming wire protocol (`chat`, `openai`, `responses`, `anthropic`,
    /// `gemini`, `cohere`, or `ollama`; defaults to `chat`).
    #[serde(default)]
    pub wire: Option<String>,
    /// Authentication header style (`bearer` or `api-key`; defaults to `bearer`).
    #[serde(default)]
    pub auth: Option<String>,
    /// Additional static HTTP headers (`Header-Name = "value"`).
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Additional HTTP headers whose values are loaded from environment
    /// variables at request time (`Header-Name = "ENV_VAR"`).
    #[serde(default)]
    pub header_envs: BTreeMap<String, String>,
}

impl std::fmt::Debug for CustomProviderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted_headers: BTreeMap<&str, &str> = self
            .headers
            .keys()
            .map(|k| (k.as_str(), "[REDACTED]"))
            .collect();
        f.debug_struct("CustomProviderConfig")
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
            .field("api_key_env", &self.api_key_env)
            .field("wire", &self.wire)
            .field("auth", &self.auth)
            .field("headers", &redacted_headers)
            .field("header_envs", &self.header_envs)
            .finish()
    }
}

/// One named profile inside the config file's `[profiles.<name>]` table.
///
/// Unknown keys are rejected so typos (`run` instead of `runs`) fail loudly
/// instead of silently falling back to defaults.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// Providers to race (CLI ids).
    #[serde(default)]
    pub providers: Vec<String>,
    /// Model override for every provider.
    #[serde(default)]
    pub model: Option<String>,
    /// Prompt text.
    #[serde(default)]
    pub prompt: Option<String>,
    /// Measured rounds per provider.
    #[serde(default)]
    pub runs: Option<usize>,
    /// Warmup rounds excluded from statistics.
    #[serde(default)]
    pub warmup: Option<usize>,
    /// What warmup rounds send (`same-prompt` or `probe`).
    #[serde(default)]
    pub warmup_mode: Option<String>,
    /// Concurrent requests per provider per round.
    #[serde(default)]
    pub concurrency: Option<usize>,
    /// Target open-loop arrival rate in requests per second (`0.01..=10000`;
    /// integers are accepted). Mutually exclusive with `concurrency > 1`.
    #[serde(default, deserialize_with = "crate::util::de_opt_f64")]
    pub rps: Option<f64>,
    /// Open-loop arrival distribution (`constant` or `poisson`; requires `rps`).
    #[serde(default)]
    pub arrival: Option<String>,
    /// Maximum concurrent in-flight requests per lane in open-loop mode
    /// (`1..=1024`; requires `rps`).
    #[serde(default)]
    pub max_in_flight: Option<usize>,
    /// Sampling cap passed as max_tokens.
    #[serde(default)]
    pub max_tokens: Option<u64>,
    /// Per-request timeout in seconds.
    #[serde(default)]
    pub timeout: Option<u64>,
    /// Additional attempts for failed rounds.
    #[serde(default)]
    pub retries: Option<usize>,
    /// Sampling temperature (`0.0` is valid; integers are accepted).
    #[serde(default, deserialize_with = "crate::util::de_opt_f64")]
    pub temperature: Option<f64>,
    /// Nucleus sampling top-p.
    #[serde(default, deserialize_with = "crate::util::de_opt_f64")]
    pub top_p: Option<f64>,
    /// Deterministic seed for providers that support one.
    #[serde(default)]
    pub seed: Option<u64>,
    /// Pin unset sampling fields (`temperature = 0`, `top_p = 1`, `seed = 0`).
    #[serde(default)]
    pub reproducible: Option<bool>,
    /// System prompt prepended to every request.
    #[serde(default)]
    pub system: Option<String>,
    /// Require JSON object output where supported.
    #[serde(default)]
    pub json_output: Option<bool>,
    /// Path to a JSON Schema file for structured output.
    #[serde(default)]
    pub response_schema: Option<String>,
    /// Unified reasoning effort tier (`off`, `minimal`, `low`, `medium`, `high`).
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    /// Explicit thinking token budget (`0` disables thinking where supported).
    #[serde(default)]
    pub thinking_budget: Option<u64>,
    /// Prompt prefix caching breakpoint TTL (`5m` or `1h`).
    #[serde(default)]
    pub prompt_cache: Option<String>,
    /// Path to a shared JSONL workload file.
    #[serde(default)]
    pub workload: Option<String>,
    /// Curated built-in benchmark preset (`coding`, `reasoning`, `tool-use`,
    /// `json-strict`, `rag-cache`). Mutually exclusive with `workload`.
    #[serde(default)]
    pub preset: Option<String>,
    /// Built-in tool task name (`weather`, `math`, `lookup`).
    #[serde(default)]
    pub tools: Option<String>,
    /// Maximum tolerated mean TTFB in milliseconds.
    #[serde(default, deserialize_with = "crate::util::de_opt_f64")]
    pub max_ttfb: Option<f64>,
    /// Maximum tolerated regression percentage against a baseline.
    #[serde(default, deserialize_with = "crate::util::de_opt_f64")]
    pub max_regression: Option<f64>,
    /// Require statistical significance (Welch p < 0.05) to fail a regression gate.
    #[serde(default)]
    pub require_significance: Option<bool>,
    /// Fail a significance gate when a breached metric lacks a usable test.
    #[serde(default)]
    pub fail_on_inconclusive: Option<bool>,
    /// Composite winner scoring weights (e.g. `ttfb=30,tps=40,p95=30`).
    #[serde(default)]
    pub weights: Option<String>,
    /// LLM judge provider for post-race response grading (`"provider"` or
    /// `"provider=model"`, e.g. `"openai=gpt-4o-mini"` or `"ollama=llama3.2:1b"`).
    #[serde(default)]
    pub judge: Option<String>,
    /// Grading rubric evaluated by the configured LLM judge (max 8192 bytes).
    #[serde(default)]
    pub rubric: Option<String>,
    /// Multi-metric SLO policy evaluated as a CI gate (`[profiles.<name>.slo]`).
    #[serde(default)]
    pub slo: Option<crate::gates::SloPolicy>,
}

/// Root of a `llmrace.toml` file.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Named profiles.
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
    /// Custom provider definitions (`[providers.<name>]`).
    #[serde(default)]
    pub providers: BTreeMap<String, CustomProviderConfig>,
    /// Custom prompt variants for `--sweep` (name → prompt; override
    /// built-ins by name).
    #[serde(default)]
    pub variants: BTreeMap<String, String>,
    /// Custom per-model token pricing overrides (`[pricing]` table mapping
    /// `"provider/model"` to shorthand `"in:out[:cached[:write[:write_1h]]]"`
    /// strings or `{ input, output, cache_read?, cache_write?, cache_write_1h? }`).
    #[serde(default, deserialize_with = "crate::cost::deserialize_pricing_map")]
    pub pricing: BTreeMap<String, crate::cost::TokenRates>,
}

impl Config {
    /// Parses and validates config TOML text.
    pub fn from_toml_str(raw: &str) -> Result<Self> {
        let config: Self = toml::from_str(raw).map_err(|e| {
            Error::Config(format!(
                "invalid llmrace.toml: {}",
                crate::util::format_toml_error(raw, &e)
            ))
        })?;
        config.validate()?;
        Ok(config)
    }

    /// Returns `true` when the configuration defines no profiles, custom
    /// providers, variants, or pricing overrides.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.profiles.is_empty()
            && self.providers.is_empty()
            && self.variants.is_empty()
            && self.pricing.is_empty()
    }

    /// Builds a validated scoped [`crate::cost::PriceBook`] from `[pricing]`.
    pub fn price_book(&self) -> Result<crate::cost::PriceBook> {
        let mut book = crate::cost::PriceBook::new();
        if self.pricing.len() > crate::cost::MAX_PRICE_ENTRIES {
            return Err(Error::Config(format!(
                "llmrace.toml defines {} pricing overrides (maximum {})",
                self.pricing.len(),
                crate::cost::MAX_PRICE_ENTRIES
            )));
        }
        let mut seen = std::collections::BTreeSet::new();
        for (raw_key, rates) in &self.pricing {
            let key = crate::cost::validate_price_key(raw_key)?;
            if !seen.insert(key.clone()) {
                return Err(Error::Config(format!(
                    "duplicate pricing key '{key}' in llmrace.toml"
                )));
            }
            rates.validate()?;
            book.insert(key, *rates);
        }
        Ok(book)
    }

    /// Loads the first existing config file from the standard locations.
    ///
    /// Returns an empty config when no file exists. Non-regular files (such as
    /// directories or FIFOs), oversized files (> 1 MiB), invalid UTF-8, and
    /// TOML/validation errors are propagated.
    pub fn discover() -> Result<Self> {
        for path in candidate_paths() {
            match crate::util::read_regular_file_bounded(&path, MAX_CONFIG_BYTES, "config") {
                Ok(raw) => return Self::from_toml_str(&raw),
                Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(Config::default())
    }

    /// Resolves a custom provider declared under `[providers.<name>]` from a
    /// CLI argument (`id` or `id=model`).
    ///
    /// Returns `Ok(None)` when `id` is not declared in [`Self::providers`].
    /// Does not read environment variables; credential and `header_envs`
    /// resolution happens lazily at request time.
    pub fn provider_spec(&self, arg: &str) -> Result<Option<ProviderSpec>> {
        let (id, model_override) = match arg.split_once('=') {
            Some((id, m)) if !id.is_empty() && !m.is_empty() => (id, Some(m)),
            _ => (arg, None),
        };
        let Some(cfg) = self.providers.get(id) else {
            return Ok(None);
        };
        let (wire, auth, headers, header_envs) = validate_custom_provider(id, cfg)?;
        let default_model = model_override.or(cfg.model.as_deref()).unwrap_or("default");
        let mut spec =
            ProviderSpec::custom(id, &cfg.endpoint, cfg.api_key_env.as_deref(), default_model);
        spec.wire = wire;
        spec.auth = auth;
        spec.opt_in = true;
        spec.experimental = false;
        spec.headers = headers;
        spec.header_envs = header_envs;
        crate::provider::check_spec_header_collisions(&spec)?;
        Ok(Some(spec))
    }

    /// Returns a profile by name, erroring with the available names otherwise.
    pub fn profile(&self, name: &str) -> Result<&Profile> {
        self.profiles.get(name).ok_or_else(|| {
            Error::Config(format!(
                "profile '{name}' not found; available: {}",
                self.available()
            ))
        })
    }

    /// Comma-separated profile names (empty string when none).
    pub fn available(&self) -> String {
        self.profiles.keys().cloned().collect::<Vec<_>>().join(", ")
    }

    fn validate(&self) -> Result<()> {
        if self.providers.len() > MAX_CUSTOM_PROVIDERS {
            return Err(Error::Config(format!(
                "llmrace.toml defines {} custom providers (maximum {MAX_CUSTOM_PROVIDERS})",
                self.providers.len()
            )));
        }
        for (id, cfg) in &self.providers {
            let _ = validate_custom_provider(id, cfg)?;
        }
        for (name, p) in &self.profiles {
            validate_profile(name, p, &self.providers)?;
        }
        let _ = self.price_book()?;
        Ok(())
    }
}

/// Inputs for building a validated custom endpoint [`ProviderSpec`] (for
/// example from CLI `--endpoint` / `--header` / `--auth-header` flags).
#[derive(Clone, Default)]
pub struct CustomEndpointSpec<'a> {
    /// Custom provider identifier.
    pub name: &'a str,
    /// Absolute HTTP(S) endpoint URL.
    pub endpoint: &'a str,
    /// Optional environment variable name holding the provider API key.
    pub api_key_env: Option<&'a str>,
    /// Default model identifier sent on requests.
    pub model: &'a str,
    /// Optional wire protocol name (`chat`, `openai`, `responses`, `anthropic`,
    /// `gemini`, `cohere`, `ollama`). Defaults to OpenAI-compatible chat.
    pub wire: Option<&'a str>,
    /// Optional auth header style (`bearer` or `api-key`). Defaults to `bearer`.
    pub auth: Option<&'a str>,
    /// Raw `KEY:VALUE` custom header strings.
    pub raw_headers: &'a [String],
}

impl std::fmt::Debug for CustomEndpointSpec<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted_headers: Vec<(&str, &str)> = self
            .raw_headers
            .iter()
            .map(|raw| {
                let name = raw.split_once(':').map(|(k, _)| k.trim()).unwrap_or("");
                (name, "[REDACTED]")
            })
            .collect();
        f.debug_struct("CustomEndpointSpec")
            .field("name", &self.name)
            .field("endpoint", &self.endpoint)
            .field("api_key_env", &self.api_key_env)
            .field("model", &self.model)
            .field("wire", &self.wire)
            .field("auth", &self.auth)
            .field("raw_headers", &redacted_headers)
            .finish()
    }
}

/// Builds and validates a custom [`ProviderSpec`] from a [`CustomEndpointSpec`].
pub fn build_custom_provider_spec(input: &CustomEndpointSpec<'_>) -> Result<ProviderSpec> {
    if input.name.is_empty() || input.name.len() > 64 || input.name.chars().any(char::is_control) {
        return Err(Error::Config("invalid custom provider name".into()));
    }
    if input.model.is_empty()
        || input.model.len() > 256
        || input.model.chars().any(char::is_control)
    {
        return Err(Error::Config(format!(
            "custom provider '{}': invalid model",
            input.name
        )));
    }
    crate::provider::validate_endpoint_url(input.endpoint)?;
    if let Some(env) = input.api_key_env {
        validate_env_name(input.name, "api_key_env", env)?;
    }
    let parsed_wire = parse_custom_wire(input.wire)?;
    let parsed_auth = parse_custom_auth(input.auth)?;
    if input.raw_headers.len() > crate::provider::MAX_CUSTOM_HEADERS {
        return Err(Error::Config(format!(
            "too many custom headers ({}; maximum {})",
            input.raw_headers.len(),
            crate::provider::MAX_CUSTOM_HEADERS
        )));
    }
    let mut headers = Vec::with_capacity(input.raw_headers.len());
    for raw in input.raw_headers {
        headers.push(crate::provider::parse_cli_header(raw)?);
    }
    crate::provider::validate_custom_headers(&headers, &[])?;

    let mut spec = ProviderSpec::custom(input.name, input.endpoint, input.api_key_env, input.model);
    spec.wire = parsed_wire;
    spec.auth = parsed_auth;
    spec.opt_in = true;
    spec.experimental = false;
    spec.headers = headers;
    crate::provider::check_spec_header_collisions(&spec)?;
    Ok(spec)
}

fn is_valid_provider_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if bytes.len() > 64 || !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .skip(1)
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

fn parse_custom_wire(wire: Option<&str>) -> Result<Wire> {
    match wire {
        None | Some("chat") | Some("openai") => Ok(Wire::OpenAiCompat),
        Some("responses") => Ok(Wire::OpenAiResponses),
        Some("anthropic") => Ok(Wire::Anthropic),
        Some("gemini") => Ok(Wire::Gemini),
        Some("cohere") => Ok(Wire::Cohere),
        Some("ollama") => Ok(Wire::Ollama),
        Some(other) => Err(Error::Config(format!(
            "unsupported wire '{other}' (expected chat, openai, responses, anthropic, gemini, cohere, or ollama)"
        ))),
    }
}

fn parse_custom_auth(auth: Option<&str>) -> Result<AuthKind> {
    match auth {
        None | Some("bearer") => Ok(AuthKind::Bearer),
        Some("api-key") => Ok(AuthKind::ApiKeyHeader),
        Some(other) => Err(Error::Config(format!(
            "unsupported auth '{other}' (expected bearer or api-key)"
        ))),
    }
}

fn validate_env_name(id: &str, field: &str, env: &str) -> Result<()> {
    if env.is_empty()
        || env.len() > 128
        || env.contains('=')
        || env
            .chars()
            .any(|c| c == '\0' || c.is_control() || c.is_whitespace())
    {
        return Err(Error::Config(format!(
            "custom provider '{id}': invalid {field}"
        )));
    }
    Ok(())
}

type ValidatedCustomProvider = (Wire, AuthKind, Vec<(String, String)>, Vec<(String, String)>);

fn validate_custom_provider(
    id: &str,
    cfg: &CustomProviderConfig,
) -> Result<ValidatedCustomProvider> {
    if !is_valid_provider_id(id) {
        return Err(Error::Config(format!(
            "invalid custom provider id '{id}' (use 1..=64 chars: [a-z0-9][a-z0-9_-]*)"
        )));
    }
    if ProviderSpec::find(id).is_some() {
        return Err(Error::Config(format!(
            "custom provider '{id}' conflicts with a built-in provider"
        )));
    }
    crate::provider::validate_endpoint_url(&cfg.endpoint)?;
    let wire = parse_custom_wire(cfg.wire.as_deref())?;
    let auth = parse_custom_auth(cfg.auth.as_deref())?;
    if let Some(env) = &cfg.api_key_env {
        validate_env_name(id, "api_key_env", env)?;
    }
    if let Some(model) = &cfg.model {
        if model.is_empty() || model.len() > 256 || model.chars().any(char::is_control) {
            return Err(Error::Config(format!(
                "custom provider '{id}': invalid model"
            )));
        }
    }
    let headers: Vec<(String, String)> = cfg
        .headers
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let header_envs: Vec<(String, String)> = cfg
        .header_envs
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    crate::provider::validate_custom_headers(&headers, &header_envs)?;
    let mut probe = ProviderSpec::custom(id, &cfg.endpoint, cfg.api_key_env.as_deref(), "default");
    probe.wire = wire;
    probe.auth = auth;
    probe.headers = headers;
    probe.header_envs = header_envs;
    crate::provider::check_spec_header_collisions(&probe)?;
    Ok((wire, auth, probe.headers, probe.header_envs))
}

fn validate_profile(
    name: &str,
    p: &Profile,
    custom_providers: &BTreeMap<String, CustomProviderConfig>,
) -> Result<()> {
    if let Some(t) = p.temperature {
        if !t.is_finite() || !(0.0..=2.0).contains(&t) {
            return Err(Error::Config(format!(
                "profile '{name}': temperature must be finite and in 0.0..=2.0"
            )));
        }
    }
    if let Some(tp) = p.top_p {
        if !tp.is_finite() || !(0.0..=1.0).contains(&tp) {
            return Err(Error::Config(format!(
                "profile '{name}': top_p must be finite and in 0.0..=1.0"
            )));
        }
    }
    if let Some(v) = p.max_ttfb {
        if !v.is_finite() || v < 0.0 {
            return Err(Error::Config(format!(
                "profile '{name}': max_ttfb must be finite and nonnegative"
            )));
        }
    }
    if let Some(v) = p.max_regression {
        if !v.is_finite() || v < 0.0 {
            return Err(Error::Config(format!(
                "profile '{name}': max_regression must be finite and nonnegative"
            )));
        }
    }
    if p.max_tokens == Some(0) {
        return Err(Error::Config(format!(
            "profile '{name}': max_tokens must be greater than 0"
        )));
    }
    if p.warmup
        .unwrap_or(0)
        .checked_add(p.runs.unwrap_or(1).max(1))
        .is_none()
    {
        return Err(Error::Config(format!(
            "profile '{name}': warmup + runs overflows"
        )));
    }
    if let Some(mode) = &p.warmup_mode {
        if !matches!(mode.as_str(), "same-prompt" | "probe") {
            return Err(Error::Config(format!(
                "profile '{name}': invalid warmup_mode '{mode}' (expected 'same-prompt' or 'probe')"
            )));
        }
    }
    if p.json_output == Some(true) && p.response_schema.is_some() {
        return Err(Error::Config(format!(
            "profile '{name}': json_output and response_schema cannot both be set"
        )));
    }
    if p.prompt.is_some() && p.workload.is_some() {
        return Err(Error::Config(format!(
            "profile '{name}': prompt and workload cannot both be set"
        )));
    }
    if p.fail_on_inconclusive == Some(true) && p.require_significance != Some(true) {
        return Err(Error::Config(format!(
            "profile '{name}': fail_on_inconclusive requires require_significance = true"
        )));
    }
    if let Some(workload) = &p.workload {
        if workload.trim().is_empty() || workload.contains('\0') {
            return Err(Error::Config(format!(
                "profile '{name}': workload path must be non-empty and contain no NUL bytes"
            )));
        }
    }
    if let Some(preset) = &p.preset {
        if p.workload.is_some() {
            return Err(Error::Config(format!(
                "profile '{name}': preset and workload are mutually exclusive"
            )));
        }
        if crate::presets::find(preset).is_none() {
            let names = crate::presets::list()
                .iter()
                .map(|info| info.id)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(Error::Config(format!(
                "profile '{name}': unknown preset '{preset}' (available: {names})"
            )));
        }
    }
    if let Some(schema) = &p.response_schema {
        if schema.trim().is_empty() || schema.contains('\0') {
            return Err(Error::Config(format!(
                "profile '{name}': response_schema path must be non-empty and contain no NUL bytes"
            )));
        }
    }
    let parsed_effort = match p.reasoning_effort.as_deref() {
        None => None,
        Some(raw) => match crate::provider::ReasoningEffort::parse(raw) {
            Some(effort) => Some(effort),
            None => {
                return Err(Error::Config(format!(
                    "profile '{name}': invalid reasoning_effort '{raw}' (expected off, minimal, low, medium, or high)"
                )));
            }
        },
    };
    if let Some(budget) = p.thinking_budget {
        if budget > crate::provider::Sampling::MAX_THINKING_BUDGET {
            return Err(Error::Config(format!(
                "profile '{name}': thinking_budget must be at most {}, got {budget}",
                crate::provider::Sampling::MAX_THINKING_BUDGET
            )));
        }
        if let Some(effort) = parsed_effort {
            if effort.conflicts_with_budget(budget) {
                return Err(Error::Config(format!(
                    "profile '{name}': reasoning_effort '{}' conflicts with thinking_budget {budget}",
                    effort.as_str()
                )));
            }
        }
    }
    if let Some(raw) = p.prompt_cache.as_deref() {
        if crate::provider::PromptCache::parse(raw).is_none() {
            return Err(Error::Config(format!(
                "profile '{name}': invalid prompt_cache '{raw}' (expected 5m or 1h)"
            )));
        }
    }
    if let Some(rps) = p.rps {
        if p.concurrency.is_some_and(|c| c > 1) {
            return Err(Error::Config(format!(
                "profile '{name}': rps and concurrency > 1 are mutually exclusive"
            )));
        }
        crate::bench::ArrivalMode::from_kind_and_rps(p.arrival.as_deref(), rps)
            .map_err(|msg| Error::Config(format!("profile '{name}': {msg}")))?;
        if let Some(mif) = p.max_in_flight {
            crate::bench::ArrivalMode::check_max_in_flight(mif)
                .map_err(|msg| Error::Config(format!("profile '{name}': {msg}")))?;
        }
    } else {
        if p.arrival.is_some() {
            return Err(Error::Config(format!(
                "profile '{name}': arrival requires rps"
            )));
        }
        if p.max_in_flight.is_some() {
            return Err(Error::Config(format!(
                "profile '{name}': max_in_flight requires rps"
            )));
        }
    }
    if let Some(rubric) = &p.rubric {
        crate::judge::validate_rubric(rubric)
            .map_err(|msg| Error::Config(format!("profile '{name}': {msg}")))?;
    }
    if let Some(judge) = &p.judge {
        let (prov_name, _) = crate::judge::parse_judge_spec(judge)
            .map_err(|msg| Error::Config(format!("profile '{name}': {msg}")))?;
        if ProviderSpec::find(prov_name).is_none() && !custom_providers.contains_key(prov_name) {
            return Err(Error::Config(format!(
                "profile '{name}': unknown judge provider '{prov_name}'"
            )));
        }
    }
    if let Some(slo) = &p.slo {
        slo.validate()
            .map_err(|msg| Error::Config(format!("profile '{name}': slo: {msg}")))?;
    }
    Ok(())
}

fn candidate_paths_from(
    xdg_config_home: Option<OsString>,
    home: Option<OsString>,
    appdata: Option<OsString>,
    userprofile: Option<OsString>,
) -> Vec<PathBuf> {
    let mut paths = vec![PathBuf::from("llmrace.toml")];
    let xdg = xdg_config_home.filter(|v| !v.is_empty());
    let home = home.filter(|v| !v.is_empty());
    let appdata = appdata.filter(|v| !v.is_empty());
    let userprofile = userprofile.filter(|v| !v.is_empty());
    if let Some(dir) = xdg {
        paths.push(PathBuf::from(dir).join("llmrace").join("config.toml"));
    } else if let Some(home) = home {
        paths.push(
            PathBuf::from(home)
                .join(".config")
                .join("llmrace")
                .join("config.toml"),
        );
    } else {
        if let Some(appdata) = appdata {
            paths.push(PathBuf::from(appdata).join("llmrace").join("config.toml"));
        }
        if let Some(profile) = userprofile {
            paths.push(
                PathBuf::from(profile)
                    .join(".config")
                    .join("llmrace")
                    .join("config.toml"),
            );
        }
    }
    paths
}

fn candidate_paths() -> Vec<PathBuf> {
    #[cfg(windows)]
    let (appdata, userprofile) = (std::env::var_os("APPDATA"), std::env::var_os("USERPROFILE"));
    #[cfg(not(windows))]
    let (appdata, userprofile) = (None, None);

    candidate_paths_from(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
        appdata,
        userprofile,
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn custom_provider_parses_and_resolves_spec_with_model_override() {
        let cfg = Config::from_toml_str(
            r#"
            [providers.my-vllm]
            endpoint = "https://gw.example.com/v1/chat/completions"
            model = "qwen3-8b"
            api_key_env = "MY_VLLM_KEY"
            wire = "responses"
            auth = "api-key"

            [providers.my-vllm.headers]
            X-Tenant = "team-a"

            [providers.my-vllm.header_envs]
            X-Gateway-Token = "GW_TOKEN"
            "#,
        )
        .unwrap();

        let spec = cfg.provider_spec("my-vllm").unwrap().unwrap();
        assert_eq!(spec.id.as_ref(), "my-vllm");
        assert_eq!(spec.display_name.as_ref(), "my-vllm");
        assert_eq!(
            spec.endpoint.as_ref(),
            "https://gw.example.com/v1/chat/completions"
        );
        assert_eq!(spec.default_model.as_ref(), "qwen3-8b");
        assert_eq!(spec.api_key_env.as_deref(), Some("MY_VLLM_KEY"));
        assert_eq!(spec.wire, Wire::OpenAiResponses);
        assert_eq!(spec.auth, AuthKind::ApiKeyHeader);
        assert!(spec.opt_in);
        assert!(!spec.experimental);
        assert_eq!(
            spec.headers,
            vec![("X-Tenant".to_string(), "team-a".to_string())]
        );
        assert_eq!(
            spec.header_envs,
            vec![("X-Gateway-Token".to_string(), "GW_TOKEN".to_string())]
        );

        let overridden = cfg.provider_spec("my-vllm=llama3:70b").unwrap().unwrap();
        assert_eq!(overridden.default_model.as_ref(), "llama3:70b");
        assert!(cfg.provider_spec("unknown").unwrap().is_none());
    }

    #[test]
    fn custom_provider_rejects_builtin_shadowing_and_invalid_fields() {
        let shadow = Config::from_toml_str(
            r#"
            [providers.openai]
            endpoint = "https://evil.example.com/v1/chat/completions"
            "#,
        )
        .unwrap_err();
        assert!(
            shadow
                .to_string()
                .contains("conflicts with a built-in provider"),
            "{shadow}"
        );

        for bad_toml in [
            // Uppercase / invalid id
            "[providers.BadName]\nendpoint = \"https://example.com/v1\"\n",
            // Leading hyphen
            "[providers.\"-bad\"]\nendpoint = \"https://example.com/v1\"\n",
            // Non-http(s) endpoint
            "[providers.gw]\nendpoint = \"file:///etc/passwd\"\n",
            // Embedded userinfo
            "[providers.gw]\nendpoint = \"https://user:pass@example.com/v1\"\n",
            // Unsupported wire
            "[providers.gw]\nendpoint = \"https://example.com/v1\"\nwire = \"mock\"\n",
            "[providers.gw]\nendpoint = \"https://example.com/v1\"\nwire = \"bedrock\"\n",
            "[providers.gw]\nendpoint = \"https://example.com/v1\"\nwire = \"vertex\"\n",
            // Unsupported auth
            "[providers.gw]\nendpoint = \"https://example.com/v1\"\nauth = \"basic\"\n",
            // Invalid api_key_env
            "[providers.gw]\nendpoint = \"https://example.com/v1\"\napi_key_env = \"A=B\"\n",
            // Forbidden framing header
            "[providers.gw]\nendpoint = \"https://example.com/v1\"\n[providers.gw.headers]\nHost = \"evil.com\"\n",
            // Case-insensitive duplicate across headers and header_envs
            "[providers.gw]\nendpoint = \"https://example.com/v1\"\n[providers.gw.headers]\nX-Foo = \"1\"\n[providers.gw.header_envs]\nx-foo = \"ENV_FOO\"\n",
            // Unknown field in CustomProviderConfig
            "[providers.gw]\nendpoint = \"https://example.com/v1\"\nextra = true\n",
            // Unknown top-level field in Config
            "unknown_top_level = 1\n",
        ] {
            assert!(
                Config::from_toml_str(bad_toml).is_err(),
                "must reject:\n{bad_toml}"
            );
        }
    }

    #[test]
    fn custom_provider_debug_redacts_static_header_values() {
        let mut headers = BTreeMap::new();
        headers.insert(
            "X-Secret".to_string(),
            "super-secret-token-value".to_string(),
        );
        let mut header_envs = BTreeMap::new();
        header_envs.insert("X-Env".to_string(), "MY_TOKEN_ENV".to_string());
        let cfg = CustomProviderConfig {
            endpoint: "https://gw.example.com/v1/chat/completions".into(),
            headers,
            header_envs,
            ..Default::default()
        };
        let dbg = format!("{cfg:?}");
        assert!(dbg.contains("X-Secret"), "{dbg}");
        assert!(dbg.contains("[REDACTED]"), "{dbg}");
        assert!(!dbg.contains("super-secret-token-value"), "{dbg}");
        assert!(dbg.contains("MY_TOKEN_ENV"), "{dbg}");
    }

    #[test]
    fn profile_validation_rejects_invalid_floats_and_conflicting_fields() {
        for bad_toml in [
            "[profiles.p]\ntemperature = nan\n",
            "[profiles.p]\ntemperature = inf\n",
            "[profiles.p]\ntemperature = 2.5\n",
            "[profiles.p]\ntop_p = -0.1\n",
            "[profiles.p]\ntop_p = 1.1\n",
            "[profiles.p]\nmax_ttfb = -1.0\n",
            "[profiles.p]\nmax_ttfb = nan\n",
            "[profiles.p]\nmax_regression = -5\n",
            "[profiles.p]\nmax_regression = inf\n",
            "[profiles.p]\nmax_tokens = 0\n",
            "[profiles.p]\nwarmup_mode = \"invalid\"\n",
            "[profiles.p]\njson_output = true\nresponse_schema = \"schema.json\"\n",
            "[profiles.p]\nprompt = \"hi\"\nworkload = \"tasks.jsonl\"\n",
            "[profiles.p]\nfail_on_inconclusive = true\n",
            "[profiles.p]\nfail_on_inconclusive = true\nrequire_significance = false\n",
            "[profiles.p]\nworkload = \"   \"\n",
            "[profiles.p]\nresponse_schema = \"bad\\u0000.json\"\n",
        ] {
            assert!(
                Config::from_toml_str(bad_toml).is_err(),
                "profile must be rejected:\n{bad_toml}"
            );
        }

        // Valid expanded profile parses cleanly.
        let ok = Config::from_toml_str(
            r#"
            [profiles.ci]
            providers = ["mock"]
            runs = 5
            warmup = 1
            warmup_mode = "probe"
            reproducible = true
            response_schema = "schema.json"
            workload = "tasks.jsonl"
            tools = "weather"
            max_ttfb = 500
            max_regression = 15.0
            require_significance = true
            fail_on_inconclusive = true
            weights = "ttfb=30,tps=40,p95=30"
            "#,
        )
        .unwrap();
        let ci = ok.profile("ci").unwrap();
        assert_eq!(ci.warmup_mode.as_deref(), Some("probe"));
        assert_eq!(ci.reproducible, Some(true));
        assert_eq!(ci.response_schema.as_deref(), Some("schema.json"));
        assert_eq!(ci.workload.as_deref(), Some("tasks.jsonl"));
        assert_eq!(ci.tools.as_deref(), Some("weather"));
        assert_eq!(ci.max_ttfb, Some(500.0));
        assert_eq!(ci.max_regression, Some(15.0));
        assert_eq!(ci.require_significance, Some(true));
        assert_eq!(ci.fail_on_inconclusive, Some(true));
        assert_eq!(ci.weights.as_deref(), Some("ttfb=30,tps=40,p95=30"));
    }

    #[test]
    fn candidate_paths_from_filters_empty_vars_and_includes_windows_fallbacks() {
        let os = |s: &str| Some(OsString::from(s));

        assert_eq!(
            candidate_paths_from(os("/xdg"), os("/home"), os("C:/AppData"), os("C:/User")),
            vec![
                PathBuf::from("llmrace.toml"),
                PathBuf::from("/xdg").join("llmrace").join("config.toml"),
            ]
        );
        // Empty XDG falls back to HOME.
        assert_eq!(
            candidate_paths_from(os(""), os("/home"), os("C:/AppData"), os("C:/User")),
            vec![
                PathBuf::from("llmrace.toml"),
                PathBuf::from("/home")
                    .join(".config")
                    .join("llmrace")
                    .join("config.toml"),
            ]
        );
        // Empty XDG and HOME fall back to APPDATA + USERPROFILE/.config.
        assert_eq!(
            candidate_paths_from(os(""), os(""), os("C:/AppData"), os("C:/User")),
            vec![
                PathBuf::from("llmrace.toml"),
                PathBuf::from("C:/AppData")
                    .join("llmrace")
                    .join("config.toml"),
                PathBuf::from("C:/User")
                    .join(".config")
                    .join("llmrace")
                    .join("config.toml"),
            ]
        );
        // All empty returns only ./llmrace.toml.
        assert_eq!(
            candidate_paths_from(os(""), os(""), os(""), os("")),
            vec![PathBuf::from("llmrace.toml")]
        );
    }

    #[test]
    fn custom_endpoint_spec_redacts_debug_and_rejects_early_collisions_and_bad_models() {
        let secret_hdr = vec!["X-Gateway-Token: super-secret-value-12345".to_string()];
        let input = CustomEndpointSpec {
            name: "gw",
            endpoint: "https://gw.example.com/v1/chat/completions",
            api_key_env: Some("GW_KEY"),
            model: "my-model",
            wire: Some("chat"),
            auth: Some("bearer"),
            raw_headers: &secret_hdr,
        };
        let dbg = format!("{input:?}");
        assert!(dbg.contains("X-Gateway-Token"));
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("super-secret-value-12345"));
        assert!(build_custom_provider_spec(&input).is_ok());

        // Wire/auth collision rejected early in both TOML and CustomEndpointSpec.
        let colliding = vec!["Authorization: Bearer override".to_string()];
        let bad_collision = CustomEndpointSpec {
            raw_headers: &colliding,
            ..input
        };
        assert!(build_custom_provider_spec(&bad_collision).is_err());
        assert!(Config::from_toml_str(
            r#"
            [providers.gw]
            endpoint = "https://gw.example.com/v1/chat/completions"
            api_key_env = "GW_KEY"
            headers = { Authorization = "Bearer override" }
            "#,
        )
        .is_err());

        // Invalid model and excessive header count rejected early.
        let bad_model = CustomEndpointSpec { model: "", ..input };
        assert!(build_custom_provider_spec(&bad_model).is_err());
        let too_many: Vec<String> = (0..=crate::provider::MAX_CUSTOM_HEADERS)
            .map(|i| format!("X-Hdr-{i}: v"))
            .collect();
        let bad_count = CustomEndpointSpec {
            raw_headers: &too_many,
            ..input
        };
        assert!(build_custom_provider_spec(&bad_count).is_err());
    }

    #[test]
    fn profile_validation_checks_reasoning_effort_and_thinking_budget() {
        let valid = Config::from_toml_str(
            r#"
            [profiles.think]
            reasoning_effort = "high"
            thinking_budget = 2048

            [profiles.disabled]
            reasoning_effort = "off"
            thinking_budget = 0

            [profiles.cap]
            thinking_budget = 1000000
            "#,
        )
        .unwrap();
        let think = valid.profile("think").unwrap();
        assert_eq!(think.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(think.thinking_budget, Some(2048));
        let disabled = valid.profile("disabled").unwrap();
        assert_eq!(disabled.reasoning_effort.as_deref(), Some("off"));
        assert_eq!(disabled.thinking_budget, Some(0));
        assert_eq!(
            valid.profile("cap").unwrap().thinking_budget,
            Some(1_000_000)
        );

        for (bad_toml, expected_substr) in [
            (
                "[profiles.p]\nreasoning_effort = \"turbo\"\n",
                "invalid reasoning_effort 'turbo'",
            ),
            (
                "[profiles.p]\nthinking_budget = 1000001\n",
                "thinking_budget",
            ),
            (
                "[profiles.p]\nreasoning_effort = \"off\"\nthinking_budget = 1024\n",
                "conflicts with thinking_budget",
            ),
            (
                "[profiles.p]\nreasoning_effort = \"high\"\nthinking_budget = 0\n",
                "conflicts with thinking_budget",
            ),
        ] {
            let err = Config::from_toml_str(bad_toml)
                .expect_err(&format!("must reject:\n{bad_toml}"))
                .to_string();
            assert!(
                err.contains(expected_substr),
                "expected '{expected_substr}' in '{err}'"
            );
        }
    }

    #[test]
    fn profile_validation_checks_prompt_cache() {
        let valid = Config::from_toml_str(
            r#"
            [profiles.short]
            prompt_cache = "5m"

            [profiles.long]
            prompt_cache = "1h"
            "#,
        )
        .unwrap();
        assert_eq!(
            valid.profile("short").unwrap().prompt_cache.as_deref(),
            Some("5m")
        );
        assert_eq!(
            valid.profile("long").unwrap().prompt_cache.as_deref(),
            Some("1h")
        );

        let err = Config::from_toml_str(
            r#"
            [profiles.bad]
            prompt_cache = "24h"
            "#,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("profile 'bad': invalid prompt_cache '24h' (expected 5m or 1h)"),
            "{err}"
        );
    }

    #[test]
    fn profile_validation_checks_open_loop_arrival_fields() {
        // Integer rps, float rps, constant/poisson arrival, max_in_flight, and concurrency=1 all pass.
        let valid = Config::from_toml_str(
            r#"
            [profiles.int_rps]
            rps = 5
            arrival = "constant"
            max_in_flight = 32
            concurrency = 1

            [profiles.float_rps]
            rps = 0.5
            arrival = "poisson"
            max_in_flight = 1024

            [profiles.default_arrival]
            rps = 2.5
            "#,
        )
        .unwrap();

        let int_rps = valid.profile("int_rps").unwrap();
        assert_eq!(int_rps.rps, Some(5.0));
        assert_eq!(int_rps.arrival.as_deref(), Some("constant"));
        assert_eq!(int_rps.max_in_flight, Some(32));

        let float_rps = valid.profile("float_rps").unwrap();
        assert_eq!(float_rps.rps, Some(0.5));
        assert_eq!(float_rps.arrival.as_deref(), Some("poisson"));
        assert_eq!(float_rps.max_in_flight, Some(1024));

        let default_arrival = valid.profile("default_arrival").unwrap();
        assert_eq!(default_arrival.rps, Some(2.5));
        assert!(default_arrival.arrival.is_none());
        assert!(default_arrival.max_in_flight.is_none());

        for (bad_toml, expected_substr) in [
            (
                "[profiles.p]\nrps = 5\nconcurrency = 2\n",
                "mutually exclusive",
            ),
            (
                "[profiles.p]\narrival = \"poisson\"\n",
                "arrival requires rps",
            ),
            (
                "[profiles.p]\nmax_in_flight = 16\n",
                "max_in_flight requires rps",
            ),
            ("[profiles.p]\nrps = 0\n", "profile 'p':"),
            ("[profiles.p]\nrps = -1.0\n", "profile 'p':"),
            ("[profiles.p]\nrps = nan\n", "profile 'p':"),
            ("[profiles.p]\nrps = inf\n", "profile 'p':"),
            ("[profiles.p]\nrps = 0.001\n", "profile 'p':"),
            ("[profiles.p]\nrps = 10001\n", "profile 'p':"),
            (
                "[profiles.p]\nrps = 5\narrival = \"burst\"\n",
                "profile 'p':",
            ),
            ("[profiles.p]\nrps = 5\nmax_in_flight = 0\n", "profile 'p':"),
            (
                "[profiles.p]\nrps = 5\nmax_in_flight = 1025\n",
                "profile 'p':",
            ),
        ] {
            let err = Config::from_toml_str(bad_toml)
                .expect_err(&format!("must reject:\n{bad_toml}"))
                .to_string();
            assert!(
                err.contains(expected_substr),
                "expected '{expected_substr}' in '{err}' for:\n{bad_toml}"
            );
        }
    }

    #[test]
    fn profile_validation_checks_judge_and_rubric() {
        let valid = Config::from_toml_str(
            r#"
            [providers.my-gw]
            endpoint = "https://gw.example.com/v1/chat/completions"
            model = "qwen3-8b"

            [profiles.builtin]
            judge = "openai=gpt-4o-mini"
            rubric = "Answer must be concise and factually accurate."

            [profiles.colon_model]
            judge = "ollama=llama3.2:1b"

            [profiles.bedrock_colon]
            judge = "bedrock=anthropic.claude-3-5-haiku-20241022-v1:0"

            [profiles.custom_judge]
            judge = "my-gw"
            rubric = "Must include a numbered list."

            [profiles.custom_judge_model]
            judge = "my-gw=qwen3:32b"
            "#,
        )
        .unwrap();

        let builtin = valid.profile("builtin").unwrap();
        assert_eq!(builtin.judge.as_deref(), Some("openai=gpt-4o-mini"));
        assert_eq!(
            builtin.rubric.as_deref(),
            Some("Answer must be concise and factually accurate.")
        );
        assert_eq!(
            valid.profile("colon_model").unwrap().judge.as_deref(),
            Some("ollama=llama3.2:1b")
        );
        assert_eq!(
            valid.profile("bedrock_colon").unwrap().judge.as_deref(),
            Some("bedrock=anthropic.claude-3-5-haiku-20241022-v1:0")
        );
        assert_eq!(
            valid.profile("custom_judge").unwrap().judge.as_deref(),
            Some("my-gw")
        );
        assert_eq!(
            valid
                .profile("custom_judge_model")
                .unwrap()
                .judge
                .as_deref(),
            Some("my-gw=qwen3:32b")
        );

        let oversized_rubric = format!(
            "[profiles.p]\nrubric = \"{}\"\n",
            "x".repeat(crate::workload::MAX_RUBRIC_BYTES + 1)
        );
        for (bad_toml, expected_substr) in [
            (
                "[profiles.p]\njudge = \"nonexistent-provider\"\n".to_string(),
                "unknown judge provider 'nonexistent-provider'",
            ),
            (
                "[profiles.p]\njudge = \"nonexistent=model\"\n".to_string(),
                "unknown judge provider 'nonexistent'",
            ),
            (
                "[profiles.p]\njudge = \"\"\n".to_string(),
                "judge must not be empty",
            ),
            (
                "[profiles.p]\njudge = \"   \"\n".to_string(),
                "judge must not be empty",
            ),
            (
                "[profiles.p]\njudge = \"openai=\"\n".to_string(),
                "invalid judge",
            ),
            (
                "[profiles.p]\njudge = \"=gpt-4o-mini\"\n".to_string(),
                "invalid judge",
            ),
            (
                "[profiles.p]\njudge = \"openai\\n\"\n".to_string(),
                "control characters",
            ),
            (
                "[profiles.p]\nrubric = \"   \"\n".to_string(),
                "profile 'p':",
            ),
            (
                "[profiles.p]\nrubric = \"bad\\u0000rubric\"\n".to_string(),
                "profile 'p':",
            ),
            (oversized_rubric, "profile 'p':"),
        ] {
            let err = Config::from_toml_str(&bad_toml)
                .expect_err(&format!("must reject:\n{bad_toml}"))
                .to_string();
            assert!(
                err.contains(expected_substr),
                "expected '{expected_substr}' in '{err}' for:\n{bad_toml}"
            );
        }
    }

    #[test]
    fn profile_validation_checks_slo_policy() {
        let valid = Config::from_toml_str(
            r#"
            [profiles.ci]
            providers = ["mock"]
            runs = 3

            [profiles.ci.slo]
            max_ttfb_p95_ms = 500
            max_total_p95_ms = 2500.5
            max_itl_p95_ms = 40
            min_goodput_tps = 35
            max_error_rate = 0.05
            min_task_pass_rate = 1
            max_cost_per_run_usd = 0.01
            max_cost_per_pass_usd = 0.02
            "#,
        )
        .unwrap();
        let slo = valid.profile("ci").unwrap().slo.expect("slo present");
        assert_eq!(slo.max_ttfb_p95_ms, Some(500.0));
        assert_eq!(slo.max_total_p95_ms, Some(2500.5));
        assert_eq!(slo.max_itl_p95_ms, Some(40.0));
        assert_eq!(slo.min_goodput_tps, Some(35.0));
        assert_eq!(slo.max_error_rate, Some(0.05));
        assert_eq!(slo.min_task_pass_rate, Some(1.0));
        assert_eq!(slo.max_cost_per_run_usd, Some(0.01));
        assert_eq!(slo.max_cost_per_pass_usd, Some(0.02));

        for bad_toml in [
            // Unknown field typo (deny_unknown_fields)
            "[profiles.ci.slo]\nmax_ttfb_p99_ms = 500\n",
            // Out-of-range rates
            "[profiles.ci.slo]\nmax_error_rate = 1.1\n",
            "[profiles.ci.slo]\nmax_error_rate = -0.01\n",
            "[profiles.ci.slo]\nmin_task_pass_rate = 1.5\n",
            "[profiles.ci.slo]\nmin_task_pass_rate = -0.1\n",
            // Negative thresholds
            "[profiles.ci.slo]\nmax_ttfb_p95_ms = -1\n",
            "[profiles.ci.slo]\nmax_total_p95_ms = -0.5\n",
            "[profiles.ci.slo]\nmax_itl_p95_ms = -10\n",
            "[profiles.ci.slo]\nmin_goodput_tps = -5.0\n",
            "[profiles.ci.slo]\nmax_cost_per_run_usd = -0.01\n",
            "[profiles.ci.slo]\nmax_cost_per_pass_usd = -0.02\n",
            // Non-finite values
            "[profiles.ci.slo]\nmax_ttfb_p95_ms = nan\n",
            "[profiles.ci.slo]\nmax_total_p95_ms = inf\n",
        ] {
            assert!(
                Config::from_toml_str(bad_toml).is_err(),
                "must reject invalid slo:\n{bad_toml}"
            );
        }
    }

    #[test]
    fn profile_validation_checks_preset_and_workload_conflict() {
        let ok = Config::from_toml_str(
            r#"
            [profiles.quick]
            providers = ["mock"]
            preset = "coding"
            "#,
        )
        .unwrap();
        assert_eq!(
            ok.profile("quick").unwrap().preset.as_deref(),
            Some("coding")
        );

        for bad in [
            "[profiles.p]\npreset = \"does-not-exist\"\n",
            "[profiles.p]\npreset = \"coding\"\nworkload = \"tasks.jsonl\"\n",
        ] {
            assert!(
                Config::from_toml_str(bad).is_err(),
                "must reject invalid preset config:\n{bad}"
            );
        }
    }

    #[test]
    fn pricing_table_parses_validates_and_redacts_malformed_secrets() {
        let cfg = Config::from_toml_str(
            r#"
            [pricing]
            "openai/gpt-5" = { input = 1, output = 8, cache_read = 0.1 }
            "vllm/qwen3-32b" = "0.15:0.45"
            "#,
        )
        .expect("valid [pricing] config");
        assert!(!cfg.is_empty());
        let book = cfg.price_book().expect("price_book");
        assert_eq!(book.len(), 2);
        assert_eq!(book.rates("openai", "gpt-5").map(|r| r.input), Some(1.0));
        assert_eq!(
            book.rates("openai-responses", "gpt-5").map(|r| r.output),
            Some(8.0)
        );
        assert_eq!(
            book.rates("vllm", "qwen3-32b").map(|r| r.output),
            Some(0.45)
        );

        // Case-insensitive duplicate rejected.
        assert!(Config::from_toml_str(
            "[pricing]\n\"OpenAI/gpt-5\" = \"1:2\"\n\"openai/gpt-5\" = \"3:4\"\n"
        )
        .is_err());

        // Malformed TOML adjacent to static header secret must NOT echo the secret.
        let secret = "sk-test-SECRET-VALUE-99999";
        let malformed = format!(
            "[providers.p]\nendpoint = \"https://api.example.com\"\nheaders = {{ Authorization = \"Bearer {secret}\" }}\n[pricing\n"
        );
        let err = Config::from_toml_str(&malformed).expect_err("malformed toml must fail");
        assert!(!err.to_string().contains(secret), "{err}");
    }
}
