//! Shareable standalone SVG race cards (`--card`) and Pareto frontier
//! scatter plots embedded in HTML reports.
//!
//! All coordinates are validated to be finite and all untrusted strings pass
//! through [`crate::util::xml_escape`] so generated SVGs are valid XML 1.0
//! with zero external fonts, images, or JavaScript.

use super::{lane_label, rank, sampling_inline, top_two_significance};
use crate::bench::LaneSummary;
use crate::stats::fmt_ms;

const CARD_WIDTH: f64 = 920.0;
const MAX_CARD_LANES: usize = 12;
const MAX_PARETO_POINTS: usize = 32;

/// Renders a standalone dark-theme SVG summary card suitable for sharing in
/// GitHub PRs, blog posts, READMEs, and social feeds.
///
/// `scored` carries the composite podium lanes (from `--winner`); pass an
/// empty slice to omit podium scores.
#[must_use]
pub fn svg_card(
    summaries: &[LaneSummary],
    prompt: &str,
    runs: usize,
    max_tokens: u64,
    scored: &[crate::score::Scored],
) -> String {
    let groups: Vec<(Option<String>, Vec<crate::score::Scored>)> = if scored.is_empty() {
        Vec::new()
    } else {
        vec![(None, scored.to_vec())]
    };
    svg_card_with_sampling(summaries, prompt, runs, max_tokens, &groups, None)
}

/// Optional metadata stamped onto a standalone SVG race card (`--card`).
#[derive(Debug, Default)]
pub struct SvgCardOptions<'a> {
    /// Optional inline sampling controls shown in the header metadata line.
    pub sampling: Option<&'a crate::provider::Sampling>,
    /// Optional hardware/environment badge (e.g. `Apple M4 Max · 64GB`) stamped
    /// into the card header (`--tag`).
    pub tag: Option<&'a str>,
    /// Optional monthly request volume (`--monthly-requests`) used to render a
    /// projected migration ROI callout bar beneath the Welch verdict.
    pub monthly_requests: Option<u64>,
    /// Optional SLO breaches evaluated for the race (`--slo`). Breaching lanes
    /// are marked with a red `SLO` badge, placed after SLO-compliant lanes, and
    /// accompanied by a card-level SLO failure banner so failing gates never
    /// render green.
    pub slo_breaches: &'a [crate::gates::SloBreach],
}

/// Like [`svg_card`], with grouped podiums (for `--sweep`) and an optional
/// inline sampling summary in the header.
#[must_use]
pub fn svg_card_with_sampling(
    summaries: &[LaneSummary],
    prompt: &str,
    runs: usize,
    max_tokens: u64,
    groups: &[(Option<String>, Vec<crate::score::Scored>)],
    sampling: Option<&crate::provider::Sampling>,
) -> String {
    svg_card_with_options(
        summaries,
        prompt,
        runs,
        max_tokens,
        groups,
        &SvgCardOptions {
            sampling,
            ..SvgCardOptions::default()
        },
    )
}

/// Horizontal layout of the card's metric columns, shared by the header and
/// every lane row so they cannot drift apart.
///
/// The compact variant (used only when a dedicated PASS column is shown next
/// to PODIUM) shrinks the goodput bar and shifts the numeric columns left to
/// make room; all other cards keep the original positions.
struct CardCols {
    bar_w: f64,
    goodput_x: f64,
    ttft_x: f64,
    p95_x: f64,
    pass_x: Option<f64>,
    cost_x: f64,
    right_x: f64,
}

impl CardCols {
    fn new(show_pass_col: bool) -> Self {
        if show_pass_col {
            Self {
                bar_w: 140.0,
                goodput_x: 458.0,
                ttft_x: 566.0,
                p95_x: 640.0,
                pass_x: Some(716.0),
                cost_x: 806.0,
                right_x: 886.0,
            }
        } else {
            Self {
                bar_w: 172.0,
                goodput_x: 490.0,
                ttft_x: 608.0,
                p95_x: 686.0,
                pass_x: None,
                cost_x: 782.0,
                right_x: 886.0,
            }
        }
    }
}

/// Task pass count for a card cell: `ok/n`, or a whole percentage once `n`
/// would be too wide for its column. `n == 0` has no meaningful rate.
fn pass_text(ok: usize, n: usize) -> String {
    if n == 0 {
        "\u{2014}".to_string()
    } else if n <= 999 {
        format!("{ok}/{n}")
    } else {
        format!("{}%", (ok.saturating_mul(100) / n).min(100))
    }
}

struct CardRow<'a> {
    summary: &'a LaneSummary,
    score: Option<f64>,
    slo_failed: bool,
}

/// Orders lanes for the SVG card and reports whether single-group composite
/// podium ordering is active.
///
/// Tier 0: successful SLO-compliant lanes.
/// Tier 1: successful SLO-breaching lanes (soft-disqualified).
/// Tier 2: failed lanes (`ERR`).
///
/// Within tiers 0 and 1, a single-variant race with a populated podium orders
/// by finite podium score descending (tie-broken by goodput descending, failed
/// rounds ascending, then original rank order) so row `#1` never contradicts a
/// higher PODIUM score on row `#2`. Otherwise (no `--winner`, or multi-variant
/// `--sweep` where podiums cannot be compared across prompts), goodput order
/// from [`rank`] is preserved within each tier.
fn order_card_lanes<'a>(
    summaries: &'a [LaneSummary],
    groups: &[(Option<String>, Vec<crate::score::Scored>)],
    slo_breaches: &[crate::gates::SloBreach],
) -> (Vec<CardRow<'a>>, bool) {
    let single_variant = summaries
        .first()
        .is_some_and(|first| summaries.iter().all(|s| s.variant == first.variant));

    // Built in `rank(summaries)` order (goodput desc -> failure_rate asc ->
    // input order), then failed lanes; `slice::sort_by` is stable so ties
    // inherit `rank()`'s exact tie-breaking without duplicating it.
    let mut rows: Vec<CardRow<'a>> = rank(summaries)
        .into_iter()
        .chain(summaries.iter().filter(|s| !s.successful()))
        .map(|summary| {
            let label = lane_label(summary, summaries);
            let score = crate::score::find_score_for_lane(groups, summary, &label);
            let slo_failed = crate::gates::lane_breached(summary, slo_breaches);
            CardRow {
                summary,
                score,
                slo_failed,
            }
        })
        .collect();

    let podium_ordered = single_variant
        && rows
            .iter()
            .any(|r| r.summary.successful() && r.score.is_some());

    rows.sort_by(|a, b| {
        let tier = |r: &CardRow<'_>| -> u8 {
            if !r.summary.successful() {
                2
            } else if r.slo_failed {
                1
            } else {
                0
            }
        };
        let ord = tier(a).cmp(&tier(b));
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
        if podium_ordered && tier(a) < 2 {
            return match (a.score, b.score) {
                (Some(sa), Some(sb)) => sb.total_cmp(&sa),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            };
        }
        std::cmp::Ordering::Equal
    });

    (rows, podium_ordered)
}

/// Builds a sanitized, pre-truncated summary banner whenever any SLO breach
/// occurred (including omitted lane #13+ or global policy/race breaches).
fn format_slo_banner(breaches: &[crate::gates::SloBreach]) -> Option<String> {
    let first = breaches.first()?;
    let name = crate::util::sanitize_control_chars(&first.name);
    let model = crate::util::sanitize_control_chars(&first.model);
    let metric = crate::util::sanitize_control_chars(&first.metric);
    let detail = crate::util::sanitize_control_chars(&first.detail);
    let target = if model.is_empty() {
        name
    } else {
        format!("{name}/{model}")
    };
    let rule = if metric.is_empty() {
        detail
    } else {
        format!("{metric}: {detail}")
    };
    let raw = if breaches.len() == 1 {
        format!("SLO FAILED \u{00b7} {target} \u{2014} {rule}")
    } else {
        format!(
            "SLO FAILED ({} breaches) \u{00b7} {target} \u{2014} {rule}",
            breaches.len()
        )
    };
    Some(truncate_chars(&raw, 108))
}

