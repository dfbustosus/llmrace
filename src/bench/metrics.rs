//! Benchmark data types: per-run measurements, lane tuning and live
//! progress updates.

use super::summary::LaneSummary;
use std::sync::Arc;

/// Measurements from an attempt or an aggregated round. A round retains its
/// individual request attempts in [`Self::requests`].
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct RunMetrics {
    /// Individual requests and their attempts for an aggregated round.
    /// Empty for a single attempt or a legacy manually constructed sample.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<RequestOutcome>,
    /// Wall-clock time through protocol completion, in milliseconds. On an
    /// aggregate round this includes failed requests and retry delays.
    pub total_ms: f64,
    /// Time from request to first token, in milliseconds.
    pub ttfb_ms: f64,
    /// Completion tokens (provider-reported usage when available).
    pub tokens: u64,
    /// Sum of token byte lengths.
    pub chars: u64,
    /// Provider-reported prompt tokens. `0` when the provider did not
    /// report usage; cost then falls back to a text estimate. Includes
    /// cache reads and cache writes.
    pub prompt_tokens: u64,
    /// Cache-read tokens included in [`Self::prompt_tokens`]. `0` when the
    /// provider reported none.
    pub cache_read_tokens: u64,
    /// Short-TTL cache-write tokens included in [`Self::prompt_tokens`].
    pub cache_write_tokens: u64,
    /// 1-hour cache-write tokens included in [`Self::prompt_tokens`].
    pub cache_write_1h_tokens: u64,
    /// Provider-reported reasoning tokens. `None` when the provider sent
    /// no count; the lane then estimates them from the visible stream.
    pub reasoning_tokens: Option<u64>,
    /// `true` when [`Self::reasoning_tokens`] is billed on top of [`Self::tokens`].
    pub reasoning_billed_separately: bool,
    /// `true` when the model streamed hidden thinking but the provider sent no
    /// count for it. Never serialized into JSON reports.
    #[serde(skip)]
    pub reasoning_uncounted: bool,
    /// Accumulated tool-call argument JSON (empty when the run had none).
    pub tool_args: String,
    /// First tool function name emitted on the stream, when a tool call occurred.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// Whether the model selected the expected tool function (`None` when not checked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_selected_ok: Option<bool>,
    /// Workload prompt id for this round. Empty when the race used one prompt.
    pub prompt_id: String,
    /// Whether the response passed the task. `None` when the round had no
    /// task (no `--tools`, no `expect`, and no rubric). A `false` is still a
    /// successful HTTP call.
    pub task_ok: Option<bool>,
    /// LLM-as-judge pass verdict (`None` when not judge-graded or when the judge erred).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judge_pass: Option<bool>,
    /// LLM-as-judge score in `0.0..=1.0` (`None` when not judge-graded or when the judge erred).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judge_score: Option<f64>,
    /// Sanitized short explanation from the judge (or sanitized error when the judge failed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judge_reason: Option<String>,
    /// Bounded visible response text captured for post-race LLM-as-judge grading.
    /// Never serialized into JSON reports.
    #[serde(skip)]
    pub response_text: Option<String>,
    /// Provider-reported server-side processing time in milliseconds,
    /// from response headers (e.g. OpenAI's `openai-processing-ms`).
    pub server_ms: Option<f64>,
    /// Provider-reported end-to-end server duration (prefill + generation) in
    /// milliseconds, e.g., Bedrock `metadata.metrics.latencyMs`, kept separate
    /// from pre-stream [`Self::server_ms`] so [`Self::effective_gen_ms`] and
    /// network-overhead calculations stay accurate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_total_ms: Option<f64>,
    /// Provider request ID for correlation with provider dashboards.
    pub request_id: Option<String>,
    /// Remaining rate-limit requests after this call.
    pub ratelimit_remaining: Option<String>,
    /// Inter-token gaps in milliseconds (time between consecutive streamed
    /// tokens); TTFB itself is not included.
    pub itl_gaps_ms: Vec<f64>,
    /// Count of inter-token gaps exceeding [`STUTTER_MS`].
    pub stutters: u64,
    /// Estimated tokens actually streamed as visible content (each SSE
    /// delta may carry several tokens). `tokens` minus this (when the
    /// provider reports usage) is the hidden reasoning token count.
    pub visible_tokens: u64,
}

