//! llmrace CLI: argument definitions, profile/provider resolution and
//! dispatch. Execution lives in [`run`], standalone modes in [`modes`].

#![forbid(unsafe_code)]

mod mcp;
mod modes;
mod run;
#[deny(clippy::unwrap_used)]
mod ui;

use anyhow::{Context, Result};
use clap::Parser;
use llmrace::bench::{ArrivalMode, BenchConfig};
use llmrace::provider::ProviderSpec;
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
        default_value = "llmrace-report.md"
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

fn main() -> Result<()> {
    // Parse synchronously on a clean stack before starting the Tokio runtime
    // (critical on Windows where the default main-thread stack is 1 MiB) and
    // retain `cmd` so `--completions`/`--man` never rebuild `Cli::command()`
    // inside the async dispatch state machine.
    let cmd = <Cli as clap::CommandFactory>::command();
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
        run::run_race(cfg).await.map(|(code, _)| code)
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

/// Pre-flight credential check for experimental providers (Bedrock, Vertex),
/// shared by `--suite` and standard race builds.
pub(crate) fn check_provider_credentials(selected: &[ProviderSpec]) -> Result<()> {
    for spec in selected {
        if spec.experimental {
            match spec.wire {
                llmrace::provider::Wire::Bedrock => {
                    if llmrace::provider::sigv4_credential_check().is_none() {
                        anyhow::bail!(
                            "bedrock requires AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY (AWS_REGION defaults to us-east-1)"
                        );
                    }
                }
                llmrace::provider::Wire::Vertex
                    if std::env::var("GOOGLE_APPLICATION_CREDENTIALS").is_err() =>
                {
                    anyhow::bail!(
                        "vertex requires GOOGLE_APPLICATION_CREDENTIALS (service-account JSON), GOOGLE_CLOUD_PROJECT and GOOGLE_CLOUD_REGION"
                    );
                }
                llmrace::provider::Wire::Vertex => {}
                _ => {}
            }
        }
    }
    Ok(())
}

pub(crate) fn discover_config_if_missing(
    config: Option<&llmrace::config::Config>,
) -> Result<Option<llmrace::config::Config>> {
    match config {
        Some(_) => Ok(None),
        None => Ok(Some(
            llmrace::config::Config::discover().with_context(|| "loading llmrace.toml")?,
        )),
    }
}

/// Resolves the CLI into the plain data the race path needs.
#[cfg(test)]
pub(crate) fn build_run_config(
    cli: Cli,
    config: Option<&llmrace::config::Config>,
) -> Result<RunConfig> {
    build_run_config_with_prices(cli, config, None)
}

pub(crate) fn build_run_config_with_prices(
    cli: Cli,
    config: Option<&llmrace::config::Config>,
    preloaded_cli_prices: Option<&llmrace::cost::PriceBook>,
) -> Result<RunConfig> {
    let discovered = discover_config_if_missing(config)?;
    let effective_config = config.or(discovered.as_ref());
    let owned_cli_prices;
    let cli_prices = match preloaded_cli_prices {
        Some(book) => book,
        None => {
            owned_cli_prices = build_cli_price_overrides(cli.price_file.as_deref(), &cli.prices)?;
            &owned_cli_prices
        }
    };
    let price_book = merge_config_pricing(effective_config, cli_prices)?;
    let selected = resolve_providers(&cli, effective_config)?;
    let mut custom_variants = effective_config
        .map(|c| c.variants.clone())
        .unwrap_or_default();
    let mut sweep = cli.sweep.clone();
    if let Some(spec) = &cli.context_tokens {
        if cli.workload.is_some() || cli.preset.is_some() {
            anyhow::bail!("--context-tokens cannot be combined with --workload or --preset");
        }
        let sizes = llmrace::context::parse_sizes(spec).map_err(|e| anyhow::anyhow!("{e}"))?;
        let question = if cli.prompt == llmrace::race::DEFAULT_PROMPT {
            llmrace::context::DEFAULT_CONTEXT_QUESTION
        } else {
            cli.prompt.as_str()
        };
        let generated = llmrace::context::build_variants(&sizes, question);
        let mut names = Vec::with_capacity(generated.len());
        for (name, prompt) in generated {
            names.push(name.clone());
            custom_variants.insert(name, prompt);
        }
        sweep = Some(names.join(","));
    }

    // pre-flight: fail fast on experimental providers missing credentials
    // (better than starting the race and failing on the first request)
    check_provider_credentials(&selected)?;
    let sampling = sampling_from_cli(&cli)?;
    let (arrival_mode, max_in_flight) = resolve_arrival_from_cli(&cli)?;
    let slo = resolve_slo_from_cli(&cli)?;
    if slo.is_some() && (cli.ramp.is_some() || cli.ramp_rps.is_some() || cli.suite.is_some()) {
        anyhow::bail!("--slo / profile slo cannot be combined with --ramp, --ramp-rps, or --suite");
    }

    let runs = if cli.duration.is_some() {
        100_000
    } else {
        cli.runs
    };
    if cli.warmup.checked_add(runs.max(1)).is_none() {
        anyhow::bail!("round count overflow: warmup + runs exceeds maximum");
    }
    if cli.workload.is_some() && cli.preset.is_some() {
        anyhow::bail!("--preset and --workload are mutually exclusive");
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
    if cli.images.len() > llmrace::image::MAX_IMAGES_PER_PROMPT {
        anyhow::bail!(
            "prompt attaches {} images (maximum {})",
            cli.images.len(),
            llmrace::image::MAX_IMAGES_PER_PROMPT
        );
    }
    let mut images = Vec::with_capacity(cli.images.len());
    for raw_img in &cli.images {
        let img = llmrace::image::ImageAttachment::from_cli_arg(raw_img)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        images.push(img);
    }
    llmrace::image::validate_prompt_images(&images).map_err(|e| anyhow::anyhow!("{e}"))?;
    let workload = if let Some(path) = &cli.workload {
        llmrace::workload::load(std::path::Path::new(path)).map_err(|e| anyhow::anyhow!("{e}"))?
    } else if let Some(preset_name) = &cli.preset {
        llmrace::presets::load(preset_name).map_err(|e| anyhow::anyhow!("{e}"))?
    } else {
        Vec::new()
    };
    if let Some(rubric) = &cli.rubric {
        llmrace::judge::validate_rubric(rubric)
            .map_err(|msg| anyhow::anyhow!("invalid --rubric: {msg}"))?;
    }
    let any_rubric = cli.rubric.is_some() || workload.iter().any(|w| w.rubric.is_some());
    if (cli.judge.is_some() || any_rubric)
        && (cli.ramp.is_some() || cli.ramp_rps.is_some() || cli.watch)
    {
        anyhow::bail!("--judge / --rubric cannot be combined with --ramp, --ramp-rps, or --watch");
    }
    if any_rubric && cli.judge.is_none() {
        anyhow::bail!("rubric requires --judge <provider[=model]>");
    }
    if cli.judge.is_some() && !any_rubric {
        anyhow::bail!("--judge requires --rubric <TEXT> or a workload with per-prompt rubrics");
    }
    let judge = match &cli.judge {
        Some(raw) => Some(resolve_judge_arg(raw, effective_config)?),
        None => None,
    };
    let (judge_provider, judge_model) = match &judge {
        Some(j) => (Some(j.spec.id.to_string()), Some(j.model.clone())),
        None => (None, None),
    };
    let prompt_label = if let Some(path) = &cli.workload {
        format!("workload {path} ({} prompts)", workload.len())
    } else if let Some(preset_name) = &cli.preset {
        format!("preset {preset_name} ({} prompts)", workload.len())
    } else if let Some(spec) = &cli.context_tokens {
        format!("context sweep ({spec})")
    } else {
        cli.prompt.clone()
    };
    let bench_prompt = if let Some(first) = workload.first() {
        first.prompt.clone()
    } else {
        match &cli.tools {
            Some(task) => {
                let t = llmrace::tools::find(task).with_context(|| {
                    format!("unknown tool task '{task}' (weather, math, lookup)")
                })?;
                t.prompt.to_string()
            }
            None => cli.prompt.clone(),
        }
    };
    let bench = BenchConfig {
        prompt: bench_prompt,
        workload,
        images,
        max_tokens: cli.max_tokens,
        runs: runs.max(1),
        warmup: cli.warmup,
        concurrency: cli.concurrency.max(1),
        timeout_secs: cli.timeout,
        tools: cli.tools.is_some(),
        tool_task: cli.tools.clone().unwrap_or_else(|| "weather".to_string()),
        variant: None,
        duration_secs: cli.duration,
        retries: cli.retries,
        sampling,
        price_book: Some(price_book),
        warmup_mode: cli.warmup_mode(),
        arrival_mode,
        max_in_flight,
        rubric: cli.rubric,
        judge_provider,
        judge_model,
    };
    bench
        .validate_arrival()
        .map_err(|msg| anyhow::anyhow!("{msg}"))?;
    let pool_size = bench
        .effective_pool_size()
        .max(judge.as_ref().map_or(1, |j| j.concurrency));
    let client_timeout_secs = cli
        .timeout
        .max(judge.as_ref().map_or(0, |j| j.timeout_secs));
    let client = llmrace::provider::benchmark_client(
        std::time::Duration::from_secs(client_timeout_secs),
        pool_size,
    )?;
    let weights = match &cli.weights {
        Some(spec) => llmrace::score::Weights::parse(spec)
            .map_err(|e| anyhow::anyhow!("invalid --weights '{spec}': {e}"))?,
        None => llmrace::score::Weights::default(),
    };
    let tag = match cli.tag.as_deref() {
        Some(raw) => Some(
            llmrace::report::normalize_tag(raw)
                .map_err(|msg| anyhow::anyhow!("invalid --tag: {msg}"))?,
        ),
        None if cli.local => Some(host_hardware_label()),
        None => None,
    };
    let ramp_rps_arrival = cli
        .ramp_rps
        .as_ref()
        .and_then(|_| cli.arrival.map(ArrivalArg::as_str));
    let ramp_rps_max_in_flight = cli.ramp_rps.as_ref().and(cli.max_in_flight);
    Ok(RunConfig {
        client,
        providers: selected,
        model_overrides: cli.model,
        bench,
        prompt: prompt_label,
        sweep,
        custom_variants,
        ramp: cli.ramp,
        ramp_rps: cli.ramp_rps,
        ramp_rps_arrival,
        ramp_rps_max_in_flight,
        quiet: cli.quiet,
        no_tui: cli.no_tui,
        winner: cli.winner,
        weights,
        histogram: cli.histogram,
        json: cli.json,
        csv: cli.csv,
        html: cli.html,
        card: cli.card,
        pr_comment: cli.pr_comment,
        junit: cli.junit,
        sarif: cli.sarif,
        out: cli.out,
        region: cli.region,
        tag,
        monthly_requests: cli.monthly_requests,
        push_gateway: cli.push_gateway,
        prom_output: cli.prom_output,
        alert_webhook: cli.alert_webhook,
        notify_desktop: cli.notify_desktop,
        record: cli.record,
        storage: cli.storage,
        max_ttfb: cli.max_ttfb,
        slo,
        baseline: cli.baseline,
        max_regression: cli.max_regression,
        require_significance: cli.require_significance,
        fail_on_inconclusive: cli.fail_on_inconclusive,
        watch: cli.watch,
        every_secs: cli.every,
        alert_rounds: cli.alert_rounds.max(1),
        judge,
    })
}

pub(crate) fn report_sibling(out: &str, ext: &str) -> String {
    if out == "-" {
        return format!("llmrace-report.{ext}");
    }
    let path = std::path::Path::new(out);
    if path.extension().is_some() {
        // `--out race.md` → race.json; `--out probe-eu.json` stays probe-eu.json
        path.with_extension(ext).to_string_lossy().into_owned()
    } else {
        format!("{out}.{ext}")
    }
}

/// Borrowed custom endpoint CLI arguments shared across race and `--models`.
pub(crate) struct CustomEndpointArgs<'a> {
    pub(crate) endpoint: &'a str,
    pub(crate) name: &'a str,
    pub(crate) api_key_env: Option<&'a str>,
    pub(crate) wire: Option<&'a str>,
    pub(crate) auth_header: Option<&'a str>,
    pub(crate) headers: &'a [String],
}

pub(crate) fn build_custom_provider(
    args: &CustomEndpointArgs<'_>,
    model: &str,
) -> Result<ProviderSpec> {
    llmrace::config::build_custom_provider_spec(&llmrace::config::CustomEndpointSpec {
        name: args.name,
        endpoint: args.endpoint,
        api_key_env: args.api_key_env,
        model,
        wire: args.wire,
        auth: args.auth_header,
        raw_headers: args.headers,
    })
    .map_err(|e| anyhow::anyhow!("{e}"))
}

pub(crate) fn resolve_provider_arg(
    arg: &str,
    config: Option<&llmrace::config::Config>,
) -> Result<ProviderSpec> {
    if let Some(cfg) = config {
        if let Some(spec) = cfg.provider_spec(arg).map_err(|e| anyhow::anyhow!("{e}"))? {
            return Ok(spec);
        }
    }
    ProviderSpec::parse(arg).with_context(|| format!("unknown provider '{arg}' (try --list)"))
}

fn resolve_judge_arg(
    raw: &str,
    config: Option<&llmrace::config::Config>,
) -> Result<llmrace::judge::JudgeConfig> {
    let (prov, model_opt) =
        llmrace::judge::parse_judge_spec(raw).map_err(|msg| anyhow::anyhow!("{msg}"))?;
    let normalized = match model_opt {
        Some(m) => format!("{prov}={m}"),
        None => prov.to_string(),
    };
    let spec = resolve_provider_arg(&normalized, config)?;
    let model = spec.default_model.to_string();
    let judge = llmrace::judge::JudgeConfig::new(spec, model);
    judge.validate().map_err(|e| anyhow::anyhow!("{e}"))?;
    judge
        .check_available()
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(judge)
}

const NO_PROVIDERS_HINT: &str = "no providers configured.\n\n\
Try the interactive Web Studio or an instant zero-key CLI demo:\n  \
  llmrace --ui\n  \
  llmrace mock mock --preset coding --winner --card\n\n\
Or configure an API key / local model server:\n  \
  export OPENAI_API_KEY=...        # also ANTHROPIC_API_KEY, GEMINI_API_KEY, GROQ_API_KEY, OPENROUTER_API_KEY\n  \
  llmrace ollama                   # or: mlx, vllm, sglang, lmstudio, llamacpp\n  \
  llmrace --doctor                 # inspect keys, endpoints, and local daemons";

const NO_LOCAL_PROVIDERS_HINT: &str = "no running local LLM servers found for --local.\n\n\
Start at least one local inference server, then re-run `llmrace --local --winner --card`:\n  \
  ollama serve                                  # http://localhost:11434\n  \
  mlx_lm.server --model <repo> --port 8080      # http://localhost:8080\n  \
  llama-server -m <model.gguf> --port 8080      # http://localhost:8080\n  \
  vllm serve <model> --port 8000                # http://localhost:8000\n  \
  python -m sglang.launch_server --port 30000   # http://localhost:30000\n  \
  LM Studio local server                        # http://localhost:1234\n\n\
Tip: when running both mlx and llama-server on different ports, register the second via `--endpoint` or `llmrace.toml`.\n\
Run `llmrace --doctor` to inspect local daemon reachability.";

/// Concise cross-platform host hardware summary shared by `--local` auto-tags
/// and Studio `/api/meta`.
pub(crate) fn host_hardware_label() -> String {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    format!(
        "{} {} \u{00b7} {} cores",
        std::env::consts::OS,
        std::env::consts::ARCH,
        cpus
    )
}

/// Returns `true` for built-in keyless non-mock local inference providers.
pub(crate) fn is_builtin_local_provider(spec: &ProviderSpec) -> bool {
    spec.api_key_env.is_none() && *spec.id != *"mock"
}

/// Extracts `(normalized_host, port)` strictly for loopback endpoints
/// (`localhost` or `IpAddr::is_loopback()`), never triggering DNS or SSRF.
pub(crate) fn loopback_host_port(endpoint: &str) -> Option<(String, u16)> {
    let url = reqwest::Url::parse(endpoint).ok()?;
    let host = url.host_str()?;
    let port = url.port_or_known_default()?;
    let is_loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if !is_loopback {
        return None;
    }
    Some((host.to_ascii_lowercase(), port))
}

/// Filters the built-in registry to keyless non-mock local providers whose
/// loopback endpoint responds to `probe`, excluding opt-in wire aliases
/// (`ollama-native`) and deduplicating shared loopback ports (such as `:8080`
/// between `mlx` and `llamacpp`) so one daemon is never raced concurrently
/// against itself.
fn discover_local_providers(
    registry: &[ProviderSpec],
    probe: impl Fn(&str) -> bool,
) -> Vec<ProviderSpec> {
    let mut candidates: Vec<&ProviderSpec> = registry
        .iter()
        .filter(|p| is_builtin_local_provider(p) && *p.id != *"ollama-native")
        .collect();
    // On Apple Silicon, prefer `mlx` when a single server is listening on :8080.
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        candidates.sort_by_key(|p| usize::from(*p.id != *"mlx"));
    }

    let mut seen_ports: std::collections::BTreeSet<u16> = std::collections::BTreeSet::new();
    let mut discovered = Vec::new();
    for spec in candidates {
        let Some((_, port)) = loopback_host_port(&spec.endpoint) else {
            continue;
        };
        if seen_ports.contains(&port) {
            continue;
        }
        if probe(&spec.endpoint) {
            seen_ports.insert(port);
            discovered.push(spec.clone());
        }
    }
    discovered
}

