//! Saturation-curve modes: closed-loop concurrency ramp (`--ramp`) and
//! open-loop arrival-rate ramp (`--ramp-rps`).

use super::collect::{race_collect, SignalGuard};
use super::config::RunConfig;
use super::reports::write_atomic;
use anyhow::Result;
use llmrace::bench::{ArrivalMode, LaneSummary};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// One `--ramp` level and its lane summaries.
pub(crate) struct RampLevel {
    /// Concurrency raced at this level.
    pub concurrency: usize,
    /// Lane results at this level.
    pub summaries: Vec<LaneSummary>,
}

/// Per-concurrency-level measurements for one lane in a ramp.
struct RampPoint {
    concurrency: usize,
    tps: f64,
    goodput: f64,
    request_ttfb_p50_ms: Option<f64>,
    request_ttfb_p95_ms: Option<f64>,
}

/// Aggregated saturation summary for one provider/model lane across `--ramp`
/// phases, shared by terminal, Markdown, JSON, and HTML outputs so peak
/// goodput and post-peak degradation never drift between renderers.
struct RampRow {
    name: String,
    model: String,
    /// Per-concurrency measurements for each completed phase.
    points: Vec<RampPoint>,
    peak_concurrency: usize,
    peak_tps: f64,
    peak_goodput: f64,
    failure_rate_crosses_at: Option<usize>,
    degraded: bool,
}

impl RampRow {
    fn peak_label(&self) -> String {
        if self.degraded {
            format!(
                "c={} ({:.1}) \u{2b07}",
                self.peak_concurrency, self.peak_goodput
            )
        } else {
            format!("c={} ({:.1})", self.peak_concurrency, self.peak_goodput)
        }
    }
}

/// One `--ramp-rps` arrival-rate step and its lane summaries.
struct RampRpsLevel {
    target_rps: f64,
    summaries: Vec<LaneSummary>,
}

/// Per-arrival-rate measurements for one lane in an open-loop `--ramp-rps`.
struct RampRpsPoint {
    target_rps: f64,
    achieved_rps: Option<f64>,
    wall_tps: Option<f64>,
    request_ttfb_p95_ms: Option<f64>,
    request_total_p95_ms: Option<f64>,
}

/// Aggregated open-loop saturation summary for one provider/model lane across
/// `--ramp-rps` phases. Peak and degradation are evaluated using aggregate
/// wall-clock token throughput (`wall_tokens_per_sec`).
struct RampRpsRow {
    name: String,
    model: String,
    points: Vec<RampRpsPoint>,
    peak_rps: f64,
    peak_wall_tps: f64,
    failure_rate_crosses_at: Option<f64>,
    degraded: bool,
}

impl RampRpsRow {
    fn peak_label(&self) -> String {
        if self.degraded {
            format!("{} rps ({:.1}) \u{2b07}", self.peak_rps, self.peak_wall_tps)
        } else {
            format!("{} rps ({:.1})", self.peak_rps, self.peak_wall_tps)
        }
    }
}

/// Axis metadata shared across terminal, Markdown, and HTML/SVG curve renderers.
struct RampAxis<'a> {
    x_ticks: Vec<(f64, String)>,
    x_label: &'a str,
    y_label: &'a str,
    title: &'a str,
    subtitle: &'a str,
}

struct MetricTable<'a> {
    title: &'a str,
    col_headers: &'a [String],
    rows: Vec<MetricTableRow>,
    peak_header: Option<&'a str>,
}

struct MetricTableRow {
    name: String,
    model: String,
    cells: Vec<String>,
    peak: Option<String>,
}

