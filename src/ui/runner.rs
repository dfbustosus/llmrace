//! Race execution lifecycle, live `LaneUpdate` streaming bridge, instant
//! cancellation, and bounded completed-race storage for `llmrace --ui`.

use llmrace::bench::{LaneSummary, LaneUpdate};
use llmrace::gates::SloPolicy;
use llmrace::provider::Sampling;
use llmrace::race::{Race, RaceOutcome};
use llmrace::score::Weights;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, oneshot, watch};

/// Maximum completed races retained in memory for inspection and card re-export.
const MAX_STORED_RACES: usize = 10;
/// Maximum estimated memory retained across stored race snapshots (32 MiB).
const MAX_STORED_BYTES: usize = 32 * 1024 * 1024;
/// Maximum terminated (cancelled/failed) race records retained for late SSE subscribers.
const MAX_TERMINATED_RACES: usize = 16;
/// Broadcast channel capacity for live SSE frames.
const BROADCAST_CAPACITY: usize = 512;
/// Maximum bytes forwarded per incremental `last_token` delta.
const MAX_SSE_TOKEN_BYTES: usize = 1024;
/// Maximum live streaming preview bytes accumulated per lane.
const MAX_LIVE_PREVIEW_BYTES: usize = 1024;
/// Maximum per-round response preview bytes returned in the sibling `previews` field.
const MAX_ROUND_PREVIEW_BYTES: usize = 2048;
/// Maximum measured rounds retained per lane in `previews`.
const MAX_PREVIEW_ROUNDS: usize = 50;

/// Live state for one racing lane, updated as `LaneUpdate` ticks arrive.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct LaneLiveState {
    pub(crate) provider: String,
    pub(crate) model: String,
    pub(crate) tokens: u64,
    pub(crate) elapsed_ms: f64,
    pub(crate) ttfb_ms: Option<f64>,
    pub(crate) server_ms: Option<f64>,
    pub(crate) live_tps: f64,
    pub(crate) rounds_done: usize,
    pub(crate) expected_rounds: usize,
    pub(crate) finished: bool,
    pub(crate) error: Option<String>,
    pub(crate) ratelimit: Option<String>,
    pub(crate) preview: String,
}

impl LaneLiveState {
    fn new(provider: String, model: String, expected_rounds: usize) -> Self {
        Self {
            provider,
            model,
            tokens: 0,
            elapsed_ms: 0.0,
            ttfb_ms: None,
            server_ms: None,
            live_tps: 0.0,
            rounds_done: 0,
            expected_rounds,
            finished: false,
            error: None,
            ratelimit: None,
            preview: String::new(),
        }
    }

    fn apply_update(&mut self, update: &LaneUpdate) {
        // When a new round starts within the same lane, token/elapsed counters reset.
        if !update.finished && self.tokens > 0 && update.tokens < self.tokens {
            self.rounds_done = self.rounds_done.saturating_add(1);
            self.preview.clear();
        }
        self.tokens = update.tokens;
        self.elapsed_ms = if update.elapsed_ms.is_finite() && update.elapsed_ms >= 0.0 {
            update.elapsed_ms
        } else {
            0.0
        };
        if let Some(ttfb) = update.ttfb_ms.filter(|v| v.is_finite() && *v >= 0.0) {
            self.ttfb_ms = Some(ttfb);
        }
        if let Some(srv) = update.server_ms.filter(|v| v.is_finite() && *v >= 0.0) {
            self.server_ms = Some(srv);
        }
        if self.tokens > 0 && self.elapsed_ms > 0.0 {
            let gen_ms = (self.elapsed_ms - self.ttfb_ms.unwrap_or(0.0)).max(1.0);
            let tps = (self.tokens as f64) / gen_ms * 1000.0;
            if tps.is_finite() && tps > 0.0 {
                self.live_tps = tps;
            }
        }
        if let Some(rl) = &update.ratelimit {
            self.ratelimit = Some(llmrace::util::sanitize_control_chars(rl));
        }
        if let Some(tok) = &update.last_token {
            let clean = llmrace::util::sanitize_control_chars(tok);
            let trimmed = truncate_utf8(&clean, MAX_SSE_TOKEN_BYTES);
            self.preview.push_str(trimmed);
            if self.preview.len() > MAX_LIVE_PREVIEW_BYTES {
                let keep_from = self.preview.len() - MAX_LIVE_PREVIEW_BYTES;
                let mut idx = keep_from;
                while idx < self.preview.len() && !self.preview.is_char_boundary(idx) {
                    idx += 1;
                }
                self.preview.drain(..idx);
            }
        }
        // Clear transient retry/warmup errors once a lane recovers or finishes cleanly.
        self.error = update
            .error
            .as_deref()
            .map(llmrace::util::sanitize_control_chars);
        if update.finished {
            self.rounds_done = self.expected_rounds;
            self.finished = true;
        }
    }
}

