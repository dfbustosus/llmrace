//! llmrace CLI: argument definitions, profile/provider resolution and
//! dispatch. Execution lives in [`run`], standalone modes in [`modes`].

#![forbid(unsafe_code)]

mod mcp;
mod modes;
#[path = "main/resolve.rs"]
mod resolve;
mod run;
#[deny(clippy::unwrap_used)]
mod ui;

use anyhow::{Context, Result};
use clap::Parser;
use llmrace::bench::{ArrivalMode, BenchConfig};
use llmrace::provider::ProviderSpec;
pub(crate) use resolve::*;
use run::{resolve_model, RunConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum ArrivalArg {
    Constant,
    Poisson,
}

impl ArrivalArg {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Constant => "constant",
            Self::Poisson => "poisson",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "constant" => Some(Self::Constant),
            "poisson" => Some(Self::Poisson),
            _ => None,
        }
    }
}

#[derive(Parser, Clone)]
#[command(
    name = "llmrace",
    version,
    about = "\u{1f3c1} Race LLM providers head-to-head in your terminal",
    long_about = "llmrace benchmarks streaming latency, throughput and cost across LLM providers (OpenAI, Anthropic, Groq, OpenRouter, local Ollama or any OpenAI-compatible endpoint) with a live TUI race and shareable markdown, JSON and CSV reports."
)]
pub(crate) struct Cli {
    /// Providers to race (see --list). Omit to auto-detect from env vars.
    /// `provider=model` entries race a specific model; repeat a provider
    /// with different models to race them head-to-head.
    providers: Vec<String>,

