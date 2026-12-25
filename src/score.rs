//! Composite winner scoring: ranks lanes by a weighted combination of
//! TTFB, throughput and p95 latency.
//!
//! Each metric is normalized against the best lane (`best / value` for
//! lower-is-better metrics, `value / best` for throughput), multiplied by
//! its weight and summed into a penalty. The final score is `100` for the
//! best lane and decreases linearly as a lane drifts from best-in-class.

use crate::bench::LaneSummary;
use crate::error::{Error, Result};

/// Metric weights in percent; they need not sum to any particular value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    /// Weight of mean TTFB (lower is better).
    pub ttfb: f64,
    /// Weight of goodput (tokens/s × success rate, higher is better).
    ///
    /// With no failed rounds this is tokens/s, so a clean race scores as before.
    pub tps: f64,
    /// Weight of p95 latency (lower is better).
    pub p95: f64,
    /// Weight of cost per run (lower is better). Applied only when every
    /// scored lane has pricing data; otherwise the weight is ignored.
    pub cost: f64,
    /// Weight of task success (higher is better). Applied only when every
    /// scored lane had a task (`expect` or `--tools`); otherwise ignored,
    /// so a plain latency race keeps the previous podium.
    pub task: f64,
    /// Weight of cost per passing task (lower is better). Applied only when
    /// every scored lane has pricing data and a task; a lane with zero passes
    /// receives the maximum penalty rather than escaping the weight.
    pub cost_per_pass: f64,
}

impl Default for Weights {
    fn default() -> Self {
        Weights {
            ttfb: 30.0,
            tps: 40.0,
            p95: 30.0,
            cost: 0.0,
            task: 40.0,
            cost_per_pass: 0.0,
        }
    }
}

impl Weights {
    /// Parses a `ttfb=30,tps=40,p95=30` spec. Unmentioned keys keep their
    /// defaults; unknown keys are rejected.
    ///
    /// ```
    /// use llmrace::score::Weights;
    ///
    /// let w = Weights::parse("tps=60").unwrap();
    /// assert_eq!(w.tps, 60.0);
    /// assert_eq!(w.ttfb, 30.0);
    /// assert!(Weights::parse("bogus=1").is_err());
    /// ```
    pub fn parse(spec: &str) -> Result<Self> {
        let mut w = Weights::default();
        for part in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (key, value) = part.split_once('=').ok_or_else(|| {
                Error::Config(format!(
                    "invalid --weights entry '{part}': expected key=value"
                ))
            })?;
            let value: f64 = value
                .trim()
                .parse()
                .map_err(|_| Error::Config(format!("invalid weight '{value}' in '{part}'")))?;
            if !value.is_finite() || value < 0.0 {
                return Err(Error::Config(format!(
                    "weight must be finite and nonnegative in '{part}'"
                )));
            }
            match key.trim() {
                "ttfb" => w.ttfb = value,
                "tps" => w.tps = value,
                "p95" => w.p95 = value,
                "cost" => w.cost = value,
                "task" => w.task = value,
                "cost_per_pass" => w.cost_per_pass = value,
                other => {
                    return Err(Error::Config(format!(
                        "unknown weight key '{other}' (expected ttfb, tps, p95, cost, task or cost_per_pass)"
                    )))
                }
            }
        }
        if w.total() <= 0.0 {
            return Err(Error::Config(
                "all weights are zero — at least one must be positive".into(),
            ));
        }
        Ok(w)
    }

    fn total(&self) -> f64 {
        self.ttfb + self.tps + self.p95 + self.cost + self.task + self.cost_per_pass
    }

    /// Returns `true` when every weight is finite, non-negative, and has a
    /// strictly positive sum.
    pub(crate) fn is_valid(&self) -> bool {
        let vals = [
            self.ttfb,
            self.tps,
            self.p95,
            self.cost,
            self.task,
            self.cost_per_pass,
        ];
        let sum = self.total();
        vals.iter().all(|v| v.is_finite() && *v >= 0.0) && sum.is_finite() && sum > 0.0
    }
}