fn resolve_providers(
    cli: &Cli,
    config: Option<&llmrace::config::Config>,
) -> Result<Vec<ProviderSpec>> {
    let mut out: Vec<ProviderSpec> = Vec::new();
    if let Some(custom) = cli.custom_endpoint_args() {
        let model = resolve_model(&cli.model, "custom", "default");
        out.push(build_custom_provider(&custom, &model)?);
    }
    if cli.local {
        let locals = discover_local_providers(&ProviderSpec::registry(), local_endpoint_listening);
        if locals.is_empty() {
            anyhow::bail!("{NO_LOCAL_PROVIDERS_HINT}");
        }
        out.extend(locals);
    }
    if !cli.providers.is_empty() {
        let mut explicit_specs = Vec::with_capacity(cli.providers.len());
        for arg in &cli.providers {
            // `provider=model` entries race that provider with a specific
            // model; the same provider may appear multiple times with
            // different models.
            explicit_specs.push(resolve_provider_arg(arg, config)?);
        }
        if cli.local {
            // If an explicit provider overrides a discovered local engine
            // (e.g. `llmrace --local ollama=qwen2.5:7b`), replace the
            // auto-discovered default lane instead of double-racing it.
            let overridden_ids: std::collections::BTreeSet<&str> =
                explicit_specs.iter().map(|s| s.id.as_ref()).collect();
            out.retain(|existing| !overridden_ids.contains(existing.id.as_ref()));
        }
        out.extend(explicit_specs);
        return Ok(out);
    }
    if out.is_empty() {
        let available: Vec<ProviderSpec> = ProviderSpec::registry()
            .into_iter()
            .filter(|p| *p.id != *"mock" && !p.opt_in && p.is_available())
            .filter(|p| p.api_key_env.is_some() || local_endpoint_listening(&p.endpoint))
            .collect();
        if available.is_empty() {
            anyhow::bail!("{NO_PROVIDERS_HINT}");
        }
        return Ok(available);
    }
    Ok(out)
}