/// Bounded per-round response preview kept strictly separate from canonical `report` JSON.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RoundPreview {
    pub(crate) round: usize,
    pub(crate) prompt_id: String,
    pub(crate) ttfb_ms: f64,
    pub(crate) total_ms: f64,
    pub(crate) stutters: u64,
    pub(crate) task_ok: Option<bool>,
    pub(crate) tool_name: Option<String>,
    pub(crate) tool_args: Option<String>,
    pub(crate) judge_pass: Option<bool>,
    pub(crate) judge_score: Option<f64>,
    pub(crate) judge_reason: Option<String>,
    pub(crate) text: Option<String>,
}

/// Bounded response previews for one completed lane.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct LanePreviews {
    pub(crate) provider: String,
    pub(crate) model: String,
    pub(crate) rounds: Vec<RoundPreview>,
}

/// Completed race snapshot stored in the bounded ring buffer.
#[derive(Debug)]
pub(crate) struct RaceSnapshot {
    pub(crate) id: String,
    pub(crate) created_unix: u64,
    pub(crate) summaries: Vec<LaneSummary>,
    pub(crate) prompt_label: String,
    pub(crate) actual_runs: usize,
    pub(crate) max_tokens: u64,
    pub(crate) sampling: Sampling,
    /// Parsed canonical `llmrace` JSON report (unmodified from `outcome.json*()`
    /// so downloaded reports validate against `docs/schema.json`).
    report_value: serde_json::Value,
    /// Separate bounded response/judge previews for the Studio diff inspector.
    pub(crate) previews: Vec<LanePreviews>,
    /// SLO breaches evaluated when the race completed (forwarded to SVG cards).
    pub(crate) slo_breaches: Vec<llmrace::gates::SloBreach>,
    /// Optional non-fatal persistence warning if `--record` failed.
    pub(crate) record_warning: Option<String>,
    estimated_bytes: usize,
}

impl RaceSnapshot {
    /// Builds the Studio API envelope `{ id, status, created_unix, report, previews, record_warning? }`.
    pub(crate) fn to_envelope_value(&self) -> serde_json::Value {
        let mut obj = serde_json::json!({
            "id": self.id,
            "status": "complete",
            "created_unix": self.created_unix,
            "report": self.report_value,
            "previews": self.previews,
        });
        if let Some(warn) = &self.record_warning {
            if let Some(map) = obj.as_object_mut() {
                map.insert("record_warning".into(), serde_json::json!(warn));
            }
        }
        obj
    }

    /// Renders an on-demand standalone SVG card using the caller's chosen
    /// `weights`, optional hardware/environment `tag`, and optional
    /// `monthly_requests` volume.
    pub(crate) fn render_svg_card(
        &self,
        weights: &Weights,
        tag: Option<&str>,
        monthly_requests: Option<u64>,
    ) -> String {
        let applied = llmrace::score::applied_weights(&self.summaries, weights);
        let groups = llmrace::score::score_groups(&self.summaries, &applied);
        llmrace::report::svg_card_with_options(
            &self.summaries,
            &self.prompt_label,
            self.actual_runs,
            self.max_tokens,
            &groups,
            &llmrace::report::SvgCardOptions {
                sampling: Some(&self.sampling),
                tag,
                monthly_requests,
                slo_breaches: &self.slo_breaches,
            },
        )
    }
}