    /// Prompt sent to every provider.
    #[arg(
        short,
        long,
        default_value = llmrace::race::DEFAULT_PROMPT
    )]
    prompt: String,

    /// Read the prompt from a file (use `-` for stdin).
    #[arg(help_heading = "Race", long, conflicts_with = "workload")]
    prompt_file: Option<String>,

    /// JSONL workload shared by every lane and by `--ramp`. Each line is
    /// `{"id","prompt","expect"?}`. Rounds walk the file in order and wrap.
    #[arg(help_heading = "Race", long, value_name = "FILE")]
    workload: Option<String>,

    /// Curated built-in benchmark preset (`coding`, `reasoning`, `tool-use`,
    /// `json-strict`, `rag-cache`). See `--list-presets`.
    #[arg(
        help_heading = "Race",
        long,
        value_name = "NAME",
        conflicts_with_all = ["workload", "prompt_file"]
    )]
    preset: Option<String>,

    /// Run a 5-second offline demo race. No API key, no network: simulated
    /// lanes answer the `json-strict` preset, and the fastest one breaks the
    /// schema.
    #[arg(
        help_heading = "Race",
        long,
        conflicts_with_all = [
            "providers", "prompt", "prompt_file", "workload", "preset", "local",
            "model", "images", "tools", "sweep", "context_tokens", "suite",
            "profile", "endpoint", "judge", "rubric", "repeat", "ramp",
            "ramp_rps", "watch", "record", "baseline", "mcp", "ui"
        ]
    )]
    demo: bool,

    /// Auto-discover all running local LLM servers (`ollama`, `mlx`, `llamacpp`,
    /// `vllm`, `sglang`, `lmstudio`) and auto-stamp host hardware into `--tag`
    /// when no explicit `--tag` is given. Combine with cloud providers (e.g.
    /// `llmrace --local openai`) for local-vs-cloud shootouts.
    #[arg(help_heading = "Race", long, conflicts_with = "suite")]
    local: bool,

    /// Measured rounds per provider.
    #[arg(help_heading = "Race", short = 'n', long, default_value_t = 3)]
    runs: usize,

    /// What a warmup round sends: `same-prompt` (default) or `probe`, a
    /// minimal request that cannot prime the provider's prefix cache for
    /// a workload prompt.
    #[arg(help_heading = "Race", long, value_parser = ["same-prompt", "probe"], default_value = "same-prompt")]
    warmup_mode: String,

    /// Warmup rounds excluded from statistics.
    #[arg(help_heading = "Race", long, default_value_t = 1)]
    warmup: usize,

    /// Run rounds for this many seconds instead of a fixed count.
    #[arg(help_heading = "Race", long)]
    duration: Option<u64>,

    /// Run the whole race N times (2..=20), one after another, and report each
    /// lane's median and min-max spread across runs. Multiplies API spend by
    /// N. Writes a Markdown summary to --out (default llmrace-report.md,
    /// overwritten); gates, judging, --record, --duration and the JSON, CSV,
    /// HTML, card and CI report formats are not supported with it.
    #[arg(
        help_heading = "Race",
        long,
        value_name = "N",
        value_parser = clap::value_parser!(u8).range(2..=20),
        conflicts_with_all = [
            "ramp", "ramp_rps", "watch", "suite", "compare", "merge", "ui", "mcp",
            "recommend", "trend", "dashboard", "models", "doctor", "list",
            "list_presets", "init", "init_ci", "import_workload", "alert_test",
            "version_json", "completions", "man", "schema", "duration", "winner",
            "weights", "json", "csv", "html", "card", "pr_comment", "junit",
            "sarif", "baseline", "require_significance", "fail_on_inconclusive",
            "max_ttfb", "slo", "record", "push_gateway", "prom_output",
            "alert_webhook", "notify_desktop", "monthly_requests", "judge",
            "rubric", "histogram", "region", "gate"
        ]
    )]
    repeat: Option<u8>,

    /// Concurrent requests per provider per round.
    #[arg(help_heading = "Race", short = 'c', long, default_value_t = 1)]
    concurrency: usize,

    /// Saturation curve: race at each concurrency level (e.g. 1,2,4,8) and
    /// report throughput per level; conflicts with -c, --sweep and --watch.
    #[arg(help_heading = "Race", long, conflicts_with_all = ["concurrency", "sweep", "watch"])]
    ramp: Option<String>,

    /// Open-loop arrival rate in requests per second (0.01..=10000). Launches
    /// requests on an independent schedule instead of waiting for prior
    /// responses; conflicts with -c, --ramp, --ramp-rps, and --suite.
    #[arg(
        help_heading = "Race",
        long,
        value_name = "RPS",
        conflicts_with_all = ["concurrency", "ramp", "ramp_rps", "suite"]
    )]
    rps: Option<f64>,

    /// Open-loop arrival distribution (`constant` or `poisson`, default
    /// `constant`). Used with `--rps` or `--ramp-rps`.
    #[arg(help_heading = "Race", long, value_enum)]
    arrival: Option<ArrivalArg>,

    /// Maximum concurrent in-flight requests per lane in open-loop mode
    /// (1..=1024, default 64). Used with `--rps` or `--ramp-rps`.
    #[arg(help_heading = "Race", long, value_name = "N")]
    max_in_flight: Option<usize>,

    /// Open-loop saturation curve: race at each arrival rate in requests/sec
    /// (e.g. 0.5,1,2,5) and report aggregate throughput and tail latency;
    /// conflicts with --ramp, --rps, -c, --suite, --sweep, and --watch.
    #[arg(
        help_heading = "Race",
        long,
        value_name = "RATES",
        conflicts_with_all = ["ramp", "rps", "concurrency", "suite", "sweep", "watch"]
    )]
    ramp_rps: Option<String>,

    /// Model override: plain (`gpt-4o-mini`) applies to every provider,
    /// `provider=model` (e.g. `ollama=llama3.2:1b`) targets one. Repeatable.
    #[arg(help_heading = "Race", short, long)]
    model: Vec<String>,

    /// Sampling cap passed as max_tokens.
    #[arg(help_heading = "Race", long, default_value_t = 256)]
    max_tokens: u64,

    /// Sampling temperature (0.0..=2.0), passed through to the provider.
    /// Omit to keep the provider default. Ignored for OpenAI reasoning
    /// models (gpt-5, o-series), which reject the field. Anthropic only
    /// accepts 0..=1.
    #[arg(help_heading = "Prompt shaping", long)]
    temperature: Option<f64>,

    /// Nucleus sampling top-p (0.0..=1.0). Omit to keep the provider default.
    #[arg(help_heading = "Prompt shaping", long)]
    top_p: Option<f64>,

    /// Deterministic seed for OpenAI-compatible, Gemini, and Ollama native wires.
    /// Other providers ignore it. Omit to leave sampling unseeded.
    #[arg(help_heading = "Prompt shaping", long)]
    seed: Option<u64>,

    /// Fill whichever of temperature, top-p and seed are still unset, after
    /// the profile is applied: 0, 1 and 0. A flag or a profile value already
    /// set wins. Omit to leave each provider's own default. OpenAI reasoning
    /// models still ignore these three fields on the wire.
    #[arg(help_heading = "Prompt shaping", long)]
    reproducible: bool,

    /// System prompt sent with every request. Omit to send only the user prompt.
    #[arg(help_heading = "Prompt shaping", long)]
    system: Option<String>,

    /// Require every lane to answer with a JSON object
    /// (`response_format: json_object` / `responseMimeType` / Ollama `format: "json"`).
    #[arg(
        help_heading = "Prompt shaping",
        long,
        conflicts_with = "response_schema"
    )]
    json_output: bool,

    /// Require every lane to answer with JSON matching this JSON Schema
    /// file (OpenAI `json_schema`, Anthropic `output_config.format`,
    /// Cohere `response_format.schema`, Gemini/Vertex `responseSchema`;
    /// Bedrock and mock ignore it).
    #[arg(help_heading = "Prompt shaping", long, value_name = "FILE")]
    response_schema: Option<String>,

    /// Unified reasoning effort tier (`off`, `minimal`, `low`, `medium`, `high`).
    /// Mapped per wire: OpenAI `reasoning_effort` / Responses `reasoning.effort`,
    /// Anthropic adaptive `output_config.effort`, Gemini `thinkingLevel`,
    /// Ollama `think`, and Bedrock Claude reasoning settings.
    #[arg(help_heading = "Prompt shaping", long, value_parser = ["off", "minimal", "low", "medium", "high"])]
    reasoning_effort: Option<String>,

    /// Explicit thinking token budget (`0` disables thinking where supported).
    /// Anthropic and Bedrock require `--max-tokens > --thinking-budget` and a
    /// budget `>= 1024` when enabling thinking.
    #[arg(help_heading = "Prompt shaping", long)]
    thinking_budget: Option<u64>,

    /// Prompt prefix caching breakpoint TTL (`5m` or `1h`).
    /// Emits Anthropic `cache_control`, Bedrock Converse `cachePoint`
    /// (`1h` on Claude models), and a deterministic `prompt_cache_key` on
    /// OpenAI Chat/Responses; other wires ignore it while stamping the
    /// request hash.
    #[arg(
        help_heading = "Prompt shaping",
        long,
        visible_alias = "cache-prefix",
        value_parser = ["5m", "1h"]
    )]
    prompt_cache: Option<String>,

    /// Attach a local image file (PNG, JPEG, WebP, GIF; max 5 MiB) or inline
    /// `data:image/<png|jpeg|webp|gif>;base64,...` URI to the prompt.
    /// Repeatable up to 8 images (20 MiB total). For multi-prompt vision
    /// benchmarks, declare `"images"` per line in a `--workload` JSONL file.
    #[arg(
        help_heading = "Prompt shaping",
        long = "image",
        value_name = "PATH_OR_DATA_URI",
        conflicts_with_all = [
            "workload",
            "preset",
            "context_tokens",
            "suite",
            "import_workload",
            "mcp",
            "ui",
            "compare",
            "merge",
            "doctor",
            "list",
            "list_presets",
            "init",
            "init_ci",
            "models",
            "dashboard",
            "trend",
            "recommend",
            "version_json",
            "alert_test",
            "completions",
            "man",
            "schema",
        ]
    )]
    images: Vec<String>,

    /// Per-request timeout in seconds.
    #[arg(help_heading = "Race", long, default_value_t = 120)]
    timeout: u64,

    /// Retry a failed round up to N additional times before it counts as failed.
    #[arg(help_heading = "Race", long, default_value_t = 0)]
    retries: usize,

    /// Declare an overall winner with a composite score (ttfb/tps/p95 weighted).
    #[arg(help_heading = "Scoring", long)]
    winner: bool,

    /// Composite score weights: ttfb=30,tps=40,p95=30,task=40 (with --winner).
    /// `task` counts only when the race had a task. `cost` counts only when
    /// every scored lane has a price.
    #[arg(help_heading = "Scoring", long)]
    weights: Option<String>,

    /// Run an MCP server on stdio — agents race providers and gate
    /// baselines as tools (race, gate, doctor, list).
    #[arg(help_heading = "Modes", long)]
    mcp: bool,

    /// Launch the interactive local Web Studio (`http://127.0.0.1:<port>`)
    /// with live streaming race track, interactive weight sliders, Pareto
    /// frontier, ROI calculator, diff inspector, and 2x PNG/SVG card export.
    #[arg(
        help_heading = "Modes",
        long,
        conflicts_with_all = [
            "mcp",
            "local",
            "watch",
            "suite",
            "ramp",
            "ramp_rps",
            "compare",
            "merge",
            "doctor",
            "schema",
            "dashboard",
            "trend",
            "recommend",
            "list",
            "list_presets",
            "init",
            "init_ci",
            "man",
            "version_json",
            "alert_test",
            "import_workload",
            "models",
            "completions",
        ]
    )]
    ui: bool,

    /// Loopback TCP port for `--ui` (use `0` for an OS-assigned port).
    #[arg(help_heading = "Modes", long, default_value_t = 7878, requires = "ui")]
    ui_port: u16,

    /// With `--ui`: print the Studio URL without auto-opening a browser.
    #[arg(help_heading = "Modes", long, requires = "ui")]
    no_open: bool,

    /// Compare two saved JSON reports side by side (a.json,b.json) and exit.
    #[arg(help_heading = "Modes", long, value_delimiter = ',')]
    compare: Vec<String>,

    /// With --compare: exit 1 when the comparison fails the regression gate.
    #[arg(help_heading = "Modes", long)]
    gate: bool,

    /// Merge region-tagged probe reports (comma-separated) into a
    /// cross-region comparison table and exit.
    #[arg(help_heading = "Modes", long, value_delimiter = ',')]
    merge: Vec<String>,

    /// Region tag stamped into the JSON report (used by distributed probes).
    #[arg(help_heading = "Modes", long)]
    region: Option<String>,

    /// Register a custom OpenAI-compatible endpoint (e.g. vLLM, LiteLLM).
    #[arg(help_heading = "Custom endpoint", long, requires = "provider_name")]
    endpoint: Option<String>,

    /// Name for the custom endpoint provider.
    #[arg(help_heading = "Custom endpoint", long)]
    provider_name: Option<String>,

    /// Env var holding the API key for the custom endpoint.
    #[arg(help_heading = "Custom endpoint", long)]
    api_key_env: Option<String>,

    /// Wire protocol of the custom endpoint: `chat` (OpenAI
    /// /v1/chat/completions, the default), `responses` (/v1/responses),
    /// or `ollama` (Ollama native /api/chat NDJSON).
    #[arg(help_heading = "Custom endpoint", long, value_parser = ["chat", "responses", "ollama"], requires = "endpoint")]
    wire: Option<String>,

    /// Authentication header style for the custom endpoint: `bearer`
    /// (`Authorization: Bearer <key>`, the default) or `api-key`
    /// (`api-key: <key>`, e.g. Azure OpenAI).
    #[arg(help_heading = "Custom endpoint", long = "auth-header", value_parser = ["bearer", "api-key"], requires = "endpoint")]
    auth_header: Option<String>,

    /// Additional HTTP header (`KEY:VALUE`) sent to the custom endpoint.
    /// Repeatable. For secret values, prefer `header_envs` in `llmrace.toml`
    /// so credentials do not appear in process arguments.
    #[arg(
        help_heading = "Custom endpoint",
        long = "header",
        value_name = "KEY:VALUE",
        requires = "endpoint"
    )]
    headers: Vec<String>,

    /// Disable the live TUI (CI-friendly).
    #[arg(help_heading = "Output", long)]
    no_tui: bool,

    /// Also write a JSON report.
    #[arg(help_heading = "Output", long)]
    json: bool,

    /// Also write a CSV report with per-run rows.
    #[arg(help_heading = "Output", long)]
    csv: bool,

    /// Also write a self-contained shareable HTML report.
    #[arg(help_heading = "Output", long)]
    html: bool,

    /// Also write a shareable standalone dark-theme SVG race card.
    #[arg(help_heading = "Output", long)]
    card: bool,

    /// Write a sticky GitHub PR comment in Markdown (use `-` for stdout).
    #[arg(help_heading = "Output", long, value_name = "FILE")]
    pr_comment: Option<String>,

    /// Hardware or environment label stamped into `--card`, `--html`,
    /// `--pr-comment`, and Markdown reports (e.g. `"Apple M4 Max · 64GB"` or
    /// `"us-east-1 · H100"`).
    #[arg(help_heading = "Output", long, value_name = "LABEL")]
    tag: Option<String>,

    /// Project monthly & annual spend plus migration ROI across priced lanes
    /// (accepts positive integers or `k`/`m`/`b` shorthand, e.g. `100k`, `1m`,
    /// `2.5m`).
    #[arg(
        help_heading = "Output",
        long,
        value_name = "N",
        value_parser = llmrace::report::parse_monthly_requests
    )]
    monthly_requests: Option<u64>,

    /// Also write a JUnit XML report — one test case per checked prompt,
    /// so CI test reporters show a failing prompt as a failing test.
    #[arg(help_heading = "Output", long)]
    junit: bool,

    /// Also write a SARIF 2.1.0 report — every gate failure becomes a
    /// code-scanning alert (upload with codeql-action/upload-sarif).
    #[arg(help_heading = "Output", long)]
    sarif: bool,

    /// Compare results against a baseline JSON report (CI quality gate).
    #[arg(help_heading = "CI gates", long)]
    baseline: Option<String>,

    /// Maximum tolerated regression in percent when --baseline is set.
    #[arg(help_heading = "CI gates", long, default_value_t = 15.0)]
    max_regression: f64,

    /// With --baseline: only fail the gate on statistically significant
    /// regressions (Welch p < 0.05 on per-run data) — flake-resistant CI.
    #[arg(help_heading = "CI gates", long)]
    require_significance: bool,

    /// Fail a significance gate when a breached metric has no usable test
    /// (for example p95 or too few per-prompt samples).
    #[arg(help_heading = "CI gates", long, requires = "require_significance")]
    fail_on_inconclusive: bool,

    /// Exit 1 if any provider's mean TTFB exceeds this many milliseconds.
    #[arg(help_heading = "CI gates", long)]
    max_ttfb: Option<f64>,

    /// Multi-metric SLO gate (e.g. `max_ttfb_p95_ms=500,max_error_rate=0.02,min_goodput_tps=50`).
    /// Repeatable; later entries and CLI flags overlay earlier/profile thresholds.
    #[arg(
        help_heading = "CI gates",
        long = "slo",
        value_name = "SPEC",
        conflicts_with_all = ["compare", "ramp", "ramp_rps", "suite"]
    )]
    pub(crate) slo: Vec<String>,

    /// Profile-supplied SLO policy loaded from `[profiles.<name>.slo]`,
    /// merged under any CLI `--slo` overlays.
    #[arg(skip)]
    pub(crate) profile_slo: Option<llmrace::gates::SloPolicy>,

    /// Output report path (markdown).
    #[arg(
        help_heading = "Output",
        short,
        long,
        default_value = DEFAULT_REPORT_PATH
    )]
    out: String,

    /// Append this run to the persistent history (~/.local/share/llmrace/history.jsonl).
    #[arg(help_heading = "History & monitoring", long)]
    record: bool,

    /// History storage backend for --record/--trend/--dashboard.
    #[arg(help_heading = "History & monitoring", long, default_value = "jsonl")]
    storage: String,

    /// Print provider trends from recorded history and exit (with --days).
    #[arg(help_heading = "History & monitoring", long)]
    trend: bool,

    /// Print a provider recommendation from recorded history and exit.
    #[arg(help_heading = "History & monitoring", long)]
    recommend: bool,

    /// Export format for `--recommend` (supported: `litellm` for a LiteLLM
    /// proxy router YAML config; prints to stdout or `--out <file>`).
    #[arg(help_heading = "History & monitoring", long, value_name = "FORMAT")]
    export: Option<String>,

    /// Render the recorded history into a static HTML dashboard and exit.
    #[arg(help_heading = "History & monitoring", long)]
    dashboard: bool,

    /// Days of history to analyze with --trend.
    #[arg(help_heading = "History & monitoring", long, default_value_t = 30)]
    days: u64,

    /// Include the latency distribution section (percentiles + histogram) in the markdown report.
    #[arg(help_heading = "Output", long)]
    histogram: bool,

    /// Benchmark tool calling and measure argument validity. Optional task
    /// name from the registry (weather, math, lookup); defaults to weather.
    /// Conflicts with --sweep (both control the prompt).
    #[arg(help_heading = "Prompt shaping", long, num_args = 0..=1, default_missing_value = "weather", conflicts_with = "sweep")]
    tools: Option<String>,

    /// LLM judge provider for post-race response grading (`provider` or
    /// `provider=model`, e.g. `openai=gpt-4o-mini`, `ollama=llama3.2:1b`, or
    /// `mock`). Requires `--rubric` or per-prompt workload rubrics.
    #[arg(
        help_heading = "Evaluation",
        long,
        value_name = "PROVIDER[=MODEL]",
        conflicts_with_all = ["ramp", "ramp_rps", "watch"]
    )]
    judge: Option<String>,

    /// Grading rubric evaluated by `--judge` (single-prompt or fallback for
    /// workload prompts without their own `rubric`, max 8192 bytes).
    #[arg(
        help_heading = "Evaluation",
        long,
        value_name = "TEXT",
        conflicts_with_all = ["ramp", "ramp_rps", "watch"]
    )]
    rubric: Option<String>,

    /// Push race metrics to a Prometheus pushgateway job URL after the race.
    #[arg(help_heading = "History & monitoring", long)]
    push_gateway: Option<String>,

    /// Write Prometheus text-format metrics to a file (no pushgateway needed).
    #[arg(help_heading = "History & monitoring", long)]
    prom_output: Option<String>,

    /// Continuous monitoring: re-run the race every N seconds and alert on degradation.
    #[arg(help_heading = "History & monitoring", long)]
    watch: bool,

    /// Seconds between watch rounds (with --watch).
    #[arg(help_heading = "History & monitoring", long, default_value_t = 900)]
    every: u64,

    /// Consecutive degraded rounds before a --watch alert fires (debounce).
    #[arg(help_heading = "History & monitoring", long, default_value_t = 1)]
    alert_rounds: usize,

    /// POST watch alerts to a webhook URL (Slack/Discord-compatible JSON).
    #[arg(help_heading = "History & monitoring", long)]
    alert_webhook: Option<String>,

    /// Desktop notification on race completion and watch alerts.
    #[arg(help_heading = "Output", long)]
    notify_desktop: bool,

    /// Send a test alert to --alert-webhook (verify your pipeline).
    #[arg(help_heading = "History & monitoring", long)]
    alert_test: bool,

    /// Print machine-readable version info for CI scripts.
    #[arg(help_heading = "Modes", long)]
    version_json: bool,

    /// Run the race once per comma-separated prompt variant (short,long,code,json,reasoning).
    #[arg(help_heading = "Prompt shaping", long)]
    sweep: Option<String>,

    /// Long-context prefill & cache scaling sweep at comma-separated token
    /// budgets (e.g. `1k,4k,16k`). Generates deterministic prompts sized to
    /// each target context length; pair with `--prompt-cache 5m --warmup-mode probe`.
    #[arg(
        help_heading = "Prompt shaping",
        long,
        value_name = "SIZES",
        conflicts_with_all = ["sweep", "workload", "preset", "tools", "ramp", "ramp_rps", "watch", "suite"]
    )]
    context_tokens: Option<String>,

    /// Load a named profile from llmrace.toml (explicit flags win).
    #[arg(help_heading = "Prompt shaping", long)]
    profile: Option<String>,

    /// Run a benchmark suite (multiple named races from a TOML file).
    #[arg(help_heading = "Prompt shaping", long)]
    suite: Option<String>,

    /// List built-in providers.
    #[arg(help_heading = "Modes", long)]
    list: bool,

    /// List curated built-in benchmark presets (`--preset`).
    #[arg(help_heading = "Modes", long)]
    list_presets: bool,

    /// Import a Promptfoo (YAML/JSON), OpenAI Evals (JSONL), HuggingFace
    /// (JSONL), or CSV dataset into an `llmrace` JSONL workload (`--out -` for stdout).
    #[arg(help_heading = "Modes", long, value_name = "FILE")]
    import_workload: Option<String>,

    /// Source format for `--import-workload`: `auto` (default), `promptfoo`,
    /// `openai-evals`, `huggingface`, or `csv`.
    #[arg(
        help_heading = "Modes",
        long,
        value_name = "FORMAT",
        default_value = "auto"
    )]
    import_format: String,

    /// List the models a provider currently offers (e.g. `--models groq`).
    /// Bare `--models` lists models for every auto-detected provider.
    #[arg(help_heading = "Modes", long, num_args = 0..=1, default_missing_value = "*")]
    models: Option<String>,

    /// Run environment diagnostics (keys, endpoints, Ollama, config, history).
    #[arg(help_heading = "Modes", long)]
    doctor: bool,

    /// Suppress terminal output except for errors (for scripts and CI).
    #[arg(help_heading = "Output", long)]
    quiet: bool,

    /// Create a starter llmrace.toml with example profiles and exit.
    #[arg(help_heading = "Modes", long)]
    init: bool,

    /// Create a ready-to-commit `.github/workflows/llmrace-gate.yml` CI gate
    /// workflow tailored to detected provider env vars (or offline `mock`
    /// fallback) and exit.
    #[arg(help_heading = "Modes", long, conflicts_with = "init")]
    init_ci: bool,

    /// Override pricing: provider/model=input:output[:cached[:write[:write_1h]]] (USD per million tokens). Repeatable.
    #[arg(
        help_heading = "Prompt shaping",
        long = "price",
        conflicts_with = "mcp"
    )]
    prices: Vec<String>,

    /// Load custom per-model pricing overrides from a TOML or JSON file
    /// (layered above `[pricing]` in `llmrace.toml` and below `--price`).
    #[arg(
        help_heading = "Prompt shaping",
        long = "price-file",
        value_name = "PATH",
        conflicts_with = "mcp"
    )]
    price_file: Option<String>,

    /// Print shell completions for the given shell and exit.
    #[arg(help_heading = "Modes", long)]
    completions: Option<String>,

    /// Print the man page (roff) and exit.
    #[arg(help_heading = "Modes", long)]
    man: bool,

    /// Print the JSON Schema for race.json reports and exit.
    #[arg(help_heading = "Modes", long)]
    schema: bool,
}

