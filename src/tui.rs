//! Live terminal race view and interactive post-race results explorer.

mod palette;
mod render;
mod results;

use crate::bench::{LaneSummary, LaneUpdate};
use crate::gates::SloPolicy;
use crate::score::Weights;
use palette::Palette;
use ratatui::{
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    Frame,
};
use results::{presets_for, RaceAnalysis, ScatterMode, WeightPreset};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const REDRAW_TICK: Duration = Duration::from_millis(250);
const POST_RACE_IDLE_HOLD: Duration = Duration::from_secs(30);
const MAX_POST_RACE_HOLD: Duration = Duration::from_secs(300);
const SPARK_POINTS: usize = 40;
const PREVIEW_CHARS: usize = 60;

static RESTORE_ARMED: AtomicBool = AtomicBool::new(false);

/// Matches a lane against a (provider, variant, model) key; a `None` model
/// in the key matches any lane of that provider and variant (legacy updates).
fn lane_matches(lane: &Lane, provider: &str, variant: Option<&str>, model: Option<&str>) -> bool {
    *lane.name == *provider
        && lane.variant.as_deref() == variant
        && model.is_none_or(|m| lane.model == m)
}

fn is_quit_key(key: KeyEvent, allow_enter: bool) -> bool {
    if key.kind != KeyEventKind::Press {
        return false;
    }
    matches!(key.code, KeyCode::Char('q') | KeyCode::Esc)
        || (allow_enter && key.code == KeyCode::Enter)
        || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
}

fn is_plain_key(key: KeyEvent, ch: char) -> bool {
    key.kind == KeyEventKind::Press
        && key.code == KeyCode::Char(ch)
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
}

fn next_hold_deadline(now: Instant, abs_deadline: Instant) -> Instant {
    (now + POST_RACE_IDLE_HOLD).min(abs_deadline)
}

fn restore_once() {
    if RESTORE_ARMED.swap(false, Ordering::AcqRel) {
        ratatui::restore();
    }
}

struct TerminalGuard;

impl TerminalGuard {
    fn install() -> Self {
        RESTORE_ARMED.store(true, Ordering::Release);
        TerminalGuard
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_once();
    }
}

/// Averages over every measured round, sent once when a lane finishes.
#[derive(Clone, Copy)]
struct LaneResult {
    tokens: u64,
    total_ms: f64,
    ttfb_ms: f64,
}

/// Flat scalar snapshot extracted once from a terminal [`LaneSummary`] so
/// `Tui::render` never scans `runs`, sorts percentiles, or solves Student-t CIs
/// on redraw ticks.
#[derive(Clone, Copy)]
struct CachedLaneSummary {
    successful: bool,
    mean_tokens: u64,
    mean_total_ms: f64,
    mean_ttfb_ms: f64,
    goodput: f64,
    p95_total_ms: Option<f64>,
    ci95_half_ms: Option<f64>,
    task_pass: Option<(usize, usize)>,
    task_rate: Option<f64>,
    cost_per_pass_usd: Option<f64>,
    cost_per_run_usd: Option<f64>,
    thinking_ms: Option<f64>,
    is_reasoning: bool,
}

impl CachedLaneSummary {
    fn from_summary(s: &LaneSummary) -> Self {
        let successful = s.successful();
        let mean_tokens = if successful {
            let v = s.mean_tokens();
            if v.is_finite() && v >= 0.0 {
                v as u64
            } else {
                0
            }
        } else {
            0
        };
        let mean_total_ms = if successful {
            let v = s.mean_total_ms();
            if v.is_finite() && v >= 0.0 {
                v
            } else {
                0.0
            }
        } else {
            0.0
        };
        let mean_ttfb_ms = if successful {
            let v = s.mean_ttfb_ms();
            if v.is_finite() && v >= 0.0 {
                v
            } else {
                0.0
            }
        } else {
            0.0
        };
        let goodput = if successful {
            let v = s.goodput_tokens_per_sec();
            if v.is_finite() && v >= 0.0 {
                v
            } else {
                0.0
            }
        } else {
            0.0
        };
        let p95_total_ms = successful
            .then(|| s.p95_total_ms())
            .filter(|v| v.is_finite() && *v > 0.0);
        let ci95_half_ms = successful
            .then(|| s.ci95_total_ms())
            .flatten()
            .and_then(|(lo, hi)| {
                let half = (hi - lo) / 2.0;
                (half.is_finite() && half >= 0.0).then_some(half)
            });
        let task_pass = successful.then(|| s.task_pass()).flatten();
        let task_rate = successful
            .then(|| s.task_rate())
            .flatten()
            .filter(|v| v.is_finite() && *v >= 0.0);
        let cost_per_pass_usd = successful
            .then(|| s.cost_per_pass_usd())
            .flatten()
            .filter(|v| v.is_finite() && *v >= 0.0);
        let cost_per_run_usd = successful
            .then(|| s.cost_per_run_usd())
            .flatten()
            .filter(|v| v.is_finite() && *v >= 0.0);
        let thinking_ms = successful
            .then(|| s.thinking_ms_estimate())
            .flatten()
            .filter(|v| v.is_finite() && *v > 0.0);
        Self {
            successful,
            mean_tokens,
            mean_total_ms,
            mean_ttfb_ms,
            goodput,
            p95_total_ms,
            ci95_half_ms,
            task_pass,
            task_rate,
            cost_per_pass_usd,
            cost_per_run_usd,
            thinking_ms,
            is_reasoning: thinking_ms.is_some(),
        }
    }
}