struct SvgSeries {
    name: String,
    model: String,
    points: Vec<(f64, f64)>,
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn json_opt_round1(v: Option<f64>) -> serde_json::Value {
    match v.filter(|x| x.is_finite()) {
        Some(x) => serde_json::json!(round1(x)),
        None => serde_json::Value::Null,
    }
}

fn json_opt_round2(v: Option<f64>) -> serde_json::Value {
    match v.filter(|x| x.is_finite()) {
        Some(x) => serde_json::json!(round2(x)),
        None => serde_json::Value::Null,
    }
}

fn fmt_opt_ms(v: Option<f64>) -> String {
    v.filter(|x| x.is_finite())
        .map(llmrace::stats::fmt_ms)
        .unwrap_or_else(|| "\u{2014}".to_string())
}

fn fmt_opt_f64_1(v: Option<f64>) -> String {
    v.filter(|x| x.is_finite())
        .map(|x| format!("{x:.1}"))
        .unwrap_or_else(|| "\u{2014}".to_string())
}

fn fmt_opt_f64_2(v: Option<f64>) -> String {
    v.filter(|x| x.is_finite())
        .map(|x| format!("{x:.2}"))
        .unwrap_or_else(|| "\u{2014}".to_string())
}

fn render_terminal_table(table: &MetricTable<'_>, show_title: bool) -> String {
    let mut out = String::new();
    if show_title {
        let _ = writeln!(out, "\n{}", table.title);
    }
    let mut header = format!("{:<20}", "Provider");
    for col in table.col_headers {
        let _ = write!(header, " {col:>10}");
    }
    if let Some(peak_header) = table.peak_header {
        let _ = write!(header, " {peak_header:>9}");
    }
    let sep_len = header.len();
    out.push_str(&header);
    out.push('\n');
    out.push_str(&"-".repeat(sep_len));
    out.push('\n');
    for row in &table.rows {
        let name = llmrace::util::sanitize_control_chars(&row.name);
        let _ = write!(out, "{name:<20}");
        for cell in &row.cells {
            let _ = write!(out, " {cell:>10}");
        }
        if let Some(peak) = &row.peak {
            let _ = write!(out, "  {peak}");
        }
        out.push('\n');
    }
    out
}

fn render_markdown_table(table: &MetricTable<'_>, include_heading: bool) -> String {
    let mut out = String::new();
    if include_heading {
        let _ = write!(out, "\n### {}\n\n", table.title);
    }
    out.push_str("| Provider |");
    for col in table.col_headers {
        let _ = write!(out, " {} |", llmrace::util::md_escape_cell(col));
    }
    if let Some(peak_header) = table.peak_header {
        let _ = write!(out, " {peak_header} |");
    }
    out.push_str("\n|---|");
    for _ in table.col_headers {
        out.push_str("---:|");
    }
    if table.peak_header.is_some() {
        out.push_str("---:|");
    }
    out.push('\n');
    for row in &table.rows {
        let _ = write!(out, "| {} |", llmrace::util::md_escape_cell(&row.name));
        for cell in &row.cells {
            let _ = write!(out, " {} |", llmrace::util::md_escape_cell(cell));
        }
        if let Some(peak) = &row.peak {
            let _ = write!(out, " {} |", llmrace::util::md_escape_cell(peak));
        }
        out.push('\n');
    }
    out
}

fn render_html_table(table: &MetricTable<'_>, include_heading: bool) -> String {
    let mut out = String::new();
    if include_heading {
        let _ = write!(out, "<h2>{}</h2>", llmrace::util::html_escape(table.title));
    }
    out.push_str("<table><tr><th>Provider</th>");
    for col in table.col_headers {
        let _ = write!(out, "<th>{}</th>", llmrace::util::html_escape(col));
    }
    if let Some(peak_header) = table.peak_header {
        let _ = write!(out, "<th>{}</th>", llmrace::util::html_escape(peak_header));
    }
    out.push_str("</tr>");
    for row in &table.rows {
        let _ = write!(
            out,
            "<tr><td>{} ({})</td>",
            llmrace::util::html_escape(&row.name),
            llmrace::util::html_escape(&row.model)
        );
        for cell in &row.cells {
            let _ = write!(out, "<td>{}</td>", llmrace::util::html_escape(cell));
        }
        if let Some(peak) = &row.peak {
            let _ = write!(out, "<td><b>{}</b></td>", llmrace::util::html_escape(peak));
        }
        out.push_str("</tr>");
    }
    out.push_str("</table>");
    out
}

fn render_ramp_html(
    axis: &RampAxis<'_>,
    series: &[SvgSeries],
    primary: &MetricTable<'_>,
    secondary: &[MetricTable<'_>],
) -> String {
    const W: f64 = 760.0;
    const H: f64 = 320.0;
    const PAD: f64 = 44.0;
    const COLORS: [&str; 6] = [
        "#3390ff", "#3fb950", "#d29922", "#f778ba", "#a371f7", "#39c5cf",
    ];

    let max_y = series
        .iter()
        .flat_map(|s| s.points.iter().map(|(_, y)| *y))
        .filter(|v| v.is_finite())
        .fold(1.0, f64::max);
    let max_x = axis
        .x_ticks
        .iter()
        .map(|(x, _)| *x)
        .filter(|v| v.is_finite())
        .fold(0.0, f64::max)
        .max(f64::EPSILON);
    let x_pos = |val: f64| PAD + (val / max_x) * (W - 2.0 * PAD);
    let y_pos = |val: f64| H - PAD - (val / max_y) * (H - 2.0 * PAD);

    let mut svg = format!(
        "<svg viewBox='0 0 {W} {H}' xmlns='http://www.w3.org/2000/svg' role='img' aria-label='saturation curve'>"
    );
    for step in 1..=3 {
        let gv = max_y * step as f64 / 4.0;
        let gy = y_pos(gv);
        let _ = write!(
            svg,
            "<line x1='{PAD}' y1='{gy:.1}' x2='{:.1}' y2='{gy:.1}' stroke='#21262d'/>",
            W - PAD
        );
        let _ = write!(svg, "<text x='{}' y='{gy:.1}'>{gv:.0}</text>", PAD - 6.0);
    }
    for (tick_x, tick_label) in &axis.x_ticks {
        let _ = write!(
            svg,
            "<text x='{:.1}' y='{}' text-anchor='middle'>{}</text>",
            x_pos(*tick_x),
            H - PAD + 14.0,
            llmrace::util::html_escape(tick_label)
        );
    }
    let _ = write!(
        svg,
        "<text x='{PAD}' y='{}'>{}</text><text transform='rotate(-90)' x='{}' y='14'>{}</text>",
        H - 8.0,
        llmrace::util::html_escape(axis.x_label),
        -(H / 2.0),
        llmrace::util::html_escape(axis.y_label),
    );

    let mut legend = String::new();
    for (i, item) in series.iter().enumerate() {
        let color = COLORS[i % COLORS.len()];
        let pts: Vec<String> = item
            .points
            .iter()
            .map(|(xv, yv)| format!("{:.1},{:.1}", x_pos(*xv), y_pos(*yv)))
            .collect();
        let _ = write!(
            svg,
            "<polyline fill='none' stroke='{color}' stroke-width='2' points='{}'/>",
            pts.join(" ")
        );
        for (xv, yv) in &item.points {
            let _ = write!(
                svg,
                "<circle cx='{:.1}' cy='{:.1}' r='3' fill='{color}'/>",
                x_pos(*xv),
                y_pos(*yv)
            );
        }
        let _ = write!(
            legend,
            "<li><span style='color:{color}'>\u{25cf}</span> {} ({})</li>",
            llmrace::util::html_escape(&item.name),
            llmrace::util::html_escape(&item.model)
        );
    }
    svg.push_str("</svg>");

    let mut tables = render_html_table(primary, false);
    for extra in secondary {
        tables.push_str(&render_html_table(extra, true));
    }

    format!(
        "<!DOCTYPE html><html lang='en'><head><meta charset='utf-8'><meta name='viewport' content='width=device-width,initial-scale=1'><title>{}</title><style>:root {{ color-scheme: dark; }}body {{ font-family: ui-monospace, 'SF Mono', Menlo, monospace; background: #0d1117; color: #e6edf3; margin: 0 auto; max-width: 820px; padding: 2rem 1rem; }}h1 {{ color: #3390ff; }} h2 {{ color: #e6edf3; font-size: 1.1rem; margin-top: 2rem; }} svg {{ width: 100%; height: auto; background: #161b22; border: 1px solid #21262d; border-radius: 6px; }}text {{ fill: #8b949e; font-size: 10px; }} table {{ border-collapse: collapse; width: 100%; margin-top: 1rem; }}th, td {{ border: 1px solid #21262d; padding: .3rem .6rem; text-align: left; }} th {{ color: #8b949e; }}ul {{ list-style: none; padding: 0; }} footer {{ color: #484f58; margin-top: 3rem; }}
</style></head><body><h1>\u{1f3c1} {}</h1><p>{}</p>{svg}<ul>{legend}</ul>{tables}<footer>generated with <a style='color:#3390ff' href='https://github.com/dfbustosus/llmrace'>llmrace</a> v{} \u{1f980}</footer></body></html>",
        llmrace::util::html_escape(axis.title),
        llmrace::util::html_escape(axis.title),
        llmrace::util::html_escape(axis.subtitle),
        env!("CARGO_PKG_VERSION"),
    )
}

fn has_request_ttfb_p95(rows: &[RampRow]) -> bool {
    rows.iter()
        .any(|row| row.points.iter().any(|p| p.request_ttfb_p95_ms.is_some()))
}

fn build_ramp_rows(phases: &[RampLevel]) -> Vec<RampRow> {
    let order: Vec<(String, String)> = phases
        .first()
        .map(|p| {
            p.summaries
                .iter()
                .map(|s| (s.name.clone(), s.model.clone()))
                .collect()
        })
        .unwrap_or_default();

    let mut rows = Vec::with_capacity(order.len());
    for (name, model) in order {
        let mut points = Vec::with_capacity(phases.len());
        let mut best: Option<(usize, f64, f64)> = None;
        let mut failure_rate_crosses_at = None;
        for phase in phases {
            let lane = phase
                .summaries
                .iter()
                .find(|s| s.name == name && s.model == model);
            let ok_lane = lane.filter(|s| s.successful());
            let tps = ok_lane.map(|s| s.mean_tokens_per_sec()).unwrap_or(0.0);
            let goodput = ok_lane.map(|s| s.goodput_tokens_per_sec()).unwrap_or(0.0);
            let request_ttfb_p50_ms = ok_lane.and_then(|s| s.request_ttfb_p50_ms());
            let request_ttfb_p95_ms = ok_lane.and_then(|s| s.request_ttfb_p95_ms());
            if best.is_none_or(|(_, _, b)| goodput > b) {
                best = Some((phase.concurrency, tps, goodput));
            }
            if failure_rate_crosses_at.is_none()
                && lane
                    .and_then(|s| s.failure_rate())
                    .is_some_and(|rate| rate > 0.05)
            {
                failure_rate_crosses_at = Some(phase.concurrency);
            }
            points.push(RampPoint {
                concurrency: phase.concurrency,
                tps,
                goodput,
                request_ttfb_p50_ms,
                request_ttfb_p95_ms,
            });
        }
        let (peak_concurrency, peak_tps, peak_goodput) = best.unwrap_or((1, 0.0, 0.0));
        // Flag degradation when any higher concurrency drops >10% below peak goodput.
        let degraded = peak_goodput > 0.0
            && points
                .iter()
                .any(|p| p.concurrency > peak_concurrency && p.goodput < peak_goodput * 0.9);
        rows.push(RampRow {
            name,
            model,
            points,
            peak_concurrency,
            peak_tps,
            peak_goodput,
            failure_rate_crosses_at,
            degraded,
        });
    }
    rows
}

fn build_ramp_json(rows: &[RampRow]) -> Vec<serde_json::Value> {
    let mut ramp_json: Vec<serde_json::Value> = Vec::with_capacity(rows.len());
    for row in rows {
        let mut per_level = serde_json::Map::new();
        let mut ttfb_p50_by_level = serde_json::Map::new();
        let mut ttfb_p95_by_level = serde_json::Map::new();
        for point in &row.points {
            let key = point.concurrency.to_string();
            per_level.insert(key.clone(), serde_json::json!(round1(point.tps)));
            ttfb_p50_by_level.insert(key.clone(), json_opt_round1(point.request_ttfb_p50_ms));
            ttfb_p95_by_level.insert(key, json_opt_round1(point.request_ttfb_p95_ms));
        }
        ramp_json.push(serde_json::json!({
            "provider": row.name,
            "model": row.model,
            "tokens_per_sec_by_concurrency": per_level,
            "request_ttfb_p50_ms_by_concurrency": ttfb_p50_by_level,
            "request_ttfb_p95_ms_by_concurrency": ttfb_p95_by_level,
            "peak_concurrency": row.peak_concurrency,
            "peak_tokens_per_sec": round1(row.peak_tps),
            "peak_goodput_tokens_per_sec": round1(row.peak_goodput),
            "failure_rate_crosses_at": row.failure_rate_crosses_at,
            "degrades_past_peak": row.degraded,
        }));
    }
    ramp_json
}

fn ramp_tables<'a>(
    col_headers: &'a [String],
    rows: &[RampRow],
) -> (MetricTable<'a>, Vec<MetricTable<'a>>) {
    let primary = MetricTable {
        title: "Saturation curve (tokens/s by concurrency)",
        col_headers,
        rows: rows
            .iter()
            .map(|row| MetricTableRow {
                name: row.name.clone(),
                model: row.model.clone(),
                cells: row.points.iter().map(|p| format!("{:.1}", p.tps)).collect(),
                peak: Some(row.peak_label()),
            })
            .collect(),
        peak_header: Some("peak"),
    };
    let mut secondary = Vec::new();
    if has_request_ttfb_p95(rows) {
        secondary.push(MetricTable {
            title: "Request TTFT p95 (ms)",
            col_headers,
            rows: rows
                .iter()
                .map(|row| MetricTableRow {
                    name: row.name.clone(),
                    model: row.model.clone(),
                    cells: row
                        .points
                        .iter()
                        .map(|p| fmt_opt_ms(p.request_ttfb_p95_ms))
                        .collect(),
                    peak: None,
                })
                .collect(),
            peak_header: None,
        });
    }
    (primary, secondary)
}

fn ramp_terminal(levels: &[usize], rows: &[RampRow]) -> String {
    let col_headers: Vec<String> = levels.iter().map(|l| format!("c={l}")).collect();
    let (primary, secondary) = ramp_tables(&col_headers, rows);
    let mut out = render_terminal_table(&primary, false);
    for table in &secondary {
        out.push_str(&render_terminal_table(table, true));
    }
    out
}

fn ramp_markdown_curve(levels: &[usize], rows: &[RampRow]) -> String {
    let col_headers: Vec<String> = levels.iter().map(|l| format!("c={l}")).collect();
    let (primary, secondary) = ramp_tables(&col_headers, rows);
    let mut out = render_markdown_table(&primary, false);
    out.push_str("\n> Peak is the concurrency where goodput is highest. The cells are tokens/s of successful rounds. \u{2b07} flags a goodput drop of more than 10% past that peak. A failure rate above 5% is `failure_rate_crosses_at` in the JSON.\n");
    for table in &secondary {
        out.push_str(&render_markdown_table(table, true));
    }
    out
}

fn ramp_html(levels: &[usize], rows: &[RampRow]) -> String {
    let col_headers: Vec<String> = levels.iter().map(|l| format!("c={l}")).collect();
    let (primary, secondary) = ramp_tables(&col_headers, rows);
    let axis = RampAxis {
        x_ticks: levels.iter().map(|l| (*l as f64, l.to_string())).collect(),
        x_label: "c (concurrency)",
        y_label: "tokens/s",
        title: "llmrace ramp",
        subtitle: "throughput by concurrency \u{2014} peak marks each provider's saturation point (by goodput; \u{2b07} flags >10% post-peak drop)",
    };
    let series: Vec<SvgSeries> = rows
        .iter()
        .map(|row| SvgSeries {
            name: row.name.clone(),
            model: row.model.clone(),
            points: row
                .points
                .iter()
                .map(|p| (p.concurrency as f64, p.tps))
                .collect(),
        })
        .collect();
    render_ramp_html(&axis, &series, &primary, &secondary)
}

fn build_ramp_rps_rows(phases: &[RampRpsLevel]) -> Vec<RampRpsRow> {
    let order: Vec<(String, String)> = phases
        .first()
        .map(|p| {
            p.summaries
                .iter()
                .map(|s| (s.name.clone(), s.model.clone()))
                .collect()
        })
        .unwrap_or_default();

    let mut rows = Vec::with_capacity(order.len());
    for (name, model) in order {
        let mut points = Vec::with_capacity(phases.len());
        let mut best: Option<(f64, f64)> = None;
        let mut failure_rate_crosses_at = None;
        for phase in phases {
            let lane = phase
                .summaries
                .iter()
                .find(|s| s.name == name && s.model == model);
            let ok_lane = lane.filter(|s| s.successful());
            let achieved_rps = lane
                .and_then(|s| s.achieved_rps())
                .filter(|v| v.is_finite() && *v >= 0.0);
            let wall_tps = lane
                .and_then(|s| s.wall_tokens_per_sec())
                .filter(|v| v.is_finite() && *v >= 0.0);
            let request_ttfb_p95_ms = ok_lane.and_then(|s| s.request_ttfb_p95_ms());
            let request_total_p95_ms = ok_lane.and_then(|s| s.request_total_p95_ms());
            let score = wall_tps.unwrap_or(0.0);
            if best.is_none_or(|(_, b)| score > b) {
                best = Some((phase.target_rps, score));
            }
            if failure_rate_crosses_at.is_none()
                && lane
                    .and_then(|s| s.failure_rate())
                    .is_some_and(|rate| rate > 0.05)
            {
                failure_rate_crosses_at = Some(phase.target_rps);
            }
            points.push(RampRpsPoint {
                target_rps: phase.target_rps,
                achieved_rps,
                wall_tps,
                request_ttfb_p95_ms,
                request_total_p95_ms,
            });
        }
        let fallback_rps = phases.first().map(|p| p.target_rps).unwrap_or(0.0);
        let (peak_rps, peak_wall_tps) = best.unwrap_or((fallback_rps, 0.0));
        // Flag degradation when any higher arrival rate drops >10% below peak
        // aggregate wall-clock throughput.
        let degraded = peak_wall_tps > 0.0
            && points.iter().any(|p| {
                p.target_rps > peak_rps && p.wall_tps.unwrap_or(0.0) < peak_wall_tps * 0.9
            });
        rows.push(RampRpsRow {
            name,
            model,
            points,
            peak_rps,
            peak_wall_tps,
            failure_rate_crosses_at,
            degraded,
        });
    }
    rows
}

fn build_ramp_rps_json(rows: &[RampRpsRow]) -> Vec<serde_json::Value> {
    let mut providers = Vec::with_capacity(rows.len());
    for row in rows {
        let mut achieved = serde_json::Map::new();
        let mut wall_tps = serde_json::Map::new();
        let mut ttfb_p95 = serde_json::Map::new();
        let mut total_p95 = serde_json::Map::new();
        for point in &row.points {
            let key = point.target_rps.to_string();
            achieved.insert(key.clone(), json_opt_round2(point.achieved_rps));
            wall_tps.insert(key.clone(), json_opt_round1(point.wall_tps));
            ttfb_p95.insert(key.clone(), json_opt_round1(point.request_ttfb_p95_ms));
            total_p95.insert(key, json_opt_round1(point.request_total_p95_ms));
        }
        providers.push(serde_json::json!({
            "provider": row.name,
            "model": row.model,
            "achieved_rps_by_target_rps": achieved,
            "wall_tokens_per_sec_by_target_rps": wall_tps,
            "request_ttfb_p95_ms_by_target_rps": ttfb_p95,
            "request_total_p95_ms_by_target_rps": total_p95,
            "peak_rps": row.peak_rps,
            "peak_wall_tokens_per_sec": round1(row.peak_wall_tps),
            "failure_rate_crosses_at": row.failure_rate_crosses_at,
            "degraded": row.degraded,
        }));
    }
    providers
}

fn ramp_rps_tables<'a>(
    col_headers: &'a [String],
    rows: &[RampRpsRow],
) -> (MetricTable<'a>, Vec<MetricTable<'a>>) {
    let primary = MetricTable {
        title: "Aggregate throughput (wall tok/s by target RPS)",
        col_headers,
        rows: rows
            .iter()
            .map(|row| MetricTableRow {
                name: row.name.clone(),
                model: row.model.clone(),
                cells: row
                    .points
                    .iter()
                    .map(|p| fmt_opt_f64_1(p.wall_tps))
                    .collect(),
                peak: Some(row.peak_label()),
            })
            .collect(),
        peak_header: Some("peak"),
    };
    let mut secondary = Vec::new();
    if rows
        .iter()
        .any(|r| r.points.iter().any(|p| p.achieved_rps.is_some()))
    {
        secondary.push(MetricTable {
            title: "Achieved RPS",
            col_headers,
            rows: rows
                .iter()
                .map(|row| MetricTableRow {
                    name: row.name.clone(),
                    model: row.model.clone(),
                    cells: row
                        .points
                        .iter()
                        .map(|p| fmt_opt_f64_2(p.achieved_rps))
                        .collect(),
                    peak: None,
                })
                .collect(),
            peak_header: None,
        });
    }
    if rows
        .iter()
        .any(|r| r.points.iter().any(|p| p.request_ttfb_p95_ms.is_some()))
    {
        secondary.push(MetricTable {
            title: "Request TTFT p95 (ms)",
            col_headers,
            rows: rows
                .iter()
                .map(|row| MetricTableRow {
                    name: row.name.clone(),
                    model: row.model.clone(),
                    cells: row
                        .points
                        .iter()
                        .map(|p| fmt_opt_ms(p.request_ttfb_p95_ms))
                        .collect(),
                    peak: None,
                })
                .collect(),
            peak_header: None,
        });
    }
    if rows
        .iter()
        .any(|r| r.points.iter().any(|p| p.request_total_p95_ms.is_some()))
    {
        secondary.push(MetricTable {
            title: "Request Total p95 (ms)",
            col_headers,
            rows: rows
                .iter()
                .map(|row| MetricTableRow {
                    name: row.name.clone(),
                    model: row.model.clone(),
                    cells: row
                        .points
                        .iter()
                        .map(|p| fmt_opt_ms(p.request_total_p95_ms))
                        .collect(),
                    peak: None,
                })
                .collect(),
            peak_header: None,
        });
    }
    (primary, secondary)
}