/// Default `--out` path.
pub(crate) const DEFAULT_REPORT_PATH: &str = "llmrace-report.md";

/// Options `-h` lists. Every other option stays in `--help`.
const COMMON_OPTIONS: &[&str] = &[
    "providers",
    "prompt",
    "workload",
    "preset",
    "demo",
    "local",
    "runs",
    "concurrency",
    "model",
    "max_tokens",
    "ui",
    "winner",
    "judge",
    "rubric",
    "no_tui",
    "json",
    "html",
    "card",
    "out",
    "baseline",
    "slo",
    "init_ci",
    "record",
    "mcp",
    "list",
    "list_presets",
    "doctor",
];

const HELP_EXAMPLES: &str = "\
Examples:
  llmrace --demo                                  Simulated race, no API key needed
  llmrace --local --preset coding --winner        Race every local server that is running
  llmrace openai anthropic --preset coding --winner
  llmrace openai=gpt-6-luna openai=gpt-5.6-luna   Race two models of one provider
  llmrace --ui                                    Race from your browser";

/// The CLI definition, with `-h` cut down to [`COMMON_OPTIONS`].
fn command() -> clap::Command {
    <Cli as clap::CommandFactory>::command()
        .mut_args(|arg| {
            let common = COMMON_OPTIONS.contains(&arg.get_id().as_str());
            arg.hide_short_help(!common)
        })
        .after_help(format!(
            "{HELP_EXAMPLES}\n\nThese are the common options. Run `llmrace --help` for all of them."
        ))
        .after_long_help(HELP_EXAMPLES)
}