/// Renders a standalone dark-theme SVG summary card with grouped podiums,
/// optional sampling metadata, optional hardware/environment tag badge, and
/// optional monthly ROI callout.
#[must_use]
pub fn svg_card_with_options(
    summaries: &[LaneSummary],
    prompt: &str,
    runs: usize,
    max_tokens: u64,
    groups: &[(Option<String>, Vec<crate::score::Scored>)],
    opts: &SvgCardOptions<'_>,
) -> String {
    let (ordered, podium_ordered) = order_card_lanes(summaries, groups, opts.slo_breaches);
    let omitted = ordered.len().saturating_sub(MAX_CARD_LANES);
    let shown: Vec<CardRow<'_>> = ordered.into_iter().take(MAX_CARD_LANES).collect();

    let any_task = shown.iter().any(|r| r.summary.task_pass().is_some());
    let any_cpp = shown.iter().any(|r| {
        r.summary
            .cost_per_pass_usd()
            .is_some_and(|v| v.is_finite() && v >= 0.0)
    });
    let any_cost = shown.iter().any(|r| {
        r.summary
            .cost_per_run_usd()
            .is_some_and(|v| v.is_finite() && v >= 0.0)
    });
    let any_podium = groups.iter().any(|(_, lanes)| !lanes.is_empty());
    // Without a podium the right-hand column already shows PASS, so a second
    // PASS column is only added next to PODIUM.
    let show_pass_col = any_podium && any_task;
    let cols = CardCols::new(show_pass_col);

    let max_goodput = shown
        .iter()
        .filter(|r| r.summary.successful())
        .map(|r| finite_nonneg(r.summary.goodput_tokens_per_sec()))
        .fold(0.0_f64, f64::max)
        .max(1.0);

    let verdict = top_two_significance(summaries).map(|(a, b, delta, p, significant)| {
        let a_clean = truncate_chars(short_verdict_name(&a), 26);
        let b_clean = truncate_chars(short_verdict_name(&b), 26);
        if significant {
            format!(
                "Welch t-test: {a_clean} vs {b_clean} \u{2014} \u{0394} {delta:+.0} ms, statistically significant ({})",
                crate::stats::significant_p(p)
            )
        } else {
            format!(
                "Welch t-test: {a_clean} vs {b_clean} \u{2014} \u{0394} {delta:+.0} ms, not significant (p = {p:.2}) \u{2014} gap could be noise"
            )
        }
    });

    let roi_line = opts
        .monthly_requests
        .and_then(|vol| super::monthly_roi(summaries, vol))
        .and_then(|roi| roi.headline())
        .map(|h| truncate_chars(&h, 112));

    let slo_banner = format_slo_banner(opts.slo_breaches);
    let tag_badge = super::clean_tag(opts.tag).map(|s| truncate_chars(&s, 32));

    let row_h = 52.0;
    let header_h = 108.0;
    let table_head_h = 28.0;
    let lanes_count = shown.len().max(1);
    let lanes_h = lanes_count as f64 * row_h;
    let omitted_h = if omitted > 0 { 22.0 } else { 0.0 };
    let slo_h = if slo_banner.is_some() { 40.0 } else { 0.0 };
    let verdict_h = if verdict.is_some() { 44.0 } else { 8.0 };
    let roi_h = if roi_line.is_some() { 40.0 } else { 0.0 };
    let footer_h = 34.0;
    let total_h =
        header_h + table_head_h + lanes_h + omitted_h + slo_h + verdict_h + roi_h + footer_h;

    let prompt_preview = truncate_chars(prompt, if tag_badge.is_some() { 56 } else { 82 });
    let sampling_text = opts
        .sampling
        .and_then(sampling_inline)
        .map(|inline| format!(" \u{00b7} {}", truncate_chars(&inline, 48)))
        .unwrap_or_default();
    let meta_line = format!(
        "{runs} runs \u{00b7} max {max_tokens} tok{sampling_text} \u{00b7} {}",
        crate::util::today_utc()
    );

    let mut out = String::with_capacity(4096);
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {CARD_WIDTH:.0} {total_h:.0}\" width=\"{CARD_WIDTH:.0}\" height=\"{total_h:.0}\" role=\"img\" aria-label=\"llmrace benchmark card\">\n\
<defs>\n\
  <linearGradient id=\"card-bg\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\"><stop offset=\"0%\" stop-color=\"#090a0f\"/><stop offset=\"100%\" stop-color=\"#101420\"/></linearGradient>\n\
  <linearGradient id=\"bar-win\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"0\"><stop offset=\"0%\" stop-color=\"#059669\"/><stop offset=\"100%\" stop-color=\"#34d399\"/></linearGradient>\n\
  <linearGradient id=\"bar-lane\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"0\"><stop offset=\"0%\" stop-color=\"#2563eb\"/><stop offset=\"100%\" stop-color=\"#38bdf8\"/></linearGradient>\n\
</defs>\n\
<style>\n\
  .bg {{ fill: url(#card-bg); }}\n\
  .card {{ fill: #0f1219; stroke: #232838; stroke-width: 1.25; }}\n\
  .row-win {{ fill: #10b981; fill-opacity: 0.08; stroke: #10b981; stroke-opacity: 0.34; stroke-width: 1; }}\n\
  .row {{ fill: #151924; stroke: #232838; stroke-width: 1; }}\n\
  .title {{ fill: #f8fafc; font: 800 21px -apple-system, BlinkMacSystemFont, 'Inter', 'Segoe UI', sans-serif; letter-spacing: -0.02em; }}\n\
  .accent {{ fill: #38bdf8; }}\n\
  .meta {{ fill: #94a3b8; font: 500 12px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .prompt {{ fill: #cbd5e1; font: 400 12px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .th {{ fill: #64748b; font: 700 10.5px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; letter-spacing: 0.6px; }}\n\
  .lane {{ fill: #f8fafc; font: 700 13px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .model {{ fill: #64748b; font: 500 10.5px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .num {{ fill: #e2e8f0; font: 500 12px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .ttft {{ fill: #fbbf24; font: 500 12px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .win {{ fill: #34d399; font: 700 12.5px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .fail {{ fill: #fb7185; font: 600 12px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .track {{ fill: #1e2433; }}\n\
  .divider {{ stroke: #1e2433; stroke-width: 1; }}\n\
  .verdict-box {{ fill: #0a0d14; stroke: #232838; stroke-width: 1; }}\n\
  .verdict {{ fill: #cbd5e1; font: 500 12px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .roi-box {{ fill: #052e16; fill-opacity: 0.55; stroke: #10b981; stroke-opacity: 0.42; stroke-width: 1; }}\n\
  .roi {{ fill: #34d399; font: 600 12px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .slo-box {{ fill: #3b0a1a; fill-opacity: 0.65; stroke: #fb7185; stroke-opacity: 0.50; stroke-width: 1; }}\n\
  .slo {{ fill: #fda4af; font: 600 12px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .tag-pill {{ fill: #0f1d33; stroke: #38bdf8; stroke-opacity: 0.45; stroke-width: 1; }}\n\
  .tag-text {{ fill: #7dd3fc; font: 600 11px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
  .footer {{ fill: #64748b; font: 500 11px ui-monospace, 'SF Mono', Menlo, Consolas, monospace; }}\n\
</style>\n\
<rect class=\"bg\" width=\"{CARD_WIDTH:.0}\" height=\"{total_h:.0}\" rx=\"16\"/>\n\
<rect class=\"card\" x=\"12\" y=\"12\" width=\"{:.0}\" height=\"{:.0}\" rx=\"12\"/>\n",
        CARD_WIDTH - 24.0,
        total_h - 24.0,
    ));

    // Header with geometric brand mark
    out.push_str(
        "<g transform=\"translate(32, 26)\">\n\
  <rect width=\"26\" height=\"26\" rx=\"7\" fill=\"#151924\" stroke=\"#ffffff\" stroke-opacity=\"0.14\"/>\n\
  <rect x=\"5\" y=\"6.5\" width=\"12\" height=\"3\" rx=\"1.5\" fill=\"url(#bar-win)\"/>\n\
  <circle cx=\"19.5\" cy=\"8\" r=\"1.5\" fill=\"#6ee7b7\"/>\n\
  <rect x=\"5\" y=\"11.5\" width=\"10.5\" height=\"3\" rx=\"1.5\" fill=\"url(#bar-lane)\"/>\n\
  <rect x=\"5\" y=\"16.5\" width=\"7\" height=\"3\" rx=\"1.5\" fill=\"#64748b\"/>\n\
</g>\n\
<text class=\"title\" x=\"68\" y=\"46\">llmrace <tspan class=\"accent\" font-weight=\"600\" font-size=\"15\">benchmark</tspan></text>\n",
    );
    out.push_str(&format!(
        "<text class=\"meta\" x=\"{:.0}\" y=\"44\" text-anchor=\"end\">{}</text>\n\
<text class=\"prompt\" x=\"32\" y=\"75\">Prompt: {}</text>\n",
        CARD_WIDTH - 32.0,
        crate::util::xml_escape(&meta_line),
        crate::util::xml_escape(&prompt_preview),
    ));
    if let Some(tag) = &tag_badge {
        let pill_w = (tag.chars().count() as f64 * 6.8 + 20.0).clamp(60.0, 264.0);
        let pill_x = CARD_WIDTH - 32.0 - pill_w;
        out.push_str(&format!(
            "<rect class=\"tag-pill\" x=\"{pill_x:.0}\" y=\"59\" width=\"{pill_w:.0}\" height=\"23\" rx=\"6\"/>\n\
<text class=\"tag-text\" x=\"{:.0}\" y=\"74\">{}</text>\n",
            pill_x + 10.0,
            crate::util::xml_escape(tag),
        ));
    }
    out.push_str(&format!(
        "<line class=\"divider\" x1=\"32\" y1=\"92\" x2=\"{:.0}\" y2=\"92\"/>\n",
        CARD_WIDTH - 32.0,
    ));

    // Column headers
    let head_y = header_h + 10.0;
    let cost_header = if any_cpp {
        "$/PASS"
    } else if any_cost {
        "COST/RUN"
    } else {
        ""
    };
    let right_header = if any_podium && podium_ordered {
        "PODIUM \u{25bc}"
    } else if any_podium {
        "PODIUM"
    } else if any_task {
        "PASS"
    } else {
        "FAIL"
    };
    let pass_header = cols.pass_x.map_or_else(String::new, |x| {
        format!(
            "<text class=\"th\" x=\"{x:.0}\" y=\"{head_y:.1}\" text-anchor=\"end\">PASS</text>\n"
        )
    });
    out.push_str(&format!(
        "<text class=\"th\" x=\"32\" y=\"{head_y:.1}\">LANE</text>\n\
<text class=\"th\" x=\"308\" y=\"{head_y:.1}\">GOODPUT (TOK/S)</text>\n\
<text class=\"th\" x=\"{:.0}\" y=\"{head_y:.1}\" text-anchor=\"end\">TTFT</text>\n\
<text class=\"th\" x=\"{:.0}\" y=\"{head_y:.1}\" text-anchor=\"end\">P95</text>\n\
{pass_header}\
<text class=\"th\" x=\"{:.0}\" y=\"{head_y:.1}\" text-anchor=\"end\">{cost_header}</text>\n\
<text class=\"th\" x=\"{:.0}\" y=\"{head_y:.1}\" text-anchor=\"end\">{right_header}</text>\n",
        cols.ttft_x, cols.p95_x, cols.cost_x, cols.right_x
    ));

    // Lane rows
    let start_y = header_h + table_head_h;
    if shown.is_empty() {
        out.push_str(&format!(
            "<text class=\"meta\" x=\"32\" y=\"{:.1}\">No lanes recorded.</text>\n",
            start_y + 24.0
        ));
    } else {
        for (i, row) in shown.iter().enumerate() {
            let s = row.summary;
            let y = start_y + i as f64 * row_h;
            let is_winner = i == 0 && s.successful() && !row.slo_failed;
            let rank_badge = if !s.successful() {
                "ERR".to_string()
            } else if row.slo_failed {
                "SLO".to_string()
            } else {
                format!("#{}", i + 1)
            };
            let (headline, subline) = card_lane_display(s, summaries);
            let name_short = truncate_chars(&headline, 28);
            let model_short = truncate_chars(&subline, 34);

            let row_cls = if is_winner { "row-win" } else { "row" };
            let rank_cls = if !s.successful() || row.slo_failed {
                "fail"
            } else if is_winner {
                "win"
            } else {
                "meta"
            };
            out.push_str(&format!(
                "<rect class=\"{row_cls}\" x=\"26\" y=\"{:.1}\" width=\"{:.0}\" height=\"44\" rx=\"9\"/>\n\
<text class=\"{rank_cls}\" x=\"40\" y=\"{:.1}\">{rank_badge}</text>\n\
<text class=\"lane\" x=\"72\" y=\"{:.1}\">{}</text>\n\
<text class=\"model\" x=\"72\" y=\"{:.1}\">{}</text>\n",
                y + 2.0,
                CARD_WIDTH - 52.0,
                y + 23.0,
                y + 21.0,
                crate::util::xml_escape(&name_short),
                y + 37.0,
                crate::util::xml_escape(&model_short),
            ));

            if s.successful() {
                let goodput = finite_nonneg(s.goodput_tokens_per_sec());
                let bar_max = cols.bar_w;
                let bar_w = ((goodput / max_goodput).clamp(0.0, 1.0) * bar_max).max(6.0);
                let bar_fill = if is_winner {
                    "url(#bar-win)"
                } else {
                    "url(#bar-lane)"
                };
                let ttfb_str = fmt_ms(finite_nonneg(s.mean_ttfb_ms()));
                let p95_str = format!("{:.0} ms", finite_nonneg(s.p95_total_ms()));
                let cost_str = if any_cpp {
                    match s.cost_per_pass_usd().filter(|v| v.is_finite() && *v >= 0.0) {
                        Some(v) => crate::cost::format_usd(v),
                        None => "\u{2014}".to_string(),
                    }
                } else if any_cost {
                    match s.cost_per_run_usd().filter(|v| v.is_finite() && *v >= 0.0) {
                        Some(v) => crate::cost::format_usd(v),
                        None => "\u{2014}".to_string(),
                    }
                } else {
                    String::new()
                };
                let right_str = if any_podium {
                    row.score
                        .map(|score| format!("{score:.1}"))
                        .unwrap_or_else(|| "\u{2014}".to_string())
                } else if any_task {
                    s.task_pass()
                        .map_or_else(|| "\u{2014}".to_string(), |(ok, n)| pass_text(ok, n))
                } else {
                    format!("{}/{}", s.failed_rounds(), s.measured_rounds())
                };
                let tps_cls = if is_winner { "win" } else { "num" };
                let right_cls = if row.slo_failed { "fail" } else { tps_cls };
                let pass_cell = match cols.pass_x {
                    Some(x) => {
                        let (text, cls) = match s.task_pass() {
                            Some((ok, n)) => {
                                (pass_text(ok, n), if ok < n { "fail" } else { "num" })
                            }
                            None => ("\u{2014}".to_string(), "num"),
                        };
                        format!(
                            "<text class=\"{cls}\" x=\"{x:.0}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>\n",
                            y + 28.0,
                            crate::util::xml_escape(&text)
                        )
                    }
                    None => String::new(),
                };

                out.push_str(&format!(
                    "<rect class=\"track\" x=\"308\" y=\"{:.1}\" width=\"{bar_max:.0}\" height=\"12\" rx=\"6\"/>\n\
<rect fill=\"{bar_fill}\" x=\"308\" y=\"{:.1}\" width=\"{bar_w:.1}\" height=\"12\" rx=\"6\"/>\n\
<text class=\"{tps_cls}\" x=\"{:.0}\" y=\"{:.1}\">{goodput:.1}</text>\n\
<text class=\"ttft\" x=\"{:.0}\" y=\"{:.1}\" text-anchor=\"end\">{} ms</text>\n\
<text class=\"num\" x=\"{:.0}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>\n\
{pass_cell}\
<text class=\"num\" x=\"{:.0}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>\n\
<text class=\"{right_cls}\" x=\"{:.0}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>\n",
                    y + 18.0,
                    y + 18.0,
                    cols.goodput_x,
                    y + 28.0,
                    cols.ttft_x,
                    y + 28.0,
                    crate::util::xml_escape(&ttfb_str),
                    cols.p95_x,
                    y + 28.0,
                    crate::util::xml_escape(&p95_str),
                    cols.cost_x,
                    y + 28.0,
                    crate::util::xml_escape(&cost_str),
                    cols.right_x,
                    y + 28.0,
                    crate::util::xml_escape(&right_str),
                ));
            } else {
                let err_hint = s.error.as_deref().unwrap_or("all rounds failed");
                let err_short = truncate_chars(err_hint, 54);
                out.push_str(&format!(
                    "<text class=\"fail\" x=\"308\" y=\"{:.1}\">FAILED \u{00b7} {}</text>\n",
                    y + 28.0,
                    crate::util::xml_escape(&err_short),
                ));
            }
        }
    }

    let mut cursor_y = start_y + lanes_h;
    if omitted > 0 {
        out.push_str(&format!(
            "<text class=\"meta\" x=\"32\" y=\"{:.1}\">+ {omitted} additional lane(s) omitted from card</text>\n",
            cursor_y + 14.0
        ));
        cursor_y += omitted_h;
    }

    if let Some(banner) = &slo_banner {
        let box_y = cursor_y + 6.0;
        out.push_str(&format!(
            "<rect class=\"slo-box\" x=\"26\" y=\"{box_y:.1}\" width=\"{:.0}\" height=\"30\" rx=\"8\"/>\n\
<text class=\"slo\" x=\"40\" y=\"{:.1}\">{}</text>\n",
            CARD_WIDTH - 52.0,
            box_y + 19.0,
            crate::util::xml_escape(banner),
        ));
        cursor_y += slo_h;
    }

    if let Some(v) = &verdict {
        let box_y = cursor_y + 8.0;
        out.push_str(&format!(
            "<rect class=\"verdict-box\" x=\"26\" y=\"{box_y:.1}\" width=\"{:.0}\" height=\"30\" rx=\"8\"/>\n\
<text class=\"verdict\" x=\"40\" y=\"{:.1}\">{}</text>\n",
            CARD_WIDTH - 52.0,
            box_y + 19.0,
            crate::util::xml_escape(v),
        ));
        cursor_y += verdict_h;
    } else {
        cursor_y += verdict_h;
    }

    if let Some(roi) = &roi_line {
        let box_y = cursor_y + 2.0;
        out.push_str(&format!(
            "<rect class=\"roi-box\" x=\"26\" y=\"{box_y:.1}\" width=\"{:.0}\" height=\"30\" rx=\"8\"/>\n\
<text class=\"roi\" x=\"40\" y=\"{:.1}\">{}</text>\n",
            CARD_WIDTH - 52.0,
            box_y + 19.0,
            crate::util::xml_escape(roi),
        ));
        cursor_y += roi_h;
    }

    // Footer
    let footer_y = cursor_y + 16.0;
    out.push_str(&format!(
        "<text class=\"footer\" x=\"32\" y=\"{footer_y:.1}\">generated with llmrace v{}</text>\n\
<text class=\"footer\" x=\"{:.0}\" y=\"{footer_y:.1}\" text-anchor=\"end\">github.com/dfbustosus/llmrace</text>\n\
</svg>\n",
        env!("CARGO_PKG_VERSION"),
        CARD_WIDTH - 32.0,
    ));

    out
}