/// Live events delivered over SSE to subscribed Studio clients.
#[derive(Debug, Clone)]
pub(crate) enum UiEvent {
    Update(serde_json::Value),
    Phase(String),
    Complete(Arc<RaceSnapshot>),
    Cancelled { id: String },
    Error { id: String, message: String },
}

/// Result of attaching an SSE subscriber to a race id.
pub(crate) enum StreamAttachment {
    Live {
        lanes: Vec<LaneLiveState>,
        phase: String,
        rx: broadcast::Receiver<UiEvent>,
    },
    Completed(Arc<RaceSnapshot>),
    Terminated {
        status: &'static str,
        message: String,
    },
    NotFound,
}

/// Parameters for launching one race via [`RaceRunner`].
pub(crate) struct RaceLaunch {
    pub(crate) id: String,
    pub(crate) race: Race,
    pub(crate) lanes: Vec<(String, String)>,
    pub(crate) expected_rounds: usize,
    pub(crate) prompt_label: String,
    pub(crate) max_tokens: u64,
    pub(crate) sampling: Sampling,
    pub(crate) slo: Option<SloPolicy>,
    pub(crate) has_judge: bool,
    pub(crate) record: bool,
    pub(crate) storage: String,
}

struct ActiveRace {
    id: String,
    phase: String,
    lanes: Vec<LaneLiveState>,
    tx: broadcast::Sender<UiEvent>,
    cancel_tx: Option<oneshot::Sender<()>>,
}

struct TerminatedRace {
    id: String,
    status: &'static str,
    message: String,
}

struct RunnerState {
    active: Option<ActiveRace>,
    completed: VecDeque<Arc<RaceSnapshot>>,
    completed_bytes: usize,
    terminated: VecDeque<TerminatedRace>,
}

/// Coordinates a single active race and bounded history of recent Studio races.
#[derive(Clone)]
pub(crate) struct RaceRunner {
    state: Arc<Mutex<RunnerState>>,
}