fn main() -> Result<()> {
    // Parse synchronously on a clean stack before starting the Tokio runtime
    // (critical on Windows where the default main-thread stack is 1 MiB) and
    // retain `cmd` so `--completions`/`--man` never rebuild `Cli::command()`
    // inside the async dispatch state machine.
    let cmd = command();
    let matches = cmd.clone().get_matches();
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    let mut cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches)?;
    if let Some(source) = &cli.prompt_file {
        const MAX_PROMPT_BYTES: usize = 4 * 1024 * 1024;
        let content = if source == "-" {
            llmrace::util::read_utf8_bounded(
                std::io::stdin().lock(),
                MAX_PROMPT_BYTES as u64,
                "stdin",
            )
            .with_context(|| "reading prompt from stdin")?
        } else {
            llmrace::util::read_regular_file_bounded(
                std::path::Path::new(source),
                MAX_PROMPT_BYTES,
                "prompt file",
            )
            .with_context(|| format!("reading prompt file {source}"))?
        };
        cli.prompt = content;
    }
    let (mut cli, config) = apply_profile(cli, &explicit)?;
    if cli.demo {
        apply_demo(&mut cli, explicit("runs"), explicit("warmup"));
    }
    if cli.reproducible {
        cli.temperature.get_or_insert(0.0);
        cli.top_p.get_or_insert(1.0);
        cli.seed.get_or_insert(0);
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .with_context(|| "initializing Tokio runtime")?;
    let code = rt.block_on(Box::pin(dispatch(cli, config, cmd)))?;
    if code != 0 {
        use std::io::Write as _;
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        std::process::exit(code);
    }
    Ok(())
}