/// Weights actually used for this race. Task is dropped unless every eligible
/// lane had a task, cost is dropped unless every eligible lane has positive
/// pricing, and `cost_per_pass` is dropped unless every eligible lane has
/// pricing and a task — mirroring `score_group` so the podium header matches
/// the math.
#[must_use]
pub fn applied_weights(summaries: &[LaneSummary], w: &Weights) -> Weights {
    let eligible: Vec<&LaneSummary> = summaries
        .iter()
        .filter(|s| s.successful() && s.goodput_tokens_per_sec() > 0.0 && s.mean_ttfb_ms() > 0.0)
        .collect();
    let all_tasked = !eligible.is_empty() && eligible.iter().all(|s| s.task_rate().is_some());
    let all_priced = !eligible.is_empty()
        && eligible.iter().all(|s| {
            s.cost_per_run_usd()
                .is_some_and(|v| v.is_finite() && v > 0.0)
        });
    let all_priced_nonneg = !eligible.is_empty()
        && eligible.iter().all(|s| {
            s.cost_per_run_usd()
                .is_some_and(|v| v.is_finite() && v >= 0.0)
        });
    Weights {
        cost: if all_priced { w.cost } else { 0.0 },
        task: if all_tasked { w.task } else { 0.0 },
        cost_per_pass: if all_priced_nonneg && all_tasked {
            w.cost_per_pass
        } else {
            0.0
        },
        ..*w
    }
}

/// One lane's composite result.
#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    /// Display label: provider id, plus `/model` when one provider raced
    /// several models.
    pub name: String,
    /// Model that was benchmarked.
    pub model: String,
    /// Composite score: `100` for the best lane, less for the rest.
    pub score: f64,
}

/// Scores all successful lanes; returned sorted best-first.
///
/// Lanes missing a usable metric (e.g. zero tokens/s) are skipped to keep
/// ratios meaningful. Returns an empty vector when fewer than two lanes
/// qualify — a single lane cannot lose a race.
#[must_use]
pub fn score_lanes(summaries: &[LaneSummary], w: &Weights) -> Vec<Scored> {
    score_group(
        &summaries
            .iter()
            .filter(|s| s.variant.is_none())
            .collect::<Vec<_>>(),
        w,
    )
}

/// Scores each prompt-variant group separately — variants race different
/// prompts, so their lanes must not compete head-to-head in one podium.
///
/// Returns `(variant label, scored lanes)` pairs in first-seen order;
/// plain (variant-less) races yield exactly one group labelled `None`.
#[must_use]
pub fn score_groups(summaries: &[LaneSummary], w: &Weights) -> Vec<(Option<String>, Vec<Scored>)> {
    let mut order: Vec<Option<String>> = Vec::new();
    for s in summaries {
        if !order.contains(&s.variant) {
            order.push(s.variant.clone());
        }
    }
    order
        .into_iter()
        .map(|v| {
            let group: Vec<&LaneSummary> = summaries
                .iter()
                .filter(|s| s.variant == v)
                .collect::<Vec<_>>();
            (v, score_group(&group, w))
        })
        .collect()
}