fn ramp_rps_terminal(levels: &[f64], rows: &[RampRpsRow]) -> String {
    let col_headers: Vec<String> = levels.iter().map(|r| format!("{r} rps")).collect();
    let (primary, secondary) = ramp_rps_tables(&col_headers, rows);
    let mut out = render_terminal_table(&primary, false);
    for table in &secondary {
        out.push_str(&render_terminal_table(table, true));
    }
    out
}

fn ramp_rps_markdown_curve(levels: &[f64], rows: &[RampRpsRow]) -> String {
    let col_headers: Vec<String> = levels.iter().map(|r| format!("{r} rps")).collect();
    let (primary, secondary) = ramp_rps_tables(&col_headers, rows);
    let mut out = render_markdown_table(&primary, false);
    out.push_str("\n> Peak is the target arrival rate where aggregate wall-clock throughput (`wall_tokens_per_sec`) is highest. \u{2b07} flags a throughput drop of more than 10% past that peak. A failure rate above 5% is `failure_rate_crosses_at` in the JSON.\n");
    for table in &secondary {
        out.push_str(&render_markdown_table(table, true));
    }
    out
}

fn ramp_rps_html(levels: &[f64], arrival_name: &str, rows: &[RampRpsRow]) -> String {
    let col_headers: Vec<String> = levels.iter().map(|r| format!("{r} rps")).collect();
    let (primary, secondary) = ramp_rps_tables(&col_headers, rows);
    let x_label = format!("target rps ({arrival_name})");
    let axis = RampAxis {
        x_ticks: levels.iter().map(|r| (*r, r.to_string())).collect(),
        x_label: &x_label,
        y_label: "wall tokens/s",
        title: "llmrace ramp-rps",
        subtitle: "aggregate wall-clock throughput by target arrival rate \u{2014} peak marks each provider's saturation point (\u{2b07} flags >10% post-peak drop)",
    };
    let series: Vec<SvgSeries> = rows
        .iter()
        .map(|row| SvgSeries {
            name: row.name.clone(),
            model: row.model.clone(),
            points: row
                .points
                .iter()
                .map(|p| (p.target_rps, p.wall_tps.unwrap_or(0.0)))
                .collect(),
        })
        .collect();
    render_ramp_html(&axis, &series, &primary, &secondary)
}