const MAX_RESPONSE_SCHEMA_BYTES: usize = 256 * 1024;

fn read_response_schema_file(path: &str) -> Result<String> {
    llmrace::util::read_regular_file_bounded(
        std::path::Path::new(path),
        MAX_RESPONSE_SCHEMA_BYTES,
        "response schema",
    )
    .map_err(|e| anyhow::anyhow!("reading response schema {path}: {e}"))
}

/// Routes to a standalone mode or the race; returns the process exit code.
pub(crate) fn sampling_from_cli(cli: &Cli) -> Result<llmrace::provider::Sampling> {
    let json_output = if cli.json_output {
        Some(llmrace::provider::JsonOutput::Object)
    } else if let Some(path) = &cli.response_schema {
        let raw = read_response_schema_file(path)?;
        let schema: serde_json::Value = serde_json::from_str(&raw)
            .with_context(|| format!("parsing response schema {path}"))?;
        Some(llmrace::provider::JsonOutput::Schema(schema))
    } else {
        None
    };
    let reasoning_effort = match cli.reasoning_effort.as_deref() {
        None => None,
        Some(raw) => match llmrace::provider::ReasoningEffort::parse(raw) {
            Some(effort) => Some(effort),
            None => anyhow::bail!(
                "invalid --reasoning-effort '{raw}' (expected off, minimal, low, medium, or high)"
            ),
        },
    };
    let prompt_cache = match cli.prompt_cache.as_deref() {
        None => None,
        Some(raw) => match llmrace::provider::PromptCache::parse(raw) {
            Some(cache) => Some(cache),
            None => anyhow::bail!("invalid --prompt-cache '{raw}' (expected 5m or 1h)"),
        },
    };
    llmrace::provider::Sampling {
        temperature: cli.temperature,
        top_p: cli.top_p,
        seed: cli.seed,
        system: cli.system.clone(),
        json_output,
        reasoning_effort,
        thinking_budget: cli.thinking_budget,
        prompt_cache,
    }
    .checked()
    .map_err(|e| anyhow::anyhow!("{e}"))
}