/// Renders an HTML `<section>` containing inline SVG Pareto frontier scatter
/// plots (Speed: TTFT vs Goodput, plus Value: `$/pass` vs Task Pass Rate when
/// priced and graded). Returns an empty string when fewer than two successful
/// lanes have finite metrics.
pub(crate) fn pareto_section_html(summaries: &[LaneSummary]) -> String {
    let ranked = rank(summaries);
    let successful: Vec<&LaneSummary> = ranked
        .into_iter()
        .filter(|s| s.successful())
        .take(MAX_PARETO_POINTS)
        .collect();
    if successful.len() < 2 {
        return String::new();
    }

    let speed_points: Vec<ScatterPoint> = successful
        .iter()
        .filter_map(|s| {
            let x = s.mean_ttfb_ms();
            let y = s.goodput_tokens_per_sec();
            if x.is_finite() && x >= 0.0 && y.is_finite() && y >= 0.0 {
                Some(ScatterPoint {
                    label: short_lane_label(s, summaries),
                    x,
                    y,
                })
            } else {
                None
            }
        })
        .collect();

    let value_points: Vec<ScatterPoint> = successful
        .iter()
        .filter_map(|s| {
            let x = s.cost_per_pass_usd()?;
            let y = s.task_rate()? * 100.0;
            if x.is_finite() && x >= 0.0 && y.is_finite() && y >= 0.0 {
                Some(ScatterPoint {
                    label: short_lane_label(s, summaries),
                    x,
                    y,
                })
            } else {
                None
            }
        })
        .collect();

    if speed_points.len() < 2 && value_points.len() < 2 {
        return String::new();
    }

    let mut html = String::from("<section><h2>Pareto frontier</h2>");
    if speed_points.len() >= 2 {
        html.push_str(&render_pareto_svg(
            "Speed frontier: TTFT vs Goodput (top-left is faster)",
            "TTFT (ms, lower is better)",
            "Goodput (tok/s)",
            &speed_points,
            |v| format!("{v:.0} ms"),
            |v| format!("{v:.0}"),
        ));
    }
    if value_points.len() >= 2 {
        html.push_str(&render_pareto_svg(
            "Value frontier: $/pass vs Task Pass Rate (top-left is better)",
            "Cost per passing answer (USD, lower is better)",
            "Pass rate (%)",
            &value_points,
            crate::cost::format_usd,
            |v| format!("{v:.0}%"),
        ));
    }
    html.push_str("</section>");
    html
}