/// Shared scoring over a pre-selected group of lanes.
fn score_group(lanes: &[&LaneSummary], w: &Weights) -> Vec<Scored> {
    let lanes: Vec<&LaneSummary> = lanes
        .iter()
        .filter(|s| s.successful() && s.goodput_tokens_per_sec() > 0.0 && s.mean_ttfb_ms() > 0.0)
        .copied()
        .collect();
    if lanes.len() < 2 {
        return Vec::new();
    }
    let best_ttfb = lanes
        .iter()
        .map(|s| s.mean_ttfb_ms())
        .fold(f64::MAX, f64::min);
    let best_tps = lanes
        .iter()
        .map(|s| s.goodput_tokens_per_sec())
        .fold(f64::MIN, f64::max);
    let best_p95 = lanes
        .iter()
        .map(|s| s.p95_total_ms())
        .fold(f64::MAX, f64::min);
    if !best_ttfb.is_finite()
        || best_ttfb <= 0.0
        || !best_tps.is_finite()
        || best_tps <= 0.0
        || !best_p95.is_finite()
        || best_p95 <= 0.0
    {
        return Vec::new();
    }
    // Cost applies only when every scored lane has pricing; otherwise the
    // weight is dropped (and the effective total renormalized) so unpriced
    // lanes are not silently favored.
    let costs: Vec<Option<f64>> = lanes.iter().map(|s| s.cost_per_run_usd()).collect();
    let all_priced = costs
        .iter()
        .all(|c| c.is_some_and(|v| v.is_finite() && v > 0.0));
    let all_priced_nonneg = costs
        .iter()
        .all(|c| c.is_some_and(|v| v.is_finite() && v >= 0.0));
    let cost_w = if all_priced { w.cost } else { 0.0 };
    let best_cost = costs.iter().filter_map(|c| *c).fold(f64::MAX, f64::min);
    let all_tasked = lanes.iter().all(|s| s.task_rate().is_some());
    let task_w = if all_tasked { w.task } else { 0.0 };
    let best_task = lanes
        .iter()
        .filter_map(|s| s.task_rate())
        .fold(0.0_f64, f64::max);
    let cpp_w = if all_priced_nonneg && all_tasked {
        w.cost_per_pass
    } else {
        0.0
    };
    let cpps: Vec<Option<f64>> = lanes.iter().map(|s| s.cost_per_pass_usd()).collect();
    let any_cpp_pass = cpps.iter().any(Option::is_some);
    let any_free_cpp = cpps.iter().any(|c| c.is_some_and(|v| v == 0.0));
    let best_pos_cpp = cpps
        .iter()
        .filter_map(|c| c.filter(|v| v.is_finite() && *v > 0.0))
        .fold(f64::MAX, f64::min);
    let effective_total =
        w.total() - (w.cost - cost_w) - (w.task - task_w) - (w.cost_per_pass - cpp_w);
    if !effective_total.is_finite() || effective_total <= 0.0 {
        return Vec::new();
    }

    let worst_pass_cpp_ratio = cpps
        .iter()
        .flatten()
        .copied()
        .map(|v| {
            if v <= 0.0 {
                1.0
            } else if best_pos_cpp.is_finite() && best_pos_cpp < f64::MAX {
                let r = v / best_pos_cpp;
                if any_free_cpp {
                    1.0 + r
                } else {
                    r
                }
            } else {
                1.0
            }
        })
        .fold(1.0_f64, f64::max);
    let zero_pass_cpp_penalty = (worst_pass_cpp_ratio * 2.0).max(100.0);

    let mut scored: Vec<Scored> = lanes
        .iter()
        .enumerate()
        .map(|(idx, s)| {
            let cost = costs[idx];
            let cpp = cpps[idx];
            let mut penalty = w.ttfb * (s.mean_ttfb_ms() / best_ttfb)
                + w.tps * (best_tps / s.goodput_tokens_per_sec())
                + w.p95 * (s.p95_total_ms() / best_p95);
            if cost_w > 0.0 && best_cost.is_finite() && best_cost > 0.0 {
                penalty += cost_w * (cost.unwrap_or(best_cost) / best_cost);
            }
            if task_w > 0.0 {
                let rate = s.task_rate().unwrap_or(0.0);
                let ratio = if best_task <= 1e-9 {
                    1.0
                } else if rate <= 1e-9 {
                    best_task / 1e-2
                } else {
                    best_task / rate
                };
                penalty += task_w * ratio;
            }
            if cpp_w > 0.0 {
                let ratio = if !any_cpp_pass {
                    1.0
                } else {
                    match cpp {
                        None => zero_pass_cpp_penalty,
                        Some(v) if v <= 0.0 => 1.0,
                        Some(v) if best_pos_cpp.is_finite() && best_pos_cpp < f64::MAX => {
                            let r = v / best_pos_cpp;
                            if any_free_cpp {
                                1.0 + r
                            } else {
                                r
                            }
                        }
                        Some(_) => 1.0,
                    }
                };
                penalty += cpp_w * ratio;
            }
            let score = if penalty.is_finite() && penalty > 0.0 {
                100.0 * effective_total / penalty
            } else {
                0.0
            };
            Scored {
                name: s.name.clone(),
                model: s.model.clone(),
                score,
            }
        })
        .collect();
    scored.sort_by(|a, b| b.score.total_cmp(&a.score));
    // When one provider races several models, disambiguate labels with the model.
    let duplicated: Vec<String> = scored
        .iter()
        .map(|s| s.name.clone())
        .filter(|n| scored.iter().filter(|x| x.name == *n).count() > 1)
        .collect();
    for s in &mut scored {
        if duplicated.contains(&s.name) && !s.model.is_empty() {
            s.name = format!("{}/{}", s.name, s.model);
        }
    }
    scored
}

