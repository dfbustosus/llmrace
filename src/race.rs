//! A high-level multi-provider race for library callers.
//!
//! The CLI is a thin wrapper over this module: resolve providers, run every
//! lane concurrently, score, render, gate. Embedding a race in a
//! `#[tokio::test]` does not need the binary's orchestration:
//!
//! ```
//! use llmrace::provider::ProviderSpec;
//! use llmrace::race::{GatePolicy, Race};
//!
//! # fn main() {
//! # let rt = tokio::runtime::Runtime::new().unwrap();
//! # rt.block_on(async {
//! let outcome = Race::new([ProviderSpec::mock(), ProviderSpec::mock()])
//!     .runs(2)
//!     .warmup(0)
//!     .run()
//!     .await
//!     .unwrap();
//! assert_eq!(outcome.summaries.len(), 2);
//! assert!(outcome.markdown().contains("llmrace report"));
//! let baseline = llmrace::regression::BaselineReport::from_json_str(&outcome.json()).unwrap();
//! let policy = GatePolicy {
//!     max_regression_pct: 10000.0,
//!     require_significance: false,
//!     ..GatePolicy::default()
//! };
//! let report = outcome.gate(&baseline, policy);
//! assert!(!report.gate_failed_with_policy(policy.require_significance, policy.fail_on_inconclusive));
//! # });
//! # }
//! ```
//!
//! Dashboards and bots watch the same race live and stop it cleanly:
//!
//! ```
//! use llmrace::provider::ProviderSpec;
//! use llmrace::race::Race;
//!
//! # fn main() {
//! # let rt = tokio::runtime::Runtime::new().unwrap();
//! # rt.block_on(async {
//! let mut handle = Race::new([ProviderSpec::mock()])
//!     .runs(1)
//!     .warmup(0)
//!     .spawn()
//!     .unwrap();
//! let progress = handle.progress().unwrap();
//! let seen = std::thread::spawn(move || {
//!     let mut n = 0;
//!     while progress.recv().is_ok() {
//!         n += 1;
//!     }
//!     n
//! });
//! let outcome = handle.finish().await.unwrap();
//! assert!(seen.join().unwrap() > 0, "live updates flow before finish");
//! assert!(outcome.summaries[0].successful());
//! # });
//! # }
//! ```

use crate::bench::engine::spawn_lane_with_sender;
use crate::bench::{ArrivalMode, BenchConfig, LaneSummary, LaneUpdate, WarmupMode};
use crate::error::{Error, Result};
use crate::judge::{JudgeConfig, JudgeReport};
use crate::provider::{
    benchmark_client, split_model_override, PromptCache, ProviderSpec, ReasoningEffort, Sampling,
};
use crate::regression::{BaselineReport, RegressionReport};
use crate::score::Weights;
use crate::workload::WorkloadPrompt;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

/// Default prompt used when callers do not supply a custom prompt or workload.
pub const DEFAULT_PROMPT: &str = "Write one vivid paragraph about a lighthouse at dawn.";

/// How strictly [`RaceOutcome::gate`] fails.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GatePolicy {
    /// Regression threshold in percent.
    pub max_regression_pct: f64,
    /// Latency and throughput breaches fail only when statistically
    /// significant (Welch p < 0.05 on per-run data).
    pub require_significance: bool,
    /// Fail the gate when a breached metric lacks a usable significance test
    /// (inconclusive evidence under [`Self::require_significance`]).
    pub fail_on_inconclusive: bool,
}

impl Default for GatePolicy {
    fn default() -> Self {
        Self {
            max_regression_pct: 15.0,
            require_significance: true,
            fail_on_inconclusive: false,
        }
    }
}

impl GatePolicy {
    /// The CI default: 15%, significance required, inconclusive breaches warn only.
    #[must_use]
    pub fn ci_default() -> Self {
        Self::default()
    }

    /// Returns `true` when `report` fails under this policy, honoring both
    /// [`Self::require_significance`] and [`Self::fail_on_inconclusive`].
    #[must_use]
    pub fn failed(&self, report: &RegressionReport) -> bool {
        report.gate_failed_with_policy(self.require_significance, self.fail_on_inconclusive)
    }
}

/// Wrapper preserving `UnwindSafe` and `RefUnwindSafe` on [`Race`] when a
/// caller injects a [`reqwest::Client`] (whose internal pool mutexes are
/// `!RefUnwindSafe`).
#[derive(Debug, Clone)]
struct UnwindSafeClient(reqwest::Client);

impl std::panic::UnwindSafe for UnwindSafeClient {}
impl std::panic::RefUnwindSafe for UnwindSafeClient {}

/// A multi-lane race, configured with builder methods and run once.
///
/// Lanes race concurrently and rounds stay sequential within a lane — the
/// same model the CLI uses.
#[derive(Debug, Clone)]
pub struct Race {
    providers: Vec<ProviderSpec>,
    bench: BenchConfig,
    models: Vec<String>,
    weights: Weights,
    winner: bool,
    region: Option<String>,
    client: Option<UnwindSafeClient>,
    judge: Option<JudgeConfig>,
}

impl Race {
    /// A race of these providers. [`ProviderSpec::mock`] needs no network.
    #[must_use]
    pub fn new(providers: impl IntoIterator<Item = ProviderSpec>) -> Self {
        Self {
            providers: providers.into_iter().collect(),
            bench: BenchConfig {
                price_book: Some(crate::cost::PriceBook::new()),
                ..BenchConfig::default()
            },
            models: Vec::new(),
            weights: Weights::default(),
            winner: false,
            region: None,
            client: None,
            judge: None,
        }
    }

    /// The single prompt sent every round. Ignored when a workload is set.
    #[must_use]
    pub fn prompt(mut self, prompt: impl Into<String>) -> Self {
        self.bench.prompt = prompt.into();
        self
    }

