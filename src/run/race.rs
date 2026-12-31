//! The standard race (or sweep) mode.

use super::collect::{race_collect, SignalGuard};
use super::config::{resolve_model, RunConfig};
use super::reports::{
    export_metrics, load_regression, record_history, regression_gate, slo_gate, ttfb_gate,
    write_reports_full,
};
use anyhow::Result;
use llmrace::bench::{FailureClass, LaneSummary};
use llmrace::report;
use std::collections::BTreeMap;
use std::io::IsTerminal as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// API key variables that are not set, each with the lanes that need it.
fn missing_keys(cfg: &RunConfig) -> BTreeMap<&str, Vec<&str>> {
    let mut missing: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for lane in &cfg.providers {
        if let Some(env) = lane.api_key_env.as_deref() {
            if std::env::var(env).is_err() {
                let lanes = missing.entry(env).or_default();
                if !lanes.contains(&lane.id.as_ref()) {
                    lanes.push(lane.id.as_ref());
                }
            }
        }
    }
    missing
}

/// `true` when something downstream reads this run's files or metrics, so a
/// race that cannot start must still write them.
fn has_report_consumer(cfg: &RunConfig) -> bool {
    cfg.json
        || cfg.csv
        || cfg.html
        || cfg.card
        || cfg.junit
        || cfg.sarif
        || cfg.record
        || cfg.pr_comment.is_some()
        || cfg.push_gateway.is_some()
        || cfg.prom_output.is_some()
        || cfg.baseline.is_some()
        || cfg.out != crate::DEFAULT_REPORT_PATH
}

fn print_missing_keys(missing: &BTreeMap<&str, Vec<&str>>) {
    for env in missing.keys() {
        eprintln!("  {env} is not set: export {env}=... and run again");
    }
    eprintln!(
        "  hint: run `llmrace --doctor` to check keys & local servers, or `llmrace --demo` to try offline"
    );
}

/// One note per lane that lost rounds to HTTP 429, so an account limit is not
/// read as the model failing.
fn rate_limit_notes(summaries: &[LaneSummary]) -> Vec<String> {
    summaries
        .iter()
        .filter_map(|lane| {
            let limited = lane
                .failures
                .iter()
                .filter(|f| f.class == FailureClass::RateLimit)
                .count();
            (limited > 0).then(|| {
                format!(
                    "note: {} ({}) hit a rate limit in {limited} of {} rounds. That is a limit on your account or key, not a model error. Race fewer rounds, or pace requests with --rps",
                    llmrace::util::sanitize_control_chars(&lane.name),
                    llmrace::util::sanitize_control_chars(&lane.model),
                    lane.measured_rounds(),
                )
            })
        })
        .collect()
}

/// Runs one full race (or sweep) and returns the process exit code and summaries.
pub(crate) async fn run_race(cfg: RunConfig) -> Result<(i32, Vec<LaneSummary>)> {
    let missing = missing_keys(&cfg);
    let no_lane_can_start = cfg.providers.iter().all(|lane| {
        lane.api_key_env
            .as_deref()
            .is_some_and(|env| missing.contains_key(env))
    });
    if no_lane_can_start && !cfg.providers.is_empty() && !has_report_consumer(&cfg) {
        eprintln!("\u{2717} nothing to race: no API key is set for these providers");
        print_missing_keys(&missing);
        return Ok((1, Vec::new()));
    }
    let stop = Arc::new(AtomicBool::new(false));
    let _signal_guard = (cfg.no_tui || !std::io::stdout().is_terminal()).then(|| {
        SignalGuard::with_flag(
            Arc::clone(&stop),
            "\u{23f9} interrupt received — finishing in-flight rounds, then writing reports…",
        )
    });
    run_race_with_stop(cfg, stop).await
}

