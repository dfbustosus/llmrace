//! `--repeat N`: run the same race N times and report run-to-run spread.
//!
//! A single benchmark run can be an outlier (cold start, thermal state, a
//! noisy neighbour). This mode repeats the whole race sequentially and
//! summarises each lane's goodput, latency and TTFB as a median with its
//! min-max range, plus task pass totals and how often each lane was fastest.
//! The summary is descriptive: it never claims statistical significance.

use super::collect::{race_collect, SignalGuard};
use super::config::RunConfig;
use super::reports::write_atomic;
use anyhow::{bail, Result};
use llmrace::bench::LaneSummary;
use llmrace::stats::Sample;
use llmrace::util::{md_escape_cell, sanitize_control_chars};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// Refuse to start when the planned request count exceeds this ceiling.
const MAX_PLANNED_REQUESTS: u64 = 50_000;
/// A lane whose goodput varied at least this much across runs gets a caution.
const CAUTION_SPREAD: f64 = 1.5;
/// Minimum successful runs before a spread caution is meaningful.
const CAUTION_MIN_RUNS: usize = 3;
/// Terminal column width for lane labels.
const LABEL_WIDTH: usize = 34;

/// Identity of one lane, taken from the first completed run.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LaneLabel {
    name: String,
    model: String,
    variant: Option<String>,
}

/// What one run observed for one lane. Everything else in the run's
/// `LaneSummary` (per-round metrics, previews) is dropped immediately so
/// memory stays bounded however long each race is.
#[derive(Debug, Clone, PartialEq)]
struct LaneObs {
    ok: bool,
    /// Goodput in tokens/s; `0.0` when the lane failed.
    goodput: f64,
    mean_total_ms: f64,
    mean_ttfb_ms: f64,
    task_pass: Option<(usize, usize)>,
}

/// Median with its min-max range.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stat {
    median: f64,
    min: f64,
    max: f64,
}

/// One lane aggregated across the completed runs.
#[derive(Debug, Clone, PartialEq)]
struct LaneRow {
    label: LaneLabel,
    runs: usize,
    ok_runs: usize,
    goodput: Option<Stat>,
    latency: Option<Stat>,
    ttfb_median: Option<f64>,
    pass: Option<(usize, usize)>,
    fastest: usize,
    /// `max/min` goodput across ok runs when it reaches [`CAUTION_SPREAD`].
    spread: Option<f64>,
}

fn finite_nonneg(v: f64) -> f64 {
    if v.is_finite() && v >= 0.0 {
        v
    } else {
        0.0
    }
}

fn labels_of(summaries: &[LaneSummary]) -> Vec<LaneLabel> {
    summaries
        .iter()
        .map(|s| LaneLabel {
            name: s.name.clone(),
            model: s.model.clone(),
            variant: s.variant.clone(),
        })
        .collect()
}

fn same_lanes(labels: &[LaneLabel], summaries: &[LaneSummary]) -> bool {
    labels.len() == summaries.len()
        && labels.iter().zip(summaries).all(|(l, s)| {
            l.name == s.name && l.model == s.model && l.variant.as_deref() == s.variant.as_deref()
        })
}

fn observe(summaries: &[LaneSummary]) -> Vec<LaneObs> {
    summaries
        .iter()
        .map(|s| {
            let ok = s.successful();
            LaneObs {
                ok,
                goodput: if ok {
                    finite_nonneg(s.goodput_tokens_per_sec())
                } else {
                    0.0
                },
                mean_total_ms: finite_nonneg(s.mean_total_ms()),
                mean_ttfb_ms: finite_nonneg(s.mean_ttfb_ms()),
                task_pass: s.task_pass(),
            }
        })
        .collect()
}

fn stat_of(values: Vec<f64>) -> Option<Stat> {
    let sample = Sample::from_values(values.into_iter().filter(|v| v.is_finite()).collect());
    if sample.is_empty() {
        return None;
    }
    Some(Stat {
        median: sample.median(),
        min: sample.min()?,
        max: sample.max()?,
    })
}

/// Upper bound on requests one `--repeat` invocation can send.
///
/// `lanes x (warmup + rounds) x parallel x (1 + retries) x repeats`, using
/// checked arithmetic. `None` means the product overflowed.
fn planned_requests(
    lanes: usize,
    warmup: usize,
    rounds: usize,
    parallel: usize,
    retries: usize,
    repeats: usize,
) -> Option<u64> {
    let per_lane = warmup
        .checked_add(rounds)?
        .checked_mul(parallel.max(1))?
        .checked_mul(retries.checked_add(1)?)?;
    let total = per_lane.checked_mul(lanes.max(1))?.checked_mul(repeats)?;
    u64::try_from(total).ok()
}