impl RaceRunner {
    pub(crate) fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(RunnerState {
                active: None,
                completed: VecDeque::new(),
                completed_bytes: 0,
                terminated: VecDeque::new(),
            })),
        }
    }

    /// Atomically reserves the active race slot and starts execution.
    ///
    /// Returns `Err((409, ...))` if a race is already running, or `Err((400, ...))`
    /// if `Race::spawn()` rejects the configuration.
    pub(crate) fn start(
        &self,
        launch: RaceLaunch,
        mut shutdown_rx: watch::Receiver<bool>,
    ) -> Result<String, (u16, String)> {
        let race_id = launch.id.clone();
        let (tx, _rx) = broadcast::channel::<UiEvent>(BROADCAST_CAPACITY);
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();

        let initial_lanes: Vec<LaneLiveState> = launch
            .lanes
            .iter()
            .map(|(p, m)| LaneLiveState::new(p.clone(), m.clone(), launch.expected_rounds))
            .collect();

        // Atomically reserve the single active-race slot before spawning so two
        // simultaneous POST /api/races requests cannot race past each other.
        {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.active.is_some() {
                return Err((
                    409,
                    "a race is already running — stop it before starting another".into(),
                ));
            }
            guard.active = Some(ActiveRace {
                id: race_id.clone(),
                phase: "running".into(),
                lanes: initial_lanes,
                tx: tx.clone(),
                cancel_tx: Some(cancel_tx),
            });
        }

        // RAII guard ensures any early error or panic releases the slot.
        let mut active_guard = ActiveRaceGuard {
            state: Arc::clone(&self.state),
            id: race_id.clone(),
            tx: tx.clone(),
            finalized: false,
        };

        let mut handle = match launch.race.spawn() {
            Ok(h) => h,
            Err(err) => {
                let msg = llmrace::util::sanitize_control_chars(&err.to_string());
                active_guard.finish_error(msg.clone());
                return Err((400, msg));
            }
        };

        let progress_rx = handle.progress();
        let state_for_progress = Arc::clone(&self.state);
        let id_for_progress = race_id.clone();
        let tx_for_progress = tx.clone();
        let has_judge = launch.has_judge;
        let cancelled_flag = Arc::new(AtomicBool::new(false));
        let cancelled_for_progress = Arc::clone(&cancelled_flag);

        // Drain the blocking std::sync::mpsc channel off the Tokio worker pool.
        let progress_task = tokio::task::spawn_blocking(move || {
            let Some(rx) = progress_rx else {
                return;
            };
            while let Ok(update) = rx.recv() {
                let mut event_payload = None;
                {
                    let mut guard = state_for_progress
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(active) = guard.active.as_mut().filter(|a| a.id == id_for_progress)
                    {
                        if let Some(lane) = find_matching_lane(&mut active.lanes, &update) {
                            lane.apply_update(&update);
                            event_payload = Some(serde_json::json!({
                                "provider": lane.provider,
                                "model": lane.model,
                                "tokens": lane.tokens,
                                "elapsed_ms": lane.elapsed_ms,
                                "ttfb_ms": lane.ttfb_ms,
                                "server_ms": lane.server_ms,
                                "live_tps": lane.live_tps,
                                "rounds_done": lane.rounds_done,
                                "expected_rounds": lane.expected_rounds,
                                "finished": lane.finished,
                                "error": lane.error,
                                "ratelimit": lane.ratelimit,
                                "preview": lane.preview,
                            }));
                        }
                    } else {
                        break;
                    }
                }
                if let Some(val) = event_payload {
                    let _ = tx_for_progress.send(UiEvent::Update(val));
                }
            }
            if has_judge && !cancelled_for_progress.load(Ordering::Acquire) {
                let should_emit = {
                    let mut guard = state_for_progress
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(active) = guard.active.as_mut().filter(|a| a.id == id_for_progress)
                    {
                        active.phase = "judging".into();
                        true
                    } else {
                        false
                    }
                };
                if should_emit {
                    let _ = tx_for_progress.send(UiEvent::Phase("judging".into()));
                }
            }
        });

        let prompt_label = launch.prompt_label;
        let max_tokens = launch.max_tokens;
        let sampling = launch.sampling;
        let slo = launch.slo;
        let record = launch.record;
        let storage = launch.storage;
        let id_for_task = race_id.clone();

        tokio::spawn(async move {
            let mut guard = active_guard;
            let mut finish_fut = Box::pin(handle.finish());

            enum Outcome {
                Finished(Box<llmrace::error::Result<RaceOutcome>>),
                Cancelled,
            }

            let outcome = tokio::select! {
                res = &mut finish_fut => Outcome::Finished(Box::new(res)),
                _ = cancel_rx => Outcome::Cancelled,
                _ = super::wait_shutdown(&mut shutdown_rx) => Outcome::Cancelled,
            };

            if matches!(outcome, Outcome::Cancelled) {
                cancelled_flag.store(true, Ordering::Release);
            }

            // Dropping the boxed future genuinely drops `RaceHandle` before
            // awaiting `progress_task`, immediately aborting all lane tasks
            // and closing the `mpsc` channel on cancel/shutdown.
            drop(finish_fut);
            let _ = progress_task.await;

            match outcome {
                Outcome::Cancelled => {
                    guard.finish_cancelled();
                }
                Outcome::Finished(boxed) => match *boxed {
                    Err(err) => {
                        let msg = llmrace::util::sanitize_control_chars(&err.to_string());
                        guard.finish_error(msg);
                    }
                    Ok(mut race_outcome) => {
                        let now_unix = current_unix_secs();
                        let record_warning = if record {
                            let req_hash = race_outcome.request_sha256.clone();
                            let records: Vec<llmrace::history::HistoryRecord> = race_outcome
                                .summaries
                                .iter()
                                .map(|s| {
                                    let mut rec =
                                        llmrace::history::record_from_summary(s, now_unix);
                                    rec.request_sha256 = Some(req_hash.clone());
                                    rec
                                })
                                .collect();
                            let storage_owned = storage.clone();
                            match tokio::task::spawn_blocking(move || {
                                crate::run::reports::record_history_entries(
                                    &storage_owned,
                                    &records,
                                )
                            })
                            .await
                            {
                                Ok(Ok(_)) => None,
                                Ok(Err(e)) => {
                                    Some(llmrace::util::sanitize_control_chars(&e.to_string()))
                                }
                                Err(e) => {
                                    Some(llmrace::util::sanitize_control_chars(&e.to_string()))
                                }
                            }
                        } else {
                            None
                        };

                        let (slo_breaches, report_json) = match slo.as_ref() {
                            Some(policy) => {
                                let breaches = race_outcome.slo_breaches(policy);
                                let json = race_outcome.json_with_slo(&breaches);
                                (breaches, json)
                            }
                            None => (Vec::new(), race_outcome.json()),
                        };
                        let report_value: serde_json::Value = serde_json::from_str(&report_json)
                            .unwrap_or_else(|_| serde_json::json!({}));
                        let previews = extract_previews(&race_outcome.summaries);
                        let actual_runs = race_outcome.actual_runs();
                        for lane in &mut race_outcome.summaries {
                            for run in &mut lane.runs {
                                run.response_text = None;
                                run.tool_args.clear();
                            }
                        }
                        let estimated_bytes = estimate_snapshot_bytes(
                            &report_json,
                            &previews,
                            &race_outcome.summaries,
                        );
                        let snapshot = Arc::new(RaceSnapshot {
                            id: id_for_task,
                            created_unix: now_unix,
                            summaries: race_outcome.summaries,
                            prompt_label,
                            actual_runs,
                            max_tokens,
                            sampling,
                            report_value,
                            previews,
                            slo_breaches,
                            record_warning,
                            estimated_bytes,
                        });
                        guard.finish_completed(snapshot);
                    }
                },
            }
        });

        Ok(race_id)
    }

    /// Cancels the active race if its id matches `id`.
    pub(crate) fn cancel(&self, id: &str) -> bool {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(active) = guard.active.as_mut().filter(|a| a.id == id) {
            if let Some(tx) = active.cancel_tx.take() {
                return tx.send(()).is_ok();
            }
        }
        false
    }

    /// Subscribes to a race stream atomically under lock so fast completions never hang.
    pub(crate) fn subscribe(&self, id: &str) -> StreamAttachment {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(active) = guard.active.as_ref().filter(|a| a.id == id) {
            return StreamAttachment::Live {
                lanes: active.lanes.clone(),
                phase: active.phase.clone(),
                rx: active.tx.subscribe(),
            };
        }
        if let Some(snap) = guard.completed.iter().find(|s| s.id == id) {
            return StreamAttachment::Completed(Arc::clone(snap));
        }
        if let Some(term) = guard.terminated.iter().find(|t| t.id == id) {
            return StreamAttachment::Terminated {
                status: term.status,
                message: term.message.clone(),
            };
        }
        StreamAttachment::NotFound
    }

    /// Returns a current snapshot of live lanes for `id` (used to resync lagged SSE clients).
    pub(crate) fn current_live_lanes(&self, id: &str) -> Option<(String, Vec<LaneLiveState>)> {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .active
            .as_ref()
            .filter(|a| a.id == id)
            .map(|a| (a.phase.clone(), a.lanes.clone()))
    }

    /// Looks up a completed race snapshot by id.
    pub(crate) fn get_completed(&self, id: &str) -> Option<Arc<RaceSnapshot>> {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.completed.iter().find(|s| s.id == id).cloned()
    }

    /// Looks up a cancelled/failed terminal status by id.
    pub(crate) fn get_terminated(&self, id: &str) -> Option<(&'static str, String)> {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .terminated
            .iter()
            .find(|t| t.id == id)
            .map(|t| (t.status, t.message.clone()))
    }
}

