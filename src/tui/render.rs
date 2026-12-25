//! Pure `ratatui` panel renderers reading cached [`RaceAnalysis`] + [`RaceState`].
//!
//! Zero per-frame `LaneSummary` scans, sorts, or statistical solves occur here;
//! every string rendered to buffer cells is pre-sanitized or passed through
//! [`crate::util::sanitize_control_chars`].

use super::palette::{fmt_ms, mix, put, put_right, set, Palette};
use super::results::{Accent, PodiumView, RaceAnalysis, ScatterMode, ScatterPoint};
use super::{Lane, RaceState, SPARK_POINTS};
use crate::provider;
use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::Widget,
    Frame,
};

struct ScatterAxes<'a> {
    mode: ScatterMode,
    max_x: f64,
    max_y: f64,
    x_caption: &'a str,
}

pub(super) fn render_frame(state: &RaceState, analysis: &RaceAnalysis, p: &Palette, f: &mut Frame) {
    let area = f.area();
    if area.is_empty() {
        return;
    }
    let buf = f.buffer_mut();
    buf.set_style(area, Style::new().bg(p.bg).fg(p.ink_2));

    let header_height = if area.height >= 20 { 3 } else { 1 };
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(header_height),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    render_header(state, analysis, p, header, buf);
    render_footer(state, analysis, p, footer, buf);

    // Roomy lanes have a blank row between them; the tightest lose their bar.
    let count = u16::try_from(state.lanes.len()).unwrap_or(u16::MAX);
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

    // Compute leader ordering once per frame using cached scalar goodput.
    let standings = state.leader_order(&analysis.slo_breached);
    render_lanes(state, analysis, &standings, p, lanes, stride, buf);

    if rest.width < 90 || rest.height < 10 {
        return;
    }

    // Optional post-race SLO & Welch verdict banners when vertical room permits.
    let mut sub_rest = rest;
    if sub_rest.height >= 14 {
        if let Some(slo_msg) = &analysis.slo_summary {
            let [banner, below] =
                Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(sub_rest);
            render_banner(banner, slo_msg, p.rose, p, buf);
            sub_rest = below;
        }
        if sub_rest.height >= 14 {
            if let Some(verdict) = &analysis.verdict {
                let [banner, below] =
                    Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(sub_rest);
                let text = format!("\u{2696} {verdict}");
                render_banner(banner, &text, p.emerald, p, buf);
                sub_rest = below;
            }
        }
    }

    let tiles_height = if sub_rest.height >= 15 { 4 } else { 0 };
    let [tiles, charts] =
        Layout::vertical([Constraint::Length(tiles_height), Constraint::Fill(1)]).areas(sub_rest);
    if tiles_height > 0 {
        render_tiles(analysis, p, tiles, buf);
    }
    let [left, right] = Layout::horizontal([Constraint::Percentage(45), Constraint::Fill(1)])
        .spacing(1)
        .areas(charts);
    if let Some(podium) = &analysis.podium {
        render_podium(podium, p, left, buf);
    } else {
        render_standings(state, analysis, &standings, p, left, buf);
    }
    render_scatter(state, analysis, p, right, buf);
}

fn render_banner(area: Rect, text: &str, accent: Color, p: &Palette, buf: &mut Buffer) {
    if area.is_empty() {
        return;
    }
    buf.set_style(area, Style::new().bg(mix(accent, p.surface, 0.16)));
    let max_chars = usize::from(area.width).saturating_sub(3);
    let clean = crate::util::truncate(&crate::util::sanitize_control_chars(text), max_chars);
    put(area, 1, 0, Line::from(clean.fg(accent).bold()), buf);
}