    /// Appends one multimodal image attachment to every round of a
    /// single-prompt race.
    ///
    /// Mutually exclusive with [`Self::workload`] and [`Self::preset`];
    /// for multi-prompt vision benchmarks, attach images per [`WorkloadPrompt`].
    #[must_use]
    pub fn image(mut self, image: crate::image::ImageAttachment) -> Self {
        self.bench.images.push(image);
        self
    }

    /// Appends multiple multimodal image attachments to every round of a
    /// single-prompt race.
    ///
    /// Mutually exclusive with [`Self::workload`] and [`Self::preset`];
    /// validated against [`crate::image::MAX_IMAGES_PER_PROMPT`] and
    /// [`crate::image::MAX_TOTAL_IMAGE_BYTES`] when the race starts.
    #[must_use]
    pub fn images(
        mut self,
        images: impl IntoIterator<Item = crate::image::ImageAttachment>,
    ) -> Self {
        self.bench.images.extend(images);
        self
    }

    /// A shared workload drawn one prompt per measured round, in order.
    #[must_use]
    pub fn workload(mut self, workload: Vec<WorkloadPrompt>) -> Self {
        if let Some(first) = workload.first() {
            self.bench.prompt.clone_from(&first.prompt);
        }
        self.bench.workload = workload;
        self
    }

    /// Loads a curated built-in benchmark preset (`coding`, `reasoning`,
    /// `tool-use`, `json-strict`, `rag-cache`) as the race workload.
    pub fn preset(self, name: &str) -> Result<Self> {
        let workload = crate::presets::load(name)?;
        Ok(self.workload(workload))
    }

    /// Measured rounds per lane.
    #[must_use]
    pub fn runs(mut self, runs: usize) -> Self {
        self.bench.runs = runs.max(1);
        self
    }

    /// Warmup rounds excluded from statistics.
    #[must_use]
    pub fn warmup(mut self, warmup: usize) -> Self {
        self.bench.warmup = warmup;
        self
    }

    /// What warmup rounds send: [`WarmupMode::SamePrompt`] or
    /// [`WarmupMode::ConnectionProbe`].
    #[must_use]
    pub fn warmup_mode(mut self, mode: WarmupMode) -> Self {
        self.bench.warmup_mode = mode;
        self
    }

    /// Concurrent requests per lane per round.
    #[must_use]
    pub fn concurrency(mut self, concurrency: usize) -> Self {
        self.bench.concurrency = concurrency.max(1);
        self
    }

    /// Open-loop request arrival schedule ([`ArrivalMode::ClosedLoop`],
    /// [`ArrivalMode::ConstantRps`], or [`ArrivalMode::PoissonRps`]).
    ///
    /// Open-loop modes are mutually exclusive with `concurrency > 1` and are
    /// validated when the race is spawned or run.
    #[must_use]
    pub fn arrival_mode(mut self, mode: ArrivalMode) -> Self {
        self.bench.arrival_mode = mode;
        self
    }

    /// Maximum concurrent in-flight requests per lane in open-loop mode
    /// (`1..=1024`; defaults to [`ArrivalMode::DEFAULT_MAX_IN_FLIGHT`]).
    ///
    /// Validated when the race is spawned or run; setting this in closed-loop
    /// mode returns [`Error::Config`].
    #[must_use]
    pub fn max_in_flight(mut self, max_in_flight: usize) -> Self {
        self.bench.max_in_flight = Some(max_in_flight);
        self
    }

    /// Time-boxed measurement window in seconds.
    ///
    /// Passing `0` is rejected with [`Error::Config`] when the race is spawned
    /// or run.
    #[must_use]
    pub fn duration(mut self, secs: u64) -> Self {
        self.bench.duration_secs = Some(secs);
        self
    }

    /// Sampling cap sent as `max_tokens`.
    #[must_use]
    pub fn max_tokens(mut self, max_tokens: u64) -> Self {
        self.bench.max_tokens = max_tokens;
        self
    }

    /// Per-request timeout in seconds.
    #[must_use]
    pub fn timeout(mut self, secs: u64) -> Self {
        self.bench.timeout_secs = secs;
        self
    }

    /// Additional attempts for a retryable failure before it counts.
    #[must_use]
    pub fn retries(mut self, retries: usize) -> Self {
        self.bench.retries = retries;
        self
    }

    /// Full sampling controls (temperature, top-p, seed, system prompt).
    #[must_use]
    pub fn sampling(mut self, sampling: Sampling) -> Self {
        self.bench.sampling = sampling;
        self
    }

    /// Sets the unified reasoning effort tier (`off`, `minimal`, `low`,
    /// `medium`, `high`) on the race's [`Sampling`] controls.
    ///
    /// Note: calling [`Self::sampling`] afterward replaces the entire
    /// [`Sampling`] struct, overwriting this setting.
    #[must_use]
    pub fn reasoning_effort(mut self, effort: ReasoningEffort) -> Self {
        self.bench.sampling.reasoning_effort = Some(effort);
        self
    }

    /// Sets an explicit thinking token budget (`0` disables thinking where
    /// supported) on the race's [`Sampling`] controls.
    ///
    /// Note: calling [`Self::sampling`] afterward replaces the entire
    /// [`Sampling`] struct, overwriting this setting.
    #[must_use]
    pub fn thinking_budget(mut self, tokens: u64) -> Self {
        self.bench.sampling.thinking_budget = Some(tokens);
        self
    }

    /// Sets the prompt prefix caching breakpoint TTL (`5m` or `1h`) on the
    /// race's [`Sampling`] controls.
    ///
    /// Note: calling [`Self::sampling`] afterward replaces the entire
    /// [`Sampling`] struct, overwriting this setting.
    #[must_use]
    pub fn prompt_cache(mut self, cache: PromptCache) -> Self {
        self.bench.sampling.prompt_cache = Some(cache);
        self
    }

    /// Fills whichever of temperature, top-p and seed is still unset with
    /// 0, 1 and 0 — the CLI's `--reproducible`.
    #[must_use]
    pub fn reproducible(mut self) -> Self {
        self.bench.sampling.temperature.get_or_insert(0.0);
        self.bench.sampling.top_p.get_or_insert(1.0);
        self.bench.sampling.seed.get_or_insert(0);
        self
    }