/// All attempts of one request within a round, in attempt order.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct RequestOutcome {
    /// Wall time including retry delays, in milliseconds.
    pub elapsed_ms: f64,
    /// Attempts made; the final attempt determines request success.
    pub attempts: Vec<RequestAttempt>,
}

/// The measured outcome of an individual HTTP attempt.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "status", content = "result", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)] // Public Semver API: Success(RunMetrics) cannot be boxed in a minor release.
pub enum RequestAttempt {
    /// A complete response, including its usage and task result.
    Success(RunMetrics),
    /// A failed attempt; its elapsed time includes any partial streaming.
    Failure(super::summary::RoundFailure),
}

impl RequestOutcome {
    /// Metrics of the final attempt, when it succeeded.
    pub fn metrics(&self) -> Option<&RunMetrics> {
        match self.attempts.last() {
            Some(RequestAttempt::Success(metrics)) => Some(metrics),
            _ => None,
        }
    }

    /// Error of the final attempt, when it failed.
    pub fn failure(&self) -> Option<&super::summary::RoundFailure> {
        match self.attempts.last() {
            Some(RequestAttempt::Failure(failure)) => Some(failure),
            _ => None,
        }
    }

    /// Extra attempts after the first.
    pub fn retries(&self) -> u64 {
        self.attempts.len().saturating_sub(1) as u64
    }

    /// Effective time-to-first-byte for this request in milliseconds, including
    /// failed-attempt and retry-backoff time preceding the final successful
    /// attempt. Returns `None` when the request failed or produced a non-finite
    /// or negative duration.
    #[must_use]
    pub fn effective_ttfb_ms(&self) -> Option<f64> {
        self.metrics()
            .filter(|m| self.elapsed_ms.is_finite() && m.total_ms.is_finite())
            .map(|m| m.ttfb_ms + (self.elapsed_ms - m.total_ms).max(0.0))
            .filter(|v| v.is_finite() && *v >= 0.0)
    }
}

/// A gap between consecutive tokens longer than this (ms) counts as a
/// stutter — a visible streaming hiccup.
pub const STUTTER_MS: f64 = 250.0;

impl RunMetrics {
    /// Whether the accumulated tool-call arguments parsed as valid JSON
    /// containing the expected field.
    #[must_use]
    pub fn tool_args_valid(&self) -> bool {
        crate::tools::validate_args(&self.tool_args)
    }
}

impl RunMetrics {
    /// Generation window: total time minus time-to-first-byte.
    #[must_use]
    pub fn gen_ms(&self) -> f64 {
        (self.total_ms - self.ttfb_ms).max(0.0)
    }

    /// Effective generation window used for throughput: the observed
    /// streaming window, widened to the provider-reported server processing
    /// time when that is longer.
    ///
    /// Reasoning models (gpt-5, o-series) think before the first visible
    /// token and then deliver the whole completion in one burst — the
    /// observed window shrinks to milliseconds while the server spent far
    /// longer generating. Using the server-reported time keeps tokens/s
    /// an honest *generation* rate instead of a burst artifact (#125).
    #[must_use]
    pub fn effective_gen_ms(&self) -> f64 {
        self.gen_ms().max(self.server_ms.unwrap_or(0.0))
    }

    /// Tokens generated inside [`Self::effective_gen_ms`], the numerator of
    /// tokens/s.
    ///
    /// Without a server-reported time the window opens at the first visible
    /// token, after the model has finished thinking. Hidden reasoning tokens
    /// counted in [`Self::tokens`] fall outside that window, so they are left
    /// out: dividing them by the few milliseconds of a short answer reports
    /// hundreds of thousands of tokens per second. When the model streamed
    /// thinking without a count, the visible-text estimate is used instead.
    #[must_use]
    pub fn window_tokens(&self) -> u64 {
        if self.server_ms.is_some() || self.reasoning_billed_separately {
            return self.tokens;
        }
        let hidden = match self.reasoning_tokens {
            Some(n) => n,
            None if self.reasoning_uncounted => return self.visible_tokens.min(self.tokens),
            None => return self.tokens,
        };
        match self.tokens.saturating_sub(hidden) {
            // The provider counted every token as reasoning, yet text arrived.
            0 => self.visible_tokens.min(self.tokens),
            visible => visible,
        }
    }

