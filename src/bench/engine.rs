//! The benchmark engine: lane tasks, rounds, retries and single-request
//! streaming measurement.

use super::metrics::{
    ArrivalMode, BenchConfig, LaneUpdate, RequestAttempt, RequestOutcome, RunMetrics, STUTTER_MS,
};
use super::summary::{FailureClass, LaneSummary, RoundFailure};
use crate::error::Error;
use crate::provider::{
    stream_completion, CompletionRequest, ProviderSpec, ServerTiming, StreamEvent,
};
use futures_util::{FutureExt, Stream, StreamExt};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// Full-jitter exponential backoff (the AWS "Full Jitter" pattern),
/// capped at 8s. A `Retry-After` hint wins and is itself capped at 30s
/// so a hostile header cannot stall the race. Concurrent lanes mix the
/// clock into the jitter so they do not retry in lockstep.
fn backoff(attempt: usize, retry_after: Option<Duration>) -> Duration {
    if let Some(hint) = retry_after {
        let capped = hint.min(Duration::from_secs(30));
        if !capped.is_zero() {
            return capped;
        }
    }
    let shift = attempt.saturating_sub(1).min(5);
    let ceiling = 200u64.saturating_mul(1_u64 << shift).clamp(1, 8_000);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(1);
    let mixed = nanos.wrapping_mul(0x9E37_79B1) ^ (attempt as u32).wrapping_mul(0x85EB_CA6B);
    let millis = u64::from(mixed % u32::try_from(ceiling).unwrap_or(u32::MAX)).max(1);
    Duration::from_millis(millis)
}

const MAX_ANSWER_BYTES: usize = 1024 * 1024;
const MAX_TOOL_ARGS_BYTES: usize = 1024 * 1024;
const MAX_ITL_GAPS: usize = 65_536;
const MAX_HTML_PREVIEW_BYTES: usize = 2048;
const MAX_CAPTURED_PREVIEW_RUNS: usize = 50;

fn push_capped(buf: &mut String, s: &str, max_bytes: usize) {
    if buf.len() >= max_bytes {
        return;
    }
    let remaining = max_bytes - buf.len();
    if s.len() <= remaining {
        buf.push_str(s);
    } else {
        let mut end = remaining;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        buf.push_str(&s[..end]);
    }
}

async fn sleep_stoppable(dur: Duration, stop: &std::sync::atomic::AtomicBool) -> bool {
    let end = tokio::time::Instant::now() + dur;
    let step = Duration::from_millis(100);
    loop {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return false;
        }
        let now = tokio::time::Instant::now();
        if now >= end {
            return true;
        }
        tokio::time::sleep(step.min(end - now)).await;
    }
}

/// Spawns a benchmark lane as an independent task.
///
/// Returns the task handle yielding the final [`LaneSummary`] plus a receiver
/// of live [`LaneUpdate`] progress. Warmup rounds run first, then measured
/// rounds; every round fires `concurrency` requests simultaneously. Panics in
/// a single request are contained and surface as errors, never aborting the
/// process.
pub fn spawn_lane(
    client: reqwest::Client,
    spec: ProviderSpec,
    model: String,
    config: BenchConfig,
) -> (
    tokio::task::JoinHandle<LaneSummary>,
    mpsc::Receiver<LaneUpdate>,
) {
    spawn_lane_stoppable(
        client,
        spec,
        model,
        config,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    )
}