#[derive(Clone)]
struct Lane {
    name: Arc<str>,
    variant: Option<Arc<str>>,
    model: String,
    tokens: u64,
    cost: Option<f64>,
    elapsed_ms: f64,
    ttfb_ms: Option<f64>,
    finished: bool,
    error: Option<String>,
    result: Option<LaneResult>,
    summary: Option<Arc<LaneSummary>>,
    cached: Option<CachedLaneSummary>,
    server_ms: Option<f64>,
    ratelimit: Option<String>,
    preview: String,
    rate_history: Vec<f64>,
    last_tokens: u64,
    last_sample: Instant,
}

fn avg_lane_cost(
    book: Option<&crate::cost::PriceBook>,
    provider: &str,
    model: &str,
) -> Option<f64> {
    crate::cost::validated_token_rates_for(book, provider, model)
        .map(|r| 0.5 * r.input + 0.5 * r.output)
        .filter(|v| v.is_finite() && *v >= 0.0)
}

impl Lane {
    fn new(name: Arc<str>, variant: Option<Arc<str>>, model: String) -> Self {
        let cost = avg_lane_cost(None, name.as_ref(), &model);
        Lane {
            name,
            variant,
            model,
            tokens: 0,
            cost,
            elapsed_ms: 0.0,
            ttfb_ms: None,
            finished: false,
            error: None,
            result: None,
            summary: None,
            cached: None,
            server_ms: None,
            ratelimit: None,
            preview: String::new(),
            rate_history: Vec::new(),
            last_tokens: 0,
            last_sample: Instant::now(),
        }
    }

    /// Authoritative cached summary metrics when the lane completed cleanly.
    fn cached_summary(&self) -> Option<&CachedLaneSummary> {
        self.cached
            .as_ref()
            .filter(|c| self.error.is_none() && c.successful)
    }

    /// Response time to show: the authoritative summary mean, else the final
    /// averages update, else the request in flight.
    fn shown_ms(&self) -> f64 {
        let ms = match self.cached_summary() {
            Some(c) => c.mean_total_ms,
            None => self.result.map_or(self.elapsed_ms, |r| r.total_ms),
        };
        if ms.is_finite() {
            ms.max(0.0)
        } else {
            0.0
        }
    }

    /// Throughput to show: authoritative goodput (`tok/s * success_rate`) once
    /// a [`LaneSummary`] arrives, else live generation throughput.
    fn display_tps(&self) -> f64 {
        if let Some(c) = self.cached.as_ref() {
            if self.error.is_some() || !c.successful {
                return 0.0;
            }
            return c.goodput;
        }
        self.live_tps()
    }

    /// Computes generation throughput in tokens/s from the final averages, or
    /// from the latest progress snapshot while the lane is still racing,
    /// falling back to the most recent finite sampled rate.
    ///
    /// Like the report, the generation window is widened to the
    /// server-reported processing time when that is longer. The engine sends
    /// the median of that time rather than each round's, so a multi-round lane
    /// can still differ slightly from the report.
    fn live_tps(&self) -> f64 {
        let (tokens, elapsed_ms, ttfb_ms) = match self.result {
            Some(r) => (r.tokens, r.total_ms, Some(r.ttfb_ms)),
            None => (self.tokens, self.elapsed_ms, self.ttfb_ms),
        };
        if tokens > 0 && elapsed_ms.is_finite() && elapsed_ms > 0.0 {
            let ttfb = ttfb_ms
                .filter(|t| t.is_finite() && *t >= 0.0)
                .unwrap_or(0.0);
            let server = self
                .server_ms
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(0.0);
            let gen_ms = (elapsed_ms - ttfb).max(server).max(1.0);
            let tps = (tokens as f64) / gen_ms * 1000.0;
            if tps.is_finite() && tps > 0.0 {
                return tps;
            }
        }
        self.rate_history
            .iter()
            .rev()
            .copied()
            .find(|r| r.is_finite() && *r > 0.0)
            .unwrap_or(0.0)
    }
}

#[derive(Clone)]
struct RaceState {
    lanes: Vec<Lane>,
    prompt: String,
    rounds_label: String,
    started: Instant,
    /// Set when the last lane finishes, so later redraws keep the race time.
    duration: Option<Duration>,
    all_done: bool,
    sort_by_leader: bool,
    presets: Vec<WeightPreset>,
    active_preset: usize,
    scatter_mode: ScatterMode,
    slo: Option<SloPolicy>,
}

impl RaceState {
    fn current_preset(&self) -> WeightPreset {
        self.presets
            .get(self.active_preset)
            .copied()
            .unwrap_or(WeightPreset {
                label: "Balanced",
                weights: Weights::default(),
            })
    }

