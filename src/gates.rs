//! CI quality gates over race results.
//!
//! The binary's `run` module consumes these from the CLI; exposing them in the
//! library lets CI pipelines and embedders apply the same checks to any
//! `LaneSummary` set.

use crate::bench::LaneSummary;

/// One lane that exceeded the TTFB threshold.
#[derive(Debug, Clone, PartialEq)]
pub struct TtfbOffender {
    /// Provider id.
    pub name: String,
    /// Model that was benchmarked.
    pub model: String,
    /// Mean TTFB in ms.
    pub ttfb_ms: f64,
}

/// Lanes whose mean TTFB exceeds `max_ms` (successful lanes only).
///
/// A non-finite or negative threshold fails closed: every successful lane is
/// reported as an offender so invalid thresholds (`NaN`, `Inf`, `< 0`) cannot
/// silently pass the gate.
#[must_use]
pub fn ttfb_offenders(summaries: &[LaneSummary], max_ms: f64) -> Vec<TtfbOffender> {
    let invalid_threshold = !max_ms.is_finite() || max_ms < 0.0;
    summaries
        .iter()
        .filter(|s| {
            s.successful()
                && (invalid_threshold || !s.mean_ttfb_ms().is_finite() || s.mean_ttfb_ms() > max_ms)
        })
        .map(|s| TtfbOffender {
            name: s.name.clone(),
            model: s.model.clone(),
            ttfb_ms: s.mean_ttfb_ms(),
        })
        .collect()
}

/// `true` when at least one lane raced but none succeeded.
///
/// Without this, `--max-ttfb` and `--baseline` gates would pass on a run
/// where every provider errored — a green pipeline over a total outage.
#[must_use]
pub fn all_lanes_failed(summaries: &[LaneSummary]) -> bool {
    !summaries.is_empty() && summaries.iter().all(|s| !s.successful())
}

/// Renders the `--max-ttfb` gate outcome: failure lines to stderr level
/// (callers print them), pass line only when not quiet.
#[must_use]
pub fn render_ttfb_verdict(offenders: &[TtfbOffender], max_ms: f64, quiet: bool) -> Verdict {
    if !max_ms.is_finite() || max_ms < 0.0 {
        return Verdict::Fail(format!("✗ TTFB GATE FAILED (invalid threshold: {max_ms})"));
    }
    if offenders.is_empty() {
        Verdict::Pass(if quiet {
            String::new()
        } else {
            format!("✓ TTFB gate passed (all providers under {max_ms:.0} ms)")
        })
    } else {
        let mut out = format!("✗ TTFB GATE FAILED (threshold {max_ms:.0} ms):");
        for o in offenders {
            out.push_str(&format!(
                "\n  {} — TTFB {:.0} ms exceeds threshold",
                o.name, o.ttfb_ms
            ));
        }
        Verdict::Fail(out)
    }
}

/// Outcome of a rendered gate.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Gate passed; message may be empty when quiet.
    Pass(String),
    /// Gate failed; message lists the offenders.
    Fail(String),
}

impl Verdict {
    /// `true` when the gate failed (the process should exit non-zero).
    #[must_use]
    pub fn failed(&self) -> bool {
        matches!(self, Verdict::Fail(_))
    }

    /// The human-readable message.
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            Verdict::Pass(m) | Verdict::Fail(m) => m,
        }
    }
}