struct ActiveRaceGuard {
    state: Arc<Mutex<RunnerState>>,
    id: String,
    tx: broadcast::Sender<UiEvent>,
    finalized: bool,
}

impl ActiveRaceGuard {
    fn finish_completed(&mut self, snapshot: Arc<RaceSnapshot>) {
        self.finalized = true;
        {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.active.as_ref().is_some_and(|a| a.id == self.id) {
                guard.active = None;
            }
            guard.completed_bytes = guard
                .completed_bytes
                .saturating_add(snapshot.estimated_bytes);
            guard.completed.push_back(Arc::clone(&snapshot));
            while guard.completed.len() > MAX_STORED_RACES
                || (guard.completed_bytes > MAX_STORED_BYTES && guard.completed.len() > 1)
            {
                if let Some(evicted) = guard.completed.pop_front() {
                    guard.completed_bytes = guard
                        .completed_bytes
                        .saturating_sub(evicted.estimated_bytes);
                } else {
                    break;
                }
            }
        }
        let _ = self.tx.send(UiEvent::Complete(snapshot));
    }

    fn finish_cancelled(&mut self) {
        self.finalized = true;
        self.record_terminated("cancelled", "race cancelled".into());
        let _ = self.tx.send(UiEvent::Cancelled {
            id: self.id.clone(),
        });
    }