    /// Single-run throughput over the effective generation window.
    #[must_use]
    pub fn tokens_per_sec(&self) -> f64 {
        let tokens = self.window_tokens();
        if tokens == 0 || self.effective_gen_ms() <= 0.0 {
            0.0
        } else {
            tokens as f64 / (self.effective_gen_ms() / 1000.0)
        }
    }
}

/// What a warmup round sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WarmupMode {
    /// The same prompt the measured rounds send (the default): warms TLS
    /// and HTTP/2, and may also prime the provider's prefix cache for the
    /// first workload item.
    #[default]
    SamePrompt,
    /// A minimal probe (`"ping"`, `max_tokens: 16`, stripping `system`,
    /// `json_output`, `reasoning_effort`, `thinking_budget`, `prompt_cache`,
    /// `messages`, `images`, `tools`, `tool`, and `expect`): warms the connection
    /// without priming the prefix cache or burning thinking/vision tokens for
    /// any workload prompt.
    ConnectionProbe,
}

/// How requests are dispatched across a benchmark lane.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ArrivalMode {
    /// Closed-loop dispatch (the default): each round launches `concurrency`
    /// requests after the previous round completes.
    #[default]
    ClosedLoop,
    /// Open-loop dispatch at a fixed request rate (requests per second).
    ConstantRps(f64),
    /// Open-loop dispatch following a Poisson process with exponentially
    /// distributed inter-arrival gaps at the given mean rate (requests per
    /// second).
    PoissonRps(f64),
}

impl ArrivalMode {
    /// Minimum allowed target arrival rate in requests per second.
    pub const MIN_RPS: f64 = 0.01;
    /// Maximum allowed target arrival rate in requests per second.
    pub const MAX_RPS: f64 = 10_000.0;
    /// Default cap on simultaneous in-flight requests in open-loop mode.
    pub const DEFAULT_MAX_IN_FLIGHT: usize = 64;
    /// Maximum allowed cap on simultaneous in-flight requests in open-loop mode.
    pub const MAX_IN_FLIGHT: usize = 1024;

    /// Returns `true` when requests are dispatched on an open-loop arrival schedule.
    #[must_use]
    pub fn is_open_loop(self) -> bool {
        !matches!(self, Self::ClosedLoop)
    }

    /// Target arrival rate in requests per second, or `None` in closed-loop mode.
    #[must_use]
    pub fn target_rps(self) -> Option<f64> {
        match self {
            Self::ClosedLoop => None,
            Self::ConstantRps(rps) | Self::PoissonRps(rps) => Some(rps),
        }
    }