/// Like [`spawn_lane`], but stops starting new rounds once `stop` is set;
/// the round in flight completes and partial results are returned — the
/// graceful-interrupt path for headless races.
pub fn spawn_lane_stoppable(
    client: reqwest::Client,
    spec: ProviderSpec,
    model: String,
    config: BenchConfig,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> (
    tokio::task::JoinHandle<LaneSummary>,
    mpsc::Receiver<LaneUpdate>,
) {
    let (tx, rx) = mpsc::channel();
    let handle = spawn_lane_with_sender(client, spec, model, config, stop, Some(tx));
    (handle, rx)
}

/// Draws an exponentially distributed inter-arrival gap in seconds for a
/// Poisson process at `rps` requests per second, using an exact 52-bit
/// open-interval `(0, 1)` uniform variate so `ln(u)` is always finite and
/// strictly negative.
pub(crate) fn poisson_inter_arrival_secs(prng_state: &mut u64, rps: f64) -> f64 {
    let raw = crate::stats::splitmix64_next(prng_state);
    poisson_inter_arrival_from_raw(raw, rps)
}

fn poisson_inter_arrival_from_raw(raw: u64, rps: f64) -> f64 {
    if !rps.is_finite() || rps <= 0.0 {
        return 0.0;
    }
    let u = (((raw >> 12) as f64) + 0.5) * (1.0 / ((1u64 << 52) as f64));
    let gap = -u.ln() / rps;
    if gap.is_finite() && gap > 0.0 {
        gap
    } else {
        0.0
    }
}

/// Shared lane spawner allowing callers (such as `Race::spawn` or the TUI)
/// to pass a single shared `mpsc::Sender` directly — or `None` when no live
/// progress consumer is attached — avoiding per-lane forwarder threads.
pub(crate) fn spawn_lane_with_sender(
    client: reqwest::Client,
    spec: ProviderSpec,
    model: String,
    config: BenchConfig,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    tx: Option<mpsc::Sender<LaneUpdate>>,
) -> tokio::task::JoinHandle<LaneSummary> {
    let model_label: Arc<str> = Arc::from(model.as_str());
    tokio::spawn(async move {
        let mut summary = LaneSummary {
            name: spec.id.to_string(),
            model: model.clone(),
            runs: Vec::new(),
            failures: Vec::new(),
            retry_attempts: 0,
            error: None,
            prompt: config.prompt.clone(),
            concurrency: if config.arrival_mode.is_open_loop() {
                1
            } else {
                config.concurrency
            },
            variant: config.variant.as_ref().map(|v| v.to_string()),
            tool_task: Some(config.tool_task.clone()),
            price_book: config.price_book.clone(),
            measured_wall_ms: None,
            judge_errors: 0,
        };
        let config_check = config.validate_arrival().and_then(|()| {
            if !config.images.is_empty() && !config.workload.is_empty() {
                return Err(
                    "race-level images cannot be combined with workload; attach images per WorkloadPrompt instead"
                        .to_string(),
                );
            }
            crate::image::validate_prompt_images(&config.images).map_err(|e| e.to_string())?;
            for item in &config.workload {
                crate::image::validate_prompt_images(&item.images).map_err(|e| e.to_string())?;
            }
            Ok(())
        });
        if let Err(msg) = config_check {
            summary.error = Some(msg.clone());
            if let Some(tx) = &tx {
                let _ = tx.send(LaneUpdate {
                    provider: Arc::clone(&spec.id),
                    variant: config.variant.clone(),
                    model: Some(Arc::clone(&model_label)),
                    tokens: 0,
                    elapsed_ms: 0.0,
                    ttfb_ms: None,
                    finished: true,
                    error: Some(msg),
                    server_ms: None,
                    last_token: None,
                    ratelimit: None,
                    summary: Some(Arc::new(summary.clone())),
                });
            }
            return summary;
        }

        if config.arrival_mode.is_open_loop() {
            run_open_loop_lane(
                &client,
                &spec,
                &model,
                &model_label,
                &config,
                &stop,
                tx.as_ref(),
                &mut summary,
            )
            .await;
        } else {
            run_closed_loop_lane(
                &client,
                &spec,
                &model,
                &model_label,
                &config,
                &stop,
                tx.as_ref(),
                &mut summary,
            )
            .await;
        }

        if summary.runs.is_empty() {
            if summary.error.is_none() {
                summary.error = summary
                    .failures
                    .last()
                    .map(|failure| failure.message.clone())
                    .or_else(|| Some("no successful rounds".to_string()));
            }
            if let Some(tx) = &tx {
                let _ = tx.send(LaneUpdate {
                    provider: Arc::from(summary.name.as_str()),
                    variant: config.variant.clone(),
                    model: Some(Arc::clone(&model_label)),
                    tokens: 0,
                    elapsed_ms: 0.0,
                    ttfb_ms: None,
                    finished: true,
                    error: summary.error.clone(),
                    server_ms: None,
                    last_token: None,
                    ratelimit: None,
                    summary: Some(Arc::new(summary.clone())),
                });
            }
            return summary;
        }
        if let Some(tx) = &tx {
            let _ = tx.send(LaneUpdate {
                provider: Arc::from(summary.name.as_str()),
                variant: config.variant.clone(),
                model: Some(Arc::clone(&model_label)),
                tokens: summary.mean_tokens() as u64,
                elapsed_ms: summary.mean_total_ms(),
                ttfb_ms: Some(summary.mean_ttfb_ms()),
                finished: true,
                error: None,
                server_ms: summary.median_server_ms(),
                last_token: None,
                ratelimit: summary
                    .runs
                    .iter()
                    .rev()
                    .find_map(|r| r.ratelimit_remaining.clone()),
                summary: Some(Arc::new(summary.clone())),
            });
        }
        summary
    })
}

async fn run_warmup_rounds(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    model: &str,
    model_label: &Arc<str>,
    config: &BenchConfig,
    stop: &Arc<std::sync::atomic::AtomicBool>,
    tx: Option<&mpsc::Sender<LaneUpdate>>,
) {
    let probe = config.warmup_mode == crate::bench::WarmupMode::ConnectionProbe;
    for round in 0..config.warmup {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let (prompt_id, prompt) = if probe {
            ("", "ping")
        } else {
            crate::workload::prompt_for(&config.prompt, &config.workload, config.warmup, round)
        };
        if let Err(e) = run_round(
            client,
            spec,
            model,
            config,
            RoundPrompt {
                id: prompt_id,
                text: prompt,
                probe,
                capture_preview: false,
            },
            stop,
            tx,
        )
        .await
        {
            if let Some(tx) = tx {
                let _ = tx.send(LaneUpdate {
                    provider: Arc::clone(&spec.id),
                    variant: config.variant.clone(),
                    model: Some(Arc::clone(model_label)),
                    tokens: 0,
                    elapsed_ms: 0.0,
                    ttfb_ms: None,
                    finished: false,
                    error: Some(e.message),
                    server_ms: None,
                    last_token: None,
                    ratelimit: None,
                    summary: None,
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_closed_loop_lane(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    model: &str,
    model_label: &Arc<str>,
    config: &BenchConfig,
    stop: &Arc<std::sync::atomic::AtomicBool>,
    tx: Option<&mpsc::Sender<LaneUpdate>>,
    summary: &mut LaneSummary,
) {
    run_warmup_rounds(client, spec, model, model_label, config, stop, tx).await;

    let measured_start = Instant::now();
    let deadline = config
        .duration_secs
        .and_then(|secs| measured_start.checked_add(Duration::from_secs(secs)));

    let mut idx: usize = 0;
    loop {
        if deadline.is_none() && idx >= config.runs {
            break;
        }
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        if idx > 0 && deadline.is_some_and(|dl| Instant::now() >= dl) {
            break;
        }
        let capture_preview = idx < MAX_CAPTURED_PREVIEW_RUNS;
        let round = config.warmup.saturating_add(idx);
        idx = idx.saturating_add(1);
        let (prompt_id, prompt) =
            crate::workload::prompt_for(&config.prompt, &config.workload, config.warmup, round);
        let outcome = run_round(
            client,
            spec,
            model,
            config,
            RoundPrompt {
                id: prompt_id,
                text: prompt,
                probe: false,
                capture_preview,
            },
            stop,
            tx,
        )
        .await;
        match outcome {
            Ok(metrics) => {
                summary.retry_attempts += metrics
                    .requests
                    .iter()
                    .map(RequestOutcome::retries)
                    .sum::<u64>();
                summary.runs.push(metrics);
            }
            Err(e) => {
                if let Some(tx) = tx {
                    let _ = tx.send(LaneUpdate {
                        provider: Arc::clone(&spec.id),
                        variant: config.variant.clone(),
                        model: Some(Arc::clone(model_label)),
                        tokens: 0,
                        elapsed_ms: 0.0,
                        ttfb_ms: None,
                        finished: false,
                        error: Some(e.message.clone()),
                        server_ms: None,
                        last_token: None,
                        ratelimit: None,
                        summary: None,
                    });
                }
                summary.retry_attempts +=
                    e.requests.iter().map(RequestOutcome::retries).sum::<u64>();
                summary.failures.push(e);
            }
        }
    }
    if summary.measured_rounds() > 0 {
        summary.measured_wall_ms = Some(measured_start.elapsed().as_secs_f64() * 1000.0);
    }
}

fn wrap_single_outcome(
    outcome: RequestOutcome,
    prompt_id: &str,
    capture_preview: bool,
) -> std::result::Result<RunMetrics, RoundFailure> {
    if let Some(m) = outcome.metrics() {
        let mut metrics = m.clone();
        metrics.response_text = if capture_preview {
            m.response_text
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|text| {
                    crate::util::truncate_utf8_bytes(text, MAX_HTML_PREVIEW_BYTES).to_string()
                })
        } else {
            None
        };
        metrics.total_ms = outcome.elapsed_ms;
        metrics.ttfb_ms = outcome.effective_ttfb_ms().unwrap_or(0.0);
        metrics.requests = vec![outcome];
        Ok(metrics)
    } else {
        let mut failure = outcome.failure().cloned().unwrap_or_else(|| {
            attempt_failure(
                &Error::Protocol("round produced no metrics".into()),
                prompt_id,
                0.0,
                1,
            )
        });
        failure.elapsed_ms = outcome.elapsed_ms;
        failure.requests = vec![outcome];
        Err(failure)
    }
}

fn record_open_loop_result(
    res: std::result::Result<
        (usize, std::result::Result<RunMetrics, RoundFailure>),
        tokio::task::JoinError,
    >,
    completed: &mut Vec<(usize, std::result::Result<RunMetrics, RoundFailure>)>,
    spec: &ProviderSpec,
    model_label: &Arc<str>,
    config: &BenchConfig,
    tx: Option<&mpsc::Sender<LaneUpdate>>,
) {
    let (idx, outcome) = match res {
        Ok(pair) => pair,
        Err(join_err) => (
            usize::MAX,
            Err(attempt_failure(
                &Error::Stream(format!("request task failed: {join_err}")),
                "",
                0.0,
                1,
            )),
        ),
    };
    if let Some(tx) = tx {
        match &outcome {
            Ok(m) => {
                let _ = tx.send(LaneUpdate {
                    provider: Arc::clone(&spec.id),
                    variant: config.variant.clone(),
                    model: Some(Arc::clone(model_label)),
                    tokens: m.tokens,
                    elapsed_ms: m.total_ms,
                    ttfb_ms: Some(m.ttfb_ms),
                    finished: false,
                    error: None,
                    server_ms: m.server_ms,
                    last_token: None,
                    ratelimit: m.ratelimit_remaining.clone(),
                    summary: None,
                });
            }
            Err(e) => {
                let _ = tx.send(LaneUpdate {
                    provider: Arc::clone(&spec.id),
                    variant: config.variant.clone(),
                    model: Some(Arc::clone(model_label)),
                    tokens: 0,
                    elapsed_ms: e.elapsed_ms,
                    ttfb_ms: None,
                    finished: false,
                    error: Some(e.message.clone()),
                    server_ms: None,
                    last_token: None,
                    ratelimit: None,
                    summary: None,
                });
            }
        }
    }
    completed.push((idx, outcome));
}

#[allow(clippy::too_many_arguments)]
async fn run_open_loop_lane(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    model: &str,
    model_label: &Arc<str>,
    config: &BenchConfig,
    stop: &Arc<std::sync::atomic::AtomicBool>,
    tx: Option<&mpsc::Sender<LaneUpdate>>,
    summary: &mut LaneSummary,
) {
    summary.concurrency = 1;
    run_warmup_rounds(client, spec, model, model_label, config, stop, tx).await;

    let measured_start = tokio::time::Instant::now();
    let deadline = config
        .duration_secs
        .and_then(|secs| measured_start.checked_add(Duration::from_secs(secs)));
    let sem = Arc::new(tokio::sync::Semaphore::new(
        config.effective_max_in_flight(),
    ));
    let mut tasks: tokio::task::JoinSet<(usize, std::result::Result<RunMetrics, RoundFailure>)> =
        tokio::task::JoinSet::new();
    let mut completed: Vec<(usize, std::result::Result<RunMetrics, RoundFailure>)> = Vec::new();
    let mut prng_state = config.sampling.seed.unwrap_or(0x4C4C_4D52_4143_4531_u64);
    let mut next_tick = measured_start;
    let mut dispatch_idx: usize = 0;

    loop {
        if deadline.is_none() && dispatch_idx >= config.runs {
            break;
        }
        if stop.load(std::sync::atomic::Ordering::Relaxed)
            || deadline.is_some_and(|dl| tokio::time::Instant::now() >= dl)
        {
            break;
        }

        if dispatch_idx > 0 {
            let advanced = match config.arrival_mode {
                ArrivalMode::ConstantRps(rps) => {
                    Duration::try_from_secs_f64((dispatch_idx as f64) / rps)
                        .ok()
                        .and_then(|offset| measured_start.checked_add(offset))
                }
                ArrivalMode::PoissonRps(rps) => {
                    let gap = poisson_inter_arrival_secs(&mut prng_state, rps);
                    Duration::try_from_secs_f64(gap)
                        .ok()
                        .and_then(|step| next_tick.checked_add(step))
                }
                ArrivalMode::ClosedLoop => None,
            };
            let Some(scheduled) = advanced else {
                break;
            };
            next_tick = scheduled;
        }

        // Wait until the scheduled arrival tick (bounded by deadline), reaping
        // finished tasks and checking stop/deadline at least every 100 ms.
        let wait_target = deadline.map_or(next_tick, |dl| next_tick.min(dl));
        let mut aborted = false;
        loop {
            while let Some(res) = tasks.try_join_next() {
                record_open_loop_result(res, &mut completed, spec, model_label, config, tx);
            }
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                aborted = true;
                break;
            }
            let now = tokio::time::Instant::now();
            if deadline.is_some_and(|dl| now >= dl) {
                aborted = true;
                break;
            }
            if now >= wait_target {
                break;
            }
            let step = (wait_target - now).min(Duration::from_millis(100));
            if tasks.is_empty() {
                tokio::time::sleep(step).await;
            } else {
                tokio::select! {
                    _ = tokio::time::sleep(step) => {}
                    Some(res) = tasks.join_next() => {
                        record_open_loop_result(res, &mut completed, spec, model_label, config, tx);
                    }
                }
            }
        }
        if aborted {
            break;
        }

        // Acquire an in-flight permit while continuing to reap completed tasks
        // and honouring stop/deadline so saturation never deadlocks or hangs.
        let permit = loop {
            while let Some(res) = tasks.try_join_next() {
                record_open_loop_result(res, &mut completed, spec, model_label, config, tx);
            }
            if stop.load(std::sync::atomic::Ordering::Relaxed)
                || deadline.is_some_and(|dl| tokio::time::Instant::now() >= dl)
            {
                break None;
            }
            if let Ok(p) = Arc::clone(&sem).try_acquire_owned() {
                break Some(p);
            }
            let acq = Arc::clone(&sem).acquire_owned();
            let tick = tokio::time::sleep(Duration::from_millis(100));
            if tasks.is_empty() {
                tokio::select! {
                    res = acq => match res {
                        Ok(p) => break Some(p),
                        Err(_) => break None,
                    },
                    _ = tick => {}
                }
            } else {
                tokio::select! {
                    res = acq => match res {
                        Ok(p) => break Some(p),
                        Err(_) => break None,
                    },
                    Some(res) = tasks.join_next() => {
                        record_open_loop_result(res, &mut completed, spec, model_label, config, tx);
                    }
                    _ = tick => {}
                }
            }
        };
        let Some(permit) = permit else {
            break;
        };
        if stop.load(std::sync::atomic::Ordering::Relaxed)
            || deadline.is_some_and(|dl| tokio::time::Instant::now() >= dl)
        {
            drop(permit);
            break;
        }

        let (prompt_id, prompt) = crate::workload::prompt_for(
            &config.prompt,
            &config.workload,
            config.warmup,
            config.warmup.saturating_add(dispatch_idx),
        );
        let capture_preview = dispatch_idx < MAX_CAPTURED_PREVIEW_RUNS;
        let job = build_request_job(
            client,
            spec,
            model,
            model_label,
            config,
            RoundPrompt {
                id: prompt_id,
                text: prompt,
                probe: false,
                capture_preview,
            },
        );
        let stop_clone = Arc::clone(stop);
        let retries = config.retries;
        let prompt_id_owned = prompt_id.to_string();
        let task_checked = job.tools
            || !job.tool_definitions.is_empty()
            || job.tool.is_some()
            || job.expect.is_some()
            || job.has_rubric;
        let idx = dispatch_idx;
        tasks.spawn(async move {
            let _permit = permit;
            let outcome =
                std::panic::AssertUnwindSafe(request_with_retries(job, retries, &stop_clone, None))
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| RequestOutcome {
                        elapsed_ms: 0.0,
                        attempts: vec![RequestAttempt::Failure(RoundFailure {
                            task_checked,
                            requests: Vec::new(),
                            elapsed_ms: 0.0,
                            class: FailureClass::Stream,
                            attempts: 1,
                            message: "request task panicked".to_string(),
                            prompt_id: prompt_id_owned.clone(),
                        })],
                    });
            (
                idx,
                wrap_single_outcome(outcome, &prompt_id_owned, capture_preview),
            )
        });

        dispatch_idx = dispatch_idx.saturating_add(1);
    }

    while let Some(res) = tasks.join_next().await {
        record_open_loop_result(res, &mut completed, spec, model_label, config, tx);
    }
    if !completed.is_empty() {
        summary.measured_wall_ms = Some(measured_start.elapsed().as_secs_f64() * 1000.0);
    }
    completed.sort_by_key(|(idx, _)| *idx);
    for (_, outcome) in completed {
        match outcome {
            Ok(metrics) => {
                summary.retry_attempts += metrics
                    .requests
                    .iter()
                    .map(RequestOutcome::retries)
                    .sum::<u64>();
                summary.runs.push(metrics);
            }
            Err(failure) => {
                summary.retry_attempts += failure
                    .requests
                    .iter()
                    .map(RequestOutcome::retries)
                    .sum::<u64>();
                summary.failures.push(failure);
            }
        }
    }
}

/// What one round sends: the workload prompt, or a warmup connection probe.
struct RoundPrompt<'a> {
    id: &'a str,
    text: &'a str,
    probe: bool,
    capture_preview: bool,
}

fn build_request_job(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    model: &str,
    model_label: &Arc<str>,
    config: &BenchConfig,
    prompt: RoundPrompt<'_>,
) -> RequestJob {
    let RoundPrompt {
        id: prompt_id,
        text: prompt,
        probe,
        capture_preview,
    } = prompt;
    let item = config.workload.iter().find(|item| item.id == prompt_id);
    let mut sampling = config.sampling.clone();
    if let Some(system) = item.and_then(|item| item.system.clone()) {
        sampling.system = Some(system);
    }
    if probe {
        // A connection probe carries no system prompt, JSON output
        // constraint, reasoning/thinking controls, prompt-cache
        // breakpoints, or tool schemas, so warmup cannot prime the prefix
        // cache or trigger HTTP 400s on minimal "ping" prompts (e.g.
        // `max_tokens > budget_tokens`).
        sampling.system = None;
        sampling.json_output = None;
        sampling.reasoning_effort = None;
        sampling.thinking_budget = None;
        sampling.prompt_cache = None;
    }
    let tool_definitions = if probe {
        Vec::new()
    } else if let Some(item) = item {
        if !item.tools.is_empty() {
            item.tools.clone()
        } else if let Some(tool) = &item.tool {
            vec![tool.clone()]
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    let expect_tool = if probe {
        None
    } else {
        item.and_then(|item| item.expect_tool.clone())
    };
    let has_rubric = !probe
        && item
            .and_then(|item| item.rubric.as_deref())
            .or(config.rubric.as_deref())
            .is_some();
    RequestJob {
        client: client.clone(),
        spec: spec.clone(),
        model: model.to_string(),
        model_label: Arc::clone(model_label),
        prompt: prompt.to_string(),
        prompt_id: prompt_id.to_string(),
        messages: if probe {
            Vec::new()
        } else {
            item.map(|item| item.messages.clone()).unwrap_or_default()
        },
        images: if probe {
            Vec::new()
        } else if let Some(item) = item {
            item.images.clone()
        } else if config.workload.is_empty() {
            config.images.clone()
        } else {
            Vec::new()
        },
        expect: if probe {
            None
        } else {
            item.and_then(|item| item.expect.clone())
        },
        expect_match: item.map(|item| item.expect_match).unwrap_or_default(),
        max_tokens: if probe { 16 } else { config.max_tokens },
        timeout: Duration::from_secs(config.timeout_secs),
        tools: if probe {
            false
        } else {
            config.tools || item.is_some_and(|item| item.tool.is_some() || !item.tools.is_empty())
        },
        tool_task: config.tool_task.clone(),
        tool: if probe {
            None
        } else {
            item.and_then(|item| item.tool.clone())
        },
        tool_definitions,
        expect_tool,
        has_rubric,
        capture_preview: !probe && capture_preview,
        variant_label: config.variant.clone(),
        sampling,
    }
}

async fn run_round(
    client: &reqwest::Client,
    spec: &ProviderSpec,
    model: &str,
    config: &BenchConfig,
    prompt: RoundPrompt<'_>,
    stop: &Arc<std::sync::atomic::AtomicBool>,
    progress: Option<&mpsc::Sender<LaneUpdate>>,
) -> Result<RunMetrics, RoundFailure> {
    let started = Instant::now();
    let prompt_id = prompt.id;
    let model_label: Arc<str> = Arc::from(model);
    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..config.concurrency.max(1) {
        let job = build_request_job(
            client,
            spec,
            model,
            &model_label,
            config,
            RoundPrompt {
                id: prompt.id,
                text: prompt.text,
                probe: prompt.probe,
                capture_preview: prompt.capture_preview,
            },
        );
        let progress = progress.cloned();
        let stop = Arc::clone(stop);
        let retries = config.retries;
        tasks.spawn(async move {
            (
                index,
                request_with_retries(job, retries, &stop, progress.as_ref()).await,
            )
        });
    }

    let mut requests = Vec::new();
    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok(outcome) => requests.push(outcome),
            Err(join_err) => {
                requests.push((
                    usize::MAX,
                    RequestOutcome {
                        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                        attempts: vec![RequestAttempt::Failure(attempt_failure(
                            &Error::Stream(format!("request task failed: {join_err}")),
                            prompt_id,
                            started.elapsed().as_secs_f64() * 1000.0,
                            1,
                        ))],
                    },
                ));
            }
        }
    }
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    requests.sort_by_key(|(index, _)| *index);
    let requests: Vec<RequestOutcome> = requests.into_iter().map(|(_, outcome)| outcome).collect();
    let all: Vec<&RunMetrics> = requests
        .iter()
        .filter_map(RequestOutcome::metrics)
        .collect();
    if all.is_empty() {
        let mut failure = requests
            .iter()
            .find_map(RequestOutcome::failure)
            .cloned()
            .unwrap_or_else(|| {
                attempt_failure(
                    &Error::Protocol("round produced no metrics".into()),
                    prompt_id,
                    0.0,
                    1,
                )
            });
        failure.elapsed_ms = elapsed_ms;
        failure.requests = requests;
        Err(failure)
    } else {
        let mut itl_gaps_ms = Vec::new();
        let mut stutters = 0u64;
        for m in &all {
            itl_gaps_ms.extend(m.itl_gaps_ms.iter().copied());
            stutters += m.stutters;
        }
        let chosen_tool = all
            .iter()
            .copied()
            .max_by_key(|m| (m.tool_args.len(), usize::from(m.tool_name.is_some())));
        let mut metrics = RunMetrics {
            requests: Vec::new(),
            total_ms: elapsed_ms,
            ttfb_ms: requests
                .iter()
                .filter_map(RequestOutcome::effective_ttfb_ms)
                .reduce(f64::min)
                .unwrap_or(0.0),
            tokens: all.iter().map(|m| m.tokens).sum(),
            chars: all.iter().map(|m| m.chars).sum(),
            prompt_tokens: all.iter().map(|m| m.prompt_tokens).sum(),
            cache_read_tokens: all.iter().map(|m| m.cache_read_tokens).sum(),
            cache_write_tokens: all.iter().map(|m| m.cache_write_tokens).sum(),
            cache_write_1h_tokens: all.iter().map(|m| m.cache_write_1h_tokens).sum(),
            reasoning_tokens: {
                let reported: Vec<u64> = all.iter().filter_map(|m| m.reasoning_tokens).collect();
                if reported.is_empty() {
                    None
                } else {
                    Some(reported.iter().sum())
                }
            },
            reasoning_billed_separately: all.iter().any(|m| m.reasoning_billed_separately),
            reasoning_uncounted: all.iter().any(|m| m.reasoning_uncounted),
            tool_args: chosen_tool.map(|m| m.tool_args.clone()).unwrap_or_default(),
            tool_name: chosen_tool.and_then(|m| m.tool_name.clone()),
            tool_selected_ok: {
                let flags: Vec<bool> = all.iter().filter_map(|m| m.tool_selected_ok).collect();
                if flags.is_empty() {
                    None
                } else {
                    Some(flags.iter().all(|ok| *ok) && all.len() == requests.len())
                }
            },
            server_ms: all
                .iter()
                .filter_map(|m| m.server_ms)
                .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |a: f64| a.max(v)))),
            server_total_ms: {
                let vals: Vec<f64> = all.iter().filter_map(|m| m.server_total_ms).collect();
                if vals.is_empty() {
                    None
                } else {
                    Some(crate::stats::Sample::from_values(vals).median())
                }
            },
            request_id: all.iter().filter_map(|m| m.request_id.clone()).next(),
            ratelimit_remaining: all
                .iter()
                .filter_map(|m| m.ratelimit_remaining.clone())
                .next(),
            itl_gaps_ms,
            stutters,
            visible_tokens: all.iter().map(|m| m.visible_tokens).sum(),
            prompt_id: prompt_id.to_string(),
            task_ok: {
                let flags: Vec<bool> = all.iter().filter_map(|m| m.task_ok).collect();
                if flags.is_empty() {
                    None
                } else {
                    Some(flags.iter().all(|ok| *ok) && all.len() == requests.len())
                }
            },
            judge_pass: None,
            judge_score: None,
            judge_reason: None,
            response_text: if prompt.capture_preview {
                all.iter()
                    .find_map(|m| m.response_text.as_deref().filter(|s| !s.trim().is_empty()))
                    .map(|text| {
                        crate::util::truncate_utf8_bytes(text, MAX_HTML_PREVIEW_BYTES).to_string()
                    })
            } else {
                None
            },
        };
        metrics.requests = requests;
        Ok(metrics)
    }
}