/// How many runs each lane was fastest in, decided per prompt variant.
///
/// Lanes with different variants raced different prompts and are not
/// comparable. A failed lane has goodput 0 and can never win a run, so a lane
/// that only wins the runs it survives gets no credit for the others. Ties
/// credit every tied lane; a run where every lane failed credits nobody.
fn fastest_counts(labels: &[LaneLabel], runs: &[Vec<LaneObs>]) -> Vec<usize> {
    let mut fastest = vec![0usize; labels.len()];
    for run in runs {
        for (i, obs) in run.iter().enumerate() {
            let Some(label) = labels.get(i) else { continue };
            if !(obs.ok && obs.goodput > 0.0) {
                continue;
            }
            let group_best = run
                .iter()
                .enumerate()
                .filter(|(j, o)| {
                    o.ok && o.goodput > 0.0
                        && labels.get(*j).is_some_and(|l| l.variant == label.variant)
                })
                .map(|(_, o)| o.goodput)
                .fold(0.0_f64, f64::max);
            if obs.goodput.total_cmp(&group_best).is_eq() {
                if let Some(slot) = fastest.get_mut(i) {
                    *slot += 1;
                }
            }
        }
    }
    fastest
}

/// Aggregates completed runs into one row per lane. Pure and total: empty
/// input yields rows with no statistics, and nothing is indexed unchecked.
fn aggregate(labels: &[LaneLabel], runs: &[Vec<LaneObs>]) -> Vec<LaneRow> {
    let fastest = fastest_counts(labels, runs);
    labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let per_run: Vec<&LaneObs> = runs.iter().filter_map(|r| r.get(i)).collect();
            let ok_obs: Vec<&LaneObs> = per_run.iter().copied().filter(|o| o.ok).collect();
            let goodput = stat_of(ok_obs.iter().map(|o| o.goodput).collect());
            let latency = stat_of(ok_obs.iter().map(|o| o.mean_total_ms).collect());
            let ttfb_median =
                stat_of(ok_obs.iter().map(|o| o.mean_ttfb_ms).collect()).map(|s| s.median);
            let (mut passed, mut checked) = (0usize, 0usize);
            for (p, n) in per_run.iter().filter_map(|o| o.task_pass) {
                passed = passed.saturating_add(p);
                checked = checked.saturating_add(n);
            }
            let spread = goodput.and_then(|g| {
                (ok_obs.len() >= CAUTION_MIN_RUNS && g.min > 0.0 && g.max / g.min >= CAUTION_SPREAD)
                    .then_some(g.max / g.min)
            });
            LaneRow {
                label: label.clone(),
                runs: per_run.len(),
                ok_runs: ok_obs.len(),
                goodput,
                latency,
                ttfb_median,
                pass: (checked > 0).then_some((passed, checked)),
                fastest: fastest.get(i).copied().unwrap_or(0),
                spread,
            }
        })
        .collect()
}

fn lane_text(label: &LaneLabel) -> String {
    let base = if label.model.is_empty() {
        label.name.clone()
    } else {
        format!("{}/{}", label.name, label.model)
    };
    match &label.variant {
        Some(v) => format!("{base} [{v}]"),
        None => base,
    }
}

fn fmt_stat(stat: Option<Stat>, decimals: usize) -> String {
    match stat {
        Some(s) => format!(
            "{:.d$} ({:.d$}\u{2013}{:.d$})",
            s.median,
            s.min,
            s.max,
            d = decimals
        ),
        None => "\u{2014}".to_string(),
    }
}

/// Plain (unescaped) cell text for one row; renderers escape the lane label.
fn cells(row: &LaneRow) -> [String; 6] {
    let dash = || "\u{2014}".to_string();
    [
        format!("{}/{}", row.ok_runs, row.runs),
        fmt_stat(row.goodput, 1),
        row.latency
            .map_or_else(dash, |s| format!("{:.0}", s.median)),
        row.ttfb_median.map_or_else(dash, |v| format!("{v:.0}")),
        row.pass.map_or_else(dash, |(p, n)| format!("{p}/{n}")),
        format!("{}/{}", row.fastest, row.runs),
    ]
}