    fn effective_scatter_mode(&self, analysis: &RaceAnalysis) -> ScatterMode {
        if self.scatter_mode == ScatterMode::Value && analysis.has_value_scatter() {
            ScatterMode::Value
        } else {
            ScatterMode::Speed
        }
    }

    /// Lane indices, best first: finished SLO-compliant healthy lanes, then
    /// SLO-breaching or streaming lanes, ordered by goodput / live throughput.
    fn leader_order(&self, slo_breached: &[bool]) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.lanes.len()).collect();
        order.sort_by(|&a, &b| {
            let (la, lb) = (&self.lanes[a], &self.lanes[b]);
            let tier = |idx: usize, l: &Lane| -> u8 {
                if l.finished && l.error.is_some() {
                    3
                } else if l.finished && slo_breached.get(idx).copied().unwrap_or(false) {
                    2
                } else if l.finished && l.error.is_none() {
                    0
                } else {
                    1
                }
            };
            tier(a, la)
                .cmp(&tier(b, lb))
                .then_with(|| lb.display_tps().total_cmp(&la.display_tps()))
                .then_with(|| a.cmp(&b))
        });
        order
    }

    /// Lane name for charts: the provider, plus whatever tells it apart from others.
    fn label(&self, lane: &Lane) -> String {
        let same = |l: &&Lane| l.name == lane.name && l.variant == lane.variant;
        let mut label = crate::util::sanitize_control_chars(&lane.name);
        if let Some(variant) = lane.variant.as_deref() {
            label = format!("{label}[{}]", crate::util::sanitize_control_chars(variant));
        }
        if self.lanes.iter().filter(same).count() > 1 {
            label = format!(
                "{label}/{}",
                crate::util::sanitize_control_chars(&lane.model)
            );
        }
        label
    }

    fn all_labels(&self) -> Vec<String> {
        self.lanes.iter().map(|l| self.label(l)).collect()
    }
}

/// Terminal user interface driving the live race and post-race results screen.
pub struct Tui {
    state: RaceState,
    analysis: RaceAnalysis,
    palette: Palette,
}

impl Tui {
    /// Creates a TUI for the given lanes and round count.
    pub fn new(
        lanes: Vec<(Arc<str>, Option<Arc<str>>, String)>,
        prompt: String,
        runs: usize,
    ) -> Self {
        Self::with_rounds_label(lanes, prompt, format!("{runs} rounds"))
    }

    /// Creates a TUI for a time-bounded run (`--duration`): the header
    /// shows the bound instead of a misleading sentinel round count.
    pub fn with_rounds_label(
        lanes: Vec<(Arc<str>, Option<Arc<str>>, String)>,
        prompt: String,
        rounds_label: String,
    ) -> Self {
        let state = RaceState {
            lanes: lanes
                .into_iter()
                .map(|(name, variant, model)| Lane::new(name, variant, model))
                .collect(),
            prompt: crate::util::sanitize_control_chars(&prompt),
            rounds_label: crate::util::sanitize_control_chars(&rounds_label),
            started: Instant::now(),
            duration: None,
            all_done: false,
            sort_by_leader: false,
            presets: presets_for(Weights::default()),
            active_preset: 0,
            scatter_mode: ScatterMode::Speed,
            slo: None,
        };
        let mut tui = Tui {
            state,
            analysis: RaceAnalysis::default(),
            palette: Palette::detect(),
        };
        tui.recompute_analysis();
        tui
    }

    /// Recomputes each lane's displayed per-million-token average cost using a
    /// scoped [`crate::cost::PriceBook`] instead of process-global overrides.
    #[must_use]
    pub fn with_price_book(mut self, book: Option<&crate::cost::PriceBook>) -> Self {
        for lane in &mut self.state.lanes {
            lane.cost = avg_lane_cost(book, lane.name.as_ref(), &lane.model);
        }
        self.recompute_analysis();
        self
    }

    /// Sets the initial composite podium [`Weights`] (from `--weights`).
    ///
    /// Valid non-default weights appear as a `"Custom"` preset at index 0 so
    /// pressing `w` cycles cleanly through built-in presets and back. Invalid
    /// or non-finite weights fall back to [`Weights::default`].
    #[must_use]
    pub fn with_weights(mut self, weights: Weights) -> Self {
        self.state.presets = presets_for(weights);
        self.state.active_preset = 0;
        self.recompute_analysis();
        self
    }

    /// Configures an optional [`SloPolicy`] evaluated on finished lanes so the
    /// live and post-race TUI flags SLO breaches inline.
    #[must_use]
    pub fn with_slo(mut self, slo: Option<SloPolicy>) -> Self {
        self.state.slo = slo;
        self.recompute_analysis();
        self
    }

    /// Toggles live lane display order between registration order and
    /// leader-first order (completed healthy lanes and fastest throughput
    /// first) without mutating underlying lane state.
    pub fn toggle_sort(&mut self) {
        self.state.sort_by_leader = !self.state.sort_by_leader;
    }

    /// Returns `true` when lanes are currently displayed in leader-first order.
    #[must_use]
    pub fn is_sorted_by_leader(&self) -> bool {
        self.state.sort_by_leader
    }