fn attempt_failure(error: &Error, prompt_id: &str, elapsed_ms: f64, attempts: u32) -> RoundFailure {
    RoundFailure {
        task_checked: false,
        requests: Vec::new(),
        elapsed_ms,
        class: FailureClass::of(error),
        attempts,
        message: crate::util::truncate(&error.to_string(), 300),
        prompt_id: prompt_id.to_string(),
    }
}

async fn request_with_retries(
    job: RequestJob,
    retries: usize,
    stop: &std::sync::atomic::AtomicBool,
    progress: Option<&mpsc::Sender<LaneUpdate>>,
) -> RequestOutcome {
    let started = Instant::now();
    let mut attempts = Vec::new();
    loop {
        let attempt_start = Instant::now();
        let result = std::panic::AssertUnwindSafe(single_request(job.clone(), progress))
            .catch_unwind()
            .await
            .unwrap_or_else(|_| Err(Error::Stream("request task panicked".into())));
        match result {
            Ok(metrics) => {
                attempts.push(RequestAttempt::Success(metrics));
                break;
            }
            Err(error) => {
                let retry = attempts.len() < retries
                    && error.is_retryable()
                    && !stop.load(std::sync::atomic::Ordering::Relaxed);
                let mut failure = attempt_failure(
                    &error,
                    &job.prompt_id,
                    attempt_start.elapsed().as_secs_f64() * 1000.0,
                    (attempts.len() + 1) as u32,
                );
                failure.task_checked = job.tools
                    || !job.tool_definitions.is_empty()
                    || job.tool.is_some()
                    || job.expect.is_some()
                    || job.has_rubric;
                attempts.push(RequestAttempt::Failure(failure));
                if !retry {
                    break;
                }
                if let Some(tx) = progress {
                    let _ = tx.send(LaneUpdate {
                        provider: Arc::clone(&job.spec.id),
                        variant: job.variant_label.clone(),
                        model: Some(Arc::clone(&job.model_label)),
                        tokens: 0,
                        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                        ttfb_ms: None,
                        finished: false,
                        error: Some(format!(
                            "request failed, retrying ({} left): {error}",
                            retries + 1 - attempts.len()
                        )),
                        server_ms: None,
                        last_token: None,
                        ratelimit: None,
                        summary: None,
                    });
                }
                if !sleep_stoppable(backoff(attempts.len(), error.retry_after()), stop).await {
                    break;
                }
            }
        }
    }
    RequestOutcome {
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        attempts,
    }
}

