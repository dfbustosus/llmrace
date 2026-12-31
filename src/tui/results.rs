//! Cached post-race TUI analytics derived from finished [`LaneSummary`] values.
//!
//! All expensive domain calculations (composite podium scoring, Welch
//! significance verdicts, SLO breach evaluation, and Pareto scatter points)
//! happen here only when a lane finishes or when the user changes weights/SLO
//! — never inside `Tui::render(&self, f)`.

use super::palette::fmt_ms;
use super::{CachedLaneSummary, Lane};
use crate::bench::LaneSummary;
use crate::gates::{evaluate_slo, SloPolicy};
use crate::score::{applied_weights, find_score_for_lane, score_groups, Weights};
use crate::util::sanitize_control_chars;

/// Interactive scatter plot axis mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScatterMode {
    /// X = average TTFT (ms), Y = goodput (or raw tok/s while racing).
    Speed,
    /// X = `$/pass` (USD), Y = task pass rate (`0..=100%`).
    Value,
}

impl ScatterMode {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Speed => "TTFT",
            Self::Value => "$/pass",
        }
    }
}

/// One named weighting profile available in the interactive `w` cycle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct WeightPreset {
    pub(super) label: &'static str,
    pub(super) weights: Weights,
}

/// Built-in weight presets. Every preset keeps `ttfb + tps + p95 > 0.0` so
/// `applied_weights` never drops to zero on unpriced or ungraded races.
pub(super) fn builtin_presets() -> Vec<WeightPreset> {
    vec![
        WeightPreset {
            label: "Balanced",
            weights: Weights::default(),
        },
        WeightPreset {
            label: "Speed",
            weights: Weights {
                ttfb: 20.0,
                tps: 55.0,
                p95: 25.0,
                cost: 0.0,
                task: 0.0,
                cost_per_pass: 0.0,
            },
        },
        WeightPreset {
            label: "Low TTFT",
            weights: Weights {
                ttfb: 60.0,
                tps: 15.0,
                p95: 25.0,
                cost: 0.0,
                task: 0.0,
                cost_per_pass: 0.0,
            },
        },
        WeightPreset {
            label: "Value",
            weights: Weights {
                ttfb: 10.0,
                tps: 15.0,
                p95: 15.0,
                cost: 25.0,
                task: 20.0,
                cost_per_pass: 35.0,
            },
        },
    ]
}

/// Builds the interactive weight preset ring, prepending a `"Custom"` slot
/// whenever the caller passed valid non-default `--weights`.
pub(super) fn presets_for(initial: Weights) -> Vec<WeightPreset> {
    let mut presets = builtin_presets();
    if initial.is_valid() && initial != Weights::default() {
        presets.insert(
            0,
            WeightPreset {
                label: "Custom",
                weights: initial,
            },
        );
    }
    presets
}

/// Semantic accent token resolved against `Palette` during rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Accent {
    Emerald,
    Amber,
    Sky,
    Blue,
}

/// One precomputed top-row summary tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TileView {
    pub(super) title: &'static str,
    pub(super) accent: Accent,
    pub(super) value: String,
    pub(super) lane: String,
}

/// One row in the composite podium panel.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PodiumRow {
    pub(super) label: String,
    pub(super) score: Option<f64>,
    pub(super) goodput: f64,
    pub(super) task_pass: Option<(usize, usize)>,
    pub(super) slo_failed: bool,
    pub(super) failed: bool,
}

/// Single-variant composite podium view cached in [`RaceAnalysis`].
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PodiumView {
    pub(super) preset_label: &'static str,
    pub(super) rows: Vec<PodiumRow>,
}

/// One finite, sanitized scatter plot point (`x >= 0`, `y >= 0`).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ScatterPoint {
    pub(super) label: String,
    pub(super) x: f64,
    pub(super) y: f64,
}

