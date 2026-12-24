//! Live terminal race view.

use crate::bench::LaneUpdate;
use crate::provider;
use ratatui::{
    buffer::Buffer,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers},
    layout::{Constraint, Layout, Margin, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Widget},
    Frame,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const REDRAW_TICK: Duration = Duration::from_millis(250);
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
    matches!(key.code, KeyCode::Char('q') | KeyCode::Esc)
        || (allow_enter && key.code == KeyCode::Enter)
        || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
}

fn is_sort_key(key: KeyEvent) -> bool {
    key.code == KeyCode::Char('s') && !key.modifiers.contains(KeyModifiers::CONTROL)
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
            server_ms: None,
            ratelimit: None,
            preview: String::new(),
            rate_history: Vec::new(),
            last_tokens: 0,
            last_sample: Instant::now(),
        }
    }

    /// Response time to show: the average once finished, else the request in flight.
    fn shown_ms(&self) -> f64 {
        let ms = self.result.map_or(self.elapsed_ms, |r| r.total_ms);
        if ms.is_finite() {
            ms.max(0.0)
        } else {
            0.0
        }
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
            let gen_ms = (elapsed_ms - ttfb)
                .max(self.server_ms.unwrap_or(0.0))
                .max(1.0);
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
}

/// Terminal user interface driving the live race.
pub struct Tui {
    state: RaceState,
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
        Tui {
            palette: Palette::detect(),
            state: RaceState {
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
            },
        }
    }

    /// Recomputes each lane's displayed per-million-token average cost using a
    /// scoped [`crate::cost::PriceBook`] instead of process-global overrides.
    #[must_use]
    pub fn with_price_book(mut self, book: Option<&crate::cost::PriceBook>) -> Self {
        for lane in &mut self.state.lanes {
            lane.cost = avg_lane_cost(book, lane.name.as_ref(), &lane.model);
        }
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
        if let Some(lane) = self
            .state
            .lanes
            .iter_mut()
            .find(|l| lane_matches(l, &u.provider, u.variant.as_deref(), u.model.as_deref()))
        {
            if u.finished {
                lane.finished = true;
                lane.server_ms = u.server_ms.or(lane.server_ms);
                lane.ratelimit = u
                    .ratelimit
                    .as_deref()
                    .map(crate::util::sanitize_control_chars)
                    .or_else(|| lane.ratelimit.clone());
                if let Some(e) = u.error {
                    lane.error = Some(crate::util::sanitize_control_chars(&e));
                } else {
                    // A completed lane clears transient round errors seen
                    // earlier in the race (the lane ultimately succeeded).
                    lane.error = None;
                    if u.elapsed_ms > 0.0 {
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
                lane.elapsed_ms = u.elapsed_ms;
                lane.ttfb_ms = u.ttfb_ms.or(lane.ttfb_ms);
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
        self.set_all_done(self.state.lanes.iter().all(|l| l.finished));
    }

    fn set_all_done(&mut self, done: bool) {
        self.state.all_done = done;
        if done {
            self.state
                .duration
                .get_or_insert(self.state.started.elapsed());
        }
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
                    for lane in &mut self.state.lanes {
                        if !lane.finished {
                            lane.finished = true;
                        }
                    }
                    self.set_all_done(true);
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
                    if is_sort_key(key) {
                        self.toggle_sort();
                        terminal.draw(|f| self.render(f))?;
                        last_draw = Some(Instant::now());
                    }
                }
            }
            if self.state.all_done {
                let deadline = Instant::now() + Duration::from_secs(30);
                loop {
                    if event::poll(Duration::from_millis(200))? {
                        match event::read()? {
                            Event::Key(key) if is_quit_key(key, true) => return Ok(self),
                            Event::Key(key) if is_sort_key(key) => {
                                self.toggle_sort();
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

    /// Lane indices, best first: finished healthy lanes, then by throughput.
    fn leader_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.state.lanes.len()).collect();
        order.sort_by(|&a, &b| {
            let (la, lb) = (&self.state.lanes[a], &self.state.lanes[b]);
            let done_ok = |l: &Lane| l.finished && l.error.is_none();
            done_ok(lb)
                .cmp(&done_ok(la))
                .then_with(|| lb.live_tps().total_cmp(&la.live_tps()))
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
        if self.state.lanes.iter().filter(same).count() > 1 {
            label = format!(
                "{label}/{}",
                crate::util::sanitize_control_chars(&lane.model)
            );
        }
        label
    }

    /// Renders one frame of the race view.
    ///
    /// Public so embedders and tests can draw against any
    /// [`ratatui`] backend (e.g. `TestBackend`).
    ///
    /// Lanes always come first. Tiles and charts appear as lanes finish, on
    /// terminals with room for them.
    pub fn render(&self, f: &mut Frame) {
        let area = f.area();
        if area.is_empty() {
            return;
        }
        let p = &self.palette;
        let buf = f.buffer_mut();
        buf.set_style(area, Style::new().bg(p.bg).fg(p.ink_2));

        let header_height = if area.height >= 20 { 3 } else { 1 };
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(header_height),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(area);
        self.header(header, buf);
        self.footer(footer, buf);

        // Roomy lanes have a blank row between them; the tightest lose their bar.
        let count = self.state.lanes.len() as u16;
        let stride = [4, 3, 2]
            .into_iter()
            .find(|rows| count.saturating_mul(*rows).saturating_add(2) <= body.height)
            .unwrap_or(2);
        let wanted = count.saturating_mul(stride).saturating_add(2);
        let [lanes, rest] = Layout::vertical([
            Constraint::Length(wanted.min(body.height)),
            Constraint::Fill(1),
        ])
        .areas(body);
        self.lanes(lanes, stride, buf);

        if rest.width < 90 || rest.height < 10 {
            return;
        }
        let tiles_height = if rest.height >= 16 { 4 } else { 0 };
        let [tiles, charts] =
            Layout::vertical([Constraint::Length(tiles_height), Constraint::Fill(1)]).areas(rest);
        if tiles_height > 0 {
            self.tiles(tiles, buf);
        }
        let [standings, scatter] =
            Layout::horizontal([Constraint::Percentage(45), Constraint::Fill(1)])
                .spacing(1)
                .areas(charts);
        self.standings(standings, buf);
        self.scatter(scatter, buf);
    }

    fn header(&self, area: Rect, buf: &mut Buffer) {
        let p = &self.palette;
        buf.set_style(area, Style::new().bg(p.surface));
        let done = self.state.lanes.iter().filter(|l| l.finished).count();
        let elapsed = self
            .state
            .duration
            .unwrap_or_else(|| self.state.started.elapsed());
        let row = u16::from(area.height > 1);
        let line = Line::from(vec![
            "━━━".fg(p.emerald),
            "━━ ".fg(p.sky),
            "llmrace ".fg(p.ink).bold(),
            p.chip(&self.state.rounds_label, p.sky),
            format!(
                " {:.1}s · {}",
                elapsed.as_secs_f32(),
                crate::util::truncate(self.state.prompt.trim(), 48)
            )
            .fg(p.muted),
        ]);
        put(area, 2, row, line, buf);
        let status = if self.state.all_done {
            Line::from("● finished ".fg(p.emerald))
        } else {
            Line::from(format!("● racing {done}/{} done ", self.state.lanes.len()).fg(p.sky))
        };
        if area.width >= 100 {
            put_right(area, 1, row, status, buf);
        }
    }

    fn footer(&self, area: Rect, buf: &mut Buffer) {
        let p = &self.palette;
        buf.set_style(area, Style::new().bg(p.surface));
        let sort_mode = if self.state.sort_by_leader {
            "leader"
        } else {
            "order"
        };
        let line = Line::from(vec![
            p.chip("q/Esc", p.sky),
            " quit  ".fg(p.muted),
            p.chip("s", p.sky),
            format!(" sort ({sort_mode}) · report written on exit").fg(p.muted),
        ]);
        put(area, 1, 0, line, buf);
    }

    fn lanes(&self, area: Rect, stride: u16, buf: &mut Buffer) {
        let p = &self.palette;
        let inner = p.panel(area, "Live Telemetry", p.emerald, buf);
        let standings = self.leader_order();
        let order: Vec<usize> = if self.state.sort_by_leader {
            standings.clone()
        } else {
            (0..self.state.lanes.len()).collect()
        };
        // All bars share one time axis, so a longer bar is a slower response.
        let axis_ms = self
            .state
            .lanes
            .iter()
            .map(Lane::shown_ms)
            .fold(1.0, f64::max);

        let fits = usize::from(inner.height / stride);
        for (slot, &idx) in order.iter().take(fits).enumerate() {
            let rank = standings.iter().position(|i| *i == idx).unwrap_or(slot) + 1;
            let top = inner.y + slot as u16 * stride;
            let row = Rect::new(inner.x, top, inner.width, stride.min(3));
            self.lane(row, rank, &self.state.lanes[idx], axis_ms, buf);
        }
        if fits < order.len() {
            let more = format!(" +{} more lanes: enlarge the terminal ", order.len() - fits);
            let bottom = area.height.saturating_sub(1);
            put(area, 2, bottom, Line::from(more.fg(p.amber)), buf);
        } else if area.width >= 100 {
            let legend = Line::from(vec![
                " ■".fg(p.amber),
                " to first token  ".fg(p.muted),
                "■".fg(p.emerald),
                format!(" generating · axis {} ", fmt_ms(axis_ms)).fg(p.muted),
            ]);
            put_right(area, 2, 0, legend, buf);
        }
    }

    fn lane(&self, area: Rect, rank: usize, lane: &Lane, axis_ms: f64, buf: &mut Buffer) {
        let p = &self.palette;
        let waiting = lane.ttfb_ms.is_none() && !lane.finished;
        let brain = if lane.finished && provider::is_reasoning_model(&lane.model) {
            " 🧠"
        } else {
            ""
        };
        let (status, accent) = if lane.error.is_some() && lane.finished {
            ("✗ failed".to_string(), p.rose)
        } else if lane.error.is_some() {
            ("↻ retrying".to_string(), p.rose)
        } else if lane.finished {
            (format!("✔ done{brain}"), p.emerald)
        } else if waiting && lane.elapsed_ms > 800.0 {
            // No first token after a noticeable wait: the model is thinking or
            // the request is queueing, so "streaming" would be a lie.
            (
                format!("◌ thinking… {:.1}s", lane.elapsed_ms / 1000.0),
                p.amber,
            )
        } else if waiting && lane.elapsed_ms <= 0.0 {
            ("◌ waiting".to_string(), p.muted)
        } else {
            ("▶ streaming…".to_string(), p.sky)
        };

        let (tokens, ttfb) = match lane.result {
            Some(r) => (r.tokens, Some(r.ttfb_ms)),
            None => (lane.tokens, lane.ttfb_ms),
        };
        let mut right = Vec::new();
        if area.width >= 90 {
            let ttfb = ttfb.map_or("…".to_string(), fmt_ms);
            right.push(p.chip(&format!("TTFT {ttfb:>8}"), p.amber));
            right.push(" ".into());
        }
        if area.width >= 56 {
            right.push(p.chip(&format!("{:>6.1} tok/s", lane.live_tps()), p.blue));
        }
        let shown = fmt_ms(lane.shown_ms());
        right.push(format!(" {tokens:>4} tok · {shown:>8}  ").fg(p.ink_2));
        right.push(format!("{status:<12}").fg(accent).bold());
        let right = Line::from(right);
        let right_width = right.width() as u16;

        let mut name = vec![
            p.chip(&rank.to_string(), accent).bold(),
            format!(
                " {}",
                crate::util::sanitize_control_chars(&lane.name).to_uppercase()
            )
            .fg(p.ink)
            .bold(),
        ];
        if let Some(variant) = lane.variant.as_deref() {
            name.push(format!(" [{}]", crate::util::sanitize_control_chars(variant)).fg(p.violet));
        }
        let model = crate::util::sanitize_control_chars(&lane.model);
        name.push(format!(" / {model}").fg(p.muted));
        let left = Rect {
            width: area.width.saturating_sub(right_width + 1),
            ..area
        };
        put(left, 0, 0, Line::from(name), buf);
        put_right(area, 0, 0, right, buf);

        let has_bar = area.height >= 3;
        if has_bar {
            let shown = lane.shown_ms() / axis_ms;
            let first = ttfb.unwrap_or(0.0) / axis_ms;
            for x in 0..area.width {
                let t = (f64::from(x) + 0.5) / f64::from(area.width);
                let color = if t > shown {
                    p.track
                } else if t <= first {
                    p.amber
                } else {
                    let along = (t - first) / (shown - first).max(f64::EPSILON);
                    mix(p.emerald, p.emerald_deep, along)
                };
                set(buf, area.x + x, area.y + 1, "▀", color);
            }
        }

        let detail_row = if has_bar { 2 } else { 1 };
        let spark_width = if area.width >= 90 { SPARK_POINTS } else { 0 };
        let detail = if let Some(error) = &lane.error {
            Line::from(error.as_str().fg(p.rose))
        } else if lane.finished {
            let mut notes = vec!["average of all rounds".to_string()];
            if let Some(cost) = lane.cost.filter(|c| *c > 0.0) {
                notes.push(format!("~${cost:.2}/M tok"));
            }
            if let Some(left) = &lane.ratelimit {
                notes.push(format!("ratelimit: {left} left"));
            }
            Line::from(notes.join(" · ").fg(p.muted))
        } else if lane.preview.is_empty() {
            Line::default()
        } else {
            Line::from(vec![
                lane.preview.as_str().fg(p.ink_2).italic(),
                "▌".fg(p.sky),
            ])
        };
        let detail_area = Rect {
            width: area.width.saturating_sub(spark_width as u16 + 1),
            ..area
        };
        put(detail_area, 4, detail_row, detail, buf);
        if spark_width > 0 {
            let peak = lane.rate_history.iter().copied().filter(|r| r.is_finite());
            let peak = peak.fold(1.0, f64::max);
            let start = area.right() - lane.rate_history.len().min(spark_width) as u16;
            for (i, rate) in lane.rate_history.iter().take(spark_width).enumerate() {
                if rate.is_finite() && *rate > 0.0 {
                    let level = (rate / peak * 7.0).round().clamp(0.0, 7.0) as usize;
                    let symbol = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"][level];
                    let color = mix(p.sky, p.blue, rate / peak);
                    set(buf, start + i as u16, area.y + detail_row, symbol, color);
                }
            }
        }
    }

    /// Finished healthy lanes with their averages.
    fn results(&self) -> Vec<(&Lane, LaneResult)> {
        self.state
            .lanes
            .iter()
            .filter(|l| l.error.is_none())
            .filter_map(|l| l.result.map(|r| (l, r)))
            .collect()
    }

    fn tiles(&self, area: Rect, buf: &mut Buffer) {
        let p = &self.palette;
        let results = self.results();
        let best = |key: fn(&Lane, &LaneResult) -> Option<f64>| {
            results
                .iter()
                .filter_map(|(lane, r)| key(lane, r).map(|v| (*lane, v)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
        };
        let tiles = [
            (
                "Fastest raw tok/s",
                p.emerald,
                best(|l, _| Some(-l.live_tps())).map(|(l, v)| (l, format!("{:.1} tok/s", -v))),
            ),
            (
                "Lowest TTFT",
                p.amber,
                best(|_, r| Some(r.ttfb_ms)).map(|(l, v)| (l, fmt_ms(v))),
            ),
            (
                "Shortest Response",
                p.sky,
                best(|_, r| Some(r.total_ms)).map(|(l, v)| (l, fmt_ms(v))),
            ),
            (
                "Lowest List Price",
                p.blue,
                best(|l, _| l.cost).map(|(l, v)| (l, format!("~${v:.2}/M tok"))),
            ),
        ];
        let areas: [Rect; 4] = Layout::horizontal([Constraint::Fill(1); 4])
            .spacing(1)
            .areas(area);
        for ((title, color, best), area) in tiles.into_iter().zip(areas) {
            let inner = p.panel(area, title, color, buf);
            let (value, name) = best.map_or(("—".to_string(), String::new()), |(lane, value)| {
                (value, self.label(lane))
            });
            put(inner, 0, 0, Line::from(value.fg(p.ink).bold()), buf);
            let name = crate::util::truncate(&name, inner.width.into());
            put(inner, 0, 1, Line::from(name.fg(p.muted)), buf);
        }
    }

    fn standings(&self, area: Rect, buf: &mut Buffer) {
        let p = &self.palette;
        let inner = p.panel(area, "Standings by raw tok/s", p.blue, buf);
        let order = self.leader_order();
        let best = order
            .iter()
            .map(|i| self.state.lanes[*i].live_tps())
            .fold(1.0, f64::max);
        let count = u16::try_from(order.len()).unwrap_or(u16::MAX);
        let stride = if inner.height >= count.saturating_mul(3) {
            3
        } else {
            2
        };
        for (slot, idx) in order.iter().enumerate() {
            let top = u16::try_from(slot)
                .unwrap_or(u16::MAX)
                .saturating_mul(stride);
            if top.saturating_add(1) >= inner.height {
                break;
            }
            let lane = &self.state.lanes[*idx];
            let ok = lane.error.is_none();
            let color = match (ok, lane.finished, slot) {
                (false, _, _) => p.rose,
                (true, true, 0) => p.emerald,
                (true, true, _) => p.sky,
                (true, false, _) => p.muted,
            };
            let row = Rect::new(inner.x, inner.y + top, inner.width, 2);
            if slot == 0 && ok && lane.finished {
                buf.set_style(row, Style::new().bg(mix(p.emerald, p.surface, 0.14)));
            }
            let label = crate::util::truncate(
                &self.label(lane),
                usize::from(inner.width).saturating_sub(20),
            );
            let line = Line::from(vec![
                format!(" {} ", slot + 1).fg(color).bold(),
                label.fg(p.ink).bold(),
            ]);
            put(row, 0, 0, line, buf);
            let value = if ok {
                format!("{:.1} tok/s ", lane.live_tps())
            } else {
                "no result ".to_string()
            };
            put_right(row, 0, 0, Line::from(value.fg(color).bold()), buf);
            let share = if ok { lane.live_tps() / best } else { 0.0 };
            let width = row.width.saturating_sub(4);
            for x in 0..width {
                let filled = (f64::from(x) + 0.5) / f64::from(width) <= share;
                let color = if filled { color } else { p.track };
                set(buf, row.x + 3 + x, row.y + 1, "▀", color);
            }
        }
    }

    /// TTFT against throughput: up and to the left is better.
    fn scatter(&self, area: Rect, buf: &mut Buffer) {
        let p = &self.palette;
        let inner = p.panel(area, "TTFT vs tok/s", p.emerald, buf);
        let points: Vec<(String, f64, f64)> = self
            .results()
            .into_iter()
            .map(|(lane, r)| (self.label(lane), r.ttfb_ms, lane.live_tps()))
            .collect();
        if points.is_empty() {
            let note = "Lanes appear here as they finish.";
            put(inner, 0, 0, Line::from(note.fg(p.muted).italic()), buf);
            return;
        }
        let plot = Rect::new(
            inner.x + 6,
            inner.y,
            inner.width.saturating_sub(7),
            inner.height.saturating_sub(2),
        );
        if plot.width < 20 || plot.height < 4 {
            return;
        }
        let max_x = points.iter().map(|p| p.1).fold(1.0, f64::max) * 1.12;
        let max_y = points.iter().map(|p| p.2).fold(1.0, f64::max) * 1.14;
        for y in 0..plot.height {
            for x in 0..plot.width {
                let tx = f64::from(x) / f64::from(plot.width);
                let ty = f64::from(y) / f64::from(plot.height);
                let glow = (1.0 - (3.0 * (tx * tx + ty * ty)).sqrt()).max(0.0);
                if let Some(cell) = buf.cell_mut((plot.x + x, plot.y + y)) {
                    cell.set_bg(mix(p.emerald, p.bg, 0.22 * glow));
                }
            }
        }
        for i in 0..=2u16 {
            let y = i * (plot.height - 1) / 2;
            for x in plot.left()..plot.right() {
                set(buf, x, plot.y + y, "┈", p.border);
            }
            let label = format!("{:>5.0}", max_y * f64::from(2 - i) / 2.0);
            put(inner, 0, y, Line::from(label.fg(p.muted)), buf);
        }
        let ticks = inner.height - 2;
        put(inner, 6, ticks, Line::from("0 ms".fg(p.muted)), buf);
        put_right(inner, 0, ticks, Line::from(fmt_ms(max_x).fg(p.muted)), buf);
        let title = Rect::new(plot.x, inner.bottom() - 1, plot.width, 1);
        Line::from("average TTFT ← faster first token".fg(p.muted))
            .centered()
            .render(title, buf);

        let place = |x: f64, y: f64| {
            (
                plot.x + (x / max_x * f64::from(plot.width - 1)).round() as u16,
                plot.y + ((1.0 - y / max_y) * f64::from(plot.height - 1)).round() as u16,
            )
        };
        let mut taken: Vec<Rect> = points
            .iter()
            .map(|(_, x, y)| {
                let (x, y) = place(*x, *y);
                Rect::new(x, y, 1, 1)
            })
            .collect();
        for (label, x, y) in &points {
            let beaten = points
                .iter()
                .any(|o| o.1 <= *x && o.2 >= *y && (o.1 < *x || o.2 > *y));
            let color = if beaten { p.sky } else { p.emerald };
            let (x, y) = place(*x, *y);
            set(buf, x, y, "●", color);
            // Right of the point, else left, else above or below; else unlabelled.
            let label = crate::util::truncate(label, 24);
            let width = Line::from(label.as_str()).width() as u16;
            let left = x.saturating_sub(width + 1);
            let spots = [
                (x + 2, y),
                (left, y),
                (x + 2, y.saturating_sub(1)),
                (x + 2, y + 1),
                (left, y + 1),
            ];
            let spot = spots
                .into_iter()
                .map(|(x, y)| Rect::new(x, y, width, 1))
                .find(|r| {
                    plot.intersection(*r) == *r && !taken.iter().any(|used| used.intersects(*r))
                });
            if let Some(spot) = spot {
                put(spot, 0, 0, Line::from(label.fg(p.ink).bold()), buf);
                taken.push(spot);
            }
        }
    }
}

/// Studio colors (`web/src/styles/app.css`), or the terminal's own 16 colors
/// where truecolor is not advertised.
#[derive(Clone)]
struct Palette {
    bg: Color,
    surface: Color,
    track: Color,
    border: Color,
    ink: Color,
    ink_2: Color,
    muted: Color,
    emerald: Color,
    emerald_deep: Color,
    amber: Color,
    sky: Color,
    blue: Color,
    violet: Color,
    rose: Color,
}

impl Palette {
    const STUDIO: Self = Palette {
        bg: Color::Rgb(0x08, 0x09, 0x0d),
        surface: Color::Rgb(0x0f, 0x12, 0x19),
        track: Color::Rgb(0x1e, 0x24, 0x33),
        border: Color::Rgb(0x2a, 0x30, 0x3f),
        ink: Color::Rgb(0xf8, 0xfa, 0xfc),
        ink_2: Color::Rgb(0x94, 0xa3, 0xb8),
        muted: Color::Rgb(0x64, 0x74, 0x8b),
        emerald: Color::Rgb(0x34, 0xd3, 0x99),
        emerald_deep: Color::Rgb(0x05, 0x96, 0x69),
        amber: Color::Rgb(0xfb, 0xbf, 0x24),
        sky: Color::Rgb(0x38, 0xbd, 0xf8),
        blue: Color::Rgb(0x60, 0xa5, 0xfa),
        violet: Color::Rgb(0xa7, 0x8b, 0xfa),
        rose: Color::Rgb(0xfb, 0x71, 0x85),
    };
    const ANSI: Self = Palette {
        bg: Color::Reset,
        surface: Color::Reset,
        track: Color::DarkGray,
        border: Color::DarkGray,
        ink: Color::Reset,
        ink_2: Color::Reset,
        muted: Color::DarkGray,
        emerald: Color::Green,
        emerald_deep: Color::Green,
        amber: Color::Yellow,
        sky: Color::Cyan,
        blue: Color::Blue,
        violet: Color::Magenta,
        rose: Color::Red,
    };

    fn detect() -> Self {
        let truecolor = std::env::var_os("COLORTERM")
            .is_some_and(|v| v == "truecolor" || v == "24bit")
            || std::env::var_os("WT_SESSION").is_some();
        if truecolor {
            Self::STUDIO
        } else {
            Self::ANSI
        }
    }

    fn chip(&self, text: &str, color: Color) -> Span<'static> {
        format!(" {text} ")
            .fg(color)
            .bg(mix(color, self.surface, 0.17))
    }

    /// Draws a titled surface and returns its padded content area.
    fn panel(&self, area: Rect, title: &str, color: Color, buf: &mut Buffer) -> Rect {
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(self.border))
            .style(Style::new().bg(self.surface))
            .render(area, buf);
        let title = Line::from(vec![
            " ◆ ".fg(color),
            format!("{title} ").fg(self.ink).bold(),
        ]);
        put(area, 1, 0, title, buf);
        area.inner(Margin::new(2, 1))
    }
}

/// Blends two RGB colors; other colors cannot blend, so the stronger one wins.
fn mix(top: Color, under: Color, alpha: f64) -> Color {
    match (top, under) {
        (Color::Rgb(r, g, b), Color::Rgb(x, y, z)) => {
            let ch = |a: u8, b: u8| (f64::from(a) * alpha + f64::from(b) * (1.0 - alpha)) as u8;
            Color::Rgb(ch(r, x), ch(g, y), ch(b, z))
        }
        _ if alpha >= 0.5 => top,
        _ => under,
    }
}

fn fmt_ms(ms: f64) -> String {
    format!("{ms:.0} ms")
}

fn set(buf: &mut Buffer, x: u16, y: u16, symbol: &str, color: Color) {
    if let Some(cell) = buf.cell_mut((x, y)) {
        cell.set_symbol(symbol).set_fg(color);
    }
}

fn put(area: Rect, x: u16, y: u16, line: Line, buf: &mut Buffer) {
    if x < area.width && y < area.height {
        buf.set_line(area.x + x, area.y + y, &line, area.width - x);
    }
}

fn put_right(area: Rect, right: u16, y: u16, line: Line, buf: &mut Buffer) {
    let x = area.width.saturating_sub(line.width() as u16 + right);
    put(area, x, y, line, buf);
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn quit_key_handles_ctrl_c_q_esc_and_optional_enter() {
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
        assert!(is_sort_key(KeyEvent::new(
            KeyCode::Char('s'),
            KeyModifiers::NONE
        )));
        assert!(!is_sort_key(KeyEvent::new(
            KeyCode::Char('s'),
            KeyModifiers::CONTROL
        )));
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

    /// Any lane count, state, palette and terminal size must draw without panicking.
    #[test]
    fn render_survives_every_size_and_lane_mix() {
        use ratatui::{backend::TestBackend, Terminal};

        let sweep = |count: usize| {
            let lanes = (0..count)
                .map(|i| (Arc::from(format!("p{i}").as_str()), None, "m1".into()))
                .collect();
            let mut tui = Tui::new(lanes, "hi".into(), 2);
            for i in 0..count {
                let mut u = sample_update(&format!("p{i}"), i % 3 != 0);
                u.error = (i % 4 == 1).then(|| "boom".to_string());
                tui.update(u);
            }
            for palette in [Palette::STUDIO, Palette::ANSI] {
                tui.palette = palette;
                for w in [1, 15, 55, 56, 89, 90, 94, 100, 160, 220] {
                    for h in 1..64 {
                        let mut terminal =
                            Terminal::new(TestBackend::new(w, h)).expect("create test terminal");
                        terminal.draw(|f| tui.render(f)).expect("draw frame");
                    }
                }
            }
        };
        // One thread per lane count keeps the full sweep quick.
        std::thread::scope(|scope| {
            for count in [0, 1, 4, 9, 30] {
                scope.spawn(move || sweep(count));
            }
        });
    }
}