/// Everything one in-flight request needs, bundled so the request path
/// stays a two-argument function.
#[derive(Clone)]
struct RequestJob {
    client: reqwest::Client,
    spec: ProviderSpec,
    model: String,
    model_label: Arc<str>,
    prompt: String,
    prompt_id: String,
    messages: Vec<crate::workload::WorkloadMessage>,
    images: Vec<crate::image::ImageAttachment>,
    expect: Option<String>,
    expect_match: crate::workload::ExpectMatch,
    max_tokens: u64,
    timeout: Duration,
    tools: bool,
    tool_task: String,
    tool: Option<crate::tools::ToolDefinition>,
    tool_definitions: Vec<crate::tools::ToolDefinition>,
    expect_tool: Option<String>,
    has_rubric: bool,
    capture_preview: bool,
    variant_label: Option<Arc<str>>,
    sampling: crate::provider::Sampling,
}

/// Streams one completion, measuring TTFB, token gaps and usage.
async fn single_request(
    job: RequestJob,
    progress: Option<&mpsc::Sender<LaneUpdate>>,
) -> crate::error::Result<RunMetrics> {
    let req = CompletionRequest {
        model: &job.model,
        prompt: &job.prompt,
        max_tokens: job.max_tokens,
        tools: job.tools,
        tool_task: Some(&job.tool_task),
        sampling: job.sampling.clone(),
        messages: &job.messages,
        images: &job.images,
        tool: job.tool.as_ref(),
        tool_definitions: &job.tool_definitions,
    };
    let start = Instant::now();
    let deadline = tokio::time::Instant::now() + job.timeout;
    let stream = tokio::time::timeout_at(deadline, stream_completion(&job.client, &job.spec, &req))
        .await
        .map_err(|_| {
            Error::Stream(format!(
                "{} ({}): request timed out after {:?}",
                job.spec.id, job.model, job.timeout
            ))
        })??;
    let server_timing = stream.server_timing();
    consume_stream(stream, server_timing, start, deadline, &job, progress).await
}