/// Cached post-race analytics consumed by `render.rs` in O(lanes).
#[derive(Debug, Clone, Default)]
pub(super) struct RaceAnalysis {
    /// `true` once at least one lane delivered a full [`LaneSummary`].
    pub(super) has_summaries: bool,
    /// `true` when the race is single-variant with >= 2 eligible finished lanes,
    /// allowing `w` to cycle presets even if a custom `--weights` had 0 effective
    /// weight on an unpriced/ungraded race.
    pub(super) can_cycle_weights: bool,
    /// Per-lane SLO breach flags parallel to `RaceState::lanes`.
    pub(super) slo_breached: Vec<bool>,
    /// Total SLO breach count across all finished lanes (plus policy errors).
    pub(super) slo_breach_count: usize,
    /// Concise sanitized SLO failure headline when `slo_breach_count > 0`.
    pub(super) slo_summary: Option<String>,
    /// Sanitized compact Welch verdict once `all_done` and >= 2 healthy lanes.
    pub(super) verdict: Option<String>,
    /// Composite podium when a single-variant race has >= 2 scored lanes.
    pub(super) podium: Option<PodiumView>,
    /// Dynamic 4 summary tiles.
    pub(super) tiles: Vec<TileView>,
    /// Speed scatter points (X = TTFT ms, Y = goodput or raw tok/s).
    pub(super) speed_scatter: Vec<ScatterPoint>,
    /// Value scatter points (X = $/pass USD, Y = task pass % 0..=100).
    pub(super) value_scatter: Vec<ScatterPoint>,
    /// Count of healthy summary lanes omitted from `value_scatter` (unpriced or 0% pass).
    pub(super) value_omitted: usize,
}

impl RaceAnalysis {
    pub(super) fn has_value_scatter(&self) -> bool {
        self.value_scatter.len() >= 2
    }

    /// Recomputes all cached view models from the current lane slice, weight
    /// preset, and optional SLO policy.
    pub(super) fn compute(
        lanes: &[Lane],
        labels: &[String],
        all_done: bool,
        preset: WeightPreset,
        slo: Option<&SloPolicy>,
    ) -> Self {
        let summaries: Vec<LaneSummary> = lanes
            .iter()
            .filter_map(|l| l.summary.as_ref().map(|s| s.as_ref().clone()))
            .collect();
        let has_summaries = !summaries.is_empty();

        let (slo_breached, slo_breach_count, slo_summary) = evaluate_lane_slos(lanes, labels, slo);

        let verdict = if all_done {
            compute_verdict(&summaries)
        } else {
            None
        };

        let single_variant = lanes
            .first()
            .is_some_and(|first| lanes.iter().all(|l| l.variant == first.variant))
            && summaries
                .first()
                .is_some_and(|first| summaries.iter().all(|s| s.variant == first.variant));

        let eligible_count = lanes
            .iter()
            .filter(|l| {
                l.cached_summary()
                    .is_some_and(|c| c.goodput > 0.0 && c.mean_ttfb_ms > 0.0)
            })
            .count();
        let can_cycle_weights = single_variant && eligible_count >= 2;

        let podium = if can_cycle_weights {
            compute_podium(lanes, labels, &summaries, &slo_breached, preset)
        } else {
            None
        };

        let tiles = compute_tiles(lanes, labels, has_summaries);
        let (speed_scatter, value_scatter, value_omitted) = compute_scatter(lanes, labels);

        RaceAnalysis {
            has_summaries,
            can_cycle_weights,
            slo_breached,
            slo_breach_count,
            slo_summary,
            verdict,
            podium,
            tiles,
            speed_scatter,
            value_scatter,
            value_omitted,
        }
    }
}