    /// A built-in tool task (`weather`, `math`, `lookup`).
    #[must_use]
    pub fn tools(mut self, task: impl Into<String>) -> Self {
        self.bench.tools = true;
        self.bench.tool_task = task.into();
        if let Some(task) = crate::tools::find(&self.bench.tool_task) {
            self.bench.prompt = task.prompt.to_string();
        }
        self
    }

    /// Model overrides (`"model"` for every lane, `"provider=model"` for one).
    #[must_use]
    pub fn models(mut self, models: &[&str]) -> Self {
        self.models = models.iter().map(|m| (*m).to_string()).collect();
        self
    }

    /// Scoped price overrides for this race.
    #[must_use]
    pub fn price_book(mut self, book: crate::cost::PriceBook) -> Self {
        self.bench.price_book = Some(book);
        self
    }

    /// Region tag stamped into the JSON report.
    #[must_use]
    pub fn region(mut self, region: impl Into<String>) -> Self {
        self.region = Some(region.into());
        self
    }

    /// Enables podium scoring with these weights.
    #[must_use]
    pub fn winner(mut self, weights: Weights) -> Self {
        self.winner = true;
        self.weights = weights;
        self
    }

    /// Uses a caller-supplied HTTP client instead of building a fresh one via
    /// [`benchmark_client`].
    ///
    /// Useful for custom TLS roots, corporate proxies, or sharing one
    /// connection pool across multiple races.
    #[must_use]
    pub fn client(mut self, client: reqwest::Client) -> Self {
        self.client = Some(UnwindSafeClient(client));
        self
    }

    /// Configures an LLM judge for post-race response grading using default
    /// judge concurrency, timeout, and token limits.
    ///
    /// Must be paired with a rubric via [`Self::rubric`] or per-prompt
    /// workload rubrics.
    #[must_use]
    pub fn judge(mut self, spec: ProviderSpec, model: impl Into<String>) -> Self {
        let model = model.into();
        self.bench.judge_provider = Some(spec.id.to_string());
        self.bench.judge_model = Some(model.clone());
        self.judge = Some(JudgeConfig::new(spec, model));
        self
    }

    /// Configures an LLM judge with custom concurrency, timeout, or max-token
    /// limits via [`JudgeConfig`].
    ///
    /// Must be paired with a rubric via [`Self::rubric`] or per-prompt
    /// workload rubrics.
    #[must_use]
    pub fn judge_config(mut self, config: JudgeConfig) -> Self {
        self.bench.judge_provider = Some(config.spec.id.to_string());
        self.bench.judge_model = Some(config.model.clone());
        self.judge = Some(config);
        self
    }

    /// Sets the grading rubric evaluated by the configured LLM judge.
    ///
    /// Used for single-prompt races and as the fallback rubric for workload
    /// prompts that do not define their own `rubric`.
    #[must_use]
    pub fn rubric(mut self, rubric: impl Into<String>) -> Self {
        self.bench.rubric = Some(rubric.into());
        self
    }

    /// Runs every lane concurrently and collects the summaries.
    ///
    /// A lane that panics or cannot start becomes a lane error; the other
    /// lanes still finish.
    pub async fn run(self) -> Result<RaceOutcome> {
        self.spawn_inner(false)?.finish().await
    }

    /// Starts the race without awaiting it: live progress plus a stop
    /// handle, collected later with [`RaceHandle::finish`].
    ///
    /// Progress arrives on a plain `std::sync::mpsc` receiver, so a GUI or
    /// logger thread needs no async runtime of its own.
    pub fn spawn(self) -> Result<RaceHandle> {
        self.spawn_inner(true)
    }