/// Fast non-DNS loopback TCP probe used during bare `llmrace` auto-detect and
/// `--local` discovery so keyless local daemons join only when listening.
fn local_endpoint_listening(endpoint: &str) -> bool {
    let Some((host, port)) = loopback_host_port(endpoint) else {
        return false;
    };
    let timeout = std::time::Duration::from_millis(80);
    if host == "localhost" {
        let v4 = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let v6 = std::net::SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], port));
        return std::net::TcpStream::connect_timeout(&v4, timeout).is_ok()
            || std::net::TcpStream::connect_timeout(&v6, timeout).is_ok();
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
        if !ip.is_loopback() {
            return false;
        }
        let addr = std::net::SocketAddr::new(ip, port);
        return std::net::TcpStream::connect_timeout(&addr, timeout).is_ok();
    }
    false
}

fn apply_profile_fields(
    cli: &mut Cli,
    profile: &llmrace::config::Profile,
    explicit: &dyn Fn(&str) -> bool,
) {
    if cli.providers.is_empty() && !profile.providers.is_empty() {
        cli.providers = profile.providers.clone();
    }
    if cli.model.is_empty() {
        if let Some(model) = &profile.model {
            cli.model = vec![model.clone()];
        }
    }
    if !explicit("prompt")
        && !explicit("prompt_file")
        && !explicit("workload")
        && !explicit("preset")
        && !explicit("context_tokens")
    {
        if let Some(prompt) = &profile.prompt {
            cli.prompt = prompt.clone();
        }
        if !explicit("images") {
            if let Some(workload) = &profile.workload {
                cli.workload = Some(workload.clone());
            }
            if let Some(preset) = &profile.preset {
                cli.preset = Some(preset.clone());
            }
        }
    }
    if !explicit("runs") {
        if let Some(v) = profile.runs {
            cli.runs = v;
        }
    }
    if !explicit("warmup") {
        if let Some(v) = profile.warmup {
            cli.warmup = v;
        }
    }
    if !explicit("warmup_mode") {
        if let Some(v) = &profile.warmup_mode {
            cli.warmup_mode = v.clone();
        }
    }
    if !explicit("concurrency") && !explicit("rps") && !explicit("ramp_rps") {
        if let Some(v) = profile.concurrency {
            cli.concurrency = v;
        }
    }
    if !explicit("concurrency") && !explicit("ramp") && !explicit("suite") {
        if !explicit("rps") && !explicit("ramp_rps") {
            if let Some(v) = profile.rps {
                cli.rps = Some(v);
            }
        }
        if !explicit("arrival") {
            if let Some(v) = &profile.arrival {
                if let Some(parsed) = ArrivalArg::parse(v) {
                    cli.arrival = Some(parsed);
                }
            }
        }
        if !explicit("max_in_flight") {
            if let Some(v) = profile.max_in_flight {
                cli.max_in_flight = Some(v);
            }
        }
    }
    if !explicit("max_tokens") {
        if let Some(v) = profile.max_tokens {
            cli.max_tokens = v;
        }
    }
    if !explicit("timeout") {
        if let Some(v) = profile.timeout {
            cli.timeout = v;
        }
    }
    if !explicit("retries") {
        if let Some(v) = profile.retries {
            cli.retries = v;
        }
    }
    if !explicit("temperature") {
        if let Some(v) = profile.temperature {
            cli.temperature = Some(v);
        }
    }
    if !explicit("top_p") {
        if let Some(v) = profile.top_p {
            cli.top_p = Some(v);
        }
    }
    if !explicit("seed") {
        if let Some(v) = profile.seed {
            cli.seed = Some(v);
        }
    }
    if !explicit("reproducible") {
        if let Some(v) = profile.reproducible {
            cli.reproducible = v;
        }
    }
    if !explicit("system") {
        if let Some(v) = &profile.system {
            cli.system = Some(v.clone());
        }
    }
    if !explicit("json_output") && !explicit("response_schema") {
        if let Some(v) = profile.json_output {
            cli.json_output = v;
        }
        if let Some(v) = &profile.response_schema {
            cli.response_schema = Some(v.clone());
        }
    }
    if !explicit("reasoning_effort") {
        if let Some(v) = &profile.reasoning_effort {
            let conflicts = cli.thinking_budget.is_some_and(|b| {
                llmrace::provider::ReasoningEffort::parse(v)
                    .is_some_and(|e| e.conflicts_with_budget(b))
            });
            if !conflicts {
                cli.reasoning_effort = Some(v.clone());
            }
        }
    }
    if !explicit("thinking_budget") {
        if let Some(b) = profile.thinking_budget {
            let conflicts = cli.reasoning_effort.as_deref().is_some_and(|v| {
                llmrace::provider::ReasoningEffort::parse(v)
                    .is_some_and(|e| e.conflicts_with_budget(b))
            });
            if !conflicts {
                cli.thinking_budget = Some(b);
            }
        }
    }
    if !explicit("prompt_cache") {
        if let Some(v) = &profile.prompt_cache {
            cli.prompt_cache = Some(v.clone());
        }
    }
    if !explicit("tools") && !explicit("sweep") {
        if let Some(v) = &profile.tools {
            cli.tools = Some(v.clone());
        }
    }
    if !explicit("max_ttfb") {
        if let Some(v) = profile.max_ttfb {
            cli.max_ttfb = Some(v);
        }
    }
    if !explicit("max_regression") {
        if let Some(v) = profile.max_regression {
            cli.max_regression = v;
        }
    }
    if !explicit("require_significance") {
        if let Some(v) = profile.require_significance {
            cli.require_significance = v;
        }
    }
    if !explicit("fail_on_inconclusive") {
        if let Some(v) = profile.fail_on_inconclusive {
            cli.fail_on_inconclusive = v;
        }
    }
    if !explicit("weights") {
        if let Some(v) = &profile.weights {
            cli.weights = Some(v.clone());
        }
    }
    if !explicit("judge") {
        if let Some(v) = &profile.judge {
            cli.judge = Some(v.clone());
        }
    }
    if !explicit("rubric") {
        if let Some(v) = &profile.rubric {
            cli.rubric = Some(v.clone());
        }
    }
    if let Some(slo) = profile.slo {
        cli.profile_slo = Some(slo);
    }
}