fn evaluate_lane_slos(
    lanes: &[Lane],
    labels: &[String],
    slo: Option<&SloPolicy>,
) -> (Vec<bool>, usize, Option<String>) {
    let mut breached = vec![false; lanes.len()];
    let Some(policy) = slo else {
        return (breached, 0, None);
    };
    if let Err(msg) = policy.validate() {
        breached.fill(true);
        return (
            breached,
            1,
            Some(sanitize_control_chars(&format!("SLO policy error: {msg}"))),
        );
    }
    if policy.is_empty() {
        return (breached, 0, None);
    }
    let mut count = 0usize;
    let mut first_msg: Option<String> = None;
    for (i, lane) in lanes.iter().enumerate() {
        let lbl = labels.get(i).map(String::as_str).unwrap_or("");
        if let Some(s) = &lane.summary {
            let bs = evaluate_slo(std::slice::from_ref(s.as_ref()), policy);
            if !bs.is_empty() {
                breached[i] = true;
                count += bs.len();
                if first_msg.is_none() {
                    if let Some(b) = bs.first() {
                        let metric = sanitize_control_chars(&b.metric);
                        let detail = sanitize_control_chars(&b.detail);
                        first_msg = Some(format!("{lbl} — {metric}: {detail}"));
                    }
                }
            }
        } else if lane.finished && (lane.error.is_some() || lane.result.is_none()) {
            // Legacy failed or disconnected lane under an active SLO fails closed.
            breached[i] = true;
            count += 1;
            if first_msg.is_none() {
                first_msg = Some(format!("{lbl} — availability: lane failed"));
            }
        }
    }
    let summary = first_msg.map(|first| {
        if count == 1 {
            format!("SLO FAILED · {first}")
        } else {
            format!("SLO FAILED ({count} breaches) · {first}")
        }
    });
    (breached, count, summary)
}

/// Builds a compact, sanitized single-line verdict so the Welch `p`-value stays
/// visible even on 120–140 column terminals.
fn compute_verdict(summaries: &[LaneSummary]) -> Option<String> {
    let finite: Vec<LaneSummary> = summaries
        .iter()
        .filter(|s| {
            s.successful()
                && s.goodput_tokens_per_sec().is_finite()
                && s.goodput_tokens_per_sec() >= 0.0
                && s.mean_total_ms().is_finite()
                && s.mean_total_ms() >= 0.0
                && s.mean_ttfb_ms().is_finite()
                && s.mean_ttfb_ms() >= 0.0
        })
        .cloned()
        .collect();
    if finite.len() < 2 {
        return None;
    }
    let ranked = crate::report::rank(&finite);
    let leader = *ranked.first()?;
    let runner = ranked
        .iter()
        .skip(1)
        .find(|s| s.variant == leader.variant)?;
    let leader_name = sanitize_control_chars(&crate::report::lane_label(leader, &finite));
    let runner_name = sanitize_control_chars(&crate::report::lane_label(runner, &finite));

    let mut line = format!(
        "Verdict: {leader_name} leads ({:.1} tok/s",
        leader.goodput_tokens_per_sec(),
    );
    if let Some((ok, n)) = leader.task_pass() {
        line.push_str(&format!(", {ok}/{n} pass"));
    }
    line.push(')');

    if let Some((_, _, delta, p, significant)) = crate::report::top_two_significance(&finite) {
        if delta.is_finite() && p.is_finite() {
            if significant {
                line.push_str(&format!(
                    " · Welch vs {runner_name}: \u{0394} {delta:+.0} ms, significant ({})",
                    crate::stats::significant_p(p)
                ));
            } else {
                line.push_str(&format!(
                    " · Welch vs {runner_name}: \u{0394} {delta:+.0} ms, not significant (p={p:.2})"
                ));
            }
        }
    } else if leader.mean_total_ms() > 0.0 {
        let ratio = runner.mean_total_ms() / leader.mean_total_ms();
        if ratio.is_finite() && ratio >= 1.1 {
            line.push_str(&format!(" · {ratio:.1}\u{00d7} faster than {runner_name}"));
        } else if ratio.is_finite() && ratio > 0.0 && ratio <= 1.0 / 1.1 {
            line.push_str(&format!(
                " · {:.1}\u{00d7} slower than {runner_name}",
                1.0 / ratio
            ));
        } else {
            line.push_str(&format!(" · within 10% of {runner_name}"));
        }
    }
    Some(sanitize_control_chars(&line))
}