fn render_terminal(rows: &[LaneRow], completed: usize, requested: usize) -> String {
    let mut out = format!("Repeat summary \u{2014} {completed} of {requested} runs completed\n\n");
    let _ = writeln!(
        out,
        "{:<w$} {:>5}  {:<28} {:>10} {:>8} {:>8} {:>8}",
        "Lane",
        "OK",
        "Goodput tok/s median (range)",
        "Latency ms",
        "TTFB ms",
        "Pass",
        "Fastest",
        w = LABEL_WIDTH
    );
    for row in rows {
        let [ok, goodput, latency, ttfb, pass, fastest] = cells(row);
        // Sanitise before padding so control bytes cannot shift the columns.
        let label: String = sanitize_control_chars(&lane_text(&row.label))
            .chars()
            .take(LABEL_WIDTH)
            .collect();
        let _ = writeln!(
            out,
            "{label:<w$} {:>5}  {:<28} {:>10} {:>8} {:>8} {:>8}",
            ok,
            goodput,
            latency,
            ttfb,
            pass,
            fastest,
            w = LABEL_WIDTH
        );
    }
    for row in rows {
        if let Some(ratio) = row.spread {
            let _ = writeln!(
                out,
                "\n\u{26a0} {}: goodput varied {ratio:.1}x across runs \u{2014} a single run's speed gap is unreliable.",
                sanitize_control_chars(&lane_text(&row.label))
            );
        }
    }
    out
}

fn render_markdown(
    cfg: &RunConfig,
    rows: &[LaneRow],
    completed: usize,
    requested: usize,
) -> String {
    let mut md = String::from("# llmrace repeat report\n\n");
    let _ = writeln!(md, "- Runs completed: {completed} of {requested}");
    let _ = writeln!(
        md,
        "- Per run: {} rounds, {} warmup, concurrency {}",
        cfg.bench.runs, cfg.bench.warmup, cfg.bench.concurrency
    );
    if let Some(tag) = &cfg.tag {
        let _ = writeln!(md, "- Tag: {}", md_escape_cell(tag));
    }
    let prompt: String = cfg.prompt.replace('\n', " ").chars().take(160).collect();
    let _ = writeln!(md, "- Prompt: {}", md_escape_cell(&prompt));
    if completed < requested {
        md.push_str(
            "\n> Incomplete: fewer runs finished than were requested, so this summary covers only the completed runs.\n",
        );
    }
    md.push_str("\n## Repeat summary\n\n");
    md.push_str(
        "| Lane | OK runs | Goodput tok/s median (min\u{2013}max) | Latency ms (median) | TTFB ms (median) | Task pass | Fastest in |\n",
    );
    md.push_str("| :--- | ---: | ---: | ---: | ---: | ---: | ---: |\n");
    for row in rows {
        let [ok, goodput, latency, ttfb, pass, fastest] = cells(row);
        let _ = writeln!(
            md,
            "| {} | {ok} | {goodput} | {latency} | {ttfb} | {pass} | {fastest} |",
            md_escape_cell(&lane_text(&row.label)),
        );
    }
    for row in rows {
        if let Some(ratio) = row.spread {
            let _ = writeln!(
                md,
                "\n> Caution: {} goodput varied {ratio:.1}x across runs. A single run's speed gap is unreliable.",
                md_escape_cell(&lane_text(&row.label))
            );
        }
    }
    md.push_str(
        "\n### How to read this\n\n\
- Goodput, latency and TTFB are medians over the runs where the lane succeeded; `OK runs` shows how many that is.\n\
- `Fastest in` counts runs where the lane had the highest goodput within its prompt variant. A failed lane counts as 0, and ties credit every tied lane.\n\
- These figures are descriptive. They are not a significance test, and runs on one machine are not independent samples.\n\
- The first run can include cold-start effects such as loading the model.\n",
    );
    md
}

/// Report path for this mode: only Markdown/text paths are written as given.
/// Every other extension (or none) gets a `.md` sibling, so a typo such as
/// `--out llmrace.toml` or `--out history.jsonl` can never replace a config,
/// history or baseline file.
fn repeat_out_path(out: &str) -> String {
    let keep = Path::new(out)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["md", "markdown", "txt"].contains(&e.to_ascii_lowercase().as_str()));
    if keep {
        out.to_string()
    } else {
        crate::report_sibling(out, "md")
    }
}

fn persist(cfg: &RunConfig, md: &str) -> Result<Option<String>> {
    if cfg.out == "-" {
        return Ok(None);
    }
    let path = repeat_out_path(&cfg.out);
    write_atomic(Path::new(&path), md.as_bytes())?;
    Ok(Some(path))
}