fn resolve_arrival_from_cli(cli: &Cli) -> Result<(ArrivalMode, Option<usize>)> {
    if cli.rps.is_some() || cli.ramp_rps.is_some() {
        if cli.concurrency > 1 {
            anyhow::bail!("--rps/--ramp-rps cannot be combined with --concurrency > 1");
        }
        if let Some(mif) = cli.max_in_flight {
            ArrivalMode::check_max_in_flight(mif)
                .map_err(|msg| anyhow::anyhow!("--max-in-flight: {msg}"))?;
        }
        if let Some(rps) = cli.rps {
            let mode = ArrivalMode::from_kind_and_rps(cli.arrival.map(ArrivalArg::as_str), rps)
                .map_err(|msg| anyhow::anyhow!("--rps: {msg}"))?;
            Ok((mode, cli.max_in_flight))
        } else {
            Ok((ArrivalMode::ClosedLoop, None))
        }
    } else {
        if cli.arrival.is_some() {
            anyhow::bail!("--arrival requires --rps or --ramp-rps");
        }
        if cli.max_in_flight.is_some() {
            anyhow::bail!("--max-in-flight requires --rps or --ramp-rps");
        }
        Ok((ArrivalMode::ClosedLoop, None))
    }
}

fn resolve_slo_from_cli(cli: &Cli) -> Result<Option<llmrace::gates::SloPolicy>> {
    let mut policy = cli.profile_slo;
    for spec in &cli.slo {
        let parsed = llmrace::gates::SloPolicy::parse_spec(spec)
            .map_err(|msg| anyhow::anyhow!("invalid --slo '{spec}': {msg}"))?;
        policy = Some(match policy {
            Some(base) => base.merge(parsed),
            None => parsed,
        });
    }
    if let Some(p) = policy {
        p.validate()
            .map_err(|msg| anyhow::anyhow!("invalid SLO policy: {msg}"))?;
        if p.is_empty() {
            return Ok(None);
        }
    }
    Ok(policy)
}