    fn finish_error(&mut self, message: String) {
        self.finalized = true;
        self.record_terminated("error", message.clone());
        let _ = self.tx.send(UiEvent::Error {
            id: self.id.clone(),
            message,
        });
    }

    fn record_terminated(&self, status: &'static str, message: String) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.active.as_ref().is_some_and(|a| a.id == self.id) {
            guard.active = None;
        }
        guard.terminated.push_back(TerminatedRace {
            id: self.id.clone(),
            status,
            message,
        });
        while guard.terminated.len() > MAX_TERMINATED_RACES {
            guard.terminated.pop_front();
        }
    }
}

impl Drop for ActiveRaceGuard {
    fn drop(&mut self) {
        if !self.finalized {
            self.finish_error("race task terminated unexpectedly".into());
        }
    }
}

fn find_matching_lane<'a>(
    lanes: &'a mut [LaneLiveState],
    update: &LaneUpdate,
) -> Option<&'a mut LaneLiveState> {
    let idx = update
        .model
        .as_deref()
        .and_then(|model| {
            lanes
                .iter()
                .position(|l| l.provider == update.provider.as_ref() && l.model == model)
        })
        .or_else(|| {
            lanes
                .iter()
                .position(|l| l.provider == update.provider.as_ref())
        })?;
    lanes.get_mut(idx)
}

fn extract_previews(summaries: &[LaneSummary]) -> Vec<LanePreviews> {
    summaries
        .iter()
        .map(|lane| {
            let rounds = lane
                .runs
                .iter()
                .take(MAX_PREVIEW_ROUNDS)
                .enumerate()
                .map(|(idx, r)| RoundPreview {
                    round: idx + 1,
                    prompt_id: r.prompt_id.clone(),
                    ttfb_ms: r.ttfb_ms,
                    total_ms: r.total_ms,
                    stutters: r.stutters,
                    task_ok: r.task_ok,
                    tool_name: r.tool_name.clone(),
                    tool_args: (!r.tool_args.trim().is_empty())
                        .then(|| truncate_utf8(&r.tool_args, MAX_ROUND_PREVIEW_BYTES).to_string()),
                    judge_pass: r.judge_pass,
                    judge_score: r.judge_score,
                    judge_reason: r
                        .judge_reason
                        .as_deref()
                        .map(|s| truncate_utf8(s, 512).to_string()),
                    text: r
                        .response_text
                        .as_deref()
                        .map(|s| truncate_utf8(s, MAX_ROUND_PREVIEW_BYTES).to_string()),
                })
                .collect();
            LanePreviews {
                provider: lane.name.clone(),
                model: lane.model.clone(),
                rounds,
            }
        })
        .collect()
}

fn estimate_snapshot_bytes(
    report_json: &str,
    previews: &[LanePreviews],
    summaries: &[LaneSummary],
) -> usize {
    let preview_bytes: usize = previews
        .iter()
        .flat_map(|p| p.rounds.iter())
        .map(|r| {
            r.prompt_id.len()
                + r.text.as_ref().map_or(0, String::len)
                + r.tool_args.as_ref().map_or(0, String::len)
                + r.judge_reason.as_ref().map_or(0, String::len)
                + 96
        })
        .sum();
    let summary_bytes: usize = summaries
        .iter()
        .map(|s| {
            let runs_bytes: usize = s
                .runs
                .iter()
                .map(|r| {
                    256 + r.itl_gaps_ms.len().saturating_mul(8)
                        + r.requests.len().saturating_mul(256)
                })
                .sum();
            512 + runs_bytes
        })
        .sum();
    report_json
        .len()
        .saturating_mul(2)
        .saturating_add(preview_bytes)
        .saturating_add(summary_bytes)
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn current_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