/// Declarative multi-metric Service Level Objective (SLO) policy evaluated
/// against race results.
///
/// Every configured rule must hold for every raced lane. Unset fields (`None`)
/// are not checked; an empty policy produces zero breaches.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SloPolicy {
    /// Maximum allowed per-request TTFB p95 in milliseconds.
    #[serde(
        default,
        deserialize_with = "crate::util::de_opt_f64",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_ttfb_p95_ms: Option<f64>,
    /// Maximum allowed per-request total latency p95 in milliseconds.
    #[serde(
        default,
        deserialize_with = "crate::util::de_opt_f64",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_total_p95_ms: Option<f64>,
    /// Maximum allowed inter-token latency (ITL) p95 in milliseconds.
    #[serde(
        default,
        deserialize_with = "crate::util::de_opt_f64",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_itl_p95_ms: Option<f64>,
    /// Minimum required goodput in output tokens per second.
    #[serde(
        default,
        deserialize_with = "crate::util::de_opt_f64",
        skip_serializing_if = "Option::is_none"
    )]
    pub min_goodput_tps: Option<f64>,
    /// Maximum allowed request failure rate (`0.0..=1.0`).
    #[serde(
        default,
        deserialize_with = "crate::util::de_opt_f64",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_error_rate: Option<f64>,
    /// Minimum required task pass rate (`0.0..=1.0`).
    #[serde(
        default,
        deserialize_with = "crate::util::de_opt_f64",
        skip_serializing_if = "Option::is_none"
    )]
    pub min_task_pass_rate: Option<f64>,
    /// Maximum allowed cost per round in USD.
    #[serde(
        default,
        deserialize_with = "crate::util::de_opt_f64",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_cost_per_run_usd: Option<f64>,
    /// Maximum allowed cost per passing checked request in USD.
    #[serde(
        default,
        deserialize_with = "crate::util::de_opt_f64",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_cost_per_pass_usd: Option<f64>,
}

const MAX_SLO_SPEC_BYTES: usize = 4096;

impl SloPolicy {
    /// `true` when no SLO threshold is configured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.max_ttfb_p95_ms.is_none()
            && self.max_total_p95_ms.is_none()
            && self.max_itl_p95_ms.is_none()
            && self.min_goodput_tps.is_none()
            && self.max_error_rate.is_none()
            && self.min_task_pass_rate.is_none()
            && self.max_cost_per_run_usd.is_none()
            && self.max_cost_per_pass_usd.is_none()
    }

    /// Validates that every configured threshold is finite, non-negative, and
    /// within `0.0..=1.0` for rate fields (`max_error_rate`, `min_task_pass_rate`).
    pub fn validate(&self) -> std::result::Result<(), String> {
        let non_neg = [
            ("max_ttfb_p95_ms", self.max_ttfb_p95_ms),
            ("max_total_p95_ms", self.max_total_p95_ms),
            ("max_itl_p95_ms", self.max_itl_p95_ms),
            ("min_goodput_tps", self.min_goodput_tps),
            ("max_error_rate", self.max_error_rate),
            ("min_task_pass_rate", self.min_task_pass_rate),
            ("max_cost_per_run_usd", self.max_cost_per_run_usd),
            ("max_cost_per_pass_usd", self.max_cost_per_pass_usd),
        ];
        for (name, value) in non_neg {
            if let Some(v) = value {
                if !v.is_finite() || v < 0.0 {
                    return Err(format!(
                        "SLO threshold '{name}' must be a finite non-negative number, got {v}"
                    ));
                }
            }
        }
        for (name, value) in [
            ("max_error_rate", self.max_error_rate),
            ("min_task_pass_rate", self.min_task_pass_rate),
        ] {
            if let Some(v) = value {
                if !(0.0..=1.0).contains(&v) {
                    return Err(format!(
                        "SLO threshold '{name}' must be between 0.0 and 1.0, got {v}"
                    ));
                }
            }
        }
        Ok(())
    }

    /// Parses a comma-separated `key=value` SLO specification string.
    ///
    /// Rejects strings longer than 4096 bytes, control characters, empty specs
    /// or empty segments, duplicate keys, unknown keys, and invalid values.
    pub fn parse_spec(spec: &str) -> std::result::Result<Self, String> {
        if spec.len() > MAX_SLO_SPEC_BYTES {
            return Err(format!(
                "SLO spec exceeds maximum length of {MAX_SLO_SPEC_BYTES} bytes"
            ));
        }
        if spec.chars().any(char::is_control) {
            return Err("SLO spec must not contain control characters".to_string());
        }
        let trimmed = spec.trim();
        if trimmed.is_empty() {
            return Err("SLO spec must not be empty".to_string());
        }
        let mut policy = Self::default();
        for raw_part in trimmed.split(',') {
            let part = raw_part.trim();
            if part.is_empty() {
                return Err("SLO spec contains an empty entry".to_string());
            }
            let Some((raw_key, raw_val)) = part.split_once('=') else {
                return Err(format!("invalid SLO entry '{part}': expected key=value"));
            };
            let key = raw_key.trim();
            let val_str = raw_val.trim();
            if key.is_empty() || val_str.is_empty() {
                return Err(format!("invalid SLO entry '{part}': expected key=value"));
            }
            let parsed: f64 = val_str.parse().map_err(|_| {
                format!("invalid numeric value '{val_str}' for SLO threshold '{key}'")
            })?;
            let val = normalize_zero(parsed);
            let slot = match key {
                "max_ttfb_p95_ms" => &mut policy.max_ttfb_p95_ms,
                "max_total_p95_ms" => &mut policy.max_total_p95_ms,
                "max_itl_p95_ms" => &mut policy.max_itl_p95_ms,
                "min_goodput_tps" => &mut policy.min_goodput_tps,
                "max_error_rate" => &mut policy.max_error_rate,
                "min_task_pass_rate" => &mut policy.min_task_pass_rate,
                "max_cost_per_run_usd" => &mut policy.max_cost_per_run_usd,
                "max_cost_per_pass_usd" => &mut policy.max_cost_per_pass_usd,
                _ => {
                    return Err(format!("unknown SLO threshold '{key}'"));
                }
            };
            if slot.is_some() {
                return Err(format!("duplicate SLO threshold '{key}'"));
            }
            *slot = Some(val);
        }
        policy.validate()?;
        Ok(policy)
    }

    /// Merges `overlay` onto `self`, preferring any `Some` threshold in `overlay`.
    #[must_use]
    pub fn merge(self, overlay: Self) -> Self {
        Self {
            max_ttfb_p95_ms: overlay.max_ttfb_p95_ms.or(self.max_ttfb_p95_ms),
            max_total_p95_ms: overlay.max_total_p95_ms.or(self.max_total_p95_ms),
            max_itl_p95_ms: overlay.max_itl_p95_ms.or(self.max_itl_p95_ms),
            min_goodput_tps: overlay.min_goodput_tps.or(self.min_goodput_tps),
            max_error_rate: overlay.max_error_rate.or(self.max_error_rate),
            min_task_pass_rate: overlay.min_task_pass_rate.or(self.min_task_pass_rate),
            max_cost_per_run_usd: overlay.max_cost_per_run_usd.or(self.max_cost_per_run_usd),
            max_cost_per_pass_usd: overlay.max_cost_per_pass_usd.or(self.max_cost_per_pass_usd),
        }
    }
}