#[derive(Debug, Clone)]
struct ScatterPoint {
    label: String,
    x: f64,
    y: f64,
}

/// Returns indices of Pareto-optimal points for minimizing `x` and maximizing `y`,
/// sorted by ascending `x` then ascending `y`.
fn pareto_frontier_indices(points: &[ScatterPoint]) -> Vec<usize> {
    let mut frontier: Vec<usize> = (0..points.len())
        .filter(|&i| {
            let p = &points[i];
            !points
                .iter()
                .enumerate()
                .any(|(j, q)| j != i && q.x <= p.x && q.y >= p.y && (q.x < p.x || q.y > p.y))
        })
        .collect();
    frontier.sort_by(|&a, &b| {
        points[a]
            .x
            .total_cmp(&points[b].x)
            .then_with(|| points[a].y.total_cmp(&points[b].y))
    });
    frontier
}

fn render_pareto_svg<Fx, Fy>(
    title: &str,
    x_label: &str,
    y_label: &str,
    points: &[ScatterPoint],
    fmt_x: Fx,
    fmt_y: Fy,
) -> String
where
    Fx: Fn(f64) -> String,
    Fy: Fn(f64) -> String,
{
    const W: f64 = 720.0;
    const H: f64 = 250.0;
    const PAD_L: f64 = 68.0;
    const PAD_R: f64 = 32.0;
    const PAD_T: f64 = 34.0;
    const PAD_B: f64 = 44.0;
    let plot_w = W - PAD_L - PAD_R;
    let plot_h = H - PAD_T - PAD_B;

    let (x_lo, x_hi) = padded_bounds(points.iter().map(|p| p.x));
    let (y_lo, y_hi) = padded_bounds(points.iter().map(|p| p.y));

    let map_x = |x: f64| PAD_L + ((x - x_lo) / (x_hi - x_lo)).clamp(0.0, 1.0) * plot_w;
    let map_y = |y: f64| PAD_T + (1.0 - ((y - y_lo) / (y_hi - y_lo)).clamp(0.0, 1.0)) * plot_h;

    let frontier = pareto_frontier_indices(points);
    let mut is_frontier = vec![false; points.len()];
    for &idx in &frontier {
        if let Some(slot) = is_frontier.get_mut(idx) {
            *slot = true;
        }
    }

    let mut svg = format!(
        "<svg viewBox='0 0 {W:.0} {H:.0}' style='margin-bottom:1rem'>\
<text x='{PAD_L:.0}' y='20' style='fill:#e6edf3;font-weight:600;font-size:11px'>{}</text>\
<line x1='{PAD_L:.0}' y1='{:.0}' x2='{:.0}' y2='{:.0}' stroke='#30363d'/>\
<line x1='{PAD_L:.0}' y1='{PAD_T:.0}' x2='{PAD_L:.0}' y2='{:.0}' stroke='#30363d'/>\
<text x='{:.1}' y='{:.1}' text-anchor='middle'>{}</text>\
<text x='14' y='{:.1}' text-anchor='middle' transform='rotate(-90 14 {:.1})'>{}</text>\
<text x='{PAD_L:.0}' y='{:.1}'>{}</text>\
<text x='{:.0}' y='{:.1}' text-anchor='end'>{}</text>\
<text x='{:.0}' y='{:.1}' text-anchor='end'>{}</text>\
<text x='{:.0}' y='{:.1}' text-anchor='end'>{}</text>",
        crate::util::xml_escape(title),
        PAD_T + plot_h,
        PAD_L + plot_w,
        PAD_T + plot_h,
        PAD_T + plot_h,
        PAD_L + plot_w / 2.0,
        H - 8.0,
        crate::util::xml_escape(x_label),
        PAD_T + plot_h / 2.0,
        PAD_T + plot_h / 2.0,
        crate::util::xml_escape(y_label),
        PAD_T + plot_h + 14.0,
        crate::util::xml_escape(&fmt_x(x_lo)),
        PAD_L + plot_w,
        PAD_T + plot_h + 14.0,
        crate::util::xml_escape(&fmt_x(x_hi)),
        PAD_L - 6.0,
        PAD_T + 8.0,
        crate::util::xml_escape(&fmt_y(y_hi)),
        PAD_L - 6.0,
        PAD_T + plot_h,
        crate::util::xml_escape(&fmt_y(y_lo)),
    );

    if frontier.len() >= 2 {
        let coords: Vec<String> = frontier
            .iter()
            .map(|&idx| format!("{:.1},{:.1}", map_x(points[idx].x), map_y(points[idx].y)))
            .collect();
        svg.push_str(&format!(
            "<polyline fill='none' stroke='#3fb950' stroke-width='1.5' stroke-dasharray='4,3' points='{}'/>",
            coords.join(" ")
        ));
    }

    for (idx, p) in points.iter().enumerate() {
        let cx = map_x(p.x);
        let cy = map_y(p.y);
        let optimal = is_frontier.get(idx).copied().unwrap_or(false);
        let fill = if optimal { "#3fb950" } else { "#58a6ff" };
        let radius = if optimal { 5 } else { 4 };
        let anchor = if cx > PAD_L + plot_w * 0.72 {
            "end"
        } else {
            "start"
        };
        let tx = if anchor == "end" { cx - 8.0 } else { cx + 8.0 };
        let ty = (cy - 4.0).max(PAD_T + 10.0);
        svg.push_str(&format!(
            "<circle cx='{cx:.1}' cy='{cy:.1}' r='{radius}' fill='{fill}'/>\
<text x='{tx:.1}' y='{ty:.1}' text-anchor='{anchor}' style='fill:#c9d1d9;font-size:10px'>{}</text>",
            crate::util::xml_escape(&p.label),
        ));
    }

    svg.push_str("</svg>");
    svg
}