    /// Stable machine-readable name (`"closed_loop"`, `"constant"`, or `"poisson"`).
    #[must_use]
    pub fn kind_name(self) -> &'static str {
        match self {
            Self::ClosedLoop => "closed_loop",
            Self::ConstantRps(_) => "constant",
            Self::PoissonRps(_) => "poisson",
        }
    }

    /// Validates that any open-loop target rate is finite and within
    /// [`Self::MIN_RPS`]`..=`[`Self::MAX_RPS`].
    pub fn checked(self) -> std::result::Result<Self, String> {
        match self {
            Self::ClosedLoop => Ok(self),
            Self::ConstantRps(r) | Self::PoissonRps(r) => {
                if r.is_finite() && (Self::MIN_RPS..=Self::MAX_RPS).contains(&r) {
                    Ok(self)
                } else {
                    Err(format!(
                        "invalid arrival rate {r}: must be finite and within {}..={} RPS",
                        Self::MIN_RPS,
                        Self::MAX_RPS
                    ))
                }
            }
        }
    }

    /// Validates that `n` is within `1..=`[`Self::MAX_IN_FLIGHT`].
    pub fn check_max_in_flight(n: usize) -> std::result::Result<usize, String> {
        if (1..=Self::MAX_IN_FLIGHT).contains(&n) {
            Ok(n)
        } else {
            Err(format!(
                "invalid max_in_flight {n}: must be within 1..={}",
                Self::MAX_IN_FLIGHT
            ))
        }
    }

    /// Constructs and validates an open-loop [`ArrivalMode`] from an optional
    /// kind (`"constant"` or `"poisson"`, defaulting to `"constant"`) and rate.
    pub fn from_kind_and_rps(kind: Option<&str>, rps: f64) -> std::result::Result<Self, String> {
        match kind {
            None | Some("constant") => Self::ConstantRps(rps).checked(),
            Some("poisson") => Self::PoissonRps(rps).checked(),
            Some(other) => Err(format!(
                "invalid arrival mode {other:?}: expected \"constant\" or \"poisson\""
            )),
        }
    }
}

/// Tuning parameters of one benchmark lane.
#[derive(Debug, Clone)]
pub struct BenchConfig {
    /// Prompt sent to every provider.
    pub prompt: String,
    /// Sampling cap sent as `max_tokens`.
    pub max_tokens: u64,
    /// Number of measured rounds per provider.
    pub runs: usize,
    /// Warmup rounds excluded from statistics.
    pub warmup: usize,
    /// Concurrent requests per provider within one round.
    ///
    /// With `concurrency > 1` the aggregate tokens/s is computed over the
    /// round's wall-clock generation window, measuring
    /// saturation throughput instead of single-stream speed.
    pub concurrency: usize,
    /// Per-request timeout in seconds.
    pub timeout_secs: u64,
    /// Enable the tool-calling task (attaches tool schemas to requests).
    pub tools: bool,
    /// Which tool task to race (see `crate::tools::registry`).
    pub tool_task: String,
    /// Prompt variant label when running a sweep.
    pub variant: Option<Arc<str>>,
    /// When set, measured rounds continue until this many seconds have
    /// elapsed (overrides `runs` as the stopping condition).
    pub duration_secs: Option<u64>,
    /// Additional attempts made for a failed round before it counts as
    /// failed. `0` keeps the previous behaviour of failing immediately.
    /// Only retryable failures (timeouts, 429, 5xx) consume an attempt;
    /// permanent 4xx errors fail the round immediately.
    pub retries: usize,
    /// Sampling controls forwarded to every request in the lane.
    pub sampling: crate::provider::Sampling,
    /// Prompts drawn one per measured round, in order, shared by every
    /// lane. Empty means every round uses [`Self::prompt`].
    pub workload: Vec<crate::workload::WorkloadPrompt>,
    /// Multimodal image attachments sent on every measured round of a
    /// single-prompt race (mutually exclusive with [`Self::workload`]).
    pub images: Vec<crate::image::ImageAttachment>,
    /// Per-race price overrides. Lanes stamped from this config price
    /// themselves from this book and the built-in table, not from the
    /// process-global override map.
    pub price_book: Option<crate::cost::PriceBook>,
    /// What a warmup round sends.
    pub warmup_mode: WarmupMode,
    /// Request arrival schedule (closed-loop by default, or open-loop constant/Poisson RPS).
    pub arrival_mode: ArrivalMode,
    /// Maximum simultaneous in-flight requests in open-loop arrival mode.
    /// Defaults to [`ArrivalMode::DEFAULT_MAX_IN_FLIGHT`] when `None`.
    pub max_in_flight: Option<usize>,
    /// Race-level grading rubric for LLM-as-judge evaluation (overridden per
    /// prompt by [`crate::workload::WorkloadPrompt::rubric`]).
    pub rubric: Option<String>,
    /// Judge provider id recorded in the experiment manifest when LLM-as-judge
    /// grading is configured.
    pub judge_provider: Option<String>,
    /// Judge model id recorded in the experiment manifest when LLM-as-judge
    /// grading is configured.
    pub judge_model: Option<String>,
}