fn apply_profile(
    mut cli: Cli,
    explicit: &dyn Fn(&str) -> bool,
) -> Result<(Cli, Option<llmrace::config::Config>)> {
    let Some(name) = cli.profile.clone() else {
        return Ok((cli, None));
    };
    let config = llmrace::config::Config::discover().with_context(|| "loading llmrace.toml")?;
    let profile = config
        .profile(&name)
        .with_context(|| format!("profile '{name}'"))?
        .clone();

    apply_profile_fields(&mut cli, &profile, explicit);
    if !cli.quiet && !cli.mcp {
        eprintln!(
            "\u{2699}  profile '{}' loaded",
            llmrace::util::sanitize_control_chars(&name)
        );
    }
    Ok((cli, Some(config)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_flag_is_bounded_and_conflicts_with_gates_and_other_modes() {
        let ok = Cli::try_parse_from(["llmrace", "mock", "--repeat", "5"]).unwrap();
        assert_eq!(ok.repeat, Some(5));
        assert!(Cli::try_parse_from(["llmrace", "mock"])
            .unwrap()
            .repeat
            .is_none());
        for bad in ["0", "1", "21", "256", "x"] {
            assert!(
                Cli::try_parse_from(["llmrace", "mock", "--repeat", bad]).is_err(),
                "--repeat {bad} must be rejected"
            );
        }
        for conflict in [
            ["--ramp", "1,2"],
            ["--duration", "5"],
            ["--max-ttfb", "100"],
            ["--baseline", "b.json"],
            ["--judge", "mock"],
            ["--slo", "max_error_rate=0.1"],
            ["--weights", "speed=1"],
        ] {
            assert!(
                Cli::try_parse_from(["llmrace", "mock", "--repeat", "2", conflict[0], conflict[1]])
                    .is_err(),
                "--repeat must conflict with {}",
                conflict[0]
            );
        }
        for conflict in [
            "--json",
            "--record",
            "--card",
            "--watch",
            "--doctor",
            "--require-significance",
        ] {
            assert!(
                Cli::try_parse_from(["llmrace", "mock", "--repeat", "2", conflict]).is_err(),
                "--repeat must conflict with {conflict}"
            );
        }
        // Options that do not change what is repeated stay allowed.
        assert!(Cli::try_parse_from([
            "llmrace", "mock", "--repeat", "2", "-n", "3", "--tag", "m5", "-c", "2"
        ])
        .is_ok());
    }

    #[test]
    fn repeat_conflict_catches_profile_supplied_options() {
        let mut cli = Cli::try_parse_from(["llmrace", "mock", "--repeat", "2"]).unwrap();
        assert_eq!(repeat_conflict(&cli, false), None);
        assert_eq!(repeat_conflict(&cli, true), Some("--slo / profile slo"));
        // A profile can set these after clap has already validated the CLI.
        cli.json = true;
        assert_eq!(repeat_conflict(&cli, false), Some("--json"));
        cli.json = false;
        cli.max_ttfb = Some(100.0);
        assert_eq!(repeat_conflict(&cli, false), Some("--max-ttfb"));
        cli.max_ttfb = None;
        cli.duration = Some(5);
        assert_eq!(repeat_conflict(&cli, false), Some("--duration"));
    }

    #[test]
    fn read_response_schema_file_rejects_directories_and_oversized_files() {
        let dir =
            std::env::temp_dir().join(format!("llmrace-main-schema-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let dir_err = read_response_schema_file(dir.to_str().unwrap())
            .unwrap_err()
            .to_string();
        assert!(dir_err.contains("regular file"), "{dir_err}");

        let ok_file = dir.join("ok.json");
        let ok_body = r#"{"type":"object"}"#;
        std::fs::write(&ok_file, ok_body).unwrap();
        assert_eq!(
            read_response_schema_file(ok_file.to_str().unwrap()).unwrap(),
            ok_body
        );

        let exact_file = dir.join("exact.json");
        let exact_body = " ".repeat(MAX_RESPONSE_SCHEMA_BYTES);
        std::fs::write(&exact_file, &exact_body).unwrap();
        assert_eq!(
            read_response_schema_file(exact_file.to_str().unwrap())
                .unwrap()
                .len(),
            MAX_RESPONSE_SCHEMA_BYTES
        );

        let big_file = dir.join("big.json");
        std::fs::write(&big_file, "a".repeat(MAX_RESPONSE_SCHEMA_BYTES + 1)).unwrap();
        let big_err = read_response_schema_file(big_file.to_str().unwrap())
            .unwrap_err()
            .to_string();
        assert!(big_err.contains("256 KiB"), "{big_err}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_custom_provider_maps_wire_auth_and_headers() {
        let default_spec = build_custom_provider(
            &CustomEndpointArgs {
                endpoint: "http://localhost:8000/v1/chat/completions",
                name: "local",
                api_key_env: None,
                wire: None,
                auth_header: None,
                headers: &[],
            },
            "m",
        )
        .unwrap();
        assert_eq!(default_spec.wire, llmrace::provider::Wire::OpenAiCompat);
        assert_eq!(default_spec.auth, llmrace::provider::AuthKind::Bearer);

        let chat = build_custom_provider(
            &CustomEndpointArgs {
                endpoint: "http://localhost:8000/v1/chat/completions",
                name: "local",
                api_key_env: None,
                wire: Some("chat"),
                auth_header: Some("api-key"),
                headers: &["X-Org: acme".to_string()],
            },
            "m",
        )
        .unwrap();
        assert_eq!(chat.wire, llmrace::provider::Wire::OpenAiCompat);
        assert_eq!(chat.auth, llmrace::provider::AuthKind::ApiKeyHeader);
        assert_eq!(
            chat.headers,
            vec![("X-Org".to_string(), "acme".to_string())]
        );

        let responses = build_custom_provider(
            &CustomEndpointArgs {
                endpoint: "https://api.example.com/v1/responses",
                name: "resp",
                api_key_env: Some("KEY"),
                wire: Some("responses"),
                auth_header: None,
                headers: &[],
            },
            "m",
        )
        .unwrap();
        assert_eq!(responses.wire, llmrace::provider::Wire::OpenAiResponses);

        let ollama = build_custom_provider(
            &CustomEndpointArgs {
                endpoint: "http://localhost:11434/api/chat",
                name: "my-ollama",
                api_key_env: None,
                wire: Some("ollama"),
                auth_header: None,
                headers: &[],
            },
            "llama3.2",
        )
        .unwrap();
        assert_eq!(ollama.wire, llmrace::provider::Wire::Ollama);

        // Bad URL and bad/forbidden header are rejected.
        assert!(build_custom_provider(
            &CustomEndpointArgs {
                endpoint: "file:///etc/passwd",
                name: "bad",
                api_key_env: None,
                wire: None,
                auth_header: None,
                headers: &[],
            },
            "m",
        )
        .is_err());

        assert!(build_custom_provider(
            &CustomEndpointArgs {
                endpoint: "https://api.example.com/v1/chat/completions",
                name: "bad",
                api_key_env: None,
                wire: None,
                auth_header: None,
                headers: &["Host: evil.com".to_string()],
            },
            "m",
        )
        .is_err());
    }

    #[test]
    fn resolve_provider_arg_prefers_config_custom_providers_then_builtins() {
        let cfg = llmrace::config::Config::from_toml_str(
            r#"
            [providers.local-gw]
            endpoint = "http://localhost:8000/v1/chat/completions"
            model = "llama3"
            "#,
        )
        .unwrap();

        let custom = resolve_provider_arg("local-gw=qwen3", Some(&cfg)).unwrap();
        assert_eq!(custom.id.as_ref(), "local-gw");
        assert_eq!(custom.default_model.as_ref(), "qwen3");

        let builtin = resolve_provider_arg("mock", Some(&cfg)).unwrap();
        assert_eq!(builtin.id.as_ref(), "mock");

        assert!(resolve_provider_arg("does-not-exist", Some(&cfg)).is_err());
    }

    #[test]
    fn apply_profile_fields_merges_expanded_options_and_respects_conflict_guards() {
        let profile = llmrace::config::Profile {
            warmup_mode: Some("probe".into()),
            reproducible: Some(true),
            response_schema: Some("schema.json".into()),
            workload: Some("tasks.jsonl".into()),
            tools: Some("math".into()),
            max_ttfb: Some(250.0),
            max_regression: Some(10.0),
            require_significance: Some(true),
            fail_on_inconclusive: Some(true),
            weights: Some("ttfb=50,tps=50".into()),
            ..Default::default()
        };

        // Without explicit CLI overrides, all profile fields apply.
        let mut cli = Cli::parse_from(["llmrace", "mock"]);
        apply_profile_fields(&mut cli, &profile, &|_| false);
        assert_eq!(cli.warmup_mode, "probe");
        assert!(cli.reproducible);
        assert_eq!(cli.response_schema.as_deref(), Some("schema.json"));
        assert_eq!(cli.workload.as_deref(), Some("tasks.jsonl"));
        assert_eq!(cli.tools.as_deref(), Some("math"));
        assert_eq!(cli.max_ttfb, Some(250.0));
        assert_eq!(cli.max_regression, 10.0);
        assert!(cli.require_significance);
        assert!(cli.fail_on_inconclusive);
        assert_eq!(cli.weights.as_deref(), Some("ttfb=50,tps=50"));

        // Explicit --prompt-file blocks profile.workload; explicit --json-output blocks profile.response_schema.
        let mut guarded =
            Cli::parse_from(["llmrace", "--prompt-file", "p.txt", "--json-output", "mock"]);
        apply_profile_fields(&mut guarded, &profile, &|id| {
            matches!(id, "prompt_file" | "json_output")
        });
        assert!(guarded.workload.is_none());
        assert!(guarded.json_output);
        assert!(guarded.response_schema.is_none());
    }

    #[test]
    fn apply_profile_fields_merges_reasoning_controls_conflict_aware() {
        // 1. profile reasoning_effort="off" + CLI --thinking-budget 1024 -> suppresses profile effort
        let profile_off = llmrace::config::Profile {
            reasoning_effort: Some("off".into()),
            ..Default::default()
        };
        let mut cli = Cli::parse_from(["llmrace", "--thinking-budget", "1024", "mock"]);
        apply_profile_fields(&mut cli, &profile_off, &|id| id == "thinking_budget");
        assert!(cli.reasoning_effort.is_none());
        assert_eq!(cli.thinking_budget, Some(1024));
        let sampling = sampling_from_cli(&cli).unwrap();
        assert_eq!(sampling.reasoning_effort, None);
        assert_eq!(sampling.thinking_budget, Some(1024));

        // 2. profile thinking_budget=2048 + CLI --reasoning-effort off -> suppresses profile budget
        let profile_budget = llmrace::config::Profile {
            thinking_budget: Some(2048),
            ..Default::default()
        };
        let mut cli = Cli::parse_from(["llmrace", "--reasoning-effort", "off", "mock"]);
        apply_profile_fields(&mut cli, &profile_budget, &|id| id == "reasoning_effort");
        assert_eq!(cli.reasoning_effort.as_deref(), Some("off"));
        assert!(cli.thinking_budget.is_none());
        let sampling = sampling_from_cli(&cli).unwrap();
        assert_eq!(
            sampling.reasoning_effort,
            Some(llmrace::provider::ReasoningEffort::Off)
        );
        assert_eq!(sampling.thinking_budget, None);

        // 3. profile reasoning_effort="high" + CLI --thinking-budget 0 -> suppresses profile effort
        let profile_high = llmrace::config::Profile {
            reasoning_effort: Some("high".into()),
            ..Default::default()
        };
        let mut cli = Cli::parse_from(["llmrace", "--thinking-budget", "0", "mock"]);
        apply_profile_fields(&mut cli, &profile_high, &|id| id == "thinking_budget");
        assert!(cli.reasoning_effort.is_none());
        assert_eq!(cli.thinking_budget, Some(0));
        let sampling = sampling_from_cli(&cli).unwrap();
        assert_eq!(sampling.reasoning_effort, None);
        assert_eq!(sampling.thinking_budget, Some(0));

        // 4. profile thinking_budget=0 + CLI --reasoning-effort low -> suppresses profile budget
        let profile_zero = llmrace::config::Profile {
            thinking_budget: Some(0),
            ..Default::default()
        };
        let mut cli = Cli::parse_from(["llmrace", "--reasoning-effort", "low", "mock"]);
        apply_profile_fields(&mut cli, &profile_zero, &|id| id == "reasoning_effort");
        assert_eq!(cli.reasoning_effort.as_deref(), Some("low"));
        assert!(cli.thinking_budget.is_none());
        let sampling = sampling_from_cli(&cli).unwrap();
        assert_eq!(
            sampling.reasoning_effort,
            Some(llmrace::provider::ReasoningEffort::Low)
        );
        assert_eq!(sampling.thinking_budget, None);

        // 5. Compatible override: profile reasoning_effort="high" + CLI --thinking-budget 1024 -> preserves both
        let mut cli = Cli::parse_from(["llmrace", "--thinking-budget", "1024", "mock"]);
        apply_profile_fields(&mut cli, &profile_high, &|id| id == "thinking_budget");
        assert_eq!(cli.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(cli.thinking_budget, Some(1024));
        let sampling = sampling_from_cli(&cli).unwrap();
        assert_eq!(
            sampling.reasoning_effort,
            Some(llmrace::provider::ReasoningEffort::High)
        );
        assert_eq!(sampling.thinking_budget, Some(1024));

        // 6. Both explicit on CLI and conflicting -> neither suppressed, sampling_from_cli fails loudly
        let mut cli = Cli::parse_from([
            "llmrace",
            "--reasoning-effort",
            "off",
            "--thinking-budget",
            "1024",
            "mock",
        ]);
        apply_profile_fields(&mut cli, &profile_high, &|id| {
            matches!(id, "reasoning_effort" | "thinking_budget")
        });
        assert!(sampling_from_cli(&cli).is_err());
    }

    #[test]
    fn apply_profile_fields_merges_prompt_cache_and_preserves_cli_override_and_alias() {
        let profile = llmrace::config::Profile {
            prompt_cache: Some("5m".into()),
            ..Default::default()
        };

        // 1. CLI omits --prompt-cache -> profile value applies.
        let matches = <Cli as clap::CommandFactory>::command()
            .try_get_matches_from(["llmrace", "mock"])
            .unwrap();
        let explicit =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        let mut cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
        apply_profile_fields(&mut cli, &profile, &explicit);
        assert_eq!(cli.prompt_cache.as_deref(), Some("5m"));
        assert_eq!(
            sampling_from_cli(&cli).unwrap().prompt_cache,
            Some(llmrace::provider::PromptCache::Ephemeral5m)
        );

        // 2. Explicit --prompt-cache overrides profile.
        let matches = <Cli as clap::CommandFactory>::command()
            .try_get_matches_from(["llmrace", "--prompt-cache", "1h", "mock"])
            .unwrap();
        let explicit =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        let mut cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
        apply_profile_fields(&mut cli, &profile, &explicit);
        assert_eq!(cli.prompt_cache.as_deref(), Some("1h"));
        assert_eq!(
            sampling_from_cli(&cli).unwrap().prompt_cache,
            Some(llmrace::provider::PromptCache::Ephemeral1h)
        );

        // 3. Explicit --cache-prefix alias overrides profile (same clap id "prompt_cache").
        let matches = <Cli as clap::CommandFactory>::command()
            .try_get_matches_from(["llmrace", "--cache-prefix", "1h", "mock"])
            .unwrap();
        let explicit =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        let mut cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
        apply_profile_fields(&mut cli, &profile, &explicit);
        assert_eq!(cli.prompt_cache.as_deref(), Some("1h"));
        assert_eq!(
            sampling_from_cli(&cli).unwrap().prompt_cache,
            Some(llmrace::provider::PromptCache::Ephemeral1h)
        );
    }

    #[test]
    fn cli_open_loop_flags_profile_merging_and_validation() {
        let parse_with_explicit = |args: &[&str]| {
            let matches = <Cli as clap::CommandFactory>::command()
                .try_get_matches_from(args)
                .unwrap();
            let cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
            (cli, matches)
        };

        // Clap rejects conflicting flag pairs.
        for bad_args in [
            vec!["llmrace", "--rps", "5", "-c", "2", "mock"],
            vec!["llmrace", "--rps", "5", "--ramp", "1,2", "mock"],
            vec!["llmrace", "--rps", "5", "--ramp-rps", "1,2", "mock"],
            vec!["llmrace", "--rps", "5", "--suite", "s.toml"],
            vec!["llmrace", "--ramp-rps", "1,2", "--ramp", "1,2", "mock"],
            vec!["llmrace", "--ramp-rps", "1,2", "-c", "2", "mock"],
            vec!["llmrace", "--ramp-rps", "1,2", "--sweep", "short", "mock"],
            vec!["llmrace", "--ramp-rps", "1,2", "--watch", "mock"],
            vec!["llmrace", "--ramp-rps", "1,2", "--suite", "s.toml"],
        ] {
            assert!(
                <Cli as clap::CommandFactory>::command()
                    .try_get_matches_from(&bad_args)
                    .is_err(),
                "must reject conflicting args: {bad_args:?}"
            );
        }

        // Profile with rps/arrival/max_in_flight merges cleanly and accepts --arrival override.
        let load_profile = llmrace::config::Profile {
            rps: Some(5.0),
            arrival: Some("constant".into()),
            max_in_flight: Some(32),
            ..Default::default()
        };
        let (mut cli, matches) = parse_with_explicit(&["llmrace", "--arrival", "poisson", "mock"]);
        let explicit =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        apply_profile_fields(&mut cli, &load_profile, &explicit);
        assert_eq!(cli.rps, Some(5.0));
        assert_eq!(cli.arrival, Some(ArrivalArg::Poisson));
        assert_eq!(cli.max_in_flight, Some(32));
        let (mode, mif) = resolve_arrival_from_cli(&cli).unwrap();
        assert_eq!(mode, ArrivalMode::PoissonRps(5.0));
        assert_eq!(mif, Some(32));

        // Explicit -c suppresses profile rps/arrival/max_in_flight.
        let (mut cli, matches) = parse_with_explicit(&["llmrace", "-c", "4", "mock"]);
        let explicit =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        apply_profile_fields(&mut cli, &load_profile, &explicit);
        assert_eq!(cli.concurrency, 4);
        assert!(cli.rps.is_none());
        assert!(cli.arrival.is_none());
        assert!(cli.max_in_flight.is_none());
        assert_eq!(
            resolve_arrival_from_cli(&cli).unwrap(),
            (ArrivalMode::ClosedLoop, None)
        );

        // Explicit --ramp suppresses profile open-loop settings.
        let (mut cli, matches) = parse_with_explicit(&["llmrace", "--ramp", "1,2,4", "mock"]);
        let explicit =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        apply_profile_fields(&mut cli, &load_profile, &explicit);
        assert!(cli.rps.is_none());
        assert!(cli.arrival.is_none());
        assert!(cli.max_in_flight.is_none());

        // Explicit --rps or --ramp-rps suppresses profile concurrency.
        let heavy_profile = llmrace::config::Profile {
            concurrency: Some(8),
            ..Default::default()
        };
        let (mut cli, matches) = parse_with_explicit(&["llmrace", "--rps", "2.5", "mock"]);
        let explicit =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        apply_profile_fields(&mut cli, &heavy_profile, &explicit);
        assert_eq!(cli.concurrency, 1);
        assert_eq!(
            resolve_arrival_from_cli(&cli).unwrap(),
            (ArrivalMode::ConstantRps(2.5), None)
        );

        let (mut cli, matches) = parse_with_explicit(&["llmrace", "--ramp-rps", "0.5,1,2", "mock"]);
        let explicit =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        apply_profile_fields(&mut cli, &heavy_profile, &explicit);
        assert_eq!(cli.concurrency, 1);
        assert_eq!(
            resolve_arrival_from_cli(&cli).unwrap(),
            (ArrivalMode::ClosedLoop, None)
        );

        // Orphan --arrival and --max-in-flight fail post-merge validation.
        let (orphan_arrival, _) = parse_with_explicit(&["llmrace", "--arrival", "poisson", "mock"]);
        assert!(resolve_arrival_from_cli(&orphan_arrival)
            .unwrap_err()
            .to_string()
            .contains("--arrival requires"));

        let (orphan_mif, _) = parse_with_explicit(&["llmrace", "--max-in-flight", "16", "mock"]);
        assert!(resolve_arrival_from_cli(&orphan_mif)
            .unwrap_err()
            .to_string()
            .contains("--max-in-flight requires"));

        // Out-of-range --rps and --max-in-flight fail validation.
        let (bad_rps, _) = parse_with_explicit(&["llmrace", "--rps", "0", "mock"]);
        assert!(resolve_arrival_from_cli(&bad_rps).is_err());

        let (bad_mif, _) =
            parse_with_explicit(&["llmrace", "--rps", "5", "--max-in-flight", "0", "mock"]);
        assert!(resolve_arrival_from_cli(&bad_mif).is_err());
    }

    #[test]
    fn cli_judge_and_rubric_parsing_profile_merging_and_validation() {
        let parse_with_explicit = |args: &[&str]| {
            let matches = <Cli as clap::CommandFactory>::command()
                .try_get_matches_from(args)
                .unwrap();
            let cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
            (cli, matches)
        };

        // 1. Valid --judge mock + --rubric builds RunConfig and stamps BenchConfig.
        let (cli, _) = parse_with_explicit(&[
            "llmrace",
            "mock",
            "--judge",
            "mock=mock-default",
            "--rubric",
            "Response must be concise.",
        ]);
        let run_cfg = build_run_config(cli, None).unwrap();
        let judge = run_cfg.judge.as_ref().expect("judge must be configured");
        assert_eq!(judge.spec.id.as_ref(), "mock");
        assert_eq!(judge.model, "mock-default");
        assert_eq!(run_cfg.bench.judge_provider.as_deref(), Some("mock"));
        assert_eq!(run_cfg.bench.judge_model.as_deref(), Some("mock-default"));
        assert_eq!(
            run_cfg.bench.rubric.as_deref(),
            Some("Response must be concise.")
        );

        // 2. Colon-containing model IDs (ollama=llama3.2:1b) resolve cleanly.
        let ollama_judge = resolve_judge_arg("ollama=llama3.2:1b", None).unwrap();
        assert_eq!(ollama_judge.spec.id.as_ref(), "ollama");
        assert_eq!(ollama_judge.model, "llama3.2:1b");

        // 3. Custom [providers.<name>] in llmrace.toml resolves for --judge.
        let custom_cfg = llmrace::config::Config::from_toml_str(
            r#"
            [providers.local-judge]
            endpoint = "http://localhost:8000/v1/chat/completions"
            model = "qwen3:8b"
            "#,
        )
        .unwrap();
        let custom_default = resolve_judge_arg("local-judge", Some(&custom_cfg)).unwrap();
        assert_eq!(custom_default.spec.id.as_ref(), "local-judge");
        assert_eq!(custom_default.model, "qwen3:8b");
        let custom_override =
            resolve_judge_arg("local-judge=qwen3:32b", Some(&custom_cfg)).unwrap();
        assert_eq!(custom_override.spec.id.as_ref(), "local-judge");
        assert_eq!(custom_override.model, "qwen3:32b");

        // 4. Profile merging applies judge/rubric unless overridden on CLI.
        let profile = llmrace::config::Profile {
            judge: Some("mock".into()),
            rubric: Some("Profile rubric.".into()),
            ..Default::default()
        };
        let (mut cli, matches) = parse_with_explicit(&["llmrace", "mock"]);
        let explicit =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        apply_profile_fields(&mut cli, &profile, &explicit);
        assert_eq!(cli.judge.as_deref(), Some("mock"));
        assert_eq!(cli.rubric.as_deref(), Some("Profile rubric."));

        let (mut cli_override, matches) = parse_with_explicit(&[
            "llmrace",
            "mock",
            "--judge",
            "mock=mock-fail",
            "--rubric",
            "CLI rubric.",
        ]);
        let explicit =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        apply_profile_fields(&mut cli_override, &profile, &explicit);
        assert_eq!(cli_override.judge.as_deref(), Some("mock=mock-fail"));
        assert_eq!(cli_override.rubric.as_deref(), Some("CLI rubric."));

        // 5. Mispaired --judge without --rubric and --rubric without --judge fail cleanly.
        let (judge_only, _) = parse_with_explicit(&["llmrace", "mock", "--judge", "mock"]);
        let err = build_run_config(judge_only, None).unwrap_err().to_string();
        assert!(err.contains("--rubric"), "{err}");

        let (rubric_only, _) =
            parse_with_explicit(&["llmrace", "mock", "--rubric", "Must be accurate."]);
        let err = build_run_config(rubric_only, None).unwrap_err().to_string();
        assert!(err.contains("--judge"), "{err}");

        // 6. Malformed --judge and invalid --rubric are rejected.
        for bad_judge in [
            "",
            "   ",
            "openai=",
            "=gpt-4o-mini",
            "unknown-prov",
            "mock\n",
        ] {
            assert!(
                resolve_judge_arg(bad_judge, None).is_err(),
                "must reject invalid --judge '{bad_judge}'"
            );
        }
        let (blank_rubric, _) =
            parse_with_explicit(&["llmrace", "mock", "--judge", "mock", "--rubric", "   "]);
        assert!(build_run_config(blank_rubric, None).is_err());
    }

    #[tokio::test]
    async fn cli_slo_parsing_merging_profile_overlay_and_compare_gate_validation() {
        let parse_with_explicit = |args: &[&str]| {
            let matches = <Cli as clap::CommandFactory>::command()
                .try_get_matches_from(args)
                .unwrap();
            let cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
            (cli, matches)
        };

        // 1. Multiple --slo flags overlay left-to-right on top of profile.slo.
        let profile = llmrace::config::Profile {
            slo: Some(llmrace::gates::SloPolicy {
                max_ttfb_p95_ms: Some(500.0),
                max_error_rate: Some(0.05),
                ..Default::default()
            }),
            ..Default::default()
        };
        let (mut cli, matches) = parse_with_explicit(&[
            "llmrace",
            "mock",
            "--slo",
            "max_ttfb_p95_ms=250,min_goodput_tps=40",
            "--slo",
            "min_goodput_tps=60",
        ]);
        let explicit =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        apply_profile_fields(&mut cli, &profile, &explicit);
        let run_cfg = build_run_config(cli, None).unwrap();
        let slo = run_cfg.slo.expect("merged slo present");
        assert_eq!(slo.max_ttfb_p95_ms, Some(250.0));
        assert_eq!(slo.max_error_rate, Some(0.05));
        assert_eq!(slo.min_goodput_tps, Some(60.0));

        // 2. Clap rejects --slo with --compare, --ramp, --ramp-rps.
        for bad_args in [
            vec![
                "llmrace",
                "--slo",
                "max_ttfb_p95_ms=500",
                "--compare",
                "a.json,b.json",
            ],
            vec![
                "llmrace",
                "--slo",
                "max_ttfb_p95_ms=500",
                "--ramp",
                "1,2",
                "mock",
            ],
            vec![
                "llmrace",
                "--slo",
                "max_ttfb_p95_ms=500",
                "--ramp-rps",
                "1,2",
                "mock",
            ],
        ] {
            assert!(
                <Cli as clap::CommandFactory>::command()
                    .try_get_matches_from(&bad_args)
                    .is_err(),
                "must reject conflicting args: {bad_args:?}"
            );
        }

        // 3. Post-profile check rejects profile.slo combined with --compare, --ramp, --ramp-rps.
        let (mut cmp_cli, _) = parse_with_explicit(&["llmrace", "--compare", "a.json,b.json"]);
        apply_profile_fields(&mut cmp_cli, &profile, &|_| false);
        let cmp_err = dispatch(cmp_cli, None, clap::Command::new("llmrace"))
            .await
            .unwrap_err()
            .to_string();
        assert!(cmp_err.contains("cannot be combined"), "{cmp_err}");

        let (mut ramp_cli, _) = parse_with_explicit(&["llmrace", "--ramp", "1,2", "mock"]);
        apply_profile_fields(&mut ramp_cli, &profile, &|_| false);
        assert!(build_run_config(ramp_cli, None).is_err());

        let (mut ramp_rps_cli, _) = parse_with_explicit(&["llmrace", "--ramp-rps", "1,2", "mock"]);
        apply_profile_fields(&mut ramp_rps_cli, &profile, &|_| false);
        assert!(build_run_config(ramp_rps_cli, None).is_err());

        // 4. --gate without --compare is rejected.
        let (orphan_gate, _) = parse_with_explicit(&["llmrace", "--gate", "mock"]);
        let gate_err = dispatch(orphan_gate, None, clap::Command::new("llmrace"))
            .await
            .unwrap_err()
            .to_string();
        assert!(gate_err.contains("--gate requires --compare"), "{gate_err}");

        // 5. --compare with 1 path or 3 paths is rejected (fixes latent len >= 3 bug).
        for bad_cmp in ["a.json", "a.json,b.json,c.json"] {
            let (cli, _) = parse_with_explicit(&["llmrace", "--compare", bad_cmp]);
            let err = dispatch(cli, None, clap::Command::new("llmrace"))
                .await
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("--compare expects exactly two"),
                "expected error for --compare {bad_cmp}, got: {err}"
            );
        }

        // 6. Malformed --slo spec is rejected cleanly.
        let (bad_slo, _) = parse_with_explicit(&["llmrace", "mock", "--slo", "bogus=10"]);
        assert!(resolve_slo_from_cli(&bad_slo).is_err());
    }

    #[test]
    fn no_providers_hint_and_local_probe_behave_deterministically() {
        assert!(NO_PROVIDERS_HINT.contains("no providers configured"));
        assert!(NO_PROVIDERS_HINT.contains("llmrace mock mock --preset coding --winner --card"));
        assert!(NO_PROVIDERS_HINT.contains("llmrace --doctor"));

        // Non-loopback, link-local metadata, private RFC1918, or malformed URLs
        // must fail closed without DNS lookups or outbound TCP connects.
        assert!(!local_endpoint_listening(
            "https://api.openai.com/v1/chat/completions"
        ));
        assert!(!local_endpoint_listening(
            "http://169.254.169.254:80/latest"
        ));
        assert!(!local_endpoint_listening(
            "http://10.0.0.1:8080/v1/chat/completions"
        ));
        assert!(!local_endpoint_listening("not-a-url"));
        assert!(!local_endpoint_listening(
            "http://127.0.0.1:0/v1/chat/completions"
        ));

        // When loopback bind is permitted, a listening socket is detected and a closed one is not.
        if let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") {
            let port = listener.local_addr().expect("local addr").port();
            let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
            assert!(local_endpoint_listening(&url));
            drop(listener);
            assert!(!local_endpoint_listening(&url));
        }

        // Local discovery only returns keyless non-mock engines matching the probe,
        // excludes `ollama-native`, deduplicates shared loopback ports (:8080, :11434),
        // and `host_hardware_label` is always a valid `--tag`.
        let registry = ProviderSpec::registry();
        let found = discover_local_providers(&registry, |_| true);
        assert!(found.iter().any(|p| *p.id == *"ollama"));
        assert!(!found.iter().any(|p| *p.id == *"ollama-native"));
        assert!(found.iter().all(is_builtin_local_provider));
        let ports: Vec<u16> = found
            .iter()
            .filter_map(|p| loopback_host_port(&p.endpoint).map(|(_, port)| port))
            .collect();
        let unique_ports: std::collections::BTreeSet<u16> = ports.iter().copied().collect();
        assert_eq!(
            ports.len(),
            unique_ports.len(),
            "duplicate ports: {ports:?}"
        );
        let none = discover_local_providers(&registry, |_| false);
        assert!(none.is_empty());
        let hw = host_hardware_label();
        assert_eq!(llmrace::report::normalize_tag(&hw), Ok(hw));
    }
}