/// Consumes a decoded [`StreamEvent`] stream until completion or deadline,
/// tracking TTFT, deduplicated inter-token latency (for both `token` and
/// `tool_args`), usage, and task validation.
async fn consume_stream<S>(
    mut stream: S,
    server_timing: ServerTiming,
    start: Instant,
    deadline: tokio::time::Instant,
    job: &RequestJob,
    progress: Option<&mpsc::Sender<LaneUpdate>>,
) -> crate::error::Result<RunMetrics>
where
    S: Stream<Item = crate::error::Result<StreamEvent>> + Unpin,
{
    let mut ttfb: Option<Duration> = None;
    let mut tokens = 0u64;
    let mut chars = 0u64;
    let mut answer = String::new();
    let mut usage: Option<u64> = None;
    let mut prompt_tokens: Option<u64> = None;
    let mut cache_read_tokens = 0u64;
    let mut cache_write_tokens = 0u64;
    let mut cache_write_1h_tokens = 0u64;
    let mut reasoning_tokens: Option<u64> = None;
    let mut reasoning_billed_separately = false;
    let mut saw_reasoning = false;
    let mut server_total_ms: Option<f64> = None;
    let mut tool_name: Option<String> = None;
    let mut tool_name_seen_at: Option<Instant> = None;
    let mut tool_args = String::new();
    let mut last_token_at: Option<Instant> = None;
    let mut itl_gaps_ms: Vec<f64> = Vec::new();
    let mut stutters = 0u64;
    let mut arg_fragments: u64 = 0;

    let sleep = tokio::time::sleep_until(deadline);
    tokio::pin!(sleep);
    loop {
        let next = tokio::select! {
            biased;
            _ = &mut sleep => {
                return Err(Error::Stream(format!(
                    "{} ({}): request timed out after {:?} ({} tokens received)",
                    job.spec.id,
                    job.model,
                    job.timeout,
                    tokens,
                )));
            }
            item = stream.next() => item,
        };
        let Some(event) = next else { break };
        let event: StreamEvent = event?;
        let now = Instant::now();
        if tool_name.is_none() {
            if let Some(raw_name) = &event.tool_name {
                let cleaned = crate::util::sanitize_control_chars(raw_name);
                let trimmed = cleaned.trim();
                let bounded =
                    crate::util::truncate_utf8_bytes(trimmed, crate::tools::MAX_TOOL_NAME_BYTES);
                if !bounded.is_empty() {
                    tool_name = Some(bounded.to_string());
                    tool_name_seen_at.get_or_insert(now);
                }
            }
        }
        let has_output = event.token.is_some() || event.tool_args.is_some();
        if has_output {
            if ttfb.is_none() {
                ttfb = Some(now.duration_since(start));
            } else if let Some(prev) = last_token_at {
                let gap_ms = now.duration_since(prev).as_secs_f64() * 1000.0;
                if itl_gaps_ms.len() < MAX_ITL_GAPS {
                    itl_gaps_ms.push(gap_ms);
                }
                if gap_ms > STUTTER_MS {
                    stutters += 1;
                }
            }
            last_token_at = Some(now);
        }
        if let Some(fragment) = &event.tool_args {
            push_capped(&mut tool_args, fragment, MAX_TOOL_ARGS_BYTES);
            // streamed argument fragments are delivered content: each
            // fragment is roughly one token on OpenAI-style streams, and
            // the characters back the estimate — without this, classic
            // models in `--tools` mode appear to have hidden "reasoning"
            arg_fragments += 1;
            chars += fragment.len() as u64;
        }
        if let Some(t) = &event.token {
            tokens += 1;
            chars += t.len() as u64;
            if job.expect.is_some() || job.has_rubric || job.capture_preview {
                let cap = if job.expect.is_some() {
                    MAX_ANSWER_BYTES
                } else if job.has_rubric {
                    crate::judge::MAX_JUDGE_ANSWER_BYTES
                } else {
                    MAX_HTML_PREVIEW_BYTES
                };
                push_capped(&mut answer, t, cap);
            }
            if let Some(tx) = progress {
                let _ = tx.send(LaneUpdate {
                    provider: Arc::clone(&job.spec.id),
                    variant: job.variant_label.clone(),
                    model: Some(Arc::clone(&job.model_label)),
                    tokens,
                    elapsed_ms: now.duration_since(start).as_secs_f64() * 1000.0,
                    ttfb_ms: ttfb.map(|d| d.as_secs_f64() * 1000.0),
                    finished: false,
                    error: None,
                    server_ms: None,
                    last_token: Some(t.clone()),
                    ratelimit: None,
                    summary: None,
                });
            }
        }
        if let Some(n) = event.completion_tokens {
            usage = Some(n);
        }
        // A usage-only event must not start the TTFB clock. Input tokens
        // often arrive in `message_start`, before any visible text. Cache
        // counts update independently so a later output-only usage event
        // does not wipe a cache hit reported at the start.
        if let Some(n) = event.prompt_tokens.filter(|n| *n > 0) {
            prompt_tokens = Some(n);
        }
        if let Some(n) = event.cache_read_tokens {
            cache_read_tokens = n;
        }
        if let Some(n) = event.cache_write_tokens {
            cache_write_tokens = n;
        }
        if let Some(n) = event.cache_write_1h_tokens {
            cache_write_1h_tokens = n;
        }
        if event.reasoning_seen {
            saw_reasoning = true;
        }
        if let Some(n) = event.reasoning_tokens {
            reasoning_tokens = Some(n);
            reasoning_billed_separately |= event.reasoning_billed_separately;
            if n > 0 {
                saw_reasoning = true;
            }
        }
        if let Some(ms) = event
            .server_total_ms
            .filter(|v| v.is_finite() && (0.0..=86_400_000.0).contains(v))
        {
            server_total_ms = Some(ms);
        }
    }

    let total = start.elapsed();
    if ttfb.is_none() && tool_name.is_some() {
        ttfb = tool_name_seen_at.map(|seen| seen.duration_since(start));
    }
    let ttfb = ttfb.ok_or_else(|| {
        if saw_reasoning {
            Error::Protocol(format!(
                "{}: reasoning budget exhausted before first visible token (increase --max-tokens={})",
                job.spec.id, job.max_tokens
            ))
        } else {
            Error::Protocol(format!("{}: empty response stream", job.spec.id))
        }
    })?;
    // Visible streamed tokens: event count floored by a chars/4 estimate,
    // so coalesced multi-token deltas are not undercounted (#125).
    let visible_tokens = (tokens + arg_fragments).max((chars / 4).max(1));
    if let Some(n) = usage {
        tokens = n;
    } else {
        tokens = visible_tokens;
    }
    let eval = crate::tools::evaluate_task(crate::tools::ToolEval {
        tools: job.tools,
        tool_task: &job.tool_task,
        tool_name: tool_name.as_deref(),
        tool_args: &tool_args,
        tool_definitions: &job.tool_definitions,
        expect_tool: job.expect_tool.as_deref(),
        tool_parameters: job.tool.as_ref().map(|tool| &tool.parameters),
        expect: job.expect.as_deref(),
        mode: job.expect_match,
        answer: &answer,
    });
    let response_text = if job.has_rubric {
        Some(
            crate::util::truncate_utf8_bytes(&answer, crate::judge::MAX_JUDGE_ANSWER_BYTES)
                .to_string(),
        )
    } else if job.capture_preview && !answer.trim().is_empty() {
        Some(crate::util::truncate_utf8_bytes(&answer, MAX_HTML_PREVIEW_BYTES).to_string())
    } else {
        None
    };
    Ok(RunMetrics {
        requests: Vec::new(),
        total_ms: total.as_secs_f64() * 1000.0,
        ttfb_ms: ttfb.as_secs_f64() * 1000.0,
        tokens,
        chars,
        prompt_tokens: prompt_tokens.unwrap_or(0),
        cache_read_tokens,
        cache_write_tokens,
        cache_write_1h_tokens,
        reasoning_tokens,
        reasoning_billed_separately,
        reasoning_uncounted: saw_reasoning && reasoning_tokens.is_none(),
        tool_args,
        tool_name,
        tool_selected_ok: eval.tool_selected_ok,
        server_ms: server_timing.processing_ms,
        server_total_ms,
        request_id: server_timing.request_id,
        ratelimit_remaining: server_timing.ratelimit_remaining,
        itl_gaps_ms,
        stutters,
        visible_tokens,
        prompt_id: job.prompt_id.clone(),
        task_ok: eval.task_ok,
        judge_pass: None,
        judge_score: None,
        judge_reason: None,
        response_text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_after_is_honored_and_capped() {
        assert_eq!(
            backoff(1, Some(Duration::from_secs(2))),
            Duration::from_secs(2)
        );
        assert_eq!(
            backoff(3, Some(Duration::from_secs(120))),
            Duration::from_secs(30)
        );
    }

    #[test]
    fn jitter_stays_inside_the_exponential_ceiling() {
        let first = backoff(1, None);
        assert!(first >= Duration::from_millis(1));
        assert!(first <= Duration::from_millis(200), "{first:?}");
        let later = backoff(4, None);
        assert!(later <= Duration::from_millis(1_600), "{later:?}");
        let capped = backoff(12, None);
        assert!(capped <= Duration::from_millis(8_000), "{capped:?}");
    }

    #[test]
    fn push_capped_respects_utf8_boundaries_and_byte_cap() {
        let mut buf = String::from("abc");
        push_capped(&mut buf, "ééé", 6); // 'é' is 2 bytes; remaining is 3 bytes -> fits 1 'é' (2 bytes)
        assert_eq!(buf, "abcé");
        push_capped(&mut buf, "xyz", 5);
        assert_eq!(buf, "abcé");
    }

    #[tokio::test]
    async fn spawn_lane_stoppable_always_emits_finished_update_on_early_stop() {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (handle, rx) = spawn_lane_stoppable(
            reqwest::Client::new(),
            ProviderSpec::mock(),
            "mock-1".into(),
            BenchConfig {
                prompt: "hi".into(),
                runs: 3,
                warmup: 0,
                ..BenchConfig::default()
            },
            stop,
        );
        let summary = handle.await.expect("lane task");
        assert!(summary.runs.is_empty());
        let updates: Vec<LaneUpdate> = rx.try_iter().collect();
        assert!(
            updates.iter().any(|u| u.finished && u.summary.is_some()),
            "must emit a final finished:true update with summary: {updates:?}"
        );
        assert!(
            updates
                .iter()
                .filter(|u| !u.finished)
                .all(|u| u.summary.is_none()),
            "non-terminal updates must not carry summary"
        );
    }

    #[tokio::test]
    async fn sleep_stoppable_exits_promptly_when_stopped() {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let started = Instant::now();
        let completed = sleep_stoppable(Duration::from_secs(30), &stop).await;
        assert!(!completed);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn poisson_inter_arrival_52bit_open_interval_is_strictly_positive_and_finite() {
        for raw in [
            0u64,
            1,
            (1u64 << 12) - 1,
            1u64 << 12,
            u64::MAX - 1,
            u64::MAX,
        ] {
            let gap = poisson_inter_arrival_from_raw(raw, 10.0);
            assert!(
                gap.is_finite() && gap > 0.0,
                "raw={raw:#x} produced non-positive/non-finite gap {gap}"
            );
        }
        // Determinism (Common Random Numbers): identical seed yields identical draws.
        let mut s1 = 42u64;
        let mut s2 = 42u64;
        let draws_a: Vec<f64> = (0..128)
            .map(|_| poisson_inter_arrival_secs(&mut s1, 5.0))
            .collect();
        let draws_b: Vec<f64> = (0..128)
            .map(|_| poisson_inter_arrival_secs(&mut s2, 5.0))
            .collect();
        assert_eq!(draws_a, draws_b);
        assert!(draws_a.iter().all(|g| g.is_finite() && *g > 0.0));
    }

    #[tokio::test]
    async fn open_loop_constant_rps_runs_deterministically_and_stamps_wall_ms() {
        let workload = vec![
            crate::workload::WorkloadPrompt::text("p0", "zero"),
            crate::workload::WorkloadPrompt::text("p1", "one"),
            crate::workload::WorkloadPrompt::text("p2", "two"),
        ];
        let (handle, rx) = spawn_lane(
            reqwest::Client::new(),
            ProviderSpec::mock(),
            "mock-1".into(),
            BenchConfig {
                prompt: "hi".into(),
                runs: 4,
                warmup: 1,
                concurrency: 1,
                arrival_mode: ArrivalMode::ConstantRps(200.0),
                max_in_flight: Some(2),
                workload,
                ..BenchConfig::default()
            },
        );
        let summary = handle.await.expect("lane task");
        assert!(summary.successful(), "error: {:?}", summary.error);
        assert_eq!(summary.concurrency, 1);
        assert_eq!(summary.runs.len(), 4);
        assert!(summary.measured_wall_ms.is_some_and(|w| w > 0.0));
        assert!(summary.achieved_rps().is_some_and(|r| r > 0.0));
        assert!(summary.wall_tokens_per_sec().is_some_and(|t| t > 0.0));
        // Deterministic dispatch-index order must match workload cycle starting after warmup.
        let ids: Vec<&str> = summary.runs.iter().map(|r| r.prompt_id.as_str()).collect();
        assert_eq!(ids, vec!["p0", "p1", "p2", "p0"]);
        let updates: Vec<LaneUpdate> = rx.try_iter().collect();
        assert_eq!(
            updates.iter().filter(|u| u.finished).count(),
            1,
            "must emit finished:true exactly once"
        );
        assert!(updates
            .iter()
            .find(|u| u.finished)
            .and_then(|u| u.summary.as_ref())
            .is_some());
        assert!(updates
            .iter()
            .filter(|u| !u.finished)
            .all(|u| u.summary.is_none()));
    }

    #[tokio::test]
    async fn open_loop_poisson_and_duration_ignores_runs_cap() {
        let (handle, rx) = spawn_lane(
            reqwest::Client::new(),
            ProviderSpec::mock(),
            "mock-1".into(),
            BenchConfig {
                prompt: "hi".into(),
                runs: 1,
                warmup: 0,
                duration_secs: Some(1),
                arrival_mode: ArrivalMode::PoissonRps(25.0),
                max_in_flight: Some(4),
                sampling: crate::provider::Sampling {
                    seed: Some(7),
                    ..crate::provider::Sampling::default()
                },
                ..BenchConfig::default()
            },
        );
        let summary = handle.await.expect("lane task");
        assert!(summary.successful(), "error: {:?}", summary.error);
        // Must not cap at runs=1 when duration_secs is set.
        assert!(
            summary.runs.len() > 1,
            "expected >1 requests during 1s duration at 25 RPS, got {}",
            summary.runs.len()
        );
        assert!(summary.measured_wall_ms.is_some_and(|w| w >= 900.0));
        let updates: Vec<LaneUpdate> = rx.try_iter().collect();
        assert_eq!(updates.iter().filter(|u| u.finished).count(), 1);
    }

    #[tokio::test]
    async fn invalid_arrival_config_fails_fast_and_emits_single_finished_update() {
        let (handle, rx) = spawn_lane(
            reqwest::Client::new(),
            ProviderSpec::mock(),
            "mock-1".into(),
            BenchConfig {
                prompt: "hi".into(),
                runs: 3,
                warmup: 0,
                concurrency: 2,
                arrival_mode: ArrivalMode::ConstantRps(5.0),
                ..BenchConfig::default()
            },
        );
        let summary = handle.await.expect("lane task");
        assert!(!summary.successful());
        assert!(summary.error.is_some());
        let updates: Vec<LaneUpdate> = rx.try_iter().collect();
        assert_eq!(updates.len(), 1);
        assert!(updates[0].finished);
        assert!(updates[0].error.is_some());
        assert!(updates[0].summary.is_some());
    }

    #[tokio::test]
    async fn consume_stream_deduplicates_token_plus_tool_args_and_tracks_tool_only_itl() {
        let make_job = || RequestJob {
            client: reqwest::Client::new(),
            spec: ProviderSpec::mock(),
            model: "mock-1".into(),
            model_label: Arc::from("mock-1"),
            prompt: "hi".into(),
            prompt_id: String::new(),
            messages: Vec::new(),
            images: Vec::new(),
            expect: None,
            expect_match: crate::workload::ExpectMatch::Exact,
            max_tokens: 32,
            timeout: Duration::from_secs(5),
            tools: false,
            tool_task: "weather".into(),
            tool: None,
            tool_definitions: Vec::new(),
            expect_tool: None,
            has_rubric: false,
            capture_preview: false,
            variant_label: None,
            sampling: crate::provider::Sampling::default(),
        };

        // 1. Frame carrying BOTH token and tool_args must record 0 ITL gaps on first frame
        //    and 1 gap on second frame (never a synthetic 0.0ms double-count).
        let combined = futures_util::stream::iter(vec![
            Ok(StreamEvent {
                prompt_tokens: Some(10),
                reasoning_seen: true,
                ..StreamEvent::default()
            }),
            Ok(StreamEvent {
                token: Some("hello".into()),
                tool_args: Some("{\"a\":".into()),
                ..StreamEvent::default()
            }),
            Ok(StreamEvent {
                token: Some(" world".into()),
                tool_args: Some("1}".into()),
                ..StreamEvent::default()
            }),
        ]);
        let start = Instant::now();
        let m = consume_stream(
            combined,
            ServerTiming::default(),
            start,
            tokio::time::Instant::now() + Duration::from_secs(5),
            &make_job(),
            None,
        )
        .await
        .expect("combined stream");
        assert_eq!(
            m.itl_gaps_ms.len(),
            1,
            "two output frames must produce exactly 1 ITL gap, got {:?}",
            m.itl_gaps_ms
        );
        assert_eq!(m.tool_args, "{\"a\":1}");

        // 2. Tool-args-only stream: usage/reasoning frame does not start TTFT or ITL,
        //    3 tool_args frames produce 2 ITL gaps.
        let tool_only = futures_util::stream::iter(vec![
            Ok(StreamEvent {
                prompt_tokens: Some(25),
                ..StreamEvent::default()
            }),
            Ok(StreamEvent {
                tool_args: Some("{\"city\":".into()),
                ..StreamEvent::default()
            }),
            Ok(StreamEvent {
                tool_args: Some("\"NYC\"".into()),
                ..StreamEvent::default()
            }),
            Ok(StreamEvent {
                tool_args: Some("}".into()),
                completion_tokens: Some(6),
                ..StreamEvent::default()
            }),
        ]);
        let m_tool = consume_stream(
            tool_only,
            ServerTiming::default(),
            Instant::now(),
            tokio::time::Instant::now() + Duration::from_secs(5),
            &make_job(),
            None,
        )
        .await
        .expect("tool-only stream");
        assert_eq!(m_tool.itl_gaps_ms.len(), 2);
        assert_eq!(m_tool.tool_args, "{\"city\":\"NYC\"}");
        assert_eq!(m_tool.tokens, 6);
    }

    #[tokio::test]
    async fn closed_loop_duration_overrides_runs_without_cli_sentinel() {
        let cfg = BenchConfig {
            prompt: "hello".into(),
            runs: 1,
            warmup: 0,
            max_tokens: 4,
            duration_secs: Some(1),
            ..BenchConfig::default()
        };
        let (handle, _rx) = spawn_lane(
            reqwest::Client::new(),
            ProviderSpec::mock(),
            "mock-fast".into(),
            cfg,
        );
        let summary = handle.await.expect("join lane");
        assert!(summary.successful());
        assert!(
            summary.runs.len() > 1,
            "closed-loop duration_secs should override runs=1, got {} runs",
            summary.runs.len()
        );
        assert!(summary.measured_wall_ms.is_some_and(|w| w >= 900.0));
    }

    #[tokio::test]
    async fn consume_stream_handles_zero_arg_tool_and_preserves_ttft_itl_with_tool_name_start() {
        let time_tool = crate::tools::ToolDefinition {
            name: "get_time".into(),
            description: "UTC clock".into(),
            parameters: serde_json::json!({"type": "object"}),
        };
        let job = RequestJob {
            client: reqwest::Client::new(),
            spec: ProviderSpec::mock(),
            model: "mock-1".into(),
            model_label: Arc::from("mock-1"),
            prompt: "What time is it?".into(),
            prompt_id: "p_time".into(),
            messages: Vec::new(),
            images: Vec::new(),
            expect: None,
            expect_match: crate::workload::ExpectMatch::Exact,
            max_tokens: 32,
            timeout: Duration::from_secs(5),
            tools: true,
            tool_task: "weather".into(),
            tool: None,
            tool_definitions: vec![time_tool],
            expect_tool: Some("get_time".into()),
            has_rubric: true,
            capture_preview: false,
            variant_label: None,
            sampling: crate::provider::Sampling::default(),
        };

        // Zero-arg tool call: emits tool_name only, no token/tool_args -> must succeed!
        let zero_arg_stream = futures_util::stream::iter(vec![
            Ok(StreamEvent {
                tool_name: Some("get_time".into()),
                ..StreamEvent::default()
            }),
            Ok(StreamEvent {
                prompt_tokens: Some(20),
                completion_tokens: Some(4),
                ..StreamEvent::default()
            }),
        ]);
        let m = consume_stream(
            zero_arg_stream,
            ServerTiming::default(),
            Instant::now(),
            tokio::time::Instant::now() + Duration::from_secs(5),
            &job,
            None,
        )
        .await
        .expect("zero-arg tool stream must not fail with empty response stream");
        assert_eq!(m.tool_name.as_deref(), Some("get_time"));
        assert_eq!(m.tool_selected_ok, Some(true));
        assert_eq!(m.task_ok, Some(true));
        assert!(m.itl_gaps_ms.is_empty());

        // tool_name start frame followed by 1 tool_args frame must produce 0 ITL gaps
        // (start frame does not distort TTFT/ITL).
        let named_then_args = futures_util::stream::iter(vec![
            Ok(StreamEvent {
                tool_name: Some("get_time".into()),
                ..StreamEvent::default()
            }),
            Ok(StreamEvent {
                tool_args: Some("{}".into()),
                ..StreamEvent::default()
            }),
        ]);
        let m2 = consume_stream(
            named_then_args,
            ServerTiming::default(),
            Instant::now(),
            tokio::time::Instant::now() + Duration::from_secs(5),
            &job,
            None,
        )
        .await
        .expect("named then args");
        assert!(
            m2.itl_gaps_ms.is_empty(),
            "tool_name start frame must not create synthetic ITL gap: {:?}",
            m2.itl_gaps_ms
        );
        assert_eq!(m2.tool_selected_ok, Some(true));
        assert_eq!(m2.task_ok, Some(true));
    }

    #[tokio::test]
    async fn html_preview_capture_is_bounded_and_disabled_when_flag_is_false() {
        let cfg = BenchConfig {
            prompt: "hello".into(),
            runs: 2,
            warmup: 0,
            max_tokens: 8,
            ..BenchConfig::default()
        };
        let (handle, _rx) = spawn_lane(
            reqwest::Client::new(),
            ProviderSpec::mock(),
            "mock-fast".into(),
            cfg,
        );
        let summary = handle.await.expect("join lane");
        assert_eq!(summary.runs.len(), 2);
        for run in &summary.runs {
            let preview = run
                .response_text
                .as_deref()
                .expect("measured run should capture bounded preview for HTML report");
            assert!(!preview.trim().is_empty());
            assert!(preview.len() <= MAX_HTML_PREVIEW_BYTES);
        }

        let long_chunk = "x".repeat(MAX_HTML_PREVIEW_BYTES + 512);
        let mut job = RequestJob {
            client: reqwest::Client::new(),
            spec: ProviderSpec::mock(),
            model: "mock-1".into(),
            model_label: Arc::from("mock-1"),
            prompt: "hi".into(),
            prompt_id: String::new(),
            messages: Vec::new(),
            images: Vec::new(),
            expect: None,
            expect_match: crate::workload::ExpectMatch::Exact,
            max_tokens: 64,
            timeout: Duration::from_secs(5),
            tools: false,
            tool_task: "weather".into(),
            tool: None,
            tool_definitions: Vec::new(),
            expect_tool: None,
            has_rubric: false,
            capture_preview: true,
            variant_label: None,
            sampling: crate::provider::Sampling::default(),
        };
        let bounded = consume_stream(
            futures_util::stream::iter(vec![Ok(StreamEvent {
                token: Some(long_chunk.clone()),
                ..StreamEvent::default()
            })]),
            ServerTiming::default(),
            Instant::now(),
            tokio::time::Instant::now() + Duration::from_secs(5),
            &job,
            None,
        )
        .await
        .expect("bounded preview");
        assert_eq!(
            bounded.response_text.as_deref().map(str::len),
            Some(MAX_HTML_PREVIEW_BYTES)
        );

        job.capture_preview = false;
        let disabled = consume_stream(
            futures_util::stream::iter(vec![Ok(StreamEvent {
                token: Some(long_chunk),
                ..StreamEvent::default()
            })]),
            ServerTiming::default(),
            Instant::now(),
            tokio::time::Instant::now() + Duration::from_secs(5),
            &job,
            None,
        )
        .await
        .expect("disabled preview");
        assert!(disabled.response_text.is_none());
    }
}