/// Looks up a lane's finite composite podium score within its prompt-variant group.
///
/// Matches either the disambiguated `label` (`provider/model`) or `(lane.name,
/// lane.model)` directly so partial failures or multi-variant sweeps never lose
/// a lane's score when `score_group` deduplicates within one variant's
/// successful lanes while callers disambiguate globally. Non-finite scores are
/// ignored.
pub(crate) fn find_score_for_lane(
    groups: &[(Option<String>, Vec<Scored>)],
    lane: &LaneSummary,
    label: &str,
) -> Option<f64> {
    groups
        .iter()
        .filter(|(variant, _)| *variant == lane.variant)
        .flat_map(|(_, lanes)| lanes.iter())
        .find(|scored| {
            (scored.name == label && (scored.model == lane.model || scored.model.is_empty()))
                || (scored.name == lane.name && scored.model == lane.model)
        })
        .map(|scored| scored.score)
        .filter(|score| score.is_finite())
}

/// Renders the podium as a terminal/markdown-friendly block. For sweep
/// runs, use [`podiums`] — one podium per variant.
#[must_use]
pub fn podium(scored: &[Scored], w: &Weights) -> String {
    if scored.is_empty() {
        return String::new();
    }
    let medals = ["🥇", "🥈", "🥉"];
    let mut out = format!(
        "\n🏆 podium — weights: ttfb {:.0} / tps {:.0} / p95 {:.0}",
        w.ttfb, w.tps, w.p95
    );
    if w.cost > 0.0 {
        out.push_str(&format!(" / cost {:.0}", w.cost));
    }
    if w.task > 0.0 {
        out.push_str(&format!(" / task {:.0}", w.task));
    }
    if w.cost_per_pass > 0.0 {
        out.push_str(&format!(" / cost/pass {:.0}", w.cost_per_pass));
    }
    out.push('\n');
    for (i, s) in scored.iter().enumerate() {
        let medal = medals.get(i).copied().unwrap_or(" ");
        out.push_str(&format!("  {medal} {:<22} score {:.1}\n", s.name, s.score));
    }
    out
}