    fn spawn_inner(mut self, with_progress: bool) -> Result<RaceHandle> {
        if self.providers.is_empty() {
            return Err(Error::Config("a race needs at least one provider".into()));
        }
        self.bench
            .sampling
            .clone()
            .checked()
            .map_err(Error::Config)?;
        if self.bench.max_tokens == 0 {
            return Err(Error::Config("max_tokens must be positive".into()));
        }
        if self.bench.duration_secs == Some(0) {
            return Err(Error::Config("duration must be positive".into()));
        }
        self.bench.validate_arrival().map_err(Error::Config)?;
        if self.bench.warmup.checked_add(self.bench.runs).is_none() {
            return Err(Error::Config("round count overflow".into()));
        }
        if self.bench.tools && crate::tools::find(&self.bench.tool_task).is_none() {
            return Err(Error::Config(format!(
                "unknown tool task '{}'",
                self.bench.tool_task
            )));
        }
        if !self.bench.images.is_empty() && !self.bench.workload.is_empty() {
            return Err(Error::Config(
                "race-level images cannot be combined with workload or preset; attach images per WorkloadPrompt instead"
                    .into(),
            ));
        }
        crate::image::validate_prompt_images(&self.bench.images)?;
        for item in &self.bench.workload {
            crate::image::validate_prompt_images(&item.images)?;
        }
        if let Some(rubric) = &self.bench.rubric {
            crate::judge::validate_rubric(rubric).map_err(Error::Config)?;
        }
        for item in &self.bench.workload {
            if let Some(rubric) = &item.rubric {
                crate::judge::validate_rubric(rubric).map_err(Error::Config)?;
            }
        }
        let any_rubric =
            self.bench.rubric.is_some() || self.bench.workload.iter().any(|w| w.rubric.is_some());
        if any_rubric && self.judge.is_none() {
            return Err(Error::Config(
                "rubric requires a judge (configure via Race::judge or --judge)".into(),
            ));
        }
        if self.judge.is_some() && !any_rubric {
            return Err(Error::Config(
                "judge configured without a rubric (set Race::rubric or workload rubric)".into(),
            ));
        }
        if let Some(judge) = &self.judge {
            judge.validate()?;
            judge.check_available()?;
            self.bench.judge_provider = Some(judge.spec.id.to_string());
            self.bench.judge_model = Some(judge.model.clone());
        }
        let pool_size = self
            .bench
            .effective_pool_size()
            .max(self.judge.as_ref().map_or(1, |j| j.concurrency));
        let client_timeout_secs = self
            .bench
            .timeout_secs
            .max(self.judge.as_ref().map_or(0, |j| j.timeout_secs));
        let client = match self.client {
            Some(UnwindSafeClient(client)) => client,
            None => benchmark_client(Duration::from_secs(client_timeout_secs), pool_size)?,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (merged_tx, merged_rx) = if with_progress {
            let (tx, rx) = mpsc::channel::<LaneUpdate>();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let mut handles = VecDeque::with_capacity(self.providers.len());
        for spec in &self.providers {
            let model = resolve_model(&self.models, &spec.id, &spec.default_model);
            let handle = spawn_lane_with_sender(
                client.clone(),
                spec.clone(),
                model.clone(),
                self.bench.clone(),
                Arc::clone(&stop),
                merged_tx.clone(),
            );
            handles.push_back((spec.id.to_string(), model, handle));
        }
        drop(merged_tx);
        let request = crate::report::request_sha256_with_images(
            &self.bench.prompt,
            &self.bench.images,
            &self.bench.workload,
            &self.bench.sampling,
            self.bench.max_tokens,
            self.bench.tools.then_some(self.bench.tool_task.as_str()),
        );
        Ok(RaceHandle {
            stop,
            progress: merged_rx,
            handles,
            client: UnwindSafeClient(client),
            judge: self.judge,
            bench: self.bench,
            weights: self.weights,
            winner: self.winner,
            region: self.region,
            request,
        })
    }
}

/// A running race: live per-lane progress, a stop handle, and the outcome
/// once every lane has finished or stopped.
///
/// Dropping a `RaceHandle` before [`Self::finish`] signals all lanes to stop
/// and aborts any remaining lane tasks.
pub struct RaceHandle {
    stop: Arc<AtomicBool>,
    progress: Option<mpsc::Receiver<LaneUpdate>>,
    handles: VecDeque<(String, String, tokio::task::JoinHandle<LaneSummary>)>,
    client: UnwindSafeClient,
    judge: Option<JudgeConfig>,
    bench: BenchConfig,
    weights: Weights,
    winner: bool,
    region: Option<String>,
    request: String,
}

impl Drop for RaceHandle {
    fn drop(&mut self) {
        if !self.handles.is_empty() {
            self.stop.store(true, Ordering::Relaxed);
            for (_, _, handle) in self.handles.drain(..) {
                handle.abort();
            }
        }
    }
}

impl RaceHandle {
    /// Live per-lane progress, in arrival order. Taken once; the channel
    /// closes when the last lane finishes.
    pub fn progress(&mut self) -> Option<mpsc::Receiver<LaneUpdate>> {
        self.progress.take()
    }

    /// Signals every lane to stop after its in-flight round. Completed
    /// rounds stay in the outcome; warmup rounds always finish.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Waits for every lane and returns the outcome.
    ///
    /// A lane task that panics or is cancelled becomes a failed [`LaneSummary`]
    /// so sibling lanes still finish and are preserved in the outcome.
    pub async fn finish(mut self) -> Result<RaceOutcome> {
        // A caller using run()/finish() without taking progress must not
        // accumulate an unread, unbounded queue of token updates.
        drop(self.progress.take());
        let mut summaries = Vec::with_capacity(self.handles.len());
        while let Some(entry) = self.handles.front_mut() {
            let res = (&mut entry.2).await;
            if let Some((name, model, _)) = self.handles.pop_front() {
                match res {
                    Ok(summary) => summaries.push(summary),
                    Err(e) => summaries.push(LaneSummary {
                        name,
                        model,
                        error: Some(format!("lane task failed: {e}")),
                        prompt: self.bench.prompt.clone(),
                        concurrency: self.bench.concurrency,
                        variant: self.bench.variant.as_ref().map(|v| v.to_string()),
                        tool_task: Some(self.bench.tool_task.clone()),
                        price_book: self.bench.price_book.clone(),
                        ..LaneSummary::default()
                    }),
                }
            }
        }
        let judge_report = if let Some(judge) = self.judge.take() {
            Some(
                crate::judge::grade_summaries(
                    &self.client.0,
                    &judge,
                    &self.bench.prompt,
                    self.bench.rubric.as_deref(),
                    &self.bench.workload,
                    &mut summaries,
                    &self.stop,
                )
                .await?,
            )
        } else {
            None
        };
        Ok(RaceOutcome {
            summaries,
            request_sha256: std::mem::take(&mut self.request),
            bench: std::mem::take(&mut self.bench),
            weights: self.weights,
            winner: self.winner,
            region: self.region.take(),
            judge_report,
        })
    }
}

/// The collected result of one [`Race`].
#[derive(Debug, Clone)]
pub struct RaceOutcome {
    /// Lane summaries, one per provider.
    pub summaries: Vec<LaneSummary>,
    /// SHA-256 of the request every lane sent.
    pub request_sha256: String,
    bench: BenchConfig,
    weights: Weights,
    winner: bool,
    region: Option<String>,
    judge_report: Option<JudgeReport>,
}

impl RaceOutcome {
    /// Post-race LLM judge grading summary, when a judge was configured.
    #[must_use]
    pub fn judge_report(&self) -> Option<&JudgeReport> {
        self.judge_report.as_ref()
    }
    /// Measured rounds in the longest lane, or the configured count.
    #[must_use]
    pub fn actual_runs(&self) -> usize {
        self.summaries
            .iter()
            .map(|s| s.measured_rounds())
            .max()
            .unwrap_or(self.bench.runs)
    }

    /// Podium markdown, as the CLI prints with `--winner`. Empty when the
    /// race was not built with [`Race::winner`] or had a single lane.
    #[must_use]
    pub fn podium(&self) -> String {
        if !self.winner {
            return String::new();
        }
        let applied = crate::score::applied_weights(&self.summaries, &self.weights);
        let groups = crate::score::score_groups(&self.summaries, &applied);
        crate::score::podiums(&groups, &applied)
    }

    /// The markdown report the CLI writes, podium included when scored.
    #[must_use]
    pub fn markdown(&self) -> String {
        let mut md = crate::report::markdown(
            &self.summaries,
            &self.bench.prompt,
            self.actual_runs(),
            self.bench.max_tokens,
        );
        if let Some(note) = crate::report::sampling_note(&self.bench.sampling) {
            crate::report::insert_note(&mut md, &note);
        }
        if let Some(note) = crate::report::short_answer_note(&self.summaries) {
            crate::report::insert_note(&mut md, &note);
        }
        if let Some(note) = crate::report::cache_note(&self.summaries) {
            crate::report::insert_note(&mut md, &note);
        }
        let podium = self.podium();
        if !podium.is_empty() {
            md.push_str("\n## Podium\n");
            md.push_str(&podium);
        }
        md
    }

    /// The JUnit XML report the CLI writes with `--junit`.
    #[must_use]
    pub fn junit(&self) -> String {
        crate::report::junit_xml(&self.summaries)
    }

    /// A standalone dark-theme SVG race card, as the CLI writes with `--card`.
    #[must_use]
    pub fn svg_card(&self) -> String {
        self.svg_card_with_options(&crate::report::SvgCardOptions {
            sampling: Some(&self.bench.sampling),
            ..crate::report::SvgCardOptions::default()
        })
    }

    /// A standalone dark-theme SVG race card stamped with optional hardware tag
    /// (`--tag`), monthly ROI callout (`--monthly-requests`), and optional
    /// `--slo` breaches.
    #[must_use]
    pub fn svg_card_with_options(&self, opts: &crate::report::SvgCardOptions<'_>) -> String {
        let groups = if self.winner {
            let applied = crate::score::applied_weights(&self.summaries, &self.weights);
            crate::score::score_groups(&self.summaries, &applied)
        } else {
            Vec::new()
        };
        let merged = crate::report::SvgCardOptions {
            sampling: opts.sampling.or(Some(&self.bench.sampling)),
            tag: opts.tag,
            monthly_requests: opts.monthly_requests,
            slo_breaches: opts.slo_breaches,
        };
        crate::report::svg_card_with_options(
            &self.summaries,
            &self.bench.prompt,
            self.actual_runs(),
            self.bench.max_tokens,
            &groups,
            &merged,
        )
    }

    /// Projected monthly production cost and migration ROI at `monthly_requests`
    /// requests/month across all priced successful lanes.
    #[must_use]
    pub fn monthly_roi(&self, monthly_requests: u64) -> Option<crate::report::MonthlyRoiSummary> {
        crate::report::monthly_roi(&self.summaries, monthly_requests)
    }

    /// Renders a sticky GitHub PR comment in GitHub-flavored Markdown,
    /// prefixed with [`crate::report::PR_COMMENT_MARKER`].
    #[must_use]
    pub fn pr_comment(&self, slo_breaches: &[crate::gates::SloBreach]) -> String {
        let groups = if self.winner {
            let applied = crate::score::applied_weights(&self.summaries, &self.weights);
            crate::score::score_groups(&self.summaries, &applied)
        } else {
            Vec::new()
        };
        crate::report::pr_comment_markdown(
            &self.summaries,
            &self.bench.prompt,
            self.actual_runs(),
            self.bench.max_tokens,
            &crate::report::PrCommentOptions {
                slo_breaches,
                scored: &groups,
                sampling: Some(&self.bench.sampling),
                ..crate::report::PrCommentOptions::default()
            },
        )
    }

    /// The JSON report the CLI writes with `--json`.
    #[must_use]
    pub fn json(&self) -> String {
        self.render_json(None)
    }

    /// Evaluates a multi-metric [`SloPolicy`](crate::gates::SloPolicy) against
    /// every lane in this outcome and returns all breaches.
    #[must_use]
    pub fn slo_breaches(&self, policy: &crate::gates::SloPolicy) -> Vec<crate::gates::SloBreach> {
        crate::gates::evaluate_slo(&self.summaries, policy)
    }

    /// The JSON report the CLI writes with `--json`, including evaluated
    /// [`SloBreach`](crate::gates::SloBreach) entries under `"slo_breaches"`.
    #[must_use]
    pub fn json_with_slo(&self, slo_breaches: &[crate::gates::SloBreach]) -> String {
        self.render_json(Some(slo_breaches))
    }

    fn render_json(&self, slo_breaches: Option<&[crate::gates::SloBreach]>) -> String {
        crate::report::render_json_report(
            &self.summaries,
            &self.bench.prompt,
            self.actual_runs(),
            self.bench.max_tokens,
            &crate::report::JsonReportOptions {
                region: self.region.as_deref(),
                sent: Some(crate::report::SentPrompts {
                    prompt: &self.bench.prompt,
                    workload: &self.bench.workload,
                    warmup: self.bench.warmup,
                }),
                request_sha256: Some(&self.request_sha256),
                sampling: Some(&self.bench.sampling),
                experiment: Some((&self.bench, &[])),
                regression: None,
                judge_cost_usd: self.judge_report.as_ref().and_then(|r| r.judge_cost_usd),
                slo_breaches,
            },
        )
    }

    /// Compares this race against a baseline report.
    ///
    /// Evaluating
    /// [`RegressionReport::gate_failed_with_policy`](crate::regression::RegressionReport::gate_failed_with_policy)
    /// with `(policy.require_significance, policy.fail_on_inconclusive)` (or
    /// [`GatePolicy::failed`]) on the returned report matches the process exit
    /// code the CLI produces for the same race.
    #[must_use]
    pub fn gate(&self, baseline: &BaselineReport, policy: GatePolicy) -> RegressionReport {
        crate::regression::evaluate_experiment(
            &self.summaries,
            baseline,
            policy.max_regression_pct,
            Some(&self.request_sha256),
            Some(&crate::report::experiment_sha256(&self.bench, &[])),
        )
    }
}

/// Resolves the model for one provider from `model` / `provider=model`
/// overrides — the same rule the CLI applies to `--model`.
#[must_use]
pub fn resolve_model(overrides: &[String], provider_id: &str, default_model: &str) -> String {
    let mut global: Option<&str> = None;
    for entry in overrides {
        if let Some((for_provider, model)) = split_model_override(entry) {
            if for_provider == provider_id {
                return model;
            }
        } else if global.is_none() {
            global = Some(entry.as_str());
        }
    }
    global
        .map(str::to_string)
        .unwrap_or_else(|| default_model.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::RunMetrics;

    #[test]
    fn gate_policy_defaults_and_inconclusive_evaluation() {
        let def = GatePolicy::default();
        assert_eq!(def, GatePolicy::ci_default());
        assert!(!def.fail_on_inconclusive);
        assert!(def.require_significance);
        assert_eq!(def.max_regression_pct, 15.0);

        let inconclusive = RegressionReport {
            comparisons: vec![crate::regression::ProviderComparison {
                name: "mock".into(),
                variant: None,
                baseline_model: "m".into(),
                current_model: "m".into(),
                metrics: vec![crate::regression::MetricComparison {
                    label: "p95 latency",
                    baseline: 100.0,
                    current: 150.0,
                    delta_pct: 50.0,
                    regressed: true,
                    p_value: None,
                    prompt_id: None,
                }],
            }],
            ..RegressionReport::default()
        };
        assert!(!def.failed(&inconclusive));
        let strict = GatePolicy {
            fail_on_inconclusive: true,
            ..def
        };
        assert!(strict.failed(&inconclusive));
    }

    #[test]
    fn podium_uses_applied_weights_on_taskless_race() {
        let lane = |name: &str, ttfb: f64| LaneSummary {
            name: name.into(),
            model: "m".into(),
            runs: vec![RunMetrics {
                total_ms: 200.0,
                ttfb_ms: ttfb,
                tokens: 50,
                ..RunMetrics::default()
            }],
            concurrency: 1,
            ..LaneSummary::default()
        };
        let outcome = RaceOutcome {
            summaries: vec![lane("a", 40.0), lane("b", 80.0)],
            request_sha256: String::new(),
            bench: BenchConfig::default(),
            weights: Weights::default(),
            winner: true,
            region: None,
            judge_report: None,
        };
        let podium = outcome.podium();
        assert!(podium.contains("podium"), "{podium}");
        assert!(
            !podium.contains("task 40"),
            "taskless race must not print task weight: {podium}"
        );
    }

    #[tokio::test]
    async fn finish_converts_panicked_lane_into_failed_summary() {
        let ok_lane = tokio::spawn(async {
            LaneSummary {
                name: "healthy".into(),
                model: "m1".into(),
                runs: vec![RunMetrics {
                    total_ms: 100.0,
                    ttfb_ms: 20.0,
                    tokens: 20,
                    ..RunMetrics::default()
                }],
                concurrency: 1,
                ..LaneSummary::default()
            }
        });
        let panicked_lane: tokio::task::JoinHandle<LaneSummary> =
            tokio::spawn(async { panic!("simulated lane panic") });
        let mut handles = VecDeque::new();
        handles.push_back(("panicked".to_string(), "m0".to_string(), panicked_lane));
        handles.push_back(("healthy".to_string(), "m1".to_string(), ok_lane));

        let handle = RaceHandle {
            stop: Arc::new(AtomicBool::new(false)),
            progress: None,
            handles,
            client: UnwindSafeClient(reqwest::Client::new()),
            judge: None,
            bench: BenchConfig::default(),
            weights: Weights::default(),
            winner: false,
            region: None,
            request: String::new(),
        };

        let outcome = handle
            .finish()
            .await
            .expect("finish must not short-circuit");
        assert_eq!(outcome.summaries.len(), 2);
        assert!(!outcome.summaries[0].successful());
        assert_eq!(outcome.summaries[0].name, "panicked");
        assert!(outcome.summaries[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("lane task failed")));
        assert!(outcome.summaries[1].successful());
        assert_eq!(outcome.summaries[1].name, "healthy");
    }

    #[tokio::test]
    async fn dropping_race_handle_sets_stop_and_aborts_tasks() {
        let stop = Arc::new(AtomicBool::new(false));
        let started = Arc::new(tokio::sync::Notify::new());
        let dropped = Arc::new(AtomicBool::new(false));
        struct DropFlag(Arc<AtomicBool>);
        impl Drop for DropFlag {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let started_tx = Arc::clone(&started);
        let flag = Arc::clone(&dropped);
        let task = tokio::spawn(async move {
            let _guard = DropFlag(flag);
            started_tx.notify_one();
            tokio::time::sleep(Duration::from_secs(60)).await;
            LaneSummary::default()
        });
        started.notified().await;
        let mut handles = VecDeque::new();
        handles.push_back(("slow".to_string(), "m".to_string(), task));

        let handle = RaceHandle {
            stop: Arc::clone(&stop),
            progress: None,
            handles,
            client: UnwindSafeClient(reqwest::Client::new()),
            judge: None,
            bench: BenchConfig::default(),
            weights: Weights::default(),
            winner: false,
            region: None,
            request: String::new(),
        };
        drop(handle);
        assert!(stop.load(Ordering::Relaxed));
        tokio::task::yield_now().await;
        assert!(dropped.load(Ordering::SeqCst), "aborted task must drop");
    }

    #[test]
    fn warmup_mode_builder_sets_bench_config() {
        let race = Race::new([ProviderSpec::mock()])
            .prompt(DEFAULT_PROMPT)
            .warmup_mode(WarmupMode::ConnectionProbe);
        assert_eq!(race.bench.warmup_mode, WarmupMode::ConnectionProbe);
        assert_eq!(race.bench.prompt, DEFAULT_PROMPT);
    }

    #[tokio::test]
    async fn custom_client_and_unknown_tool_task_validation() {
        let custom_client = reqwest::Client::new();
        let outcome = Race::new([ProviderSpec::mock()])
            .client(custom_client)
            .runs(1)
            .warmup(0)
            .run()
            .await
            .expect("race with caller-supplied client must succeed");
        assert_eq!(outcome.summaries.len(), 1);
        assert!(outcome.summaries[0].successful());

        let err = Race::new([ProviderSpec::mock()])
            .tools("nonexistent-task")
            .runs(1)
            .warmup(0)
            .spawn()
            .err()
            .expect("unknown tool task must fail");
        assert!(
            err.to_string()
                .contains("unknown tool task 'nonexistent-task'"),
            "{err}"
        );
    }

    #[test]
    fn reasoning_builders_stamp_sampling_and_validate_on_spawn() {
        let race = Race::new([ProviderSpec::mock()])
            .reasoning_effort(ReasoningEffort::High)
            .thinking_budget(2048);
        assert_eq!(
            race.bench.sampling.reasoning_effort,
            Some(ReasoningEffort::High)
        );
        assert_eq!(race.bench.sampling.thinking_budget, Some(2048));

        let off_with_budget = Race::new([ProviderSpec::mock()])
            .reasoning_effort(ReasoningEffort::Off)
            .thinking_budget(1024)
            .spawn()
            .err()
            .expect("reasoning_effort=off with positive thinking_budget must fail");
        assert!(
            off_with_budget.to_string().contains("thinking_budget")
                || off_with_budget.to_string().contains("reasoning_effort"),
            "{off_with_budget}"
        );

        let high_with_zero = Race::new([ProviderSpec::mock()])
            .reasoning_effort(ReasoningEffort::High)
            .thinking_budget(0)
            .spawn()
            .err()
            .expect("reasoning_effort=high with thinking_budget=0 must fail");
        assert!(
            high_with_zero.to_string().contains("thinking_budget")
                || high_with_zero.to_string().contains("reasoning_effort"),
            "{high_with_zero}"
        );

        let over_cap = Race::new([ProviderSpec::mock()])
            .thinking_budget(2_000_000)
            .spawn()
            .err()
            .expect("thinking_budget above MAX_THINKING_BUDGET must fail");
        assert!(
            over_cap.to_string().contains("thinking_budget"),
            "{over_cap}"
        );
    }

    #[tokio::test]
    async fn prompt_cache_builder_stamps_sampling_in_json_report() {
        let outcome = Race::new([ProviderSpec::mock()])
            .runs(1)
            .warmup(0)
            .prompt_cache(PromptCache::Ephemeral5m)
            .run()
            .await
            .expect("race with prompt_cache must succeed");
        let report: serde_json::Value =
            serde_json::from_str(&outcome.json()).expect("valid JSON report");
        assert_eq!(report["sampling"]["prompt_cache"], "5m");

        let outcome_1h = Race::new([ProviderSpec::mock()])
            .runs(1)
            .warmup(0)
            .prompt_cache(PromptCache::Ephemeral1h)
            .run()
            .await
            .expect("race with 1h prompt_cache must succeed");
        let report_1h: serde_json::Value =
            serde_json::from_str(&outcome_1h.json()).expect("valid JSON report");
        assert_eq!(report_1h["sampling"]["prompt_cache"], "1h");
    }

    #[test]
    fn arrival_mode_max_in_flight_and_duration_builders_and_validation() {
        fn assert_auto_traits<
            T: Send + Sync + Unpin + std::panic::UnwindSafe + std::panic::RefUnwindSafe,
        >() {
        }
        assert_auto_traits::<Race>();

        let configured = Race::new([ProviderSpec::mock()])
            .arrival_mode(ArrivalMode::PoissonRps(5.0))
            .max_in_flight(32)
            .duration(10);
        assert_eq!(configured.bench.arrival_mode, ArrivalMode::PoissonRps(5.0));
        assert_eq!(configured.bench.max_in_flight, Some(32));
        assert_eq!(configured.bench.duration_secs, Some(10));

        // NaN arrival rate rejected.
        assert!(Race::new([ProviderSpec::mock()])
            .arrival_mode(ArrivalMode::ConstantRps(f64::NAN))
            .spawn()
            .is_err());

        // Zero arrival rate rejected.
        assert!(Race::new([ProviderSpec::mock()])
            .arrival_mode(ArrivalMode::ConstantRps(0.0))
            .spawn()
            .is_err());

        // Out-of-range arrival rate rejected.
        assert!(Race::new([ProviderSpec::mock()])
            .arrival_mode(ArrivalMode::PoissonRps(ArrivalMode::MAX_RPS + 1.0))
            .spawn()
            .is_err());

        // concurrency > 1 with open-loop rejected.
        assert!(Race::new([ProviderSpec::mock()])
            .concurrency(2)
            .arrival_mode(ArrivalMode::ConstantRps(5.0))
            .spawn()
            .is_err());

        // max_in_flight in closed-loop rejected.
        assert!(Race::new([ProviderSpec::mock()])
            .max_in_flight(16)
            .spawn()
            .is_err());

        // max_in_flight == 0 or > MAX_IN_FLIGHT rejected.
        assert!(Race::new([ProviderSpec::mock()])
            .arrival_mode(ArrivalMode::ConstantRps(5.0))
            .max_in_flight(0)
            .spawn()
            .is_err());
        assert!(Race::new([ProviderSpec::mock()])
            .arrival_mode(ArrivalMode::ConstantRps(5.0))
            .max_in_flight(ArrivalMode::MAX_IN_FLIGHT + 1)
            .spawn()
            .is_err());

        // duration(0) rejected.
        let dur_err = Race::new([ProviderSpec::mock()])
            .duration(0)
            .spawn()
            .err()
            .expect("duration(0) must fail");
        assert!(dur_err.to_string().contains("duration"), "{dur_err}");
    }

    #[tokio::test]
    async fn open_loop_race_runs_to_completion_with_mock() {
        let outcome = Race::new([ProviderSpec::mock()])
            .runs(2)
            .warmup(0)
            .arrival_mode(ArrivalMode::ConstantRps(100.0))
            .max_in_flight(4)
            .run()
            .await
            .expect("open-loop mock race must succeed");
        assert_eq!(outcome.summaries.len(), 1);
        assert!(outcome.summaries[0].successful());
    }

    #[tokio::test]
    async fn judge_and_rubric_builders_grade_with_mock_and_validate_pairing() {
        fn assert_auto_traits<
            T: Send + Sync + Unpin + std::panic::UnwindSafe + std::panic::RefUnwindSafe,
        >() {
        }
        assert_auto_traits::<Race>();
        assert_auto_traits::<JudgeConfig>();
        assert_auto_traits::<RaceOutcome>();

        // 1. Mispaired: rubric without judge fails fast.
        let no_judge = Race::new([ProviderSpec::mock()])
            .runs(1)
            .warmup(0)
            .rubric("Response must be accurate.")
            .spawn()
            .err()
            .expect("rubric without judge must fail");
        assert!(no_judge.to_string().contains("judge"), "{no_judge}");

        // 2. Mispaired: judge without rubric fails fast.
        let no_rubric = Race::new([ProviderSpec::mock()])
            .runs(1)
            .warmup(0)
            .judge(ProviderSpec::mock(), "mock-default")
            .spawn()
            .err()
            .expect("judge without rubric must fail");
        assert!(no_rubric.to_string().contains("rubric"), "{no_rubric}");

        // 3. Invalid rubric rejected.
        assert!(Race::new([ProviderSpec::mock()])
            .runs(1)
            .warmup(0)
            .judge(ProviderSpec::mock(), "mock-default")
            .rubric("   ")
            .spawn()
            .is_err());

        // 4. Mock judge pass (mock-default).
        let pass_outcome = Race::new([ProviderSpec::mock()])
            .runs(2)
            .warmup(0)
            .judge(ProviderSpec::mock(), "mock-default")
            .rubric("Response must mention a lighthouse.")
            .run()
            .await
            .expect("mock-default judge race must succeed");
        let report = pass_outcome
            .judge_report()
            .expect("judge_report must be present");
        assert_eq!(report.graded, 2);
        assert_eq!(report.passed, 2);
        assert_eq!(report.failed, 0);
        assert_eq!(report.failed_judgments, 0);
        assert_eq!(pass_outcome.summaries[0].judge_pass_rate(), Some(1.0));
        assert!(pass_outcome.summaries[0].mean_judge_score().is_some());

        // 5. Mock judge fail (mock-fail) via judge_config.
        let mut fail_cfg = JudgeConfig::new(ProviderSpec::mock(), "mock-fail");
        fail_cfg.concurrency = 2;
        fail_cfg.timeout_secs = 15;
        let fail_outcome = Race::new([ProviderSpec::mock()])
            .runs(2)
            .warmup(0)
            .judge_config(fail_cfg)
            .rubric("Must fail.")
            .run()
            .await
            .expect("mock-fail judge race must succeed");
        let fail_report = fail_outcome
            .judge_report()
            .expect("judge_report must be present");
        assert_eq!(fail_report.graded, 2);
        assert_eq!(fail_report.passed, 0);
        assert_eq!(fail_report.failed, 2);
        assert_eq!(fail_report.failed_judgments, 0);
        assert_eq!(fail_outcome.summaries[0].judge_pass_rate(), Some(0.0));

        // 6. Mock judge error (mock-error) records failed_judgments without crashing.
        let err_outcome = Race::new([ProviderSpec::mock()])
            .runs(2)
            .warmup(0)
            .judge(ProviderSpec::mock(), "mock-error")
            .rubric("Must trigger judge error.")
            .run()
            .await
            .expect("mock-error judge race must complete with failed judgments");
        let err_report = err_outcome
            .judge_report()
            .expect("judge_report must be present");
        assert_eq!(err_report.failed_judgments, 2);
        assert_eq!(err_outcome.summaries[0].judge_errors, 2);
    }

    #[tokio::test]
    async fn race_outcome_slo_breaches_and_json_with_slo() {
        fn assert_auto_traits<
            T: Send + Sync + Unpin + std::panic::UnwindSafe + std::panic::RefUnwindSafe,
        >() {
        }
        assert_auto_traits::<RaceOutcome>();
        assert_auto_traits::<GatePolicy>();

        let outcome = Race::new([ProviderSpec::mock()])
            .runs(2)
            .warmup(0)
            .run()
            .await
            .expect("mock race must succeed");

        let loose = crate::gates::SloPolicy {
            max_ttfb_p95_ms: Some(60_000.0),
            max_error_rate: Some(0.5),
            ..Default::default()
        };
        let none = outcome.slo_breaches(&loose);
        assert!(none.is_empty(), "expected no breaches: {none:?}");

        let tight = crate::gates::SloPolicy {
            max_ttfb_p95_ms: Some(0.0001),
            min_goodput_tps: Some(1_000_000_000.0),
            ..Default::default()
        };
        let breaches = outcome.slo_breaches(&tight);
        assert!(!breaches.is_empty(), "expected SLO breaches");

        let plain: serde_json::Value =
            serde_json::from_str(&outcome.json()).expect("valid plain json");
        assert!(plain.get("slo_breaches").is_none());

        let with_slo: serde_json::Value =
            serde_json::from_str(&outcome.json_with_slo(&breaches)).expect("valid slo json");
        let arr = with_slo["slo_breaches"]
            .as_array()
            .expect("slo_breaches must be an array");
        assert_eq!(arr.len(), breaches.len());

        let card_with_slo = outcome.svg_card_with_options(&crate::report::SvgCardOptions {
            slo_breaches: &breaches,
            ..crate::report::SvgCardOptions::default()
        });
        assert!(
            card_with_slo.contains("class=\"slo-box\""),
            "{card_with_slo}"
        );
        assert!(card_with_slo.contains(">SLO<"), "{card_with_slo}");
        assert_eq!(card_with_slo.matches("class=\"row-win\"").count(), 0);
    }
}