fn padded_bounds(values: impl Iterator<Item = f64>) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for v in values {
        if v.is_finite() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        return (0.0, 1.0);
    }
    let span = (hi - lo).abs();
    let pad = if span > 1e-9 {
        span * 0.12
    } else {
        (hi.abs() * 0.15).max(1.0)
    };
    let min_v = (lo - pad).max(0.0);
    let max_v = hi + pad;
    if (max_v - min_v) <= 1e-12 {
        (min_v, min_v + 1.0)
    } else {
        (min_v, max_v)
    }
}

/// Builds concise `(headline, subline)` strings for SVG card rows, avoiding
/// redundant `openrouter/anthropic/claud…` truncation when an aggregator
/// provider hosts multiple vendor-prefixed models in the same race.
fn card_lane_display(summary: &LaneSummary, summaries: &[LaneSummary]) -> (String, String) {
    let base = lane_label(summary, summaries);
    let nested = base
        .strip_prefix(summary.name.as_str())
        .and_then(|rest| rest.strip_prefix('/'))
        .and_then(|_| summary.model.rsplit_once('/'))
        .filter(|(vendor, leaf)| !vendor.is_empty() && !leaf.is_empty());

    let (headline_base, subline) = match nested {
        Some((vendor, leaf)) => (
            leaf.to_string(),
            format!("{} \u{00b7} {vendor}", summary.name),
        ),
        None => (base, summary.model.clone()),
    };
    let headline = match &summary.variant {
        Some(v) => format!("{headline_base} [{v}]"),
        None => headline_base,
    };
    (headline, subline)
}

/// Shortens `aggregator/vendor/model` (or deeper `agg/a/b/model`) names inside
/// the one-line Welch verdict banner so both compared lanes stay readable
/// without mid-word clipping.
fn short_verdict_name(name: &str) -> &str {
    if let Some((prefix, leaf)) = name.rsplit_once('/') {
        if !leaf.is_empty() && prefix.contains('/') && prefix.split('/').all(|seg| !seg.is_empty())
        {
            return leaf;
        }
    }
    name
}