/// One SLO violation (or fail-closed availability/policy error).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct SloBreach {
    /// Provider id (or `"slo"` / `"race"` for policy/race-level errors).
    pub name: String,
    /// Model that was benchmarked (empty for policy/race-level errors).
    pub model: String,
    /// SLO rule identifier (e.g. `"max_ttfb_p95_ms"`, `"availability"`, `"policy"`).
    pub metric: String,
    /// Observed metric value, or `None` when unavailable or non-finite.
    pub observed: Option<f64>,
    /// Configured threshold value.
    pub threshold: f64,
    /// Human-readable explanation of the breach.
    pub detail: String,
}

/// Returns `true` when any breach in `breaches` applies to `lane`.
///
/// Matches exact `(name, model)` (or empty `model` for unscoped provider-level
/// breaches) plus global policy/race breaches (`name` in `{"slo", "race"}` with
/// empty `model`, or `name == "slo" && metric == "policy"`).
/// Because [`SloBreach`] carries no `variant` field under `docs/schema.json`,
/// multi-variant sweeps sharing `(name, model)` are treated fail-closed.
pub(crate) fn lane_breached(lane: &LaneSummary, breaches: &[SloBreach]) -> bool {
    breaches.iter().any(|b| {
        (matches!(b.name.as_str(), "slo" | "race") && b.model.is_empty())
            || (b.name == "slo" && b.metric == "policy")
            || (b.name == lane.name && (b.model == lane.model || b.model.is_empty()))
    })
}

#[derive(Clone, Copy)]
enum SloUnit {
    Ms,
    Tps,
    Rate,
    Usd,
}