fn build_cli_price_overrides(
    price_file: Option<&str>,
    cli_prices: &[String],
) -> Result<llmrace::cost::PriceBook> {
    let mut book = match price_file {
        Some(path) => llmrace::cost::PriceBook::load_file(std::path::Path::new(path))
            .with_context(|| format!("loading --price-file '{path}'"))?,
        None => llmrace::cost::PriceBook::new(),
    };
    for raw in cli_prices {
        let over = llmrace::cost::parse_price_override(raw)?;
        book.insert(over.key, over.rates);
    }
    Ok(book)
}

fn merge_config_pricing(
    config: Option<&llmrace::config::Config>,
    cli_overrides: &llmrace::cost::PriceBook,
) -> Result<llmrace::cost::PriceBook> {
    let mut book = match config {
        Some(cfg) => cfg.price_book().map_err(|e| anyhow::anyhow!("{e}"))?,
        None => llmrace::cost::PriceBook::new(),
    };
    book.merge(cli_overrides);
    Ok(book)
}

/// First option that cannot be combined with `--repeat`, checked after the
/// profile is applied (profile values bypass clap's `conflicts_with_all`).
fn repeat_conflict(cli: &Cli, slo_set: bool) -> Option<&'static str> {
    let flags: [(bool, &'static str); 22] = [
        (slo_set, "--slo / profile slo"),
        (cli.duration.is_some(), "--duration"),
        (cli.winner, "--winner"),
        (cli.weights.is_some(), "--weights"),
        (cli.json, "--json"),
        (cli.csv, "--csv"),
        (cli.html, "--html"),
        (cli.card, "--card"),
        (cli.pr_comment.is_some(), "--pr-comment"),
        (cli.junit, "--junit"),
        (cli.sarif, "--sarif"),
        (cli.baseline.is_some(), "--baseline"),
        (cli.require_significance, "--require-significance"),
        (cli.fail_on_inconclusive, "--fail-on-inconclusive"),
        (cli.max_ttfb.is_some(), "--max-ttfb"),
        (cli.record, "--record"),
        (cli.judge.is_some(), "--judge"),
        (cli.rubric.is_some(), "--rubric"),
        (cli.histogram, "--histogram"),
        (cli.push_gateway.is_some(), "--push-gateway"),
        (cli.prom_output.is_some(), "--prom-output"),
        (cli.watch, "--watch"),
    ];
    flags.iter().find(|(set, _)| *set).map(|(_, name)| *name)
}