fn compute_podium(
    lanes: &[Lane],
    labels: &[String],
    summaries: &[LaneSummary],
    slo_breached: &[bool],
    preset: WeightPreset,
) -> Option<PodiumView> {
    let applied = applied_weights(summaries, &preset.weights);
    let groups = score_groups(summaries, &applied);
    let mut rows: Vec<PodiumRow> = Vec::with_capacity(lanes.len());
    let mut any_scored = false;

    for (i, lane) in lanes.iter().enumerate() {
        let label = labels.get(i).cloned().unwrap_or_default();
        let slo_failed = slo_breached.get(i).copied().unwrap_or(false);
        if let Some(c) = lane.cached_summary() {
            let score = lane.summary.as_ref().and_then(|s| {
                let report_lbl = crate::report::lane_label(s, summaries);
                find_score_for_lane(&groups, s, &report_lbl)
            });
            if score.is_some() {
                any_scored = true;
            }
            rows.push(PodiumRow {
                label,
                score,
                goodput: c.goodput,
                task_pass: c.task_pass,
                slo_failed,
                failed: false,
            });
        } else if lane.finished {
            rows.push(PodiumRow {
                label,
                score: None,
                goodput: 0.0,
                task_pass: None,
                slo_failed,
                failed: true,
            });
        }
    }

    if !any_scored {
        return None;
    }

    rows.sort_by(|a, b| {
        let tier = |r: &PodiumRow| -> u8 {
            if r.failed {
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
        let score_ord = match (a.score, b.score) {
            (Some(sa), Some(sb)) => sb.total_cmp(&sa),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        if score_ord != std::cmp::Ordering::Equal {
            return score_ord;
        }
        b.goodput.total_cmp(&a.goodput)
    });

    Some(PodiumView {
        preset_label: preset.label,
        rows,
    })
}

fn compute_scatter(
    lanes: &[Lane],
    labels: &[String],
) -> (Vec<ScatterPoint>, Vec<ScatterPoint>, usize) {
    let mut speed = Vec::new();
    let mut value = Vec::new();
    let mut omitted = 0usize;

    for (i, lane) in lanes.iter().enumerate() {
        let label = labels.get(i).cloned().unwrap_or_default();
        if let Some(c) = lane.cached_summary() {
            if c.mean_ttfb_ms.is_finite()
                && c.mean_ttfb_ms >= 0.0
                && c.goodput.is_finite()
                && c.goodput >= 0.0
            {
                speed.push(ScatterPoint {
                    label: label.clone(),
                    x: c.mean_ttfb_ms,
                    y: c.goodput,
                });
            }
            if let (Some(x), Some(rate)) = (c.cost_per_pass_usd, c.task_rate) {
                value.push(ScatterPoint {
                    label,
                    x,
                    y: (rate * 100.0).clamp(0.0, 100.0),
                });
            } else {
                omitted += 1;
            }
        } else if lane.cached.is_none() && lane.error.is_none() {
            if let Some(r) = lane.result {
                let tps = lane.live_tps();
                if r.ttfb_ms.is_finite() && r.ttfb_ms >= 0.0 && tps.is_finite() && tps >= 0.0 {
                    speed.push(ScatterPoint {
                        label,
                        x: r.ttfb_ms,
                        y: tps,
                    });
                }
            }
        }
    }

    (speed, value, omitted)
}

fn compute_tiles(lanes: &[Lane], labels: &[String], has_summaries: bool) -> Vec<TileView> {
    let healthy: Vec<(usize, &Lane)> = lanes
        .iter()
        .enumerate()
        .filter(|(_, l)| match &l.cached {
            Some(_) => l.cached_summary().is_some(),
            None => l.error.is_none() && l.result.is_some(),
        })
        .collect();

    let lbl = |idx: usize| labels.get(idx).cloned().unwrap_or_default();

    // Tile 1: Best Goodput (with summaries) or Fastest raw tok/s (legacy / racing).
    let (t1_title, t1_best) = if has_summaries {
        let best = healthy
            .iter()
            .filter_map(|&(i, l)| {
                let gp = l.display_tps();
                (gp.is_finite() && gp > 0.0).then_some((i, gp))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        ("Best Goodput", best)
    } else {
        let best = healthy
            .iter()
            .filter_map(|&(i, l)| {
                let tps = l.live_tps();
                (tps.is_finite() && tps > 0.0).then_some((i, tps))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        ("Fastest raw tok/s", best)
    };
    let tile_1 = match t1_best {
        Some((i, v)) => TileView {
            title: t1_title,
            accent: Accent::Emerald,
            value: format!("{v:.1} tok/s"),
            lane: lbl(i),
        },
        None => empty_tile(t1_title, Accent::Emerald),
    };

    // Tile 2: Lowest TTFT.
    let best_ttfb = healthy
        .iter()
        .filter_map(|&(i, l)| {
            let v = l
                .cached_summary()
                .map(|c| c.mean_ttfb_ms)
                .or_else(|| l.result.map(|r| r.ttfb_ms))?;
            (v.is_finite() && v >= 0.0).then_some((i, v))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let tile_2 = match best_ttfb {
        Some((i, v)) => TileView {
            title: "Lowest TTFT",
            accent: Accent::Amber,
            value: fmt_ms(v),
            lane: lbl(i),
        },
        None => empty_tile("Lowest TTFT", Accent::Amber),
    };

    // Tile 3: Top Accuracy (if graded) else Shortest p95 (with summaries) else Shortest Response.
    let best_acc = healthy
        .iter()
        .filter_map(|&(i, l)| {
            let c: &CachedLaneSummary = l.cached_summary()?;
            let (ok, n) = c.task_pass?;
            let rate = c.task_rate?;
            Some((i, rate, ok, n))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.cmp(&b.2)));
    let tile_3 = if let Some((i, rate, ok, n)) = best_acc {
        TileView {
            title: "Top Accuracy",
            accent: Accent::Sky,
            value: format!("{:.0}% ({ok}/{n})", (rate * 100.0).clamp(0.0, 100.0)),
            lane: lbl(i),
        }
    } else if has_summaries {
        let best_p95 = healthy
            .iter()
            .filter_map(|&(i, l)| {
                let v = l.cached_summary()?.p95_total_ms?;
                Some((i, v))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        match best_p95 {
            Some((i, v)) => TileView {
                title: "Shortest p95",
                accent: Accent::Sky,
                value: fmt_ms(v),
                lane: lbl(i),
            },
            None => empty_tile("Shortest p95", Accent::Sky),
        }
    } else {
        let best_resp = healthy
            .iter()
            .filter_map(|&(i, l)| {
                let v = l.result?.total_ms;
                (v.is_finite() && v >= 0.0).then_some((i, v))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        match best_resp {
            Some((i, v)) => TileView {
                title: "Shortest Response",
                accent: Accent::Sky,
                value: fmt_ms(v),
                lane: lbl(i),
            },
            None => empty_tile("Shortest Response", Accent::Sky),
        }
    };

    // Tile 4: Best $/pass -> Lowest Cost/Run -> Lowest List Price.
    let best_cpp = healthy
        .iter()
        .filter_map(|&(i, l)| l.cached_summary()?.cost_per_pass_usd.map(|v| (i, v)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let best_cpr = healthy
        .iter()
        .filter_map(|&(i, l)| l.cached_summary()?.cost_per_run_usd.map(|v| (i, v)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let best_list = healthy
        .iter()
        .filter_map(|&(i, l)| {
            let v = l.cost?;
            (v.is_finite() && v >= 0.0).then_some((i, v))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));

    let tile_4 = if let Some((i, v)) = best_cpp {
        TileView {
            title: "Best $/pass",
            accent: Accent::Blue,
            value: crate::cost::format_usd(v),
            lane: lbl(i),
        }
    } else if let Some((i, v)) = best_cpr {
        TileView {
            title: "Lowest Cost/Run",
            accent: Accent::Blue,
            value: crate::cost::format_usd(v),
            lane: lbl(i),
        }
    } else if let Some((i, v)) = best_list {
        TileView {
            title: "Lowest List Price",
            accent: Accent::Blue,
            value: format!("~${v:.2}/M tok"),
            lane: lbl(i),
        }
    } else {
        empty_tile("Lowest List Price", Accent::Blue)
    };

    vec![tile_1, tile_2, tile_3, tile_4]
}

fn empty_tile(title: &'static str, accent: Accent) -> TileView {
    TileView {
        title,
        accent,
        value: "\u{2014}".to_string(),
        lane: String::new(),
    }
}
