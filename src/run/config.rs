//! Run configuration: the plain data the race paths need, plus model
//! resolution from `--model` overrides.

use llmrace::bench::BenchConfig;
use llmrace::provider::ProviderSpec;
use llmrace::score::Weights;

/// Everything the race path needs, resolved from the CLI.
#[derive(Debug, Clone)]
pub(crate) struct RunConfig {
    /// Shared HTTP client (timeouts already configured).
    pub client: reqwest::Client,
    /// Providers racing this run.
    pub providers: Vec<ProviderSpec>,
    /// `--model` entries (`model` or `provider=model`).
    pub model_overrides: Vec<String>,
    /// Core benchmark tuning (prompt, rounds, concurrency, timeouts…).
    pub bench: BenchConfig,
    /// Prompt as typed, for report headers (differs from `bench.prompt`
    /// in `--tools` mode).
    pub prompt: String,
    /// Prompt-variant sweep spec.
    pub sweep: Option<String>,
    /// Custom prompt variants from `llmrace.toml` (name → prompt).
    pub custom_variants: std::collections::BTreeMap<String, String>,
    /// `--ramp` level spec (saturation-curve mode).
    pub ramp: Option<String>,
    /// `--ramp-rps` arrival-rate spec (open-loop saturation-curve mode).
    pub ramp_rps: Option<String>,
    /// Arrival distribution for `--ramp-rps` (`"constant"` or `"poisson"`).
    pub ramp_rps_arrival: Option<&'static str>,
    /// Maximum concurrent in-flight cap per lane for `--ramp-rps`.
    pub ramp_rps_max_in_flight: Option<usize>,
    /// Suppress informational output.
    pub quiet: bool,
    /// Disable the live TUI.
    pub no_tui: bool,
    /// Composite winner scoring enabled.
    pub winner: bool,
    /// Composite score weights.
    pub weights: Weights,
    /// Append the latency distribution to the markdown report.
    pub histogram: bool,
    /// Write a JSON report.
    pub json: bool,
    /// Write a CSV report.
    pub csv: bool,
    /// Write an HTML report.
    pub html: bool,
    /// Write a shareable standalone SVG race card.
    pub card: bool,
    /// Optional output path (`-` for stdout) for a sticky GitHub PR comment.
    pub pr_comment: Option<String>,
    /// Write a JUnit XML report.
    pub junit: bool,
    /// Write a SARIF report.
    pub sarif: bool,
    /// Markdown report path; siblings derive from it.
    pub out: String,
    /// Region tag stamped into the JSON report.
    pub region: Option<String>,
    /// Optional hardware/environment badge stamped into SVG/HTML/PR/Markdown reports (`--tag`).
    pub tag: Option<String>,
    /// Optional monthly request volume for production spend & ROI projections (`--monthly-requests`).
    pub monthly_requests: Option<u64>,
    /// Prometheus pushgateway URL.
    pub push_gateway: Option<String>,
    /// Write Prometheus text-format metrics to this file.
    pub prom_output: Option<String>,
    /// POST watch alerts to this webhook URL.
    pub alert_webhook: Option<String>,
    /// Desktop notification on completion and alerts.
    pub notify_desktop: bool,
    /// Append every lane to the persistent history.
    pub record: bool,
    /// History backend: `jsonl` or `sqlite`.
    pub storage: String,
    /// Fail when mean TTFB exceeds this many ms.
    pub max_ttfb: Option<f64>,
    /// Multi-metric SLO policy evaluated as a CI gate (`--slo` / `[profiles.<name>.slo]`).
    pub slo: Option<llmrace::gates::SloPolicy>,
    /// Baseline report for the regression gate.
    pub baseline: Option<String>,
    /// Regression threshold in percent.
    pub max_regression: f64,
    /// Only fail the regression gate on statistically significant breaches.
    pub require_significance: bool,
    /// Fail breached metrics whose significance cannot be evaluated.
    pub fail_on_inconclusive: bool,
    /// Continuous monitoring mode.
    pub watch: bool,
    /// Seconds between watch rounds.
    pub every_secs: u64,
    /// Consecutive degraded rounds required before a --watch alert fires.
    pub alert_rounds: usize,
    /// Optional LLM judge for post-race response grading (`--judge`).
    pub judge: Option<llmrace::judge::JudgeConfig>,
}

impl RunConfig {
    /// Prints a status line to `stdout`, or to `stderr` when `--out -`
    /// reserves `stdout` for the markdown report.
    pub(super) fn status(&self, line: impl AsRef<str>) {
        if self.out == "-" {
            eprintln!("{}", line.as_ref());
        } else {
            println!("{}", line.as_ref());
        }
    }

    /// Inline variant of [`Self::status`] without a trailing newline.
    pub(super) fn status_inline(&self, text: impl AsRef<str>) {
        if self.out == "-" {
            eprint!("{}", text.as_ref());
        } else {
            print!("{}", text.as_ref());
        }
    }
}

/// Resolves the model for one provider from `--model` overrides.
pub(crate) fn resolve_model(
    cli_models: &[String],
    provider_id: &str,
    default_model: &str,
) -> String {
    llmrace::race::resolve_model(cli_models, provider_id, default_model)
}