impl BenchConfig {
    /// Resolved open-loop in-flight request cap, defaulting to
    /// [`ArrivalMode::DEFAULT_MAX_IN_FLIGHT`] and clamped to
    /// `1..=`[`ArrivalMode::MAX_IN_FLIGHT`].
    #[must_use]
    pub fn effective_max_in_flight(&self) -> usize {
        self.max_in_flight
            .unwrap_or(ArrivalMode::DEFAULT_MAX_IN_FLIGHT)
            .clamp(1, ArrivalMode::MAX_IN_FLIGHT)
    }

    /// HTTP connection-pool size appropriate for this lane's dispatch mode.
    #[must_use]
    pub fn effective_pool_size(&self) -> usize {
        if self.arrival_mode.is_open_loop() {
            self.effective_max_in_flight()
        } else {
            self.concurrency.max(1)
        }
    }

    /// Validates [`Self::arrival_mode`] and [`Self::max_in_flight`] settings
    /// together with [`Self::concurrency`].
    pub fn validate_arrival(&self) -> std::result::Result<(), String> {
        self.arrival_mode.checked()?;
        if let Some(n) = self.max_in_flight {
            if !self.arrival_mode.is_open_loop() {
                return Err(
                    "max_in_flight requires an open-loop arrival mode (\"constant\" or \"poisson\")"
                        .to_string(),
                );
            }
            ArrivalMode::check_max_in_flight(n)?;
        }
        if self.arrival_mode.is_open_loop() && self.concurrency > 1 {
            return Err(format!(
                "open-loop arrival mode ({}) cannot be combined with concurrency > 1 (got {}); use max_in_flight to bound in-flight requests",
                self.arrival_mode.kind_name(),
                self.concurrency
            ));
        }
        Ok(())
    }
}

impl Default for BenchConfig {
    fn default() -> Self {
        BenchConfig {
            prompt: String::new(),
            max_tokens: 256,
            runs: 3,
            warmup: 1,
            concurrency: 1,
            timeout_secs: 120,
            tools: false,
            tool_task: "weather".to_string(),
            variant: None,
            duration_secs: None,
            retries: 0,
            sampling: crate::provider::Sampling::default(),
            workload: Vec::new(),
            images: Vec::new(),
            price_book: None,
            warmup_mode: WarmupMode::SamePrompt,
            arrival_mode: ArrivalMode::ClosedLoop,
            max_in_flight: None,
            rubric: None,
            judge_provider: None,
            judge_model: None,
        }
    }
}

/// Live progress notification emitted while a lane runs.
#[derive(Debug, Clone)]
pub struct LaneUpdate {
    /// Provider id (shared, cheap to clone).
    pub provider: Arc<str>,
    /// Variant label when running a sweep (shared, cheap to clone).
    pub variant: Option<Arc<str>>,
    /// Model of the lane that emitted this update; used to disambiguate
    /// multiple lanes of the same provider racing different models.
    pub model: Option<Arc<str>>,
    /// Tokens received so far in the current request.
    pub tokens: u64,
    /// Elapsed milliseconds of the current request.
    pub elapsed_ms: f64,
    /// Time-to-first-byte once observed.
    pub ttfb_ms: Option<f64>,
    /// Whether the current round just finished.
    pub finished: bool,
    /// Round or lane error message.
    pub error: Option<String>,
    /// Provider-reported server-side processing time for the current round.
    pub server_ms: Option<f64>,
    /// The most recent streaming token text (for live preview in the TUI).
    pub last_token: Option<String>,
    /// Remaining rate-limit requests reported by the provider.
    pub ratelimit: Option<String>,
    /// Full per-lane summary attached once on the terminal `finished: true`
    /// update (`O(1)` clone via [`Arc`]), enabling live UIs to render
    /// authoritative post-race goodput, percentiles, accuracy, `$/pass`,
    /// composite podiums, Welch significance verdicts, and SLO indicators.
    pub summary: Option<Arc<LaneSummary>>,
}