    /// Advances the composite podium weighting preset (`Balanced`, `Speed`,
    /// `Low TTFT`, `Value`, plus `Custom` when configured via
    /// [`Self::with_weights`]) and recomputes cached post-race scores.
    pub fn cycle_weights(&mut self) {
        if !self.state.presets.is_empty() {
            self.state.active_preset = (self.state.active_preset + 1) % self.state.presets.len();
            self.recompute_analysis();
        }
    }

    /// Label of the active composite podium weighting preset.
    #[must_use]
    pub fn active_weight_label(&self) -> &'static str {
        self.state.current_preset().label
    }

    /// Toggles the scatter plot between `TTFT vs Goodput` and `$/pass vs Accuracy`.
    ///
    /// Returns `true` when the active view changed. Switching to `$/pass` is
    /// only permitted once at least two finished lanes have both pricing and
    /// task pass data, so the chart is never blanked on unpriced/ungraded runs.
    pub fn toggle_scatter_mode(&mut self) -> bool {
        match self.state.effective_scatter_mode(&self.analysis) {
            ScatterMode::Speed if self.analysis.has_value_scatter() => {
                self.state.scatter_mode = ScatterMode::Value;
                true
            }
            ScatterMode::Value => {
                self.state.scatter_mode = ScatterMode::Speed;
                true
            }
            ScatterMode::Speed => false,
        }
    }

    /// Label of the currently rendered scatter plot axis mode (`"TTFT"` or `"$/pass"`).
    #[must_use]
    pub fn scatter_mode_label(&self) -> &'static str {
        self.state.effective_scatter_mode(&self.analysis).label()
    }

    /// Progress snapshot for one lane key: `(tokens, finished)`.
    pub fn lane_progress(
        &self,
        provider: &str,
        variant: Option<&str>,
        model: Option<&str>,
    ) -> Option<(u64, bool)> {
        self.state
            .lanes
            .iter()
            .find(|l| lane_matches(l, provider, variant, model))
            .map(|l| (l.tokens, l.finished))
    }

    /// Applies one progress update.
    pub fn update(&mut self, u: LaneUpdate) {
        let mut need_recompute = false;
        if let Some(lane) = self
            .state
            .lanes
            .iter_mut()
            .find(|l| lane_matches(l, &u.provider, u.variant.as_deref(), u.model.as_deref()))
        {
            if u.finished {
                lane.finished = true;
                need_recompute = true;
                let clean_server = u.server_ms.filter(|v| v.is_finite() && *v >= 0.0);
                lane.server_ms = clean_server.or(lane.server_ms);
                lane.ratelimit = u
                    .ratelimit
                    .as_deref()
                    .map(crate::util::sanitize_control_chars)
                    .or_else(|| lane.ratelimit.clone());
                if let Some(summary) = u.summary {
                    lane.cached = Some(CachedLaneSummary::from_summary(&summary));
                    lane.summary = Some(summary);
                }
                let failed_from_summary = lane
                    .summary
                    .as_ref()
                    .filter(|s| !s.successful())
                    .map(|s| s.error.as_deref().unwrap_or("lane failed").to_string());
                if let Some(e) = u.error.or(failed_from_summary) {
                    lane.error = Some(crate::util::sanitize_control_chars(&e));
                    lane.result = None;
                } else {
                    // A completed lane clears transient round errors seen
                    // earlier in the race (the lane ultimately succeeded).
                    lane.error = None;
                    if u.elapsed_ms.is_finite() && u.elapsed_ms > 0.0 {
                        // The engine's last update carries averages of every
                        // round; the streaming fields still hold the last one.
                        lane.result = Some(LaneResult {
                            tokens: u.tokens,
                            total_ms: u.elapsed_ms,
                            ttfb_ms: u
                                .ttfb_ms
                                .filter(|t| t.is_finite() && *t >= 0.0)
                                .unwrap_or(0.0),
                        });
                    }
                }
            } else {
                // Transient state (streaming or retrying): show and clear
                // round errors as they come.
                lane.error = u.error.as_deref().map(crate::util::sanitize_control_chars);
                if u.tokens < lane.tokens {
                    lane.preview.clear(); // a new round started
                }
                lane.tokens = u.tokens;
                if u.elapsed_ms.is_finite() && u.elapsed_ms >= 0.0 {
                    lane.elapsed_ms = u.elapsed_ms;
                }
                let clean_ttfb = u.ttfb_ms.filter(|t| t.is_finite() && *t >= 0.0);
                lane.ttfb_ms = clean_ttfb.or(lane.ttfb_ms);
                if let Some(tok) = &u.last_token {
                    let clean = crate::util::sanitize_control_chars(tok);
                    lane.preview.push_str(&clean);
                    let chars: Vec<char> = lane.preview.chars().collect();
                    if chars.len() > PREVIEW_CHARS {
                        lane.preview = chars[chars.len() - PREVIEW_CHARS..].iter().collect();
                    }
                }
            }
        }
        let was_done = self.state.all_done;
        self.set_all_done(self.state.lanes.iter().all(|l| l.finished));
        if need_recompute || self.state.all_done != was_done {
            self.recompute_analysis();
        }
    }

    fn set_all_done(&mut self, done: bool) {
        self.state.all_done = done;
        if done {
            self.state
                .duration
                .get_or_insert(self.state.started.elapsed());
        }
    }

    fn recompute_analysis(&mut self) {
        let labels = self.state.all_labels();
        let preset = self.state.current_preset();
        self.analysis = RaceAnalysis::compute(
            &self.state.lanes,
            &labels,
            self.state.all_done,
            preset,
            self.state.slo.as_ref(),
        );
    }

    fn handle_nav_key(&mut self, key: KeyEvent) -> bool {
        if is_plain_key(key, 's') {
            self.toggle_sort();
            return true;
        }
        if is_plain_key(key, 'w')
            && (self.analysis.podium.is_some() || self.analysis.can_cycle_weights)
        {
            self.cycle_weights();
            return true;
        }
        if is_plain_key(key, 'p') {
            return self.toggle_scatter_mode();
        }
        false
    }

    /// Drains all pending updates, returning `(received_any, disconnected)`.
    ///
    /// When all senders drop early (e.g. cancellation or worker panic), any
    /// remaining unfinished lanes are marked finished and `all_done` is set so
    /// the UI never waits indefinitely.
    fn drain_updates(&mut self, updates: &std::sync::mpsc::Receiver<LaneUpdate>) -> (bool, bool) {
        let mut received = false;
        loop {
            match updates.try_recv() {
                Ok(u) => {
                    self.update(u);
                    received = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return (received, false),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let mut changed = false;
                    for lane in &mut self.state.lanes {
                        if !lane.finished {
                            lane.finished = true;
                            changed = true;
                        }
                    }
                    let was_done = self.state.all_done;
                    self.set_all_done(true);
                    if changed || !was_done {
                        self.recompute_analysis();
                    }
                    return (received, true);
                }
            }
        }
    }

    fn sample_rates(&mut self) {
        // Finished lanes keep their trace instead of scrolling it away.
        for lane in self.state.lanes.iter_mut().filter(|l| !l.finished) {
            let elapsed_s = lane.last_sample.elapsed().as_secs_f64();
            if elapsed_s < 0.1 {
                continue;
            }
            let delta = lane.tokens.saturating_sub(lane.last_tokens);
            let rate = delta as f64 / elapsed_s;
            if rate.is_finite() && rate >= 0.0 {
                lane.rate_history.push(rate);
                if lane.rate_history.len() > SPARK_POINTS {
                    lane.rate_history.remove(0);
                }
            }
            lane.last_tokens = lane.tokens;
            lane.last_sample = Instant::now();
        }
    }

    /// Returns `true` once every lane in the TUI has finished.
    #[must_use]
    pub fn is_all_done(&self) -> bool {
        self.state.all_done
    }

    /// Runs the event loop until the user quits or all lanes finish.
    ///
    /// The screen is only redrawn when new updates arrived or a 250 ms tick
    /// elapsed, and terminal state is restored even when rendering fails.
    /// Once all lanes finish, the post-race results view stays interactive for
    /// 30 s of idle time (extended on `s`/`w`/`p` navigation up to a hard 5 min
    /// cap) or until `q`/`Esc`/`Enter`/`Ctrl-C`.
    pub fn run(mut self, updates: std::sync::mpsc::Receiver<LaneUpdate>) -> anyhow::Result<Self> {
        let mut terminal = ratatui::init();
        let _guard = TerminalGuard::install();
        let mut last_draw: Option<Instant> = None;
        loop {
            let (received, disconnected) = self.drain_updates(&updates);

            if received || disconnected || last_draw.is_none_or(|t| t.elapsed() >= REDRAW_TICK) {
                self.sample_rates();
                terminal.draw(|f| self.render(f))?;
                last_draw = Some(Instant::now());
            }

            if event::poll(Duration::from_millis(50))? {
                if let Event::Key(key) = event::read()? {
                    if is_quit_key(key, false) {
                        return Ok(self);
                    }
                    if self.handle_nav_key(key) {
                        terminal.draw(|f| self.render(f))?;
                        last_draw = Some(Instant::now());
                    }
                }
            }
            if self.state.all_done {
                let now = Instant::now();
                let abs_deadline = now + MAX_POST_RACE_HOLD;
                let mut deadline = next_hold_deadline(now, abs_deadline);
                loop {
                    if event::poll(Duration::from_millis(200))? {
                        match event::read()? {
                            Event::Key(key) if is_quit_key(key, true) => return Ok(self),
                            Event::Key(key) if self.handle_nav_key(key) => {
                                deadline = next_hold_deadline(Instant::now(), abs_deadline);
                                terminal.draw(|f| self.render(f))?;
                            }
                            Event::Resize(..) => {
                                terminal.draw(|f| self.render(f))?;
                            }
                            _ => {}
                        }
                    }
                    if Instant::now() > deadline {
                        return Ok(self);
                    }
                }
            }
        }
    }

    /// Renders one frame of the race view.
    ///
    /// Public so embedders and tests can draw against any
    /// [`ratatui`] backend (e.g. `TestBackend`).
    ///
    /// Lanes always come first. Verdict banners, tiles, podium/standings, and
    /// Pareto scatter charts appear as lanes finish on terminals with room.
    pub fn render(&self, f: &mut Frame) {
        render::render_frame(&self.state, &self.analysis, &self.palette, f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::RunMetrics;

    fn sample_update(provider: &str, finished: bool) -> LaneUpdate {
        LaneUpdate {
            provider: Arc::from(provider),
            variant: None,
            model: Some(Arc::from("m1")),
            tokens: 12,
            elapsed_ms: 42.0,
            ttfb_ms: Some(10.0),
            finished,
            error: None,
            server_ms: None,
            last_token: None,
            ratelimit: None,
            summary: None,
        }
    }

    fn summary_lane(
        name: &str,
        ttfb_ms: f64,
        total_ms: f64,
        tokens: u64,
        pass: (usize, usize),
        book: Option<crate::cost::PriceBook>,
    ) -> LaneSummary {
        let (passed, total) = pass;
        LaneSummary {
            name: name.into(),
            model: "m1".into(),
            concurrency: 1,
            price_book: book,
            runs: (0..total)
                .map(|i| RunMetrics {
                    ttfb_ms,
                    total_ms: total_ms + i as f64,
                    tokens,
                    prompt_tokens: 100,
                    task_ok: Some(i < passed),
                    ..RunMetrics::default()
                })
                .collect(),
            ..LaneSummary::default()
        }
    }

    #[test]
    fn disconnected_channel_marks_unfinished_lanes_done() {
        let mut tui = Tui::new(
            vec![
                (Arc::from("a"), None, "m1".into()),
                (Arc::from("b"), None, "m1".into()),
            ],
            "hi".into(),
            1,
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(sample_update("a", true));
        drop(tx);

        let (received, disconnected) = tui.drain_updates(&rx);
        assert!(received);
        assert!(disconnected);
        assert!(tui.state.all_done);
        assert_eq!(tui.lane_progress("a", None, Some("m1")), Some((0, true)));
        assert_eq!(tui.lane_progress("b", None, Some("m1")), Some((0, true)));

        // Disconnected lane under an active SLO must fail closed (marked breached).
        let mut slo_tui = Tui::new(
            vec![(Arc::from("dropped"), None, "m1".into())],
            "hi".into(),
            1,
        )
        .with_slo(Some(SloPolicy {
            max_error_rate: Some(0.05),
            ..Default::default()
        }));
        let (tx2, rx2) = std::sync::mpsc::channel::<LaneUpdate>();
        drop(tx2);
        let (_, disc2) = slo_tui.drain_updates(&rx2);
        assert!(disc2);
        assert_eq!(slo_tui.analysis.slo_breached, vec![true]);
        assert!(slo_tui.analysis.slo_summary.is_some());
    }

    #[test]
    fn update_sanitizes_control_chars_in_tokens_and_errors() {
        let mut tui = Tui::new(vec![(Arc::from("a"), None, "m1".into())], "hi".into(), 1);

        let mut u = sample_update("a", false);
        u.last_token = Some("hi\x1b[31m\nworld\x07\t!".into());
        u.error = Some("bad\x1b]0;title\x07\r\nerr".into());
        tui.update(u);

        let lane = &tui.state.lanes[0];
        assert!(!lane.preview.chars().any(char::is_control));
        assert_eq!(lane.preview, "hi[31m world !");
        assert_eq!(lane.error.as_deref(), Some("bad]0;title  err"));

        let mut fin = sample_update("a", true);
        fin.error = Some("fatal\x1b[2J\x07boom".into());
        tui.update(fin);
        assert_eq!(tui.state.lanes[0].error.as_deref(), Some("fatal[2Jboom"));
    }

    #[test]
    fn quit_and_nav_keys_respect_press_kind_and_deadline_cap() {
        assert!(is_quit_key(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            false
        ));
        assert!(!is_quit_key(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
            false
        ));
        assert!(is_quit_key(
            KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE),
            false
        ));
        assert!(is_quit_key(
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            false
        ));
        assert!(!is_quit_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            false
        ));
        assert!(is_quit_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            true
        ));
        assert!(is_plain_key(
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
            's'
        ));
        assert!(!is_plain_key(
            KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
            's'
        ));
        assert!(is_plain_key(
            KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
            'w'
        ));
        assert!(is_plain_key(
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
            'p'
        ));

        // Key-release events (Windows / Kitty protocol) must never trigger toggles or quit.
        let mut release_s = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE);
        release_s.kind = KeyEventKind::Release;
        assert!(!is_plain_key(release_s, 's'));
        let mut release_q = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE);
        release_q.kind = KeyEventKind::Release;
        assert!(!is_quit_key(release_q, true));

        // Idle extension never exceeds the hard absolute hold cap.
        let t0 = Instant::now();
        let abs = t0 + Duration::from_secs(10);
        assert_eq!(next_hold_deadline(t0, abs), abs);
    }

    #[test]
    fn render_handles_degenerate_and_standard_areas_and_sanitizes_ratelimit() {
        use ratatui::{backend::TestBackend, Terminal};

        let mut tui = Tui::with_rounds_label(
            vec![
                (
                    Arc::from("slow\x1b[31m"),
                    Some(Arc::from("v\x071")),
                    "m\x1b[2J1".into(),
                ),
                (Arc::from("fast"), None, "m2".into()),
            ],
            "prompt\x1b]0;evil\x07\nhi".into(),
            "3\x1b[32m rounds".into(),
        );

        let mut slow_stream = sample_update("slow\x1b[31m", false);
        slow_stream.variant = Some(Arc::from("v\x071"));
        slow_stream.model = Some(Arc::from("m\x1b[2J1"));
        slow_stream.tokens = 10;
        slow_stream.elapsed_ms = 1000.0;
        slow_stream.ttfb_ms = Some(100.0);
        tui.update(slow_stream);

        let mut fast_stream = sample_update("fast", false);
        fast_stream.model = Some(Arc::from("m2"));
        fast_stream.tokens = 200;
        fast_stream.elapsed_ms = 1000.0;
        fast_stream.ttfb_ms = Some(100.0);
        tui.update(fast_stream);

        let mut fast_done = sample_update("fast", true);
        fast_done.model = Some(Arc::from("m2"));
        fast_done.ratelimit = Some("99\x1b[31m/100\x07".into());
        tui.update(fast_done);

        // Verify ratelimit control-char sanitization on ingest
        assert_eq!(tui.state.lanes[1].ratelimit.as_deref(), Some("99[31m/100"));

        // Inject non-finite sparkline entries to verify guard never panics or saturates
        tui.state.lanes[0].rate_history.push(f64::INFINITY);
        tui.state.lanes[0].rate_history.push(f64::NAN);
        tui.state.lanes[0].rate_history.push(-5.0);
        tui.state.lanes[0].rate_history.push(42.5);

        // Render across degenerate (0, 0), tiny (15, 4), and standard (120, 40) areas
        for (w, h) in [(0, 0), (15, 4), (120, 40)] {
            let backend = TestBackend::new(w, h);
            let mut terminal = Terminal::new(backend).expect("create test terminal");
            terminal.draw(|f| tui.render(f)).expect("draw frame");
            let buf = terminal.backend().buffer();
            for cell in buf.content() {
                assert!(
                    !cell.symbol().chars().any(char::is_control),
                    "control char leaked into TUI cell at ({w}x{h}): {:?}",
                    cell.symbol()
                );
            }
        }
    }

    #[test]
    fn toggle_sort_is_lossless_and_orders_leader_first() {
        use ratatui::{backend::TestBackend, Terminal};

        let mut tui = Tui::new(
            vec![
                (Arc::from("alpha"), None, "m1".into()),
                (Arc::from("beta"), None, "m2".into()),
            ],
            "test".into(),
            1,
        );
        let mut slow = sample_update("alpha", false);
        slow.tokens = 10;
        slow.elapsed_ms = 1000.0;
        slow.ttfb_ms = Some(100.0);
        tui.update(slow);

        let mut fast = sample_update("beta", false);
        fast.model = Some(Arc::from("m2"));
        fast.tokens = 500;
        fast.elapsed_ms = 1000.0;
        fast.ttfb_ms = Some(100.0);
        tui.update(fast);
        let mut fast_done = sample_update("beta", true);
        fast_done.model = Some(Arc::from("m2"));
        tui.update(fast_done);

        let render_text = |t: &Tui| {
            let backend = TestBackend::new(120, 40);
            let mut terminal = Terminal::new(backend).expect("create test terminal");
            terminal.draw(|f| t.render(f)).expect("draw frame");
            let buf = terminal.backend().buffer();
            let mut out = String::new();
            for y in 0..buf.area.height {
                for x in 0..buf.area.width {
                    out.push_str(buf[(x, y)].symbol());
                }
                out.push('\n');
            }
            out
        };

        assert!(!tui.is_sorted_by_leader());
        let order_view = render_text(&tui);
        assert!(order_view.contains("sort (order)"), "{order_view}");
        let alpha_pos = order_view.find("ALPHA").expect("ALPHA present");
        let beta_pos = order_view.find("BETA").expect("BETA present");
        assert!(
            alpha_pos < beta_pos,
            "registration order must show ALPHA first"
        );

        tui.toggle_sort();
        assert!(tui.is_sorted_by_leader());
        let leader_view = render_text(&tui);
        assert!(leader_view.contains("sort (leader)"), "{leader_view}");
        let alpha_pos_l = leader_view.find("ALPHA").expect("ALPHA present");
        let beta_pos_l = leader_view.find("BETA").expect("BETA present");
        assert!(
            beta_pos_l < alpha_pos_l,
            "leader sort must show finished faster BETA first"
        );

        // Toggling back restores exact original order without mutating underlying lanes
        tui.toggle_sort();
        assert!(!tui.is_sorted_by_leader());
        assert_eq!(tui.state.lanes[0].name.as_ref(), "alpha");
        assert_eq!(tui.state.lanes[1].name.as_ref(), "beta");
        let restored_view = render_text(&tui);
        assert!(
            restored_view.find("ALPHA").expect("ALPHA") < restored_view.find("BETA").expect("BETA")
        );
    }

    #[test]
    fn with_price_book_updates_lane_cost_without_global_overrides() {
        let mut book = crate::cost::PriceBook::new();
        book.insert(
            "custom/m1",
            crate::cost::TokenRates {
                input: 2.0,
                output: 6.0,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        let tui = Tui::new(
            vec![(Arc::from("custom"), None, "m1".into())],
            "hi".into(),
            1,
        )
        .with_price_book(Some(&book));
        assert_eq!(tui.state.lanes[0].cost, Some(4.0));
    }

    /// The engine's last update is the average of all rounds; the finished view
    /// must not mix it with the last round's tokens and TTFT.
    #[test]
    fn finished_lane_shows_averages_not_the_last_round() {
        use ratatui::{backend::TestBackend, Terminal};

        let mut tui = Tui::new(vec![(Arc::from("a"), None, "m1".into())], "hi".into(), 2);
        let mut last_round = sample_update("a", false);
        last_round.tokens = 900;
        last_round.elapsed_ms = 1000.0;
        last_round.ttfb_ms = Some(100.0);
        tui.update(last_round);
        let mut average = sample_update("a", true);
        average.tokens = 500;
        average.elapsed_ms = 1200.0;
        average.ttfb_ms = Some(200.0);
        tui.update(average);

        assert!((tui.state.lanes[0].live_tps() - 500.0).abs() < 1e-9);
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).expect("create test terminal");
        terminal.draw(|f| tui.render(f)).expect("draw frame");
        let text = terminal.backend().to_string();
        for expected in ["500 tok", "500.0 tok/s", "1200 ms", "200 ms"] {
            assert!(text.contains(expected), "missing {expected}: {text}");
        }
        assert!(!text.contains("900 tok"), "{text}");
    }

    /// Reasoning models can think for seconds and then stream in one burst, so
    /// the report widens the generation window to the server-reported time.
    #[test]
    fn finished_lane_rate_uses_server_time_when_longer_than_the_stream() {
        let rate = |server_ms| {
            let mut tui = Tui::new(vec![(Arc::from("a"), None, "m1".into())], "hi".into(), 1);
            let mut average = sample_update("a", true);
            average.tokens = 500;
            average.elapsed_ms = 2100.0;
            average.ttfb_ms = Some(2000.0);
            average.server_ms = server_ms;
            tui.update(average);
            tui.state.lanes[0].live_tps()
        };
        assert!((rate(Some(2000.0)) - 250.0).abs() < 1e-9);
        assert!((rate(Some(50.0)) - 5000.0).abs() < 1e-9);
        assert!((rate(None) - 5000.0).abs() < 1e-9);
    }

    /// Any lane count, state, palette, post-race summary mode and terminal size
    /// must draw without panicking.
    #[test]
    fn render_survives_every_size_and_lane_mix() {
        use ratatui::{backend::TestBackend, Terminal};

        let mut free_book = crate::cost::PriceBook::new();
        for i in 0..30 {
            free_book.insert(
                format!("p{i}/m1"),
                crate::cost::TokenRates {
                    input: 0.0,
                    output: 0.0,
                    cache_read: None,
                    cache_write: None,
                    cache_write_1h: None,
                },
            );
        }

        let sweep = |count: usize| {
            let lanes = (0..count)
                .map(|i| (Arc::from(format!("p{i}").as_str()), None, "m1".into()))
                .collect();
            let mut tui = Tui::new(lanes, "hi".into(), 2).with_slo(Some(SloPolicy {
                min_task_pass_rate: Some(0.8),
                ..Default::default()
            }));
            for i in 0..count {
                let mut u = sample_update(&format!("p{i}"), i % 3 != 0);
                if i % 4 == 1 {
                    u.error = Some("boom".to_string());
                } else if u.finished {
                    let s = summary_lane(
                        &format!("p{i}"),
                        50.0 + i as f64 * 5.0,
                        250.0 + i as f64 * 10.0,
                        80,
                        (if i % 2 == 0 { 2 } else { 1 }, 2),
                        Some(free_book.clone()),
                    );
                    u.summary = Some(Arc::new(s));
                }
                tui.update(u);
            }
            for scatter_toggle in [false, true] {
                if scatter_toggle {
                    let _ = tui.toggle_scatter_mode();
                }
                for palette in [Palette::STUDIO, Palette::ANSI] {
                    tui.palette = palette;
                    for w in [1, 15, 55, 56, 89, 90, 94, 100, 160, 220] {
                        for h in 1..64 {
                            let mut terminal = Terminal::new(TestBackend::new(w, h))
                                .expect("create test terminal");
                            terminal.draw(|f| tui.render(f)).expect("draw frame");
                        }
                    }
                }
            }
        };
        std::thread::scope(|scope| {
            for count in [0, 1, 4, 9, 30] {
                scope.spawn(move || sweep(count));
            }
        });
    }
}