/// Runs the race `n` times sequentially and writes the spread summary.
///
/// Returns the process exit code: `0` only when all `n` runs completed and no
/// run had every lane failing; `1` otherwise (including an interrupt, which
/// discards the in-flight run so a truncated run never skews the medians).
pub(crate) async fn repeat_race(cfg: RunConfig, n: usize) -> Result<i32> {
    if cfg.bench.duration_secs.is_some() {
        bail!("--repeat cannot be combined with --duration (total time and spend would be unpredictable)");
    }
    let variants = match &cfg.sweep {
        Some(spec) => llmrace::variants::parse_with_custom(spec, &cfg.custom_variants)
            .map(|v| v.len())
            .unwrap_or(1),
        None => 1,
    };
    let lanes = cfg.providers.len().saturating_mul(variants.max(1));
    let parallel = if cfg.bench.arrival_mode.target_rps().is_some() {
        1
    } else {
        cfg.bench.concurrency
    };
    let Some(planned) = planned_requests(
        lanes,
        cfg.bench.warmup,
        cfg.bench.runs,
        parallel,
        cfg.bench.retries,
        n,
    ) else {
        bail!("--repeat {n} would send an unrepresentably large number of requests; lower -n, --warmup, --retries or --repeat");
    };
    if planned > MAX_PLANNED_REQUESTS {
        bail!(
            "--repeat {n} would send up to {planned} requests (limit {MAX_PLANNED_REQUESTS}); lower -n, --warmup, --retries, -c or --repeat"
        );
    }
    // Always shown (even with --quiet): this multiplies real spend by N.
    eprintln!(
        "\u{26a0} --repeat {n} multiplies API spend: up to {planned} requests ({n} runs x {lanes} lane(s)). Press Ctrl-C to summarise the runs completed so far."
    );

    let signal_guard = SignalGuard::install(
        "\u{23f9} interrupt received \u{2014} discarding the in-flight run and summarising completed runs\u{2026}",
    );
    let stop = signal_guard.flag();
    // Per-lane progress lines would repeat N times; keep only the run counter.
    let mut inner = cfg.clone();
    inner.quiet = true;

    let mut labels: Vec<LaneLabel> = Vec::new();
    let mut runs: Vec<Vec<LaneObs>> = Vec::new();
    let mut any_all_failed = false;
    let mut interrupted = false;
    let mut aborted = false;

    for i in 0..n {
        if stop.load(Ordering::Relaxed) {
            interrupted = true;
            break;
        }
        if !cfg.quiet {
            cfg.status(format!("\u{25b8} run {}/{n}", i + 1));
        }
        let summaries = match race_collect(&inner, None, true, Arc::clone(&stop)).await {
            Ok(s) => s,
            Err(e) => {
                eprintln!(
                    "\u{26a0} run {} failed: {}",
                    i + 1,
                    sanitize_control_chars(&e.to_string())
                );
                aborted = true;
                break;
            }
        };
        if stop.load(Ordering::Relaxed) {
            // A truncated run would bias medians and pass counts: discard it.
            interrupted = true;
            break;
        }
        if labels.is_empty() {
            labels = labels_of(&summaries);
        } else if !same_lanes(&labels, &summaries) {
            eprintln!("\u{26a0} run {} had a different lane set; skipped", i + 1);
            aborted = true;
            continue;
        }
        if llmrace::gates::all_lanes_failed(&summaries) {
            any_all_failed = true;
        }
        runs.push(observe(&summaries));
        // Persist progress after every completed run so a hard abort (second
        // Ctrl-C) does not lose the spend already incurred.
        if cfg.out != "-" {
            let rows = aggregate(&labels, &runs);
            if let Err(e) = persist(&cfg, &render_markdown(&cfg, &rows, runs.len(), n)) {
                // Keep spending-protected data in memory; the final write reports hard errors.
                eprintln!(
                    "\u{26a0} could not save progress: {}",
                    sanitize_control_chars(&e.to_string())
                );
            }
        }
    }
    drop(signal_guard);

    if runs.is_empty() {
        eprintln!("\u{26a0} no run completed; nothing to report");
        return Ok(1);
    }
    let rows = aggregate(&labels, &runs);
    for row in &rows {
        if row.ok_runs < row.runs {
            eprintln!(
                "\u{26a0} {} succeeded in {} of {} runs",
                sanitize_control_chars(&lane_text(&row.label)),
                row.ok_runs,
                row.runs
            );
        }
    }
    let md = render_markdown(&cfg, &rows, runs.len(), n);
    // The summary is this mode's result, so it prints even with `--quiet`.
    cfg.status(format!("\n{}", render_terminal(&rows, runs.len(), n)));
    let mut save_failed = false;
    match persist(&cfg, &md) {
        Ok(Some(path)) => cfg.status(format!("\u{1f4c4} repeat report saved to {path}")),
        Ok(None) => println!("{md}"),
        Err(e) => {
            // The spend is already incurred: print the report instead of losing it.
            save_failed = true;
            eprintln!(
                "\u{26a0} could not save the report: {}",
                sanitize_control_chars(&e.to_string())
            );
            println!("{md}");
        }
    }
    if interrupted {
        eprintln!("\u{26a0} interrupted: {} of {n} runs completed", runs.len());
    }
    let failed = any_all_failed || interrupted || aborted || save_failed || runs.len() < n;
    Ok(i32::from(failed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeat_out_path_only_keeps_markdown_and_text_paths() {
        for keep in ["r.md", "R.MD", "notes.markdown", "out/x.txt"] {
            assert_eq!(repeat_out_path(keep), keep);
        }
        for (given, want) in [
            ("llmrace.toml", "llmrace.md"),
            ("history.jsonl", "history.md"),
            ("db.sqlite", "db.md"),
            ("ci.yml", "ci.md"),
            ("base.json", "base.md"),
            ("baseline", "baseline.md"),
            ("-", "llmrace-report.md"),
        ] {
            assert_eq!(repeat_out_path(given), want, "{given}");
        }
    }

    fn label(name: &str, model: &str, variant: Option<&str>) -> LaneLabel {
        LaneLabel {
            name: name.into(),
            model: model.into(),
            variant: variant.map(str::to_string),
        }
    }

    fn obs(goodput: f64, pass: Option<(usize, usize)>) -> LaneObs {
        LaneObs {
            ok: true,
            goodput,
            mean_total_ms: 500.0,
            mean_ttfb_ms: 100.0,
            task_pass: pass,
        }
    }

    fn failed() -> LaneObs {
        LaneObs {
            ok: false,
            goodput: 0.0,
            mean_total_ms: 0.0,
            mean_ttfb_ms: 0.0,
            task_pass: None,
        }
    }

    #[test]
    fn aggregate_reports_median_range_pass_totals_and_fastest_counts() {
        let labels = [label("a", "m", None), label("b", "m", None)];
        let runs = vec![
            vec![obs(30.0, Some((2, 4))), obs(20.0, Some((4, 4)))],
            vec![obs(36.0, Some((3, 4))), obs(21.0, Some((4, 4)))],
            vec![obs(33.0, Some((2, 4))), obs(60.0, Some((4, 4)))],
        ];
        let rows = aggregate(&labels, &runs);
        let a = &rows[0];
        let g = a.goodput.expect("goodput");
        assert_eq!((g.median, g.min, g.max), (33.0, 30.0, 36.0));
        assert_eq!((a.ok_runs, a.runs), (3, 3));
        assert_eq!(a.pass, Some((7, 12)));
        assert_eq!((rows[0].fastest, rows[1].fastest), (2, 1));
        assert_eq!(rows[1].pass, Some((12, 12)));
        // 36/30 = 1.2 < 1.5: no caution.
        assert_eq!(a.spread, None);
    }

    #[test]
    fn failed_lane_counts_as_zero_for_fastest_and_never_wins() {
        let labels = [label("flaky", "m", None), label("steady", "m", None)];
        // flaky is fast when it works but fails in 2 of 3 runs.
        let runs = vec![
            vec![obs(90.0, None), obs(30.0, None)],
            vec![failed(), obs(30.0, None)],
            vec![failed(), obs(30.0, None)],
        ];
        let rows = aggregate(&labels, &runs);
        assert_eq!((rows[0].ok_runs, rows[0].runs), (1, 3));
        assert_eq!(rows[0].fastest, 1);
        assert_eq!(rows[1].fastest, 2);
        // Speed stats use only the run where the lane worked.
        assert_eq!(rows[0].goodput.expect("goodput").median, 90.0);
    }

    #[test]
    fn all_failed_run_credits_nobody_and_ties_credit_every_tied_lane() {
        let labels = [label("a", "m", None), label("b", "m", None)];
        let runs = vec![
            vec![failed(), failed()],
            vec![obs(40.0, None), obs(40.0, None)],
        ];
        let rows = aggregate(&labels, &runs);
        assert_eq!((rows[0].fastest, rows[1].fastest), (1, 1));
    }

    #[test]
    fn fastest_is_decided_per_variant_group() {
        let labels = [
            label("p", "m", Some("short")),
            label("q", "m", Some("short")),
            label("p", "m", Some("long")),
            label("q", "m", Some("long")),
        ];
        // The short prompt is naturally much faster; it must not win "long".
        let runs = vec![vec![
            obs(200.0, None),
            obs(100.0, None),
            obs(20.0, None),
            obs(30.0, None),
        ]];
        let wins: Vec<usize> = aggregate(&labels, &runs)
            .iter()
            .map(|r| r.fastest)
            .collect();
        assert_eq!(wins, vec![1, 0, 0, 1]);
    }

    #[test]
    fn spread_caution_needs_three_ok_runs_and_a_1_5x_ratio() {
        let labels = [label("a", "m", None)];
        let three = |hi: f64| {
            vec![
                vec![obs(10.0, None)],
                vec![obs(hi, None)],
                vec![obs(10.0, None)],
            ]
        };
        assert_eq!(aggregate(&labels, &three(14.9))[0].spread, None);
        let at = aggregate(&labels, &three(15.0))[0]
            .spread
            .expect("caution at 1.5x");
        assert!((at - 1.5).abs() < 1e-9);
        // Two valid runs are never enough, however large the ratio.
        let two = vec![vec![obs(10.0, None)], vec![obs(100.0, None)]];
        assert_eq!(aggregate(&labels, &two)[0].spread, None);
    }

    #[test]
    fn aggregate_handles_empty_and_non_finite_input_without_panicking() {
        assert!(aggregate(&[], &[]).is_empty());
        let labels = [label("a", "m", None)];
        let none = aggregate(&labels, &[]);
        assert_eq!((none[0].runs, none[0].ok_runs, none[0].fastest), (0, 0, 0));
        assert!(none[0].goodput.is_none() && none[0].pass.is_none());
        let bad = LaneObs {
            ok: true,
            goodput: f64::NAN,
            mean_total_ms: f64::INFINITY,
            mean_ttfb_ms: f64::NAN,
            task_pass: None,
        };
        let rows = aggregate(&labels, &[vec![bad]]);
        assert!(rows[0].goodput.is_none() && rows[0].latency.is_none());
        assert_eq!(rows[0].fastest, 0);
        assert_eq!(cells(&rows[0])[1], "\u{2014}");
    }

    #[test]
    fn planned_requests_multiplies_every_factor_and_detects_overflow() {
        // 2 lanes x (1 warmup + 5 rounds) x 1 parallel x (1 + 0 retries) x 4 repeats
        assert_eq!(planned_requests(2, 1, 5, 1, 0, 4), Some(48));
        // concurrency and retries both multiply spend
        assert_eq!(planned_requests(1, 0, 10, 4, 2, 2), Some(240));
        assert_eq!(planned_requests(usize::MAX, 1, 1, 1, 0, 2), None);
        assert_eq!(planned_requests(1, usize::MAX, 1, 1, 0, 1), None);
    }

    #[test]
    fn hostile_lane_names_stay_inside_one_markdown_cell_and_off_the_terminal() {
        let labels = [label("evil|`<b>", "m\\|x\u{1b}[31m\u{202e}", Some("v|1"))];
        let rows = aggregate(&labels, &[vec![obs(10.0, None)]]);
        let line = lane_text(&rows[0].label);
        let cell = md_escape_cell(&line);
        // Every pipe left in the cell is escaped, and no backslash can cancel it.
        let chars: Vec<char> = cell.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            if *c == '|' {
                let backslashes = chars[..i].iter().rev().take_while(|b| **b == '\\').count();
                assert_eq!(backslashes % 2, 1, "unescaped pipe in {cell:?}");
            }
        }
        assert!(!cell.contains('\u{1b}') && !cell.contains('<'));
        assert!(!sanitize_control_chars(&line).contains('\u{1b}'));
    }

    #[test]
    fn terminal_table_sanitises_labels_and_reports_completed_runs() {
        let labels = [label("a\u{1b}[2Jb", "model", None)];
        let rows = aggregate(&labels, &[vec![obs(12.3, Some((1, 2)))]]);
        let text = render_terminal(&rows, 1, 1);
        assert!(!text.contains('\u{1b}'), "{text:?}");
        assert!(text.contains("1 of 1 runs completed"), "{text}");
        assert!(text.contains("12.3"), "{text}");
    }
}