/// Parses a `--ramp` level list (`1,2,4,8`): values must be \u{2265} 1 and
/// at least two distinct levels must remain after sorting and deduplication.
pub(crate) fn parse_ramp_levels(spec: &str) -> anyhow::Result<Vec<usize>> {
    let mut levels: Vec<usize> = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let level: usize = part.parse().map_err(|_| {
            anyhow::anyhow!("invalid --ramp level '{part}' (expected integers like 1,2,4,8)")
        })?;
        if level == 0 {
            anyhow::bail!("--ramp levels must be >= 1");
        }
        levels.push(level);
    }
    levels.sort_unstable();
    levels.dedup();
    if levels.len() < 2 {
        anyhow::bail!("--ramp needs at least two distinct concurrency levels");
    }
    Ok(levels)
}

/// Parses a `--ramp-rps` rate list (`0.5,1,2,5`): values must be finite in
/// [`ArrivalMode::MIN_RPS`]..=[`ArrivalMode::MAX_RPS`] and at least two
/// distinct rates must remain after sorting and deduplication.
pub(crate) fn parse_rps_levels(spec: &str) -> anyhow::Result<Vec<f64>> {
    let mut levels: Vec<f64> = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let rate: f64 = part.parse().map_err(|_| {
            anyhow::anyhow!("invalid --ramp-rps rate '{part}' (expected numbers like 0.5,1,2,5)")
        })?;
        ArrivalMode::from_kind_and_rps(None, rate)
            .map_err(|msg| anyhow::anyhow!("invalid --ramp-rps rate '{part}': {msg}"))?;
        levels.push(rate);
    }
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|a, b| a.total_cmp(b).is_eq());
    if levels.len() < 2 {
        anyhow::bail!("--ramp-rps needs at least two distinct arrival rates");
    }
    Ok(levels)
}