async fn dispatch(
    cli: Cli,
    config: Option<llmrace::config::Config>,
    mut cmd: clap::Command,
) -> Result<i32> {
    // Reject impossible sampling, arrival, gate, pricing, and SLO settings before any mode, including --suite.
    let _ = sampling_from_cli(&cli)?;
    let _ = resolve_arrival_from_cli(&cli)?;
    let slo = resolve_slo_from_cli(&cli)?;
    if cli.repeat.is_some() {
        if let Some(flag) = repeat_conflict(&cli, slo.is_some()) {
            anyhow::bail!("--repeat cannot be combined with {flag}");
        }
    }
    if !cli.images.is_empty()
        && (cli.workload.is_some()
            || cli.preset.is_some()
            || cli.context_tokens.is_some()
            || cli.suite.is_some()
            || cli.import_workload.is_some())
    {
        anyhow::bail!(
            "--image cannot be combined with --workload, --preset, --context-tokens, --suite, or --import-workload"
        );
    }
    let cli_prices = build_cli_price_overrides(cli.price_file.as_deref(), &cli.prices)?;
    if cli.gate && cli.compare.is_empty() {
        anyhow::bail!("--gate requires --compare <baseline.json,current.json>");
    }
    if cli.export.is_some() && !cli.recommend {
        anyhow::bail!("--export requires --recommend");
    }
    if slo.is_some()
        && (!cli.compare.is_empty()
            || cli.ramp.is_some()
            || cli.ramp_rps.is_some()
            || cli.suite.is_some())
    {
        anyhow::bail!(
            "--slo / profile slo cannot be combined with --compare, --ramp, --ramp-rps, or --suite"
        );
    }
    if !cli.max_regression.is_finite() || cli.max_regression < 0.0 {
        anyhow::bail!("--max-regression must be finite and nonnegative");
    }
    if cli
        .max_ttfb
        .is_some_and(|value| !value.is_finite() || value < 0.0)
    {
        anyhow::bail!("--max-ttfb must be finite and nonnegative");
    }
    if cli.fail_on_inconclusive && !cli.require_significance {
        anyhow::bail!("--fail-on-inconclusive requires --require-significance");
    }
    if cli.duration == Some(0) {
        anyhow::bail!("--duration must be positive");
    }
    if cli.max_tokens == 0 || cli.warmup.checked_add(cli.runs).is_none() {
        anyhow::bail!("max-tokens must be positive and round counts must not overflow");
    }
    if let Some(suite_path) = &cli.suite {
        let suite = llmrace::suite::load(std::path::Path::new(suite_path))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        return modes::run_suite(suite, &cli, config.as_ref(), Some(&cli_prices)).await;
    }

    if cli.init {
        return modes::init().map(|_| 0);
    }
    if cli.init_ci {
        return modes::init_ci().map(|_| 0);
    }
    if cli.mcp {
        return mcp::serve().await.map(|_| 0);
    }
    if cli.ui {
        return ui::serve(cli.ui_port, !cli.no_open, &cli.storage, cli_prices)
            .await
            .map(|_| 0);
    }
    if cli.doctor {
        return modes::doctor(cli.json).await.map(|_| 0);
    }
    if let Some(shell) = &cli.completions {
        return modes::completions(shell, &mut cmd).map(|_| 0);
    }
    if cli.man {
        return modes::man(cmd).map(|_| 0);
    }
    if cli.schema {
        print!("{}", llmrace::schema::race_report_schema());
        return Ok(0);
    }
    if cli.list {
        return modes::list(cli.json).map(|_| 0);
    }
    if cli.list_presets {
        return modes::list_presets(cli.json).map(|_| 0);
    }
    if let Some(src) = &cli.import_workload {
        return modes::import_workload(src, &cli.import_format, &cli.out).map(|_| 0);
    }
    if let Some(target) = &cli.models {
        let custom = cli.custom_endpoint_args();
        return modes::models_for_cli(target, custom.as_ref(), &cli.model, config.as_ref())
            .await
            .map(|_| 0);
    }
    if cli.dashboard {
        return modes::dashboard(cli.days, &cli.out, &cli.storage).map(|_| 0);
    }
    if cli.merge.len() >= 2 {
        return modes::merge(&cli.merge, cli.json, &cli.out).map(|_| 0);
    }
    if cli.merge.len() == 1 {
        anyhow::bail!("--merge expects two or more comma-separated report paths");
    }
    if !cli.compare.is_empty() {
        if cli.compare.len() != 2 {
            anyhow::bail!(
                "--compare expects exactly two comma-separated report paths (a.json,b.json)"
            );
        }
        return modes::compare(
            &cli.compare,
            &modes::CompareOptions {
                max_regression_pct: cli.max_regression,
                gate: cli.gate,
                require_significance: cli.require_significance,
                fail_on_inconclusive: cli.fail_on_inconclusive,
                json: cli.json,
                junit: cli.junit,
                sarif: cli.sarif,
                out: &cli.out,
            },
        );
    }
    if cli.version_json {
        return modes::version_json().map(|_| 0);
    }
    if cli.alert_test {
        return modes::alert_test(cli.alert_webhook.as_deref(), cli.notify_desktop)
            .await
            .map(|_| 0);
    }
    if cli.recommend {
        let discovered = discover_config_if_missing(config.as_ref())?;
        let effective_config = config.as_ref().or(discovered.as_ref());
        let price_book = merge_config_pricing(effective_config, &cli_prices)?;
        return modes::recommend(
            cli.json,
            cli.export.as_deref(),
            &cli.out,
            &cli.storage,
            Some(&price_book),
        )
        .map(|_| 0);
    }
    if cli.trend {
        return modes::trend(cli.days, &cli.providers, &cli.storage).map(|_| 0);
    }

    let repeat = cli.repeat;
    let demo_next_steps = cli.demo && !cli.quiet;
    let cfg = build_run_config_with_prices(cli, config.as_ref(), Some(&cli_prices))?;
    if let Some(n) = repeat {
        run::repeat_race(cfg, usize::from(n)).await
    } else if let Some(spec) = &cfg.ramp {
        let levels = run::parse_ramp_levels(spec)?;
        run::ramp_race(cfg, &levels).await
    } else if let Some(spec) = &cfg.ramp_rps {
        let levels = run::parse_rps_levels(spec)?;
        run::ramp_rps_race(cfg, &levels).await
    } else if cfg.watch {
        run::watch_race(cfg).await
    } else {
        let (code, _) = run::run_race(cfg).await?;
        if demo_next_steps {
            eprintln!("{DEMO_NEXT_STEPS}");
        }
        Ok(code)
    }
}

impl Cli {
    /// The warmup mode selected on the CLI, shared by the race and suite paths.
    pub(crate) fn warmup_mode(&self) -> llmrace::bench::WarmupMode {
        if self.warmup_mode == "probe" {
            llmrace::bench::WarmupMode::ConnectionProbe
        } else {
            llmrace::bench::WarmupMode::SamePrompt
        }
    }

    /// Borrowed custom endpoint flags when both `--endpoint` and
    /// `--provider-name` were given.
    pub(crate) fn custom_endpoint_args(&self) -> Option<CustomEndpointArgs<'_>> {
        let (Some(endpoint), Some(name)) =
            (self.endpoint.as_deref(), self.provider_name.as_deref())
        else {
            return None;
        };
        Some(CustomEndpointArgs {
            endpoint,
            name,
            api_key_env: self.api_key_env.as_deref(),
            wire: self.wire.as_deref(),
            auth_header: self.auth_header.as_deref(),
            headers: &self.headers,
        })
    }
}

#[cfg(test)]
#[path = "main/tests.rs"]
mod tests;