/// Renders one podium per variant group (see [`score_groups`]).
#[must_use]
pub fn podiums(groups: &[(Option<String>, Vec<Scored>)], w: &Weights) -> String {
    let mut out = String::new();
    for (variant, scored) in groups {
        let block = podium(scored, w);
        if block.is_empty() {
            continue;
        }
        match variant {
            Some(v) => out.push_str(&format!("\n\u{2014} variant `{v}` \u{2014}{block}")),
            None => out.push_str(&block),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::RunMetrics;

    fn sample_lane(name: &str, model: &str, task_ok: Option<bool>) -> LaneSummary {
        LaneSummary {
            name: name.into(),
            model: model.into(),
            runs: vec![RunMetrics {
                total_ms: 200.0,
                ttfb_ms: 50.0,
                tokens: 50,
                task_ok,
                ..RunMetrics::default()
            }],
            concurrency: 1,
            ..LaneSummary::default()
        }
    }

    #[test]
    fn zero_effective_weights_returns_empty_instead_of_nan() {
        let lanes = [
            sample_lane("unpriced-a", "local-a", None),
            sample_lane("unpriced-b", "local-b", None),
        ];
        let cost_only = Weights {
            ttfb: 0.0,
            tps: 0.0,
            p95: 0.0,
            cost: 100.0,
            task: 0.0,
            cost_per_pass: 0.0,
        };
        assert!(score_lanes(&lanes, &cost_only).is_empty());

        let task_only = Weights {
            ttfb: 0.0,
            tps: 0.0,
            p95: 0.0,
            cost: 0.0,
            task: 100.0,
            cost_per_pass: 0.0,
        };
        assert!(score_lanes(&lanes, &task_only).is_empty());
    }

    #[test]
    fn applied_weights_matches_score_group_and_podium_prints_cost() {
        let mixed = [
            sample_lane("openai", "gpt-4o-mini", Some(true)),
            sample_lane("ollama", "llama3.2", None),
        ];
        let w = Weights {
            cost: 25.0,
            task: 40.0,
            ..Weights::default()
        };
        let applied = applied_weights(&mixed, &w);
        assert_eq!(applied.cost, 0.0);
        assert_eq!(applied.task, 0.0);

        let all_ok = [
            sample_lane("openai", "gpt-4o-mini", Some(true)),
            sample_lane("gemini", "gemini-2.0-flash", Some(true)),
        ];
        let applied = applied_weights(&all_ok, &w);
        assert_eq!(applied.cost, 25.0);
        assert_eq!(applied.task, 40.0);

        let scored = score_lanes(&all_ok, &applied);
        let text = podium(&scored, &applied);
        assert!(text.contains("/ cost 25"), "{text}");
        assert!(text.contains("/ task 40"), "{text}");
    }

    #[test]
    fn cost_per_pass_weight_penalizes_zero_pass_and_handles_free_lanes() {
        let parsed = Weights::parse("ttfb=0,tps=0,p95=0,task=0,cost_per_pass=100").expect("parse");
        assert_eq!(parsed.cost_per_pass, 100.0);

        let passing = sample_lane("openai", "gpt-4o-mini", Some(true));
        let failing = sample_lane("gemini", "gemini-2.0-flash", Some(false));
        let lanes = [passing, failing];

        // Even though failing has cost_per_pass_usd() == None, weight stays active!
        let applied = applied_weights(&lanes, &parsed);
        assert_eq!(applied.cost_per_pass, 100.0);
        let scored = score_lanes(&lanes, &applied);
        assert_eq!(scored.len(), 2);
        assert_eq!(scored[0].name, "openai");
        assert!((scored[0].score - 100.0).abs() < 1e-6);
        assert!((scored[1].score - 1.0).abs() < 1e-6);

        // Both lanes 0% pass -> finite equal scores (no NaN / div-by-zero)
        let both_fail = [
            sample_lane("openai", "gpt-4o-mini", Some(false)),
            sample_lane("gemini", "gemini-2.0-flash", Some(false)),
        ];
        let scored_fail = score_lanes(&both_fail, &parsed);
        assert_eq!(scored_fail.len(), 2);
        assert!(scored_fail
            .iter()
            .all(|s| s.score.is_finite() && (s.score - 100.0).abs() < 1e-6));

        // $0.00 free passing lane beats paid passing lane without dividing by zero
        let mut free_book = crate::cost::PriceBook::new();
        free_book.insert(
            "local/free",
            crate::cost::TokenRates {
                input: 0.0,
                output: 0.0,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        let mut free_lane = sample_lane("local", "free", Some(true));
        free_lane.price_book = Some(free_book);
        let paid_lane = sample_lane("openai", "gpt-4o-mini", Some(true));
        let mixed_price = [free_lane, paid_lane];
        assert_eq!(applied_weights(&mixed_price, &parsed).cost_per_pass, 100.0);
        let scored_free = score_lanes(&mixed_price, &parsed);
        assert_eq!(scored_free[0].name, "local");
        assert!(scored_free[0].score > scored_free[1].score);
        assert!(scored_free.iter().all(|s| s.score.is_finite()));
    }

    #[test]
    fn find_score_for_lane_handles_partial_provider_failure_sweeps_and_nan() {
        let ok_openai = sample_lane("openai", "gpt-4o-mini", Some(true));
        let mut failed_openai = sample_lane("openai", "bad-model", None);
        failed_openai.runs.clear();
        failed_openai.error = Some("404".into());
        let ok_anthropic = sample_lane("anthropic", "claude-haiku", Some(true));

        let summaries = [ok_openai.clone(), failed_openai, ok_anthropic];
        let groups = score_groups(&summaries, &Weights::default());
        // Globally disambiguated label is "openai/gpt-4o-mini", whereas
        // `score_group` saw only one successful openai lane so `Scored.name` is "openai".
        let score = find_score_for_lane(&groups, &ok_openai, "openai/gpt-4o-mini");
        assert!(score.is_some(), "must match despite global disambiguation");

        // Non-finite scores injected by callers are filtered out.
        let nan_groups = vec![(
            None,
            vec![
                Scored {
                    name: "openai".into(),
                    model: "gpt-4o-mini".into(),
                    score: f64::NAN,
                },
                Scored {
                    name: "anthropic".into(),
                    model: "claude-haiku".into(),
                    score: f64::INFINITY,
                },
            ],
        )];
        assert_eq!(find_score_for_lane(&nan_groups, &ok_openai, "openai"), None);

        // Variant scoping prevents cross-variant matches.
        let mut sweep_lane = ok_openai.clone();
        sweep_lane.variant = Some("short".into());
        assert_eq!(
            find_score_for_lane(&groups, &sweep_lane, "openai/gpt-4o-mini"),
            None
        );
    }
}