fn normalize_zero(v: f64) -> f64 {
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

fn format_slo_value(v: f64, unit: SloUnit) -> String {
    match unit {
        SloUnit::Ms => format!("{v:.1} ms"),
        SloUnit::Tps => format!("{v:.1} tok/s"),
        SloUnit::Rate => format!("{:.1}%", v * 100.0),
        SloUnit::Usd => format!("${v:.6}"),
    }
}

fn check_slo_rule(
    breaches: &mut Vec<SloBreach>,
    lane: &LaneSummary,
    metric: &str,
    observed: Option<f64>,
    threshold: Option<f64>,
    is_upper_bound: bool,
    unit: SloUnit,
) {
    let Some(threshold) = threshold else {
        return;
    };
    let threshold = normalize_zero(threshold);
    match observed.filter(|v| v.is_finite()) {
        None => breaches.push(SloBreach {
            name: lane.name.clone(),
            model: lane.model.clone(),
            metric: metric.to_string(),
            observed: None,
            threshold,
            detail: format!("{metric} unavailable"),
        }),
        Some(obs) => {
            let obs = normalize_zero(obs);
            let violated = if is_upper_bound {
                obs > threshold
            } else {
                obs < threshold
            };
            if violated {
                let cmp = if is_upper_bound {
                    "exceeds max"
                } else {
                    "below min"
                };
                breaches.push(SloBreach {
                    name: lane.name.clone(),
                    model: lane.model.clone(),
                    metric: metric.to_string(),
                    observed: Some(obs),
                    threshold,
                    detail: format!(
                        "{} {cmp} {}",
                        format_slo_value(obs, unit),
                        format_slo_value(threshold, unit)
                    ),
                });
            }
        }
    }
}

/// Evaluates `policy` across every lane in `summaries`, failing closed on
/// invalid policies, empty races, failed lanes, and unavailable metrics.
#[must_use]
pub fn evaluate_slo(summaries: &[LaneSummary], policy: &SloPolicy) -> Vec<SloBreach> {
    if policy.is_empty() {
        return Vec::new();
    }
    if let Err(msg) = policy.validate() {
        if summaries.is_empty() {
            return vec![SloBreach {
                name: "slo".into(),
                model: String::new(),
                metric: "policy".into(),
                observed: None,
                threshold: 0.0,
                detail: msg,
            }];
        }
        return summaries
            .iter()
            .map(|s| SloBreach {
                name: s.name.clone(),
                model: s.model.clone(),
                metric: "policy".into(),
                observed: None,
                threshold: 0.0,
                detail: msg.clone(),
            })
            .collect();
    }
    if summaries.is_empty() {
        return vec![SloBreach {
            name: "race".into(),
            model: String::new(),
            metric: "availability".into(),
            observed: Some(0.0),
            threshold: 1.0,
            detail: "no lanes raced".into(),
        }];
    }

    let mut breaches = Vec::new();
    for s in summaries {
        if !s.successful() {
            breaches.push(SloBreach {
                name: s.name.clone(),
                model: s.model.clone(),
                metric: "availability".into(),
                observed: Some(0.0),
                threshold: 1.0,
                detail: s.error.clone().unwrap_or_else(|| "lane failed".into()),
            });
            continue;
        }
        check_slo_rule(
            &mut breaches,
            s,
            "max_ttfb_p95_ms",
            s.request_ttfb_p95_ms(),
            policy.max_ttfb_p95_ms,
            true,
            SloUnit::Ms,
        );
        check_slo_rule(
            &mut breaches,
            s,
            "max_total_p95_ms",
            s.request_total_p95_ms(),
            policy.max_total_p95_ms,
            true,
            SloUnit::Ms,
        );
        check_slo_rule(
            &mut breaches,
            s,
            "max_itl_p95_ms",
            s.itl_p95_ms(),
            policy.max_itl_p95_ms,
            true,
            SloUnit::Ms,
        );
        check_slo_rule(
            &mut breaches,
            s,
            "min_goodput_tps",
            Some(s.goodput_tokens_per_sec()),
            policy.min_goodput_tps,
            false,
            SloUnit::Tps,
        );
        check_slo_rule(
            &mut breaches,
            s,
            "max_error_rate",
            s.request_failure_rate().or_else(|| s.failure_rate()),
            policy.max_error_rate,
            true,
            SloUnit::Rate,
        );
        check_slo_rule(
            &mut breaches,
            s,
            "min_task_pass_rate",
            s.task_rate(),
            policy.min_task_pass_rate,
            false,
            SloUnit::Rate,
        );
        check_slo_rule(
            &mut breaches,
            s,
            "max_cost_per_run_usd",
            s.cost_per_run_usd(),
            policy.max_cost_per_run_usd,
            true,
            SloUnit::Usd,
        );
        check_slo_rule(
            &mut breaches,
            s,
            "max_cost_per_pass_usd",
            s.cost_per_pass_usd(),
            policy.max_cost_per_pass_usd,
            true,
            SloUnit::Usd,
        );
    }
    breaches
}

/// Renders the declarative SLO gate outcome: pass line only when not quiet,
/// or a structured failure listing every breach.
#[must_use]
pub fn render_slo_verdict(breaches: &[SloBreach], quiet: bool) -> Verdict {
    if breaches.is_empty() {
        Verdict::Pass(if quiet {
            String::new()
        } else {
            "✓ SLO gate passed".to_string()
        })
    } else {
        let mut out = format!(
            "✗ SLO GATE FAILED ({} breach{}):",
            breaches.len(),
            if breaches.len() == 1 { "" } else { "es" }
        );
        for b in breaches {
            let name = crate::util::sanitize_control_chars(&b.name);
            let model = crate::util::sanitize_control_chars(&b.model);
            let metric = crate::util::sanitize_control_chars(&b.metric);
            let detail = crate::util::sanitize_control_chars(&b.detail);
            if model.is_empty() {
                out.push_str(&format!("\n  {name} — {metric}: {detail}"));
            } else {
                out.push_str(&format!("\n  {name} ({model}) — {metric}: {detail}"));
            }
        }
        Verdict::Fail(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::{FailureClass, RequestAttempt, RequestOutcome, RoundFailure, RunMetrics};
    use std::panic::{RefUnwindSafe, UnwindSafe};

    #[test]
    fn non_finite_or_negative_ttfb_threshold_fails_closed() {
        let lane = LaneSummary {
            name: "fast".into(),
            model: "m".into(),
            runs: vec![RunMetrics {
                total_ms: 50.0,
                ttfb_ms: 10.0,
                tokens: 10,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            let offenders = ttfb_offenders(std::slice::from_ref(&lane), bad);
            assert_eq!(offenders.len(), 1, "bad threshold {bad} must fail closed");
            assert!(render_ttfb_verdict(&[], bad, false).failed());
            assert!(render_ttfb_verdict(&offenders, bad, false).failed());
        }
    }

    #[test]
    fn slo_policy_auto_traits() {
        fn assert_traits<T: Copy + Send + Sync + Unpin + UnwindSafe + RefUnwindSafe>() {}
        assert_traits::<SloPolicy>();
    }

    #[test]
    fn slo_parse_spec_valid_and_invalid_cases() {
        let p = SloPolicy::parse_spec(
            "max_ttfb_p95_ms=500, max_total_p95_ms=2000.5, max_itl_p95_ms=40, \
             min_goodput_tps=50, max_error_rate=0.05, min_task_pass_rate=0.95, \
             max_cost_per_run_usd=0.01, max_cost_per_pass_usd=0.02",
        )
        .expect("valid full spec");
        assert!(!p.is_empty());
        assert_eq!(p.max_ttfb_p95_ms, Some(500.0));
        assert_eq!(p.max_total_p95_ms, Some(2000.5));
        assert_eq!(p.max_itl_p95_ms, Some(40.0));
        assert_eq!(p.min_goodput_tps, Some(50.0));
        assert_eq!(p.max_error_rate, Some(0.05));
        assert_eq!(p.min_task_pass_rate, Some(0.95));
        assert_eq!(p.max_cost_per_run_usd, Some(0.01));
        assert_eq!(p.max_cost_per_pass_usd, Some(0.02));

        // Negative zero normalizes to positive zero.
        let neg_zero = SloPolicy::parse_spec("max_error_rate=-0.0").expect("-0.0 normalizes");
        assert!(neg_zero
            .max_error_rate
            .is_some_and(|v| v.is_sign_positive()));

        // Invalid specs: empty, empty segments, duplicates, unknown, NaN/Inf, negative, out-of-range rates, control chars, oversize.
        for bad in [
            "",
            "   ",
            ",,,",
            "max_error_rate=0.1,",
            ",max_error_rate=0.1",
            "max_error_rate=0.1,,min_goodput_tps=10",
            "max_error_rate=0.1,max_error_rate=0.2",
            "unknown_metric=10",
            "max_ttfb_p95_ms=NaN",
            "max_ttfb_p95_ms=inf",
            "max_ttfb_p95_ms=-1",
            "max_error_rate=1.1",
            "min_task_pass_rate=1.01",
            "max_error_rate=0.1\n",
            "max_error_rate=0.1\x1b[31m",
            "max_error_rate",
            "max_error_rate=",
            "=0.1",
        ] {
            assert!(
                SloPolicy::parse_spec(bad).is_err(),
                "spec '{bad}' must be rejected"
            );
        }
        let huge = format!("max_ttfb_p95_ms={}", "1".repeat(4096));
        assert!(SloPolicy::parse_spec(&huge).is_err());
    }

    #[test]
    fn slo_merge_prefers_overlay() {
        let base = SloPolicy {
            max_ttfb_p95_ms: Some(500.0),
            max_error_rate: Some(0.1),
            ..SloPolicy::default()
        };
        let overlay = SloPolicy {
            max_ttfb_p95_ms: Some(250.0),
            min_goodput_tps: Some(40.0),
            ..SloPolicy::default()
        };
        let merged = base.merge(overlay);
        assert_eq!(merged.max_ttfb_p95_ms, Some(250.0));
        assert_eq!(merged.max_error_rate, Some(0.1));
        assert_eq!(merged.min_goodput_tps, Some(40.0));
        assert_eq!(merged.max_total_p95_ms, None);
    }

    #[test]
    fn slo_deserializes_integers_in_toml_and_json_and_denies_unknown_fields() {
        let from_toml: SloPolicy =
            toml::from_str("max_ttfb_p95_ms = 500\nmin_goodput_tps = 40\nmax_error_rate = 0\n")
                .expect("toml integer deserialization");
        assert_eq!(from_toml.max_ttfb_p95_ms, Some(500.0));
        assert_eq!(from_toml.min_goodput_tps, Some(40.0));
        assert_eq!(from_toml.max_error_rate, Some(0.0));
        assert_eq!(from_toml.max_total_p95_ms, None);

        let from_json: SloPolicy = serde_json::from_str(
            r#"{"max_ttfb_p95_ms": 500, "max_total_p95_ms": null, "min_task_pass_rate": 1}"#,
        )
        .expect("json integer + null deserialization");
        assert_eq!(from_json.max_ttfb_p95_ms, Some(500.0));
        assert_eq!(from_json.max_total_p95_ms, None);
        assert_eq!(from_json.min_task_pass_rate, Some(1.0));

        assert!(toml::from_str::<SloPolicy>("bogus_field = 1").is_err());
        assert!(serde_json::from_str::<SloPolicy>(r#"{"bogus_field": 1}"#).is_err());
        assert!(serde_json::from_str::<SloPolicy>(r#"{"max_ttfb_p95_ms": "500"}"#).is_err());
        assert!(serde_json::from_str::<SloPolicy>(r#"{"max_ttfb_p95_ms": true}"#).is_err());
    }

    #[test]
    fn evaluate_slo_handles_empty_policy_invalid_policy_empty_race_and_failed_lane() {
        let mut ok_lane = LaneSummary {
            name: "ok".into(),
            model: "m".into(),
            concurrency: 1,
            runs: vec![RunMetrics {
                total_ms: 100.0,
                ttfb_ms: 20.0,
                tokens: 40,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        assert!(evaluate_slo(std::slice::from_ref(&ok_lane), &SloPolicy::default()).is_empty());

        // Invalid policy fails closed (empty summaries and non-empty summaries).
        let bad_policy = SloPolicy {
            max_error_rate: Some(1.5),
            ..SloPolicy::default()
        };
        let bad_empty = evaluate_slo(&[], &bad_policy);
        assert_eq!(bad_empty.len(), 1);
        assert_eq!(bad_empty[0].name, "slo");
        assert_eq!(bad_empty[0].metric, "policy");
        assert_eq!(bad_empty[0].observed, None);

        let bad_nonempty = evaluate_slo(std::slice::from_ref(&ok_lane), &bad_policy);
        assert_eq!(bad_nonempty.len(), 1);
        assert_eq!(bad_nonempty[0].name, "ok");
        assert_eq!(bad_nonempty[0].metric, "policy");

        // Non-empty valid policy on empty race fails closed with availability breach.
        let valid = SloPolicy {
            max_ttfb_p95_ms: Some(500.0),
            ..SloPolicy::default()
        };
        let empty_race = evaluate_slo(&[], &valid);
        assert_eq!(empty_race.len(), 1);
        assert_eq!(empty_race[0].name, "race");
        assert_eq!(empty_race[0].metric, "availability");
        assert_eq!(empty_race[0].observed, Some(0.0));
        assert_eq!(empty_race[0].threshold, 1.0);

        // Failed lane emits ONE availability breach even when many rules are set.
        let failed_lane = LaneSummary {
            name: "dead".into(),
            model: "m".into(),
            error: Some("503 service unavailable".into()),
            ..LaneSummary::default()
        };
        let multi = SloPolicy {
            max_ttfb_p95_ms: Some(100.0),
            max_total_p95_ms: Some(500.0),
            max_itl_p95_ms: Some(10.0),
            min_goodput_tps: Some(50.0),
            ..SloPolicy::default()
        };
        let failed_breaches = evaluate_slo(&[failed_lane], &multi);
        assert_eq!(failed_breaches.len(), 1);
        assert_eq!(failed_breaches[0].metric, "availability");
        assert_eq!(failed_breaches[0].detail, "503 service unavailable");

        // Missing optional metric (no ITL gaps, no tasks, unpriced) fails closed.
        ok_lane.runs[0].itl_gaps_ms.clear();
        let missing = evaluate_slo(
            &[ok_lane],
            &SloPolicy {
                max_itl_p95_ms: Some(50.0),
                min_task_pass_rate: Some(0.9),
                max_cost_per_run_usd: Some(0.01),
                max_cost_per_pass_usd: Some(0.02),
                ..SloPolicy::default()
            },
        );
        assert_eq!(missing.len(), 4);
        assert!(missing.iter().all(|b| b.observed.is_none()));
        assert!(missing.iter().all(|b| b.detail.ends_with("unavailable")));
    }

    #[test]
    fn evaluate_slo_checks_all_eight_metrics_with_request_aware_accessors() {
        let mut book = crate::cost::PriceBook::new();
        book.insert(
            "p/m",
            crate::cost::TokenRates {
                input: 1.0,
                output: 2.0,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        let ok_req = RequestOutcome {
            elapsed_ms: 200.0,
            attempts: vec![RequestAttempt::Success(RunMetrics {
                total_ms: 200.0,
                ttfb_ms: 40.0,
                tokens: 500,
                prompt_tokens: 1_000,
                task_ok: Some(true),
                ..RunMetrics::default()
            })],
        };
        let slow_req = RequestOutcome {
            elapsed_ms: 400.0,
            attempts: vec![RequestAttempt::Success(RunMetrics {
                total_ms: 400.0,
                ttfb_ms: 140.0,
                tokens: 500,
                prompt_tokens: 1_000,
                task_ok: Some(false),
                ..RunMetrics::default()
            })],
        };
        let fail_req = RequestOutcome {
            elapsed_ms: 300.0,
            attempts: vec![RequestAttempt::Failure(RoundFailure {
                task_checked: false,
                requests: Vec::new(),
                elapsed_ms: 300.0,
                class: FailureClass::RateLimit,
                attempts: 1,
                message: "429".into(),
                prompt_id: String::new(),
            })],
        };
        // Round has 3 requests (2 ok, 1 failed => request_failure_rate = 1/3 ≈ 0.3333).
        // Per-request TTFB p95 is between 40 and 140 (~135 ms); total p95 (~390 ms).
        // Cost per run = (2000 * 1 + 1000 * 2) / 1e6 = 0.004; cost per pass = 0.004 / 1 = 0.004.
        let lane = LaneSummary {
            name: "p".into(),
            model: "m".into(),
            concurrency: 3,
            price_book: Some(book),
            runs: vec![RunMetrics {
                requests: vec![ok_req, slow_req, fail_req],
                total_ms: 400.0,
                ttfb_ms: 40.0,
                tokens: 1_000,
                prompt_tokens: 2_000,
                itl_gaps_ms: vec![10.0, 30.0],
                task_ok: Some(true),
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };

        let passing = SloPolicy {
            max_ttfb_p95_ms: Some(150.0),
            max_total_p95_ms: Some(450.0),
            max_itl_p95_ms: Some(35.0),
            min_goodput_tps: Some(100.0),
            max_error_rate: Some(0.5),
            min_task_pass_rate: Some(0.5),
            max_cost_per_run_usd: Some(0.01),
            max_cost_per_pass_usd: Some(0.01),
        };
        let none = evaluate_slo(std::slice::from_ref(&lane), &passing);
        assert!(none.is_empty(), "expected no breaches, got {none:?}");
        assert!(!render_slo_verdict(&none, false).failed());
        assert_eq!(render_slo_verdict(&none, true).message(), "");

        let failing = SloPolicy {
            max_ttfb_p95_ms: Some(50.0),
            max_total_p95_ms: Some(250.0),
            max_itl_p95_ms: Some(15.0),
            min_goodput_tps: Some(10_000.0),
            max_error_rate: Some(0.1),
            min_task_pass_rate: Some(1.0),
            max_cost_per_run_usd: Some(0.001),
            max_cost_per_pass_usd: Some(0.001),
        };
        // Set task_ok to Some(false) on a second run? Actually task_rate is 1.0 on 1 run,
        // so let's add a failing task round check via a second lane check or adjust threshold:
        let mut failing_lane = lane;
        failing_lane.runs[0].task_ok = Some(false);
        // Keep one request passing so cost_per_pass_usd is Some(0.004) while round task_rate is 0.0.
        let breaches = evaluate_slo(&[failing_lane], &failing);
        let metrics: Vec<&str> = breaches.iter().map(|b| b.metric.as_str()).collect();
        assert_eq!(
            metrics,
            vec![
                "max_ttfb_p95_ms",
                "max_total_p95_ms",
                "max_itl_p95_ms",
                "min_goodput_tps",
                "max_error_rate",
                "min_task_pass_rate",
                "max_cost_per_run_usd",
                "max_cost_per_pass_usd",
            ]
        );
        let verdict = render_slo_verdict(&breaches, false);
        assert!(verdict.failed());
        assert!(
            verdict.message().contains("8 breaches"),
            "{}",
            verdict.message()
        );
    }

    #[test]
    fn lane_breached_distinguishes_models_and_handles_global_policy_breaches() {
        let model_a = LaneSummary {
            name: "openrouter".into(),
            model: "model-a".into(),
            ..LaneSummary::default()
        };
        let model_b = LaneSummary {
            name: "openrouter".into(),
            model: "model-b".into(),
            ..LaneSummary::default()
        };
        let breach_a = SloBreach {
            name: "openrouter".into(),
            model: "model-a".into(),
            metric: "min_task_pass_rate".into(),
            observed: Some(0.5),
            threshold: 1.0,
            detail: "50.0% < 100.0%".into(),
        };
        assert!(lane_breached(&model_a, std::slice::from_ref(&breach_a)));
        assert!(!lane_breached(&model_b, std::slice::from_ref(&breach_a)));

        let policy_breach = SloBreach {
            name: "slo".into(),
            model: String::new(),
            metric: "policy".into(),
            observed: None,
            threshold: 0.0,
            detail: "invalid slo".into(),
        };
        assert!(lane_breached(&model_b, &[policy_breach]));

        let global_race_breach = SloBreach {
            name: "race".into(),
            model: String::new(),
            metric: "availability".into(),
            observed: None,
            threshold: 0.0,
            detail: "race aborted".into(),
        };
        assert!(lane_breached(&model_b, &[global_race_breach]));

        // A custom provider literally named "race" with a non-empty model
        // must not taint unrelated lanes.
        let custom_race_breach = SloBreach {
            name: "race".into(),
            model: "custom-m1".into(),
            metric: "max_total_p95_ms".into(),
            observed: Some(900.0),
            threshold: 500.0,
            detail: "900.0 ms exceeds max 500.0 ms".into(),
        };
        assert!(!lane_breached(&model_b, &[custom_race_breach]));
    }
}