fn render_header(
    state: &RaceState,
    analysis: &RaceAnalysis,
    p: &Palette,
    area: Rect,
    buf: &mut Buffer,
) {
    buf.set_style(area, Style::new().bg(p.surface));
    let done = state.lanes.iter().filter(|l| l.finished).count();
    let elapsed = state.duration.unwrap_or_else(|| state.started.elapsed());
    let row = u16::from(area.height > 1);
    let line = Line::from(vec![
        "━━━".fg(p.emerald),
        "━━ ".fg(p.sky),
        "llmrace ".fg(p.ink).bold(),
        p.chip(&state.rounds_label, p.sky),
        format!(
            " {:.1}s · {}",
            elapsed.as_secs_f32(),
            crate::util::truncate(state.prompt.trim(), 48)
        )
        .fg(p.muted),
    ]);
    put(area, 2, row, line, buf);
    let status = if state.all_done && analysis.slo_breach_count > 0 {
        Line::from(format!("● finished · {} SLO ", analysis.slo_breach_count).fg(p.rose))
    } else if state.all_done {
        Line::from("● finished ".fg(p.emerald))
    } else {
        Line::from(format!("● racing {done}/{} done ", state.lanes.len()).fg(p.sky))
    };
    if area.width >= 100 {
        put_right(area, 1, row, status, buf);
    }
}

fn render_footer(
    state: &RaceState,
    analysis: &RaceAnalysis,
    p: &Palette,
    area: Rect,
    buf: &mut Buffer,
) {
    buf.set_style(area, Style::new().bg(p.surface));
    let sort_mode = if state.sort_by_leader {
        "leader"
    } else {
        "order"
    };
    let mut spans = vec![
        p.chip("q/Esc", p.sky),
        " quit  ".fg(p.muted),
        p.chip("s", p.sky),
        format!(" sort ({sort_mode})").fg(p.muted),
    ];
    if analysis.podium.is_some() || analysis.can_cycle_weights {
        spans.push("  ".into());
        spans.push(p.chip("w", p.sky));
        spans.push(format!(" weights ({})", state.current_preset().label).fg(p.muted));
    }
    if analysis.has_value_scatter() {
        let mode = state.effective_scatter_mode(analysis);
        spans.push("  ".into());
        spans.push(p.chip("p", p.sky));
        spans.push(format!(" plot ({})", mode.label()).fg(p.muted));
    }
    spans.push(" · report written on exit".fg(p.muted));
    put(area, 1, 0, Line::from(spans), buf);
}