fn short_lane_label(summary: &LaneSummary, summaries: &[LaneSummary]) -> String {
    let base = lane_label(summary, summaries);
    let combined = match &summary.variant {
        Some(v) => format!("{base} [{v}]"),
        None => base,
    };
    truncate_chars(&combined, 24)
}

fn finite_nonneg(v: f64) -> f64 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        0.0
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}\u{2026}")
    } else {
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::RunMetrics;

    fn sample_lane(name: &str, model: &str, ttfb: f64, total: f64, tokens: u64) -> LaneSummary {
        LaneSummary {
            name: name.into(),
            model: model.into(),
            concurrency: 1,
            runs: vec![
                RunMetrics {
                    ttfb_ms: ttfb,
                    total_ms: total,
                    tokens,
                    ..RunMetrics::default()
                },
                RunMetrics {
                    ttfb_ms: ttfb + 2.0,
                    total_ms: total + 4.0,
                    tokens,
                    ..RunMetrics::default()
                },
            ],
            ..LaneSummary::default()
        }
    }

    #[test]
    fn svg_card_renders_valid_escaped_svg_with_verdict_and_footer() {
        let fast = sample_lane("fast<lane>", "model&1", 80.0, 200.0, 120);
        let slow = sample_lane("slow\"lane\"", "model'2", 240.0, 600.0, 60);
        let svg = svg_card(&[fast, slow], "prompt <script> & \x07bell", 2, 128, &[]);

        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg.trim_end().ends_with("</svg>"));
        assert!(svg.contains("fast&lt;lane&gt;"), "{svg}");
        assert!(svg.contains("model&amp;1"), "{svg}");
        assert!(svg.contains("slow&quot;lane&quot;"), "{svg}");
        assert!(svg.contains("prompt &lt;script&gt; &amp; bell"), "{svg}");
        assert!(!svg.contains("<script>"), "{svg}");
        assert!(!svg.contains('\x07'), "{svg}");
        assert!(svg.contains("Welch t-test:"), "{svg}");
        assert!(svg.contains("github.com/dfbustosus/llmrace"), "{svg}");
    }

    #[test]
    fn svg_card_handles_failed_and_empty_lanes_without_nan() {
        let failed = LaneSummary {
            name: "broken".into(),
            model: "m".into(),
            concurrency: 1,
            error: Some("HTTP 503 <upstream>".into()),
            ..LaneSummary::default()
        };
        let svg = svg_card(&[failed], "hi", 3, 64, &[]);
        assert!(svg.contains("FAILED"), "{svg}");
        assert!(svg.contains("HTTP 503 &lt;upstream&gt;"), "{svg}");
        assert!(!svg.contains("NaN"), "{svg}");

        // All-non-finite groups must not claim PODIUM ▼ ordering.
        let all_nan = vec![(
            None,
            vec![crate::score::Scored {
                name: "a".into(),
                model: "m".into(),
                score: f64::NAN,
            }],
        )];
        let all_nan_svg = svg_card_with_options(
            &[
                sample_lane("a", "m", 40.0, 120.0, 200),
                sample_lane("b", "m", 60.0, 180.0, 100),
            ],
            "p",
            2,
            128,
            &all_nan,
            &SvgCardOptions::default(),
        );
        assert_eq!(
            all_nan_svg.matches(">PODIUM \u{25bc}<").count(),
            0,
            "{all_nan_svg}"
        );
        assert!(!svg.contains("inf"), "{svg}");

        let empty = svg_card(&[], "hi", 1, 32, &[]);
        assert!(empty.contains("No lanes recorded."), "{empty}");
    }

    #[test]
    fn pareto_frontier_identifies_non_dominated_lanes_and_renders_charts() {
        let pts = vec![
            ScatterPoint {
                label: "fast-high".into(),
                x: 100.0,
                y: 200.0,
            },
            ScatterPoint {
                label: "dominated".into(),
                x: 150.0,
                y: 120.0,
            },
            ScatterPoint {
                label: "fastest-ttft".into(),
                x: 50.0,
                y: 110.0,
            },
        ];
        let frontier = pareto_frontier_indices(&pts);
        assert_eq!(frontier, vec![2, 0]);

        let a = sample_lane("groq", "llama", 60.0, 260.0, 100);
        let b = sample_lane("cerebras", "llama", 140.0, 240.0, 200);
        let c = sample_lane("openai", "gpt-4o-mini", 220.0, 500.0, 90);
        let html = pareto_section_html(&[a, b, c]);
        assert!(html.contains("<h2>Pareto frontier</h2>"), "{html}");
        assert!(html.contains("Speed frontier:"), "{html}");
        assert!(html.contains("<polyline"), "{html}");
        assert!(!html.contains("NaN"), "{html}");
    }

    #[test]
    fn pareto_section_includes_value_frontier_when_priced_and_tasked() {
        let mut book = crate::cost::PriceBook::new();
        book.insert(
            "cheap/m",
            crate::cost::TokenRates {
                input: 0.1,
                output: 0.2,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        book.insert(
            "pricey/m",
            crate::cost::TokenRates {
                input: 5.0,
                output: 15.0,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        let cheap = LaneSummary {
            name: "cheap".into(),
            model: "m".into(),
            concurrency: 1,
            price_book: Some(book.clone()),
            runs: vec![RunMetrics {
                ttfb_ms: 100.0,
                total_ms: 300.0,
                tokens: 100,
                prompt_tokens: 200,
                task_ok: Some(true),
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let pricey = LaneSummary {
            name: "pricey".into(),
            model: "m".into(),
            concurrency: 1,
            price_book: Some(book),
            runs: vec![RunMetrics {
                ttfb_ms: 150.0,
                total_ms: 400.0,
                tokens: 100,
                prompt_tokens: 200,
                task_ok: Some(true),
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let html = pareto_section_html(&[cheap, pricey]);
        assert!(html.contains("Speed frontier:"), "{html}");
        assert!(html.contains("Value frontier:"), "{html}");
    }

    #[test]
    fn svg_card_with_options_stamps_escaped_tag_and_monthly_roi() {
        let mut book = crate::cost::PriceBook::new();
        book.insert(
            "cheap/m",
            crate::cost::TokenRates {
                input: 0.2,
                output: 0.6,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        book.insert(
            "pricey/m",
            crate::cost::TokenRates {
                input: 5.0,
                output: 15.0,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        let cheap = LaneSummary {
            name: "cheap".into(),
            model: "m".into(),
            concurrency: 1,
            price_book: Some(book.clone()),
            runs: vec![RunMetrics {
                ttfb_ms: 90.0,
                total_ms: 280.0,
                tokens: 200,
                prompt_tokens: 400,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let pricey = LaneSummary {
            name: "pricey".into(),
            model: "m".into(),
            concurrency: 1,
            price_book: Some(book),
            runs: vec![RunMetrics {
                ttfb_ms: 140.0,
                total_ms: 420.0,
                tokens: 200,
                prompt_tokens: 400,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let svg = svg_card_with_options(
            &[cheap, pricey],
            "Benchmark prompt",
            1,
            256,
            &[],
            &SvgCardOptions {
                sampling: None,
                tag: Some("Apple <M4> & 64GB"),
                monthly_requests: Some(1_000_000),
                ..SvgCardOptions::default()
            },
        );
        assert!(svg.contains("class=\"tag-pill\""), "{svg}");
        assert!(svg.contains("Apple &lt;M4&gt; &amp; 64GB"), "{svg}");
        assert!(!svg.contains("<M4>"), "{svg}");
        assert!(svg.contains("class=\"roi-box\""), "{svg}");
        assert!(svg.contains("ROI at 1M req/mo:"), "{svg}");
    }

    fn task_lane(name: &str, passed: usize, total: usize) -> LaneSummary {
        LaneSummary {
            name: name.into(),
            model: "m".into(),
            concurrency: 1,
            runs: (0..total)
                .map(|i| RunMetrics {
                    ttfb_ms: 100.0,
                    total_ms: 300.0 + i as f64,
                    tokens: 100,
                    task_ok: Some(i < passed),
                    ..RunMetrics::default()
                })
                .collect(),
            ..LaneSummary::default()
        }
    }

    fn podium_groups(lanes: &[LaneSummary]) -> Vec<(Option<String>, Vec<crate::score::Scored>)> {
        let weights = crate::score::applied_weights(lanes, &crate::score::Weights::default());
        crate::score::score_groups(lanes, &weights)
    }

    #[test]
    fn card_shows_pass_column_next_to_podium_and_marks_partial_passes() {
        let lanes = [task_lane("qwen", 20, 20), task_lane("llama", 9, 20)];
        let groups = podium_groups(&lanes);
        assert!(groups.iter().any(|(_, g)| !g.is_empty()), "needs a podium");
        let svg = svg_card_with_options(&lanes, "p", 20, 256, &groups, &SvgCardOptions::default());
        assert_eq!(svg.matches(">PASS<").count(), 1, "{svg}");
        assert_eq!(svg.matches(">PODIUM \u{25bc}<").count(), 1, "{svg}");
        assert!(svg.contains(">20/20<"), "{svg}");
        assert!(svg.contains(">9/20<"), "{svg}");
        // Only the partial pass is flagged red.
        assert!(
            svg.contains("class=\"fail\" x=\"716\"") && svg.contains(">9/20<"),
            "{svg}"
        );
        assert!(svg.contains("class=\"num\" x=\"716\""), "{svg}");
    }

    #[test]
    fn card_without_podium_keeps_a_single_pass_column_and_original_layout() {
        let lanes = [task_lane("a", 3, 4), task_lane("b", 4, 4)];
        let svg = svg_card(&lanes, "p", 4, 256, &[]);
        assert_eq!(svg.matches(">PASS<").count(), 1, "{svg}");
        assert_eq!(svg.matches(">PODIUM<").count(), 0, "{svg}");
        assert!(svg.contains(">3/4<") && svg.contains(">4/4<"), "{svg}");
        // Original (non-compact) layout: 172px goodput track, no PASS at x=716.
        assert!(svg.contains("width=\"172\""), "{svg}");
        assert!(!svg.contains("x=\"716\""), "{svg}");
    }

    #[test]
    fn card_without_task_data_has_no_pass_column() {
        let lanes = [
            sample_lane("a", "m", 80.0, 200.0, 120),
            sample_lane("b", "m", 90.0, 260.0, 100),
        ];
        let groups = podium_groups(&lanes);
        let svg = svg_card_with_options(&lanes, "p", 2, 128, &groups, &SvgCardOptions::default());
        assert_eq!(svg.matches(">PASS<").count(), 0, "{svg}");
    }

    #[test]
    fn pass_text_falls_back_to_a_percentage_for_wide_counts() {
        assert_eq!(pass_text(20, 20), "20/20");
        assert_eq!(pass_text(999, 999), "999/999");
        assert_eq!(pass_text(3000, 6000), "50%");
        assert_eq!(pass_text(100_000, 100_000), "100%");
        assert_eq!(pass_text(0, 0), "\u{2014}");
        // Never exceeds 100% even for inconsistent inputs.
        assert_eq!(pass_text(5000, 1000), "100%");
    }

    #[test]
    fn svg_card_formats_aggregator_models_without_redundant_prefix_truncation() {
        let a = sample_lane(
            "openrouter",
            "anthropic/claude-haiku-4.5",
            200.0,
            420.0,
            140,
        );
        let b = sample_lane(
            "openrouter",
            "meta-llama/llama-3.3-70b-instruct",
            180.0,
            510.0,
            95,
        );
        let svg = svg_card(&[a, b], "coding", 3, 128, &[]);
        assert!(svg.contains(">claude-haiku-4.5<"), "{svg}");
        assert!(svg.contains(">openrouter · anthropic<"), "{svg}");
        assert!(
            svg.contains("Welch t-test: claude-haiku-4.5 vs llama-3.3-70b-instruct"),
            "{svg}"
        );
    }

    #[test]
    fn card_with_podium_orders_rows_by_podium_so_row_one_matches_winner() {
        // Faster model passes only half its checks; slower model passes all.
        let mut fast_inaccurate = task_lane("llama", 4, 8);
        for r in &mut fast_inaccurate.runs {
            r.tokens = 140;
            r.total_ms = 260.0;
        }
        let mut slow_accurate = task_lane("qwen", 8, 8);
        for r in &mut slow_accurate.runs {
            r.tokens = 100;
            r.total_ms = 310.0;
        }
        let lanes = [fast_inaccurate, slow_accurate];
        let groups = podium_groups(&lanes);
        // Without podium, goodput puts llama first.
        let no_podium = svg_card(&lanes, "coding", 8, 256, &[]);
        assert!(
            no_podium.find(">llama<").expect("llama") < no_podium.find(">qwen<").expect("qwen"),
            "goodput card must keep llama first: {no_podium}"
        );
        // With podium, qwen wins the composite score and is row #1 (no contradiction).
        let with_podium = svg_card_with_options(
            &lanes,
            "coding",
            8,
            256,
            &groups,
            &SvgCardOptions::default(),
        );
        assert!(
            with_podium.find(">qwen<").expect("qwen") < with_podium.find(">llama<").expect("llama"),
            "podium card must place higher-scoring qwen at #1: {with_podium}"
        );
        assert!(with_podium.contains(">PODIUM \u{25bc}<"), "{with_podium}");
    }

    #[test]
    fn card_demotes_slo_breaching_lanes_and_renders_escaped_slo_banner() {
        let fast_bad = sample_lane("openrouter", "model-a", 40.0, 120.0, 200);
        let slow_good = sample_lane("openrouter", "model-b", 90.0, 240.0, 100);
        let breaches = [crate::gates::SloBreach {
            name: "openrouter".into(),
            model: "model-a".into(),
            metric: "min_task_pass_rate".into(),
            observed: Some(0.5),
            threshold: 1.0,
            detail: "50.0% < 100.0% <script>\u{202e}\nboom".into(),
        }];
        let svg = svg_card_with_options(
            &[fast_bad, slow_good],
            "coding",
            4,
            256,
            &[],
            &SvgCardOptions {
                slo_breaches: &breaches,
                ..SvgCardOptions::default()
            },
        );
        // Compliant model-b is promoted ahead of breaching model-a.
        assert!(
            svg.find(">openrouter/model-b<").expect("model-b")
                < svg.find(">openrouter/model-a<").expect("model-a"),
            "{svg}"
        );
        assert_eq!(svg.matches(">SLO<").count(), 1, "{svg}");
        assert_eq!(svg.matches("class=\"row-win\"").count(), 1, "{svg}");
        assert!(svg.contains("class=\"slo-box\""), "{svg}");
        assert!(svg.contains("min_task_pass_rate"), "{svg}");
        assert!(svg.contains("&lt;script&gt;"), "{svg}");
        assert!(!svg.contains("<script>"), "{svg}");
        assert!(!svg.contains('\u{202e}'), "{svg}");
    }

    #[test]
    fn card_podium_plus_slo_demotes_higher_scoring_breaching_lane() {
        let high_score_breach = sample_lane("fast", "m", 40.0, 120.0, 200);
        let lower_score_ok = sample_lane("safe", "m", 90.0, 260.0, 100);
        let lanes = [high_score_breach, lower_score_ok];
        let groups = podium_groups(&lanes);
        let breaches = [crate::gates::SloBreach {
            name: "fast".into(),
            model: "m".into(),
            metric: "max_ttfb_p95_ms".into(),
            observed: Some(500.0),
            threshold: 200.0,
            detail: "500.0 ms exceeds max 200.0 ms".into(),
        }];
        let svg = svg_card_with_options(
            &lanes,
            "coding",
            4,
            256,
            &groups,
            &SvgCardOptions {
                slo_breaches: &breaches,
                ..SvgCardOptions::default()
            },
        );
        assert!(
            svg.find(">safe<").expect("safe") < svg.find(">fast<").expect("fast"),
            "SLO-compliant safe lane must precede breaching fast lane even under podium: {svg}"
        );
        assert_eq!(svg.matches(">SLO<").count(), 1, "{svg}");
        assert_eq!(svg.matches("class=\"row-win\"").count(), 1, "{svg}");
    }

    #[test]
    fn card_never_highlights_winner_when_all_lanes_breach_and_shows_omitted_or_global_breaches() {
        let a = sample_lane("a", "m", 40.0, 120.0, 200);
        let b = sample_lane("b", "m", 60.0, 160.0, 150);
        let all_breached = [
            crate::gates::SloBreach {
                name: "a".into(),
                model: "m".into(),
                metric: "min_task_pass_rate".into(),
                observed: Some(0.5),
                threshold: 1.0,
                detail: "failed".into(),
            },
            crate::gates::SloBreach {
                name: "b".into(),
                model: "m".into(),
                metric: "min_task_pass_rate".into(),
                observed: Some(0.5),
                threshold: 1.0,
                detail: "failed".into(),
            },
        ];
        let svg = svg_card_with_options(
            &[a, b],
            "coding",
            4,
            256,
            &[],
            &SvgCardOptions {
                slo_breaches: &all_breached,
                ..SvgCardOptions::default()
            },
        );
        assert_eq!(svg.matches("class=\"row-win\"").count(), 0, "{svg}");
        assert_eq!(svg.matches(">SLO<").count(), 2, "{svg}");
        assert!(svg.contains("SLO FAILED (2 breaches)"), "{svg}");

        // Global race breach on empty summaries still emits the red SLO banner.
        let global = [crate::gates::SloBreach {
            name: "race".into(),
            model: String::new(),
            metric: "availability".into(),
            observed: None,
            threshold: 0.0,
            detail: "no lanes recorded".into(),
        }];
        let empty_svg = svg_card_with_options(
            &[],
            "coding",
            1,
            64,
            &[],
            &SvgCardOptions {
                slo_breaches: &global,
                ..SvgCardOptions::default()
            },
        );
        assert!(empty_svg.contains("class=\"slo-box\""), "{empty_svg}");
        assert!(empty_svg.contains("no lanes recorded"), "{empty_svg}");

        // Global race breach on non-empty summaries prevents any green winner row.
        let c = sample_lane("c", "m", 40.0, 120.0, 200);
        let global_nonempty = svg_card_with_options(
            &[c],
            "coding",
            1,
            64,
            &[],
            &SvgCardOptions {
                slo_breaches: &global,
                ..SvgCardOptions::default()
            },
        );
        assert_eq!(
            global_nonempty.matches("class=\"row-win\"").count(),
            0,
            "{global_nonempty}"
        );
        assert_eq!(
            global_nonempty.matches(">SLO<").count(),
            1,
            "{global_nonempty}"
        );

        // 13 lanes where lanes 1..=12 pass and lane #13 breaches SLO (omitted from card):
        // card-level banner must still render so the card is never false-green.
        let mut thirteen: Vec<LaneSummary> = (0..12)
            .map(|i| sample_lane(&format!("ok-{i:02}"), "m", 40.0, 150.0, 200 - i as u64))
            .collect();
        thirteen.push(sample_lane("lane-13", "m", 40.0, 150.0, 50));
        let omitted_breach = [crate::gates::SloBreach {
            name: "lane-13".into(),
            model: "m".into(),
            metric: "min_goodput_tps".into(),
            observed: Some(10.0),
            threshold: 50.0,
            detail: "10.0 tok/s below min 50.0 tok/s".into(),
        }];
        let thirteen_svg = svg_card_with_options(
            &thirteen,
            "coding",
            2,
            128,
            &[],
            &SvgCardOptions {
                slo_breaches: &omitted_breach,
                ..SvgCardOptions::default()
            },
        );
        assert!(
            thirteen_svg.contains("+ 1 additional lane(s) omitted"),
            "{thirteen_svg}"
        );
        assert_eq!(thirteen_svg.matches(">SLO<").count(), 0, "{thirteen_svg}");
        assert!(thirteen_svg.contains("class=\"slo-box\""), "{thirteen_svg}");
        assert!(thirteen_svg.contains("lane-13/m"), "{thirteen_svg}");
    }

    #[test]
    fn card_ignores_nan_podium_scores_and_preserves_goodput_order_for_sweeps() {
        let a = sample_lane("a", "m", 40.0, 120.0, 200);
        let b = sample_lane("b", "m", 60.0, 180.0, 100);
        let nan_groups = vec![(
            None,
            vec![
                crate::score::Scored {
                    name: "b".into(),
                    model: "m".into(),
                    score: f64::NAN,
                },
                crate::score::Scored {
                    name: "a".into(),
                    model: "m".into(),
                    score: 95.0,
                },
            ],
        )];
        let svg = svg_card_with_options(
            &[a, b],
            "p",
            2,
            128,
            &nan_groups,
            &SvgCardOptions::default(),
        );
        // Finite scored lane a must beat NaN lane b.
        assert!(
            svg.find(">a<").expect("a") < svg.find(">b<").expect("b"),
            "{svg}"
        );
        assert!(!svg.contains("NaN"), "{svg}");

        // All-non-finite groups must not claim PODIUM ▼ ordering.
        let all_nan = vec![(
            None,
            vec![crate::score::Scored {
                name: "a".into(),
                model: "m".into(),
                score: f64::NAN,
            }],
        )];
        let all_nan_svg = svg_card_with_options(
            &[
                sample_lane("a", "m", 40.0, 120.0, 200),
                sample_lane("b", "m", 60.0, 180.0, 100),
            ],
            "p",
            2,
            128,
            &all_nan,
            &SvgCardOptions::default(),
        );
        assert_eq!(
            all_nan_svg.matches(">PODIUM \u{25bc}<").count(),
            0,
            "{all_nan_svg}"
        );

        // Multi-variant sweep keeps plain PODIUM header (no global podium sort).
        let mut s1 = sample_lane("a", "m", 40.0, 120.0, 200);
        s1.variant = Some("short".into());
        let mut s2 = sample_lane("b", "m", 50.0, 150.0, 180);
        s2.variant = Some("short".into());
        let mut s3 = sample_lane("a", "m", 40.0, 120.0, 100);
        s3.variant = Some("json".into());
        let mut s4 = sample_lane("b", "m", 50.0, 150.0, 90);
        s4.variant = Some("json".into());
        let sweep = [s1, s2, s3, s4];
        let sweep_groups = podium_groups(&sweep);
        let sweep_svg = svg_card_with_options(
            &sweep,
            "p",
            2,
            128,
            &sweep_groups,
            &SvgCardOptions::default(),
        );
        assert_eq!(sweep_svg.matches(">PODIUM<").count(), 1, "{sweep_svg}");
        assert_eq!(
            sweep_svg.matches(">PODIUM \u{25bc}<").count(),
            0,
            "{sweep_svg}"
        );
    }
}