/// Runs one full race (or sweep) sharing a caller-owned stop flag (used by
/// `--suite` so one [`SignalGuard`] governs the entire suite).
pub(crate) async fn run_race_with_stop(
    cfg: RunConfig,
    stop: Arc<AtomicBool>,
) -> Result<(i32, Vec<LaneSummary>)> {
    if !cfg.quiet {
        let load_label = if let Some(rps) = cfg.bench.arrival_mode.target_rps() {
            format!(
                "{} {rps} rps (max-in-flight {})",
                cfg.bench.arrival_mode.kind_name(),
                cfg.bench.effective_max_in_flight()
            )
        } else {
            format!("c={}", cfg.bench.concurrency)
        };
        let rounds_desc = match cfg.bench.duration_secs {
            Some(secs) => format!("{secs}s"),
            None if cfg.bench.runs == 1 => "1 round".to_string(),
            None => format!("{} rounds", cfg.bench.runs),
        };
        cfg.status(format!(
            "\u{1f3c1} llmrace v{} — {} provider{} × {} ({} warmup, {})",
            env!("CARGO_PKG_VERSION"),
            cfg.providers.len(),
            if cfg.providers.len() == 1 { "" } else { "s" },
            rounds_desc,
            cfg.bench.warmup,
            load_label,
        ));
        if let Some(judge) = &cfg.judge {
            cfg.status(format!("   prompt: \"{}\"", cfg.prompt.replace('\n', " ")));
            cfg.status(format!(
                "   judge:  {}/{}\n",
                llmrace::util::sanitize_control_chars(&judge.spec.id),
                llmrace::util::sanitize_control_chars(&judge.model),
            ));
        } else {
            cfg.status(format!(
                "   prompt: \"{}\"\n",
                cfg.prompt.replace('\n', " ")
            ));
        }
    }
    if !cfg.quiet {
        for (env, lanes) in missing_keys(&cfg) {
            eprintln!("note: {env} is not set, so {} will fail", lanes.join(", "));
        }
    }
    if cfg.bench.tools {
        cfg.status(format!(
            "\u{1f6e0} tool-calling mode: {} task, argument validity tracked",
            cfg.bench.tool_task
        ));
    }

    // Reasoning models spend the token budget thinking first; a small cap
    // yields almost no visible output (live-verified: gpt-5-nano returned 1
    // visible token with --max-tokens 256).
    let reasoning_capped = cfg.providers.iter().any(|p| {
        let model = resolve_model(&cfg.model_overrides, &p.id, &p.default_model);
        llmrace::provider::thinks_by_default(&model)
    }) && cfg.bench.max_tokens < 512;
    if reasoning_capped && !cfg.quiet {
        cfg.status(
            "\u{1f9e0} note: reasoning models think before the first visible token — consider --max-tokens 512+ so the answer isn't starved",
        );
    }

    let mut summaries = race_collect(&cfg, None, false, Arc::clone(&stop)).await?;
    if stop.load(Ordering::Relaxed) {
        eprintln!("\u{23f9} interrupted — writing partial results");
    }

    let judge_cost_usd = if let Some(judge) = &cfg.judge {
        if !cfg.quiet {
            cfg.status(format!(
                "\u{2696} grading responses with judge {}/{}\u{2026}",
                llmrace::util::sanitize_control_chars(&judge.spec.id),
                llmrace::util::sanitize_control_chars(&judge.model),
            ));
        }
        let judge_report = llmrace::judge::grade_summaries(
            &cfg.client,
            judge,
            &cfg.bench.prompt,
            cfg.bench.rubric.as_deref(),
            &cfg.bench.workload,
            &mut summaries,
            &stop,
        )
        .await?;
        if judge_report.failed_judgments > 0 {
            eprintln!(
                "\u{26a0} judge warning: {} judgment(s) failed during grading",
                judge_report.failed_judgments
            );
        }
        judge_report.judge_cost_usd
    } else {
        None
    };

    if !cfg.quiet {
        let table = report::terminal_table(&summaries);
        cfg.status(format!("\n{table}"));
        if let Some(warning) = report::short_answer_warning(&summaries) {
            eprintln!("note: {warning}");
        }
        for note in rate_limit_notes(&summaries) {
            eprintln!("{note}");
        }
        if cfg.winner {
            let weights = llmrace::score::applied_weights(&summaries, &cfg.weights);
            let groups = llmrace::score::score_groups(&summaries, &weights);
            cfg.status_inline(llmrace::score::podiums(&groups, &weights));
        }
        if let Some(headline) = cfg
            .monthly_requests
            .and_then(|vol| report::monthly_roi(&summaries, vol))
            .and_then(|roi| roi.headline())
        {
            cfg.status(format!("\n\u{1f4b0} {headline}"));
        }
    }

    let loaded = load_regression(&summaries, &cfg);
    let slo_breaches = cfg
        .slo
        .as_ref()
        .map(|policy| llmrace::gates::evaluate_slo(&summaries, policy));
    write_reports_full(
        &summaries,
        &cfg,
        loaded.as_ref().ok().and_then(|report| report.as_ref()),
        judge_cost_usd,
        slo_breaches.as_deref(),
    )?;
    export_metrics(&summaries, &cfg).await?;
    if cfg.record {
        record_history(&summaries, &cfg)?;
    }

    if cfg.notify_desktop && !summaries.is_empty() {
        let winner = summaries.iter().filter(|s| s.successful()).max_by(|a, b| {
            a.goodput_tokens_per_sec()
                .total_cmp(&b.goodput_tokens_per_sec())
        });
        if let Some(w) = winner {
            llmrace::notify::desktop_notification(
                "llmrace complete",
                &format!(
                    "{} won at {:.0} tok/s \u{2014} {} lanes raced",
                    w.name,
                    w.goodput_tokens_per_sec(),
                    summaries.len()
                ),
            );
        }
    }

    let mut gate_failed = false;
    // A run where every lane failed must exit non-zero: the TTFB and
    // baseline gates only judge successful lanes and would otherwise
    // pass over a total outage.
    if llmrace::gates::all_lanes_failed(&summaries) {
        eprintln!("\n✗ every provider failed — no metrics were measured");
        if !cfg.quiet {
            print_missing_keys(&missing_keys(&cfg));
        }
        gate_failed = true;
    }

    if !ttfb_gate(&summaries, &cfg) {
        gate_failed = true;
    }
    if !slo_gate(slo_breaches.as_deref(), &cfg) {
        gate_failed = true;
    }
    let regression = loaded?;
    if !regression_gate(regression.as_ref(), &cfg) {
        gate_failed = true;
    }
    Ok((i32::from(gate_failed), summaries))
}

#[cfg(test)]
mod tests {
    use super::*;
    use llmrace::bench::{RoundFailure, RunMetrics};

    #[test]
    fn rate_limited_rounds_are_explained_and_other_failures_are_not() {
        let failure = |class| RoundFailure {
            task_checked: false,
            requests: Vec::new(),
            elapsed_ms: 100.0,
            class,
            attempts: 1,
            message: "failed".into(),
            prompt_id: String::new(),
        };
        let lane = |failures| LaneSummary {
            name: "openrouter".into(),
            model: "openai/gpt-6-luna".into(),
            runs: vec![RunMetrics::default()],
            failures,
            ..LaneSummary::default()
        };
        let limited = lane(vec![
            failure(FailureClass::RateLimit),
            failure(FailureClass::RateLimit),
            failure(FailureClass::Server),
        ]);
        let broken = lane(vec![failure(FailureClass::Server)]);
        let notes = rate_limit_notes(&[limited, broken]);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("2 of 4 rounds"), "{}", notes[0]);
        assert!(notes[0].contains("openai/gpt-6-luna"), "{}", notes[0]);
    }
}