fn out_extension(out: &str) -> Option<String> {
    if out == "-" {
        None
    } else {
        Path::new(out)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
    }
}

/// `--ramp`: races every provider at each concurrency level and renders the
/// saturation curve. Returns the process exit code.
pub(crate) async fn ramp_race(mut cfg: RunConfig, levels: &[usize]) -> Result<i32> {
    let max_concurrency = levels.iter().copied().max().unwrap_or(1);
    cfg.client = llmrace::provider::benchmark_client(
        std::time::Duration::from_secs(cfg.bench.timeout_secs),
        max_concurrency,
    )?;

    if !cfg.quiet {
        cfg.status(format!(
            "\u{1f3c1} llmrace v{} ramp — {} providers \u{d7} levels {:?} ({} rounds each)",
            env!("CARGO_PKG_VERSION"),
            cfg.providers.len(),
            levels,
            cfg.bench.runs
        ));
        if cfg.bench.workload.is_empty() {
            cfg.status(format!(
                "   prompt: \"{}\"\n",
                cfg.prompt.replace('\n', " ")
            ));
        } else {
            cfg.status(format!(
                "   workload: {} prompts\n",
                cfg.bench.workload.len()
            ));
        }
    }

    let mut phases: Vec<RampLevel> = Vec::new();
    // Single Ctrl-C guard across all phases: SIGINT finishes the in-flight
    // phase's rounds and skips remaining levels without leaking signal tasks.
    let signal_guard = SignalGuard::install(
        "\u{23f9} interrupt received — finishing in-flight rounds, writing the curve so far…",
    );
    let stop = signal_guard.flag();
    for (idx, level) in levels.iter().enumerate() {
        if stop.load(Ordering::Relaxed) && idx > 0 {
            break;
        }
        if !cfg.quiet {
            cfg.status(format!(
                "\u{25b8} phase {}/{} — concurrency {level}",
                idx + 1,
                levels.len()
            ));
        }
        let mut bench = cfg.bench.clone();
        bench.concurrency = *level;
        let summaries = race_collect(&cfg, Some(bench), true, Arc::clone(&stop)).await?;
        phases.push(RampLevel {
            concurrency: *level,
            summaries,
        });
    }
    drop(signal_guard);

    let completed_levels: Vec<usize> = phases.iter().map(|p| p.concurrency).collect();
    let rows = build_ramp_rows(&phases);
    let curve = ramp_markdown_curve(&completed_levels, &rows);
    let curve_term = ramp_terminal(&completed_levels, &rows);
    let ramp_json = build_ramp_json(&rows);

    if !cfg.quiet {
        cfg.status(format!("\n{curve_term}"));
    }

    // reports: markdown curve section + structured json
    let mut md = String::from("# \u{1f3c1} llmrace ramp\n\n");
    md.push_str(&format!(
        "- **Prompt**: `\"{}\"`\n- **Levels**: {:?}\n- **Rounds per level**: {}\n",
        if cfg.bench.workload.is_empty() {
            llmrace::util::md_escape_cell(&cfg.prompt)
        } else {
            format!("{} prompts", cfg.bench.workload.len())
        },
        levels,
        cfg.bench.runs
    ));
    if let Some(note) = llmrace::report::sampling_note(&cfg.bench.sampling) {
        md.push_str(&note);
    }
    md.push_str("\n## Saturation curve (tokens/s by concurrency)\n\n");
    md.push_str(&curve);

    let out_ext = out_extension(&cfg.out);
    if cfg.out == "-" {
        println!("{md}");
    } else {
        let md_path = match out_ext.as_deref() {
            Some("json" | "html") => crate::report_sibling(&cfg.out, "md"),
            _ => cfg.out.clone(),
        };
        write_atomic(Path::new(&md_path), md.as_bytes())?;
        cfg.status(format!("\u{1f4c4} ramp report saved to {md_path}"));
    }

    if cfg.html || out_ext.as_deref() == Some("html") {
        let h = ramp_html(&completed_levels, &rows);
        let path = crate::report_sibling(&cfg.out, "html");
        write_atomic(Path::new(&path), h.as_bytes())?;
        cfg.status(format!("\u{1f310} ramp html saved to {path}"));
    }

    if cfg.json || out_ext.as_deref() == Some("json") {
        let mut payload = serde_json::json!({
            "tool": "llmrace",
            "version": env!("CARGO_PKG_VERSION"),
            "mode": "ramp",
            "region": cfg.region,
            "prompt": cfg.prompt,
            "runs": cfg.bench.runs,
            "max_tokens": cfg.bench.max_tokens,
            "levels": levels,
            "ramp": ramp_json,
        });
        if let Some(secs) = cfg.bench.duration_secs {
            payload["duration_secs"] = serde_json::json!(secs);
        }
        if let Some(sampling) = llmrace::report::sampling_json(&cfg.bench.sampling) {
            payload["sampling"] = sampling;
        }
        let path = crate::report_sibling(&cfg.out, "json");
        let serialized = serde_json::to_string_pretty(&payload)?;
        write_atomic(Path::new(&path), serialized.as_bytes())?;
        cfg.status(format!("\u{1f4ca} ramp json saved to {path}"));
    }

    if llmrace::gates::all_lanes_failed(
        &phases
            .last()
            .map(|p| p.summaries.clone())
            .unwrap_or_default(),
    ) {
        eprintln!("\n\u{2717} every provider failed at the highest level");
        return Ok(1);
    }
    Ok(0)
}