fn render_lanes(
    state: &RaceState,
    analysis: &RaceAnalysis,
    standings: &[usize],
    p: &Palette,
    area: Rect,
    stride: u16,
    buf: &mut Buffer,
) {
    let inner = p.panel(area, "Live Telemetry", p.emerald, buf);
    if inner.is_empty() {
        return;
    }
    let order: Vec<usize> = if state.sort_by_leader {
        standings.to_vec()
    } else {
        (0..state.lanes.len()).collect()
    };
    // All bars share one time axis, so a longer bar is a slower response.
    let axis_ms = state.lanes.iter().map(Lane::shown_ms).fold(1.0, f64::max);

    let fits = usize::from(inner.height / stride);
    for (slot, &idx) in order.iter().take(fits).enumerate() {
        let Some(lane) = state.lanes.get(idx) else {
            continue;
        };
        let rank = standings.iter().position(|i| *i == idx).unwrap_or(slot) + 1;
        let slo_failed = analysis.slo_breached.get(idx).copied().unwrap_or(false);
        let top = inner.y.saturating_add(
            u16::try_from(slot)
                .unwrap_or(u16::MAX)
                .saturating_mul(stride),
        );
        let row = Rect::new(inner.x, top, inner.width, stride.min(3));
        render_lane_row(lane, rank, slo_failed, axis_ms, p, row, buf);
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

fn render_lane_row(
    lane: &Lane,
    rank: usize,
    slo_failed: bool,
    axis_ms: f64,
    p: &Palette,
    area: Rect,
    buf: &mut Buffer,
) {
    if area.is_empty() {
        return;
    }
    let waiting = lane.ttfb_ms.is_none() && !lane.finished;
    let is_reasoning = lane.cached_summary().is_some_and(|c| c.is_reasoning)
        || provider::is_reasoning_model(&lane.model);
    let brain = if lane.finished && is_reasoning {
        " 🧠"
    } else {
        ""
    };
    let (status, accent) = if lane.error.is_some() && lane.finished {
        ("✗ failed".to_string(), p.rose)
    } else if lane.error.is_some() {
        ("↻ retrying".to_string(), p.rose)
    } else if lane.finished && slo_failed {
        (format!("✗ SLO{brain}"), p.rose)
    } else if lane.finished {
        (format!("✔ done{brain}"), p.emerald)
    } else if waiting && lane.elapsed_ms.is_finite() && lane.elapsed_ms > 800.0 {
        // No first token after a noticeable wait: the model is thinking or
        // the request is queueing, so "streaming" would be a lie.
        (
            format!("◌ thinking… {:.1}s", lane.elapsed_ms / 1000.0),
            p.amber,
        )
    } else if waiting && (!lane.elapsed_ms.is_finite() || lane.elapsed_ms <= 0.0) {
        ("◌ waiting".to_string(), p.muted)
    } else {
        ("▶ streaming…".to_string(), p.sky)
    };

    let (tokens, ttfb) = match lane.cached_summary() {
        Some(c) => (c.mean_tokens, Some(c.mean_ttfb_ms)),
        None => match lane.result {
            Some(r) => (r.tokens, Some(r.ttfb_ms)),
            None => (lane.tokens, lane.ttfb_ms),
        },
    };
    let mut right = Vec::new();
    if area.width >= 90 {
        let ttfb_txt = ttfb.map_or("…".to_string(), fmt_ms);
        right.push(p.chip(&format!("TTFT {ttfb_txt:>8}"), p.amber));
        right.push(" ".into());
    }
    if area.width >= 56 {
        right.push(p.chip(&format!("{:>6.1} tok/s", lane.display_tps()), p.blue));
    }
    let shown = fmt_ms(lane.shown_ms());
    right.push(format!(" {tokens:>4} tok · {shown:>8}  ").fg(p.ink_2));
    right.push(format!("{status:<12}").fg(accent).bold());
    let right = Line::from(right);
    let right_width = u16::try_from(right.width()).unwrap_or(u16::MAX);

    let rank_chip = if lane.error.is_some() && lane.finished {
        "ERR".to_string()
    } else if slo_failed && lane.finished {
        "SLO".to_string()
    } else {
        rank.to_string()
    };
    let mut name = vec![
        p.chip(&rank_chip, accent).bold(),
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
        width: area.width.saturating_sub(right_width.saturating_add(1)),
        ..area
    };
    put(left, 0, 0, Line::from(name), buf);
    put_right(area, 0, 0, right, buf);

    let has_bar = area.height >= 3;
    if has_bar {
        let shown_frac = (lane.shown_ms() / axis_ms).clamp(0.0, 1.0);
        let first_ms = ttfb.filter(|t| t.is_finite() && *t >= 0.0).unwrap_or(0.0);
        let first_frac = (first_ms / axis_ms).clamp(0.0, shown_frac);
        for x in 0..area.width {
            let t = (f64::from(x) + 0.5) / f64::from(area.width);
            let color = if t > shown_frac {
                p.track
            } else if t <= first_frac {
                p.amber
            } else if slo_failed && lane.finished {
                p.rose
            } else {
                let along = ((t - first_frac) / (shown_frac - first_frac).max(f64::EPSILON))
                    .clamp(0.0, 1.0);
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
        finished_detail_line(lane, slo_failed, p)
    } else if lane.preview.is_empty() {
        Line::default()
    } else {
        Line::from(vec![
            lane.preview.as_str().fg(p.ink_2).italic(),
            "▌".fg(p.sky),
        ])
    };
    let spark_w16 = u16::try_from(spark_width).unwrap_or(u16::MAX);
    let detail_area = Rect {
        width: area.width.saturating_sub(spark_w16.saturating_add(1)),
        ..area
    };
    put(detail_area, 4, detail_row, detail, buf);
    if spark_width > 0 {
        let peak = lane
            .rate_history
            .iter()
            .copied()
            .filter(|r| r.is_finite())
            .fold(1.0, f64::max);
        let len16 = u16::try_from(lane.rate_history.len().min(spark_width)).unwrap_or(0);
        let start = area.right().saturating_sub(len16);
        for (i, rate) in lane.rate_history.iter().take(spark_width).enumerate() {
            if rate.is_finite() && *rate > 0.0 {
                let level = (rate / peak * 7.0).round().clamp(0.0, 7.0) as usize;
                let symbol = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"][level];
                let color = mix(p.sky, p.blue, (rate / peak).clamp(0.0, 1.0));
                set(
                    buf,
                    start.saturating_add(u16::try_from(i).unwrap_or(0)),
                    area.y.saturating_add(detail_row),
                    symbol,
                    color,
                );
            }
        }
    }
}

fn finished_detail_line(lane: &Lane, slo_failed: bool, p: &Palette) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let push_sep = |spans: &mut Vec<Span<'static>>| {
        if !spans.is_empty() {
            spans.push(" · ".fg(p.muted));
        }
    };

    if let Some(c) = lane.cached_summary() {
        if let Some(p95) = c.p95_total_ms {
            spans.push(format!("p95 {}", fmt_ms(p95)).fg(p.muted));
        } else {
            spans.push("average of all rounds".fg(p.muted));
        }
        if let Some(half) = c.ci95_half_ms {
            push_sep(&mut spans);
            spans.push(format!("±{half:.0} ms").fg(p.muted));
        }
        if let Some((ok, n)) = c.task_pass {
            push_sep(&mut spans);
            let cls = if ok < n { p.rose } else { p.emerald };
            spans.push(format!("pass {ok}/{n}").fg(cls));
        }
        if let Some(cpp) = c.cost_per_pass_usd {
            push_sep(&mut spans);
            spans.push(format!("{}/pass", crate::cost::format_usd(cpp)).fg(p.muted));
        } else if let Some(cpr) = c.cost_per_run_usd {
            push_sep(&mut spans);
            spans.push(format!("{}/run", crate::cost::format_usd(cpr)).fg(p.muted));
        } else if let Some(cost) = lane.cost.filter(|c| c.is_finite() && *c > 0.0) {
            push_sep(&mut spans);
            spans.push(format!("~${cost:.2}/M tok").fg(p.muted));
        }
        if let Some(think) = c.thinking_ms {
            push_sep(&mut spans);
            spans.push(format!("think {}", fmt_ms(think)).fg(p.violet));
        }
        if slo_failed {
            push_sep(&mut spans);
            spans.push("SLO breached".fg(p.rose).bold());
        }
        if let Some(left) = &lane.ratelimit {
            push_sep(&mut spans);
            spans.push(format!("ratelimit: {left} left").fg(p.muted));
        }
    } else {
        spans.push("average of all rounds".fg(p.muted));
        if let Some(cost) = lane.cost.filter(|c| c.is_finite() && *c > 0.0) {
            push_sep(&mut spans);
            spans.push(format!("~${cost:.2}/M tok").fg(p.muted));
        }
        if let Some(left) = &lane.ratelimit {
            push_sep(&mut spans);
            spans.push(format!("ratelimit: {left} left").fg(p.muted));
        }
    }
    Line::from(spans)
}

fn accent_color(accent: Accent, p: &Palette) -> Color {
    match accent {
        Accent::Emerald => p.emerald,
        Accent::Amber => p.amber,
        Accent::Sky => p.sky,
        Accent::Blue => p.blue,
    }
}

fn render_tiles(analysis: &RaceAnalysis, p: &Palette, area: Rect, buf: &mut Buffer) {
    let areas: [Rect; 4] = Layout::horizontal([Constraint::Fill(1); 4])
        .spacing(1)
        .areas(area);
    for (tile, rect) in analysis.tiles.iter().zip(areas) {
        let color = accent_color(tile.accent, p);
        let inner = p.panel(rect, tile.title, color, buf);
        if inner.is_empty() {
            continue;
        }
        put(
            inner,
            0,
            0,
            Line::from(tile.value.as_str().fg(p.ink).bold()),
            buf,
        );
        let name = crate::util::truncate(&tile.lane, usize::from(inner.width));
        put(inner, 0, 1, Line::from(name.fg(p.muted)), buf);
    }
}

fn render_podium(podium: &PodiumView, p: &Palette, area: Rect, buf: &mut Buffer) {
    let title = format!("Podium ({})", podium.preset_label);
    let inner = p.panel(area, &title, p.emerald, buf);
    if inner.is_empty() {
        return;
    }
    let best = podium
        .rows
        .iter()
        .filter_map(|r| r.score)
        .fold(1.0, f64::max);
    let count = u16::try_from(podium.rows.len()).unwrap_or(u16::MAX);
    let stride = if inner.height >= count.saturating_mul(3) {
        3
    } else {
        2
    };
    for (slot, r) in podium.rows.iter().enumerate() {
        let top = u16::try_from(slot)
            .unwrap_or(u16::MAX)
            .saturating_mul(stride);
        if top.saturating_add(1) >= inner.height {
            break;
        }
        let is_winner = slot == 0 && !r.failed && !r.slo_failed && r.score.is_some();
        let color = if r.failed || r.slo_failed {
            p.rose
        } else if is_winner {
            p.emerald
        } else {
            p.sky
        };
        let row = Rect::new(inner.x, inner.y.saturating_add(top), inner.width, 2);
        if is_winner {
            buf.set_style(row, Style::new().bg(mix(p.emerald, p.surface, 0.14)));
        }
        let badge = if r.failed {
            " ERR ".to_string()
        } else if r.slo_failed {
            " SLO ".to_string()
        } else {
            format!(" {} ", slot + 1)
        };
        let value = if r.failed {
            "failed ".to_string()
        } else {
            let mut v = r
                .score
                .map(|s| format!("{s:.1}"))
                .unwrap_or_else(|| "\u{2014}".to_string());
            if let Some((ok, n)) = r.task_pass {
                v.push_str(&format!(" ({ok}/{n})"));
            }
            v.push(' ');
            v
        };
        let reserved = value
            .chars()
            .count()
            .saturating_add(badge.chars().count() + 2);
        let label =
            crate::util::truncate(&r.label, usize::from(inner.width).saturating_sub(reserved));
        put(
            row,
            0,
            0,
            Line::from(vec![badge.fg(color).bold(), label.fg(p.ink).bold()]),
            buf,
        );
        put_right(row, 0, 0, Line::from(value.fg(color).bold()), buf);
        let share = if r.failed {
            0.0
        } else {
            r.score.map_or(0.0, |s| (s / best).clamp(0.0, 1.0))
        };
        let width = row.width.saturating_sub(4);
        for x in 0..width {
            let filled = (f64::from(x) + 0.5) / f64::from(width) <= share;
            let bar_col = if filled { color } else { p.track };
            set(buf, row.x + 3 + x, row.y + 1, "▀", bar_col);
        }
    }
}

fn render_standings(
    state: &RaceState,
    analysis: &RaceAnalysis,
    order: &[usize],
    p: &Palette,
    area: Rect,
    buf: &mut Buffer,
) {
    let title = if analysis.has_summaries {
        "Standings by goodput"
    } else {
        "Standings by raw tok/s"
    };
    let inner = p.panel(area, title, p.blue, buf);
    if inner.is_empty() {
        return;
    }
    let best = order
        .iter()
        .filter_map(|i| state.lanes.get(*i))
        .map(Lane::display_tps)
        .fold(1.0, f64::max);
    let count = u16::try_from(order.len()).unwrap_or(u16::MAX);
    let stride = if inner.height >= count.saturating_mul(3) {
        3
    } else {
        2
    };
    for (slot, idx) in order.iter().enumerate() {
        let Some(lane) = state.lanes.get(*idx) else {
            continue;
        };
        let top = u16::try_from(slot)
            .unwrap_or(u16::MAX)
            .saturating_mul(stride);
        if top.saturating_add(1) >= inner.height {
            break;
        }
        let slo_failed = analysis.slo_breached.get(*idx).copied().unwrap_or(false);
        let ok = lane.error.is_none();
        let is_winner = slot == 0 && ok && lane.finished && !slo_failed;
        let color = if !ok || slo_failed {
            p.rose
        } else if is_winner {
            p.emerald
        } else if lane.finished {
            p.sky
        } else {
            p.muted
        };
        let row = Rect::new(inner.x, inner.y.saturating_add(top), inner.width, 2);
        if is_winner {
            buf.set_style(row, Style::new().bg(mix(p.emerald, p.surface, 0.14)));
        }
        let label = crate::util::truncate(
            &state.label(lane),
            usize::from(inner.width).saturating_sub(20),
        );
        let rank_str = if !ok && lane.finished {
            " ERR ".to_string()
        } else if slo_failed && lane.finished {
            " SLO ".to_string()
        } else {
            format!(" {} ", slot + 1)
        };
        let line = Line::from(vec![rank_str.fg(color).bold(), label.fg(p.ink).bold()]);
        put(row, 0, 0, line, buf);
        let value = if ok {
            format!("{:.1} tok/s ", lane.display_tps())
        } else {
            "no result ".to_string()
        };
        put_right(row, 0, 0, Line::from(value.fg(color).bold()), buf);
        let share = if ok {
            (lane.display_tps() / best).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let width = row.width.saturating_sub(4);
        for x in 0..width {
            let filled = (f64::from(x) + 0.5) / f64::from(width) <= share;
            let bar_col = if filled { color } else { p.track };
            set(buf, row.x + 3 + x, row.y + 1, "▀", bar_col);
        }
    }
}

/// Scales a finite positive axis ceiling by `factor`, falling back to `raw` if
/// multiplying overflows `f64::MAX` to infinity.
fn safe_axis_ceil(raw: f64, factor: f64) -> f64 {
    let scaled = raw * factor;
    if scaled.is_finite() && scaled > 0.0 {
        scaled
    } else if raw.is_finite() && raw > 0.0 {
        raw
    } else {
        1.0
    }
}

/// Interactive Pareto scatter chart: Speed (`TTFT vs Goodput`/`tok/s`) or
/// Value (`$/pass vs Accuracy`). Top-left is always better.
fn render_scatter(
    state: &RaceState,
    analysis: &RaceAnalysis,
    p: &Palette,
    area: Rect,
    buf: &mut Buffer,
) {
    let mode = state.effective_scatter_mode(analysis);
    let (title, points, x_caption) = match mode {
        ScatterMode::Speed => (
            if analysis.has_summaries {
                "TTFT vs Goodput"
            } else {
                "TTFT vs tok/s"
            },
            &analysis.speed_scatter,
            "average TTFT ← faster first token".to_string(),
        ),
        ScatterMode::Value => {
            let cap = if analysis.value_omitted > 0 {
                format!(
                    "$/pass ← cheaper ({} unpriced/0%-pass omitted)",
                    analysis.value_omitted
                )
            } else {
                "$/pass ← cheaper per passing check".to_string()
            };
            ("$/pass vs Accuracy", &analysis.value_scatter, cap)
        }
    };

    let inner = p.panel(area, title, p.emerald, buf);
    if inner.is_empty() {
        return;
    }
    if points.is_empty() {
        let note = "Lanes appear here as they finish.";
        put(inner, 0, 0, Line::from(note.fg(p.muted).italic()), buf);
        return;
    }
    let gutter: u16 = 6;
    let plot = Rect::new(
        inner.x.saturating_add(gutter),
        inner.y,
        inner.width.saturating_sub(gutter.saturating_add(1)),
        inner.height.saturating_sub(2),
    );
    if plot.width < 20 || plot.height < 4 {
        return;
    }

    let raw_max_x = points
        .iter()
        .map(|pt| pt.x)
        .filter(|v| v.is_finite() && *v >= 0.0)
        .fold(0.0_f64, f64::max);
    let max_x = match mode {
        ScatterMode::Speed => safe_axis_ceil(raw_max_x.max(1.0), 1.12),
        ScatterMode::Value => {
            if raw_max_x > 0.0 {
                safe_axis_ceil(raw_max_x, 1.12)
            } else {
                // All free ($0.00) models plot safely at x = 0 without 0/0 NaN.
                0.001
            }
        }
    };
    let max_y = match mode {
        ScatterMode::Value => 100.0,
        ScatterMode::Speed => {
            let raw_max_y = points
                .iter()
                .map(|pt| pt.y)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .fold(1.0_f64, f64::max);
            safe_axis_ceil(raw_max_y, 1.14)
        }
    };

    let axes = ScatterAxes {
        mode,
        max_x,
        max_y,
        x_caption: &x_caption,
    };
    draw_scatter_points(inner, plot, points, &axes, p, buf);
}

fn draw_scatter_points(
    inner: Rect,
    plot: Rect,
    points: &[ScatterPoint],
    axes: &ScatterAxes<'_>,
    p: &Palette,
    buf: &mut Buffer,
) {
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
    let y_fixed_pct = axes.mode == ScatterMode::Value;
    for i in 0..=2u16 {
        let y = match i {
            0 => 0,
            1 => (plot.height - 1) / 2,
            _ => plot.height - 1,
        };
        for x in plot.left()..plot.right() {
            set(buf, x, plot.y + y, "┈", p.border);
        }
        let tick_val = axes.max_y * f64::from(2 - i) / 2.0;
        let label = if y_fixed_pct {
            format!("{tick_val:>4.0}%")
        } else {
            format!("{tick_val:>5.0}")
        };
        put(inner, 0, y, Line::from(label.fg(p.muted)), buf);
    }
    let ticks = inner.height.saturating_sub(2);
    let (x_min_lbl, x_max_lbl) = match axes.mode {
        ScatterMode::Speed => ("0 ms".to_string(), fmt_ms(axes.max_x)),
        ScatterMode::Value => ("$0".to_string(), crate::cost::format_usd(axes.max_x)),
    };
    put(inner, 6, ticks, Line::from(x_min_lbl.fg(p.muted)), buf);
    put_right(inner, 0, ticks, Line::from(x_max_lbl.fg(p.muted)), buf);
    let caption_rect = Rect::new(plot.x, inner.bottom().saturating_sub(1), plot.width, 1);
    let caption = crate::util::truncate(axes.x_caption, usize::from(plot.width));
    Line::from(caption.fg(p.muted))
        .centered()
        .render(caption_rect, buf);

    let place = |x: f64, y: f64| {
        let fx = (x / axes.max_x).clamp(0.0, 1.0);
        let fy = (1.0 - (y / axes.max_y).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        (
            plot.x + (fx * f64::from(plot.width - 1)).round() as u16,
            plot.y + (fy * f64::from(plot.height - 1)).round() as u16,
        )
    };
    let mut taken: Vec<Rect> = points
        .iter()
        .map(|pt| {
            let (x, y) = place(pt.x, pt.y);
            Rect::new(x, y, 1, 1)
        })
        .collect();
    for pt in points {
        let beaten = points
            .iter()
            .any(|o| o.x <= pt.x && o.y >= pt.y && (o.x < pt.x || o.y > pt.y));
        let color = if beaten { p.sky } else { p.emerald };
        let (x, y) = place(pt.x, pt.y);
        set(buf, x, y, "●", color);
        let label = crate::util::truncate(&pt.label, 24);
        let width = u16::try_from(Line::from(label.as_str()).width()).unwrap_or(u16::MAX);
        let left = x.saturating_sub(width.saturating_add(1));
        let spots = [
            (x.saturating_add(2), y),
            (left, y),
            (x.saturating_add(2), y.saturating_sub(1)),
            (x.saturating_add(2), y.saturating_add(1)),
            (left, y.saturating_add(1)),
        ];
        let spot = spots
            .into_iter()
            .map(|(sx, sy)| Rect::new(sx, sy, width, 1))
            .find(|r| plot.intersection(*r) == *r && !taken.iter().any(|used| used.intersects(*r)));
        if let Some(spot) = spot {
            put(spot, 0, 0, Line::from(label.fg(p.ink).bold()), buf);
            taken.push(spot);
        }
    }
}