/// `--ramp-rps`: races every provider at each open-loop arrival rate and
/// renders aggregate wall-clock throughput and tail-latency curves.
pub(crate) async fn ramp_rps_race(mut cfg: RunConfig, levels: &[f64]) -> Result<i32> {
    let arrival_kind = cfg.ramp_rps_arrival;
    let arrival_name = arrival_kind.unwrap_or("constant");
    let max_in_flight = cfg.ramp_rps_max_in_flight;
    if let Some(mif) = max_in_flight {
        ArrivalMode::check_max_in_flight(mif)
            .map_err(|msg| anyhow::anyhow!("--max-in-flight: {msg}"))?;
    }
    let effective_max_in_flight = max_in_flight.unwrap_or(ArrivalMode::DEFAULT_MAX_IN_FLIGHT);
    cfg.client = llmrace::provider::benchmark_client(
        std::time::Duration::from_secs(cfg.bench.timeout_secs),
        effective_max_in_flight,
    )?;

    if !cfg.quiet {
        let per_step = match cfg.bench.duration_secs {
            Some(secs) => format!("{secs}s each"),
            None => format!("{} rounds each", cfg.bench.runs),
        };
        cfg.status(format!(
            "\u{1f3c1} llmrace v{} ramp-rps — {} providers \u{d7} rates {:?} ({arrival_name}, max-in-flight {effective_max_in_flight}, {per_step})",
            env!("CARGO_PKG_VERSION"),
            cfg.providers.len(),
            levels,
        ));
        if cfg.bench.workload.is_empty() {
            cfg.status(format!(
                "   prompt: \"{}\"\n",
                cfg.prompt.replace('\n', " ")
            ));
        } else {
            cfg.status(format!(
                "   workload: {} prompts\n",
                cfg.bench.workload.len()
            ));
        }
    }

    let mut phases: Vec<RampRpsLevel> = Vec::new();
    let signal_guard = SignalGuard::install(
        "\u{23f9} interrupt received — finishing in-flight schedule, writing the curve so far…",
    );
    let stop = signal_guard.flag();
    for (idx, &rate) in levels.iter().enumerate() {
        if stop.load(Ordering::Relaxed) && idx > 0 {
            break;
        }
        if !cfg.quiet {
            cfg.status(format!(
                "\u{25b8} phase {}/{} — {arrival_name} {rate} rps (max-in-flight {effective_max_in_flight})",
                idx + 1,
                levels.len()
            ));
        }
        let mut step_bench = cfg.bench.clone();
        step_bench.concurrency = 1;
        step_bench.arrival_mode = ArrivalMode::from_kind_and_rps(arrival_kind, rate)
            .map_err(|msg| anyhow::anyhow!("{msg}"))?;
        step_bench.max_in_flight = max_in_flight;
        let summaries = race_collect(&cfg, Some(step_bench), true, Arc::clone(&stop)).await?;
        phases.push(RampRpsLevel {
            target_rps: rate,
            summaries,
        });
    }
    drop(signal_guard);

    let completed_levels: Vec<f64> = phases.iter().map(|p| p.target_rps).collect();
    let rows = build_ramp_rps_rows(&phases);
    let curve_md = ramp_rps_markdown_curve(&completed_levels, &rows);
    let curve_term = ramp_rps_terminal(&completed_levels, &rows);
    let providers_json = build_ramp_rps_json(&rows);

    if !cfg.quiet {
        cfg.status(format!("\n{curve_term}"));
    }

    let mut md = String::from("# \u{1f3c1} llmrace ramp-rps\n\n");
    let per_level_md = match cfg.bench.duration_secs {
        Some(secs) => format!("- **Duration per level**: {secs}s\n"),
        None => format!("- **Rounds per level**: {}\n", cfg.bench.runs),
    };
    md.push_str(&format!(
        "- **Prompt**: `\"{}\"`\n- **Arrival**: `{arrival_name}` (max-in-flight `{effective_max_in_flight}`)\n- **RPS levels**: {:?}\n{per_level_md}",
        if cfg.bench.workload.is_empty() {
            llmrace::util::md_escape_cell(&cfg.prompt)
        } else {
            format!("{} prompts", cfg.bench.workload.len())
        },
        completed_levels,
    ));
    if let Some(note) = llmrace::report::sampling_note(&cfg.bench.sampling) {
        md.push_str(&note);
    }
    md.push_str("\n## Saturation curve (aggregate wall tokens/s by target RPS)\n\n");
    md.push_str(&curve_md);

    let out_ext = out_extension(&cfg.out);
    if cfg.out == "-" {
        println!("{md}");
    } else {
        let md_path = match out_ext.as_deref() {
            Some("json" | "html") => crate::report_sibling(&cfg.out, "md"),
            _ => cfg.out.clone(),
        };
        write_atomic(Path::new(&md_path), md.as_bytes())?;
        cfg.status(format!("\u{1f4c4} ramp-rps report saved to {md_path}"));
    }

    if cfg.html || out_ext.as_deref() == Some("html") {
        let h = ramp_rps_html(&completed_levels, arrival_name, &rows);
        let path = crate::report_sibling(&cfg.out, "html");
        write_atomic(Path::new(&path), h.as_bytes())?;
        cfg.status(format!("\u{1f310} ramp-rps html saved to {path}"));
    }

    if cfg.json || out_ext.as_deref() == Some("json") {
        let mut payload = serde_json::json!({
            "tool": "llmrace",
            "version": env!("CARGO_PKG_VERSION"),
            "mode": "ramp_rps",
            "region": cfg.region,
            "prompt": cfg.prompt,
            "runs": cfg.bench.runs,
            "max_tokens": cfg.bench.max_tokens,
            "arrival_mode": arrival_name,
            "max_in_flight": effective_max_in_flight,
            "rps_levels": completed_levels,
            "providers": providers_json,
        });
        if let Some(secs) = cfg.bench.duration_secs {
            payload["duration_secs"] = serde_json::json!(secs);
        }
        if let Some(sampling) = llmrace::report::sampling_json(&cfg.bench.sampling) {
            payload["sampling"] = sampling;
        }
        let path = crate::report_sibling(&cfg.out, "json");
        let serialized = serde_json::to_string_pretty(&payload)?;
        write_atomic(Path::new(&path), serialized.as_bytes())?;
        cfg.status(format!("\u{1f4ca} ramp-rps json saved to {path}"));
    }

    if llmrace::gates::all_lanes_failed(
        &phases
            .last()
            .map(|p| p.summaries.clone())
            .unwrap_or_default(),
    ) {
        eprintln!("\n\u{2717} every provider failed at the highest arrival rate");
        return Ok(1);
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use llmrace::bench::{FailureClass, RequestAttempt, RequestOutcome, RoundFailure, RunMetrics};

    fn make_lane(concurrency: usize, tokens: u64, failed_rounds: usize) -> LaneSummary {
        LaneSummary {
            name: "mock".into(),
            model: "m1".into(),
            runs: vec![RunMetrics {
                total_ms: 1000.0,
                ttfb_ms: 0.0,
                tokens,
                ..RunMetrics::default()
            }],
            failures: (0..failed_rounds)
                .map(|_| RoundFailure {
                    task_checked: false,
                    requests: Vec::new(),
                    elapsed_ms: 1000.0,
                    class: FailureClass::Server,
                    attempts: 1,
                    message: "503".into(),
                    prompt_id: String::new(),
                })
                .collect(),
            concurrency,
            ..LaneSummary::default()
        }
    }

    fn make_lane_with_request_ttfb(
        name: &str,
        concurrency: usize,
        tokens: u64,
        ttfbs: &[f64],
    ) -> LaneSummary {
        let requests = ttfbs
            .iter()
            .map(|&ttfb_ms| RequestOutcome {
                elapsed_ms: 1000.0,
                attempts: vec![RequestAttempt::Success(RunMetrics {
                    total_ms: 1000.0,
                    ttfb_ms,
                    tokens: tokens / ttfbs.len().max(1) as u64,
                    ..RunMetrics::default()
                })],
            })
            .collect();
        LaneSummary {
            name: name.into(),
            model: "m1".into(),
            runs: vec![RunMetrics {
                requests,
                total_ms: 1000.0,
                ttfb_ms: ttfbs.first().copied().unwrap_or(0.0),
                tokens,
                ..RunMetrics::default()
            }],
            concurrency,
            ..LaneSummary::default()
        }
    }

    fn make_open_loop_lane(
        name: &str,
        measured_wall_ms: f64,
        tokens_per_run: u64,
        run_count: usize,
        ttfb_ms: f64,
        total_ms: f64,
        failed_rounds: usize,
    ) -> LaneSummary {
        let runs = (0..run_count)
            .map(|_| RunMetrics {
                requests: vec![RequestOutcome {
                    elapsed_ms: total_ms,
                    attempts: vec![RequestAttempt::Success(RunMetrics {
                        total_ms,
                        ttfb_ms,
                        tokens: tokens_per_run,
                        ..RunMetrics::default()
                    })],
                }],
                total_ms,
                ttfb_ms,
                tokens: tokens_per_run,
                ..RunMetrics::default()
            })
            .collect();
        let failures = (0..failed_rounds)
            .map(|_| RoundFailure {
                task_checked: false,
                requests: Vec::new(),
                elapsed_ms: total_ms,
                class: FailureClass::Server,
                attempts: 1,
                message: "503".into(),
                prompt_id: String::new(),
            })
            .collect();
        LaneSummary {
            name: name.into(),
            model: "m1".into(),
            runs,
            failures,
            concurrency: 1,
            measured_wall_ms: Some(measured_wall_ms),
            ..LaneSummary::default()
        }
    }

    fn make_failed_lane(name: &str, concurrency: usize) -> LaneSummary {
        LaneSummary {
            name: name.into(),
            model: "m1".into(),
            runs: Vec::new(),
            failures: vec![RoundFailure {
                task_checked: false,
                requests: Vec::new(),
                elapsed_ms: 1000.0,
                class: FailureClass::Server,
                attempts: 1,
                message: "503".into(),
                prompt_id: String::new(),
            }],
            error: Some("503".into()),
            concurrency,
            ..LaneSummary::default()
        }
    }

    #[test]
    fn ramp_rows_and_html_use_goodput_peak_and_degradation_flag() {
        // c=1: 100 tok/s, 0 failures => goodput 100.0
        // c=4: 120 tok/s, 1 failure (50% success) => goodput 60.0 (degraded >10% below peak!)
        let phases = vec![
            RampLevel {
                concurrency: 1,
                summaries: vec![make_lane(1, 100, 0)],
            },
            RampLevel {
                concurrency: 4,
                summaries: vec![make_lane(4, 120, 1)],
            },
        ];
        let rows = build_ramp_rows(&phases);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].peak_concurrency, 1);
        assert!((rows[0].peak_goodput - 100.0).abs() < 0.1);
        assert!(rows[0].degraded);
        assert_eq!(rows[0].failure_rate_crosses_at, Some(4));

        let html = ramp_html(&[1, 4], &rows);
        assert!(html.contains("<b>c=1 (100.0) \u{2b07}</b>"), "{html}");
    }

    #[test]
    fn ramp_points_collect_request_ttfb_percentiles_and_json_fields() {
        // [10, 20, 30, 40, 100] -> p50 = 30.0, p95 = 88.0 (linear interpolation).
        let phases = vec![
            RampLevel {
                concurrency: 1,
                summaries: vec![make_lane_with_request_ttfb(
                    "mock",
                    1,
                    100,
                    &[10.0, 20.0, 30.0, 40.0, 100.0],
                )],
            },
            RampLevel {
                concurrency: 4,
                summaries: vec![make_failed_lane("mock", 4)],
            },
        ];
        let rows = build_ramp_rows(&phases);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].points.len(), 2);

        let p0 = &rows[0].points[0];
        assert_eq!(p0.concurrency, 1);
        let p50 = p0.request_ttfb_p50_ms.expect("p50 present at c=1");
        let p95 = p0.request_ttfb_p95_ms.expect("p95 present at c=1");
        assert!((p50 - 30.0).abs() < 1e-6, "got {p50}");
        assert!((p95 - 88.0).abs() < 1e-6, "got {p95}");

        let p1 = &rows[0].points[1];
        assert_eq!(p1.concurrency, 4);
        assert!(p1.request_ttfb_p50_ms.is_none());
        assert!(p1.request_ttfb_p95_ms.is_none());

        let json = build_ramp_json(&rows);
        assert_eq!(json.len(), 1);
        let entry = &json[0];
        assert_eq!(entry["request_ttfb_p50_ms_by_concurrency"]["1"], 30.0);
        assert!(entry["request_ttfb_p50_ms_by_concurrency"]["4"].is_null());
        assert_eq!(entry["request_ttfb_p95_ms_by_concurrency"]["1"], 88.0);
        assert!(entry["request_ttfb_p95_ms_by_concurrency"]["4"].is_null());
    }

    #[test]
    fn ramp_html_escapes_sub_millisecond_ttfb_and_handles_missing() {
        let phases = vec![
            RampLevel {
                concurrency: 1,
                summaries: vec![make_lane_with_request_ttfb("edge<1>", 1, 100, &[0.4])],
            },
            RampLevel {
                concurrency: 4,
                summaries: vec![make_failed_lane("edge<1>", 4)],
            },
        ];
        let rows = build_ramp_rows(&phases);
        let html = ramp_html(&[1, 4], &rows);
        assert!(html.contains("<h2>Request TTFT p95 (ms)</h2>"), "{html}");
        assert!(html.contains("<td>&lt;1</td>"), "{html}");
        assert!(!html.contains("<td><1</td>"), "raw '<1' in HTML: {html}");
        assert!(html.contains("<td>\u{2014}</td>"), "{html}");
        assert!(html.contains("edge&lt;1&gt;"), "{html}");
    }

    #[test]
    fn ramp_markdown_and_terminal_render_ttfb_table_and_sanitize_labels() {
        let phases = vec![
            RampLevel {
                concurrency: 1,
                summaries: vec![make_lane_with_request_ttfb(
                    "acme|edge\x1b[31m",
                    1,
                    100,
                    &[0.4],
                )],
            },
            RampLevel {
                concurrency: 4,
                summaries: vec![make_failed_lane("acme|edge\x1b[31m", 4)],
            },
        ];
        let rows = build_ramp_rows(&phases);

        let md = ramp_markdown_curve(&[1, 4], &rows);
        assert!(md.contains("### Request TTFT p95 (ms)"), "{md}");
        assert!(
            md.contains("| acme\\|edge[31m | &lt;1 | \u{2014} |"),
            "{md}"
        );
        assert!(!md.contains('\x1b'), "{md}");

        let term = ramp_terminal(&[1, 4], &rows);
        assert!(term.contains("Request TTFT p95 (ms)"), "{term}");
        assert!(term.contains("<1"), "{term}");
        assert!(term.contains('\u{2014}'), "{term}");
        assert!(!term.contains('\x1b'), "{term}");

        // When no concurrency level has TTFT p95 data, omit the secondary table.
        let empty_phases = vec![RampLevel {
            concurrency: 1,
            summaries: vec![make_failed_lane("mock", 1)],
        }];
        let empty_rows = build_ramp_rows(&empty_phases);
        assert!(!ramp_terminal(&[1], &empty_rows).contains("Request TTFT p95 (ms)"));
        assert!(!ramp_markdown_curve(&[1], &empty_rows).contains("Request TTFT p95 (ms)"));
        assert!(!ramp_html(&[1], &empty_rows).contains("Request TTFT p95 (ms)"));
    }

    #[test]
    fn parse_rps_levels_sorts_dedups_and_validates_bounds() {
        assert_eq!(
            parse_rps_levels("5, 0.5, 2, 1.0, 1").unwrap(),
            vec![0.5, 1.0, 2.0, 5.0]
        );
        assert_eq!(
            parse_rps_levels("0.01,10000").unwrap(),
            vec![0.01, 10_000.0]
        );
        for bad in [
            "", "1.0", "2,2.0", "0,1", "-1,2", "0.005,1", "1,10001", "NaN,1", "inf,1", "abc,2",
        ] {
            assert!(
                parse_rps_levels(bad).is_err(),
                "must reject invalid --ramp-rps spec '{bad}'"
            );
        }
    }

    #[test]
    fn ramp_rps_rows_evaluate_wall_throughput_peak_degradation_and_json() {
        // 1 rps: 2 runs * 100 tok over 2000ms wall => 100 wall tok/s, 1.0 achieved rps
        // 2 rps: 4 runs * 100 tok over 2000ms wall => 200 wall tok/s, 2.0 achieved rps (peak!)
        // 5 rps: 2 runs * 100 tok + 2 failures over 2000ms wall => 100 wall tok/s (degraded >10%!)
        let phases = vec![
            RampRpsLevel {
                target_rps: 1.0,
                summaries: vec![make_open_loop_lane("mock", 2000.0, 100, 2, 40.0, 300.0, 0)],
            },
            RampRpsLevel {
                target_rps: 2.0,
                summaries: vec![make_open_loop_lane("mock", 2000.0, 100, 4, 55.0, 350.0, 0)],
            },
            RampRpsLevel {
                target_rps: 5.0,
                summaries: vec![make_open_loop_lane("mock", 2000.0, 100, 2, 180.0, 900.0, 2)],
            },
        ];
        let rows = build_ramp_rps_rows(&phases);
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.peak_rps, 2.0);
        assert!((row.peak_wall_tps - 200.0).abs() < 0.1);
        assert!(row.degraded);
        assert_eq!(row.failure_rate_crosses_at, Some(5.0));

        let json = build_ramp_rps_json(&rows);
        assert_eq!(json.len(), 1);
        let entry = &json[0];
        assert_eq!(entry["provider"], "mock");
        assert_eq!(entry["peak_rps"], 2.0);
        assert_eq!(entry["peak_wall_tokens_per_sec"], 200.0);
        assert_eq!(entry["degraded"], true);
        assert_eq!(entry["failure_rate_crosses_at"], 5.0);
        assert_eq!(entry["wall_tokens_per_sec_by_target_rps"]["1"], 100.0);
        assert_eq!(entry["wall_tokens_per_sec_by_target_rps"]["2"], 200.0);
        assert_eq!(entry["wall_tokens_per_sec_by_target_rps"]["5"], 100.0);
        assert_eq!(entry["achieved_rps_by_target_rps"]["1"], 1.0);
        assert_eq!(entry["achieved_rps_by_target_rps"]["2"], 2.0);
        assert_eq!(entry["request_ttfb_p95_ms_by_target_rps"]["5"], 180.0);
        assert_eq!(entry["request_total_p95_ms_by_target_rps"]["5"], 900.0);

        let levels = [1.0, 2.0, 5.0];
        let term = ramp_rps_terminal(&levels, &rows);
        assert!(term.contains("2 rps (200.0) \u{2b07}"), "{term}");
        assert!(term.contains("Achieved RPS"), "{term}");
        assert!(term.contains("Request TTFT p95 (ms)"), "{term}");
        assert!(term.contains("Request Total p95 (ms)"), "{term}");

        let md = ramp_rps_markdown_curve(&levels, &rows);
        assert!(md.contains("### Achieved RPS"), "{md}");
        assert!(md.contains("### Request TTFT p95 (ms)"), "{md}");
        assert!(md.contains("### Request Total p95 (ms)"), "{md}");

        let html = ramp_rps_html(&levels, "poisson", &rows);
        assert!(html.contains("llmrace ramp-rps"), "{html}");
        assert!(html.contains("target rps (poisson)"), "{html}");
        assert!(html.contains("<b>2 rps (200.0) \u{2b07}</b>"), "{html}");
        assert!(html.contains("<h2>Achieved RPS</h2>"), "{html}");
        assert!(html.contains("<h2>Request Total p95 (ms)</h2>"), "{html}");
    }
}
