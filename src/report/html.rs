//! Self-contained interactive dark-theme HTML report rendering.

use super::{rank, sampling_inline};
use crate::bench::LaneSummary;
use crate::stats::fmt_ms;

/// Renders the race as a self-contained dark-theme HTML page — podium,
/// ranked table and per-run latency bars — ready to share or host.
///
/// `scored` carries the composite podium lanes (from `--winner`); pass an
/// empty slice to omit the section.
pub fn html_report(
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
    html_report_grouped(summaries, prompt, runs, max_tokens, &groups)
}

/// Like [`html_report`], but with one podium per prompt-variant group —
/// sweep runs must not mix variants in a single podium.
pub fn html_report_grouped(
    summaries: &[LaneSummary],
    prompt: &str,
    runs: usize,
    max_tokens: u64,
    groups: &[(Option<String>, Vec<crate::score::Scored>)],
) -> String {
    html_report_with_sampling(summaries, prompt, runs, max_tokens, groups, None)
}

/// Optional metadata rendered into a standalone HTML report (`--html`).
#[derive(Debug, Default)]
pub struct HtmlReportOptions<'a> {
    /// Optional inline sampling controls shown in the metadata header.
    pub sampling: Option<&'a crate::provider::Sampling>,
    /// Optional hardware/environment tag badge shown beside the title (`--tag`).
    pub tag: Option<&'a str>,
    /// Optional monthly request volume for the Monthly Cost & ROI section (`--monthly-requests`).
    pub monthly_requests: Option<u64>,
}

/// Renders an interactive HTML report with grouped podiums and an optional
/// inline sampling summary in the metadata header.
#[must_use]
pub fn html_report_with_sampling(
    summaries: &[LaneSummary],
    prompt: &str,
    runs: usize,
    max_tokens: u64,
    groups: &[(Option<String>, Vec<crate::score::Scored>)],
    sampling: Option<&crate::provider::Sampling>,
) -> String {
    html_report_with_options(
        summaries,
        prompt,
        runs,
        max_tokens,
        groups,
        &HtmlReportOptions {
            sampling,
            ..HtmlReportOptions::default()
        },
    )
}

/// Renders an interactive HTML report with grouped podiums, optional sampling
/// metadata, optional hardware/environment tag badge, and optional monthly ROI
/// spend table.
#[must_use]
pub fn html_report_with_options(
    summaries: &[LaneSummary],
    prompt: &str,
    runs: usize,
    max_tokens: u64,
    groups: &[(Option<String>, Vec<crate::score::Scored>)],
    opts: &HtmlReportOptions<'_>,
) -> String {
    let mut body = String::new();

    for (variant, scored) in groups {
        if scored.is_empty() {
            continue;
        }
        let medals = ["🥇", "🥈", "🥉"];
        let heading = match variant {
            Some(v) => format!("Podium · {}", crate::util::html_escape(v)),
            None => "Podium".to_string(),
        };
        body.push_str(&format!("<section><h2>{heading}</h2><ol class='podium'>"));
        for (i, s) in scored.iter().enumerate() {
            let medal = medals.get(i).copied().unwrap_or("·");
            body.push_str(&format!(
                "<li><span class='medal'>{medal}</span> {} <span class='score'>{:.1}</span></li>",
                crate::util::html_escape(&s.name),
                s.score
            ));
        }
        body.push_str("</ol></section>");
    }

    let ranked = rank(summaries);
    let any_cpp = ranked.iter().any(|s| s.cost_per_pass_usd().is_some());
    let cpp_head = if any_cpp { "<th>$/pass</th>" } else { "" };
    body.push_str(&format!(
        "<section><h2>Results</h2><table><tr><th>#</th><th>Provider</th><th>Model</th><th>C</th><th>Latency (mean ± 95% CI)</th><th>p95</th><th>TTFT</th><th>ITL p95</th><th>Pass</th><th>Fail</th>{cpp_head}<th>Tokens/s</th></tr>"
    ));
    for (i, s) in ranked.iter().enumerate() {
        let ci = match s.ci95_total_ms() {
            Some((lo, hi)) => format!("±{:.0}", (hi - lo) / 2.0),
            None => "—".to_string(),
        };
        let cpp_cell = if any_cpp {
            let formatted = match (s.cost_per_pass_usd(), s.prompt_tokens_measured()) {
                (Some(v), true) => crate::cost::format_usd(v),
                (Some(v), false) => format!("{}~", crate::cost::format_usd(v)),
                (None, _) => "—".to_string(),
            };
            format!("<td>{}</td>", crate::util::html_escape(&formatted))
        } else {
            String::new()
        };
        body.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{:.0} ms {}</td><td>{:.0} ms</td><td>{}</td><td>{}</td><td>{}</td><td>{}/{}</td>{cpp_cell}<td><b>{:.1}</b></td></tr>",
            i + 1,
            crate::util::html_escape(&s.name),
            crate::util::html_escape(&s.model),
            s.concurrency,
            s.mean_total_ms(),
            ci,
            s.p95_total_ms(),
            crate::util::html_escape(&fmt_ms(s.mean_ttfb_ms())),
            s.itl_p95_ms().map(|v| format!("{v:.0} ms")).unwrap_or_else(|| "—".into()),
            match s.task_pass() {
                Some((ok, n)) => format!("{ok}/{n}"),
                None => "—".to_string(),
            },
            s.failed_rounds(),
            s.measured_rounds(),
            s.mean_tokens_per_sec(),
        ));
    }
    body.push_str("</table></section>");

    let eval_items: Vec<String> = summaries
        .iter()
        .filter(|s| s.successful())
        .filter_map(|s| {
            let mut parts = Vec::new();
            if let Some(rate) = s.tool_selection_rate() {
                parts.push(format!("tool selection {:.0}%", rate * 100.0));
            }
            if let Some(pass) = s.judge_pass_rate() {
                parts.push(format!("judge pass {:.0}%", pass * 100.0));
            }
            if let Some(score) = s.mean_judge_score() {
                parts.push(format!("judge score {score:.2}"));
            }
            if s.judge_errors > 0 {
                parts.push(format!("{} judge errors", s.judge_errors));
            }
            if parts.is_empty() {
                return None;
            }
            Some(format!(
                "<li>{} — {}</li>",
                crate::util::html_escape(&s.name),
                crate::util::html_escape(&parts.join(", "))
            ))
        })
        .collect();
    if !eval_items.is_empty() {
        body.push_str("<section><h2>Evaluation</h2><ul>");
        for item in eval_items {
            body.push_str(&item);
        }
        body.push_str("</ul></section>");
    }

    let pareto = super::svg::pareto_section_html(summaries);
    if !pareto.is_empty() {
        body.push_str(&pareto);
    }

    let outputs = outputs_inspector_html(&ranked);
    if !outputs.is_empty() {
        body.push_str(&outputs);
    }

    let lanes: Vec<&LaneSummary> = summaries.iter().filter(|s| s.successful()).collect();
    if !lanes.is_empty() {
        body.push_str("<section><h2>Per-run latency</h2>");
        for s in &lanes {
            body.push_str(&lane_bars(s));
        }
        body.push_str("</section>");
    }

    if let Some(roi) = opts
        .monthly_requests
        .and_then(|vol| super::monthly_roi(summaries, vol))
    {
        body.push_str(&roi.html_section());
    }

    let failures: Vec<&LaneSummary> = summaries.iter().filter(|s| !s.successful()).collect();
    if !failures.is_empty() {
        body.push_str("<section><h2>Errors</h2><ul>");
        for s in &failures {
            body.push_str(&format!(
                "<li>{} — {}</li>",
                crate::util::html_escape(&s.name),
                crate::util::html_escape(s.error.as_deref().unwrap_or("no successful rounds"))
            ));
        }
        body.push_str("</ul></section>");
    }

    let label: String = prompt.chars().take(120).collect();
    let sampling_segment = opts
        .sampling
        .and_then(sampling_inline)
        .map(|inline| format!("{} · ", crate::util::html_escape(&inline)))
        .unwrap_or_default();
    let tag_badge = super::clean_tag(opts.tag)
        .map(|t| {
            format!(
                " <span class='badge badge-ok' style='vertical-align:middle;font-size:.78rem'>{}</span>",
                crate::util::html_escape(&t)
            )
        })
        .unwrap_or_default();
    format!(
        "<!DOCTYPE html><html lang='en'><head><meta charset='utf-8'><meta name='viewport' content='width=device-width,initial-scale=1'>\
<title>llmrace report</title><style>\
:root {{ color-scheme: dark; }}\
body {{ font-family: ui-monospace, 'SF Mono', Menlo, monospace; background: #0d1117; color: #e6edf3; margin: 0 auto; max-width: 960px; padding: 2rem 1rem; }}\
h1 {{ color: #3390ff; }} h2 {{ border-bottom: 1px solid #21262d; padding-bottom: .3rem; }}\
section {{ margin: 2rem 0; }} table {{ border-collapse: collapse; width: 100%; }} th, td {{ border: 1px solid #21262d; padding: .3rem .6rem; text-align: left; }}\
th {{ color: #8b949e; }} svg {{ width: 100%; height: auto; background: #161b22; border: 1px solid #21262d; border-radius: 6px; }}\
text {{ fill: #8b949e; font-size: 10px; }} .ttfb {{ fill: #8b949e; }} .gen {{ fill: #3390ff; }}\
.podium {{ list-style: none; padding: 0; }} .podium li {{ padding: .25rem 0; }} .medal {{ margin-right: .5rem; }} .score {{ color: #8b949e; }}\
.empty {{ color: #8b949e; }} footer {{ color: #484f58; margin-top: 3rem; }} code {{ color: #8b949e; }}\
.of-in {{ position: absolute; opacity: 0; pointer-events: none; }}\
.of-lbl {{ display: inline-block; padding: .2rem .65rem; margin: 0 .4rem .8rem 0; border: 1px solid #30363d; border-radius: 999px; font-size: .8rem; color: #8b949e; cursor: pointer; user-select: none; }}\
.of-in:checked + .of-lbl {{ background: #1f6feb; border-color: #388bfd; color: #ffffff; }}\
#of-fail:checked ~ .out-list .out-round[data-has-fail='0'] {{ display: none; }}\
#of-fail:checked ~ .out-list .out-card:not([data-status='fail']) {{ display: none; }}\
#of-pass:checked ~ .out-list .out-round[data-has-pass='0'] {{ display: none; }}\
#of-pass:checked ~ .out-list .out-card:not([data-status='pass']) {{ display: none; }}\
.out-round {{ border: 1px solid #21262d; border-radius: 8px; background: #161b22; margin: .8rem 0; padding: .6rem .8rem; }}\
.out-round summary {{ cursor: pointer; font-weight: 600; color: #e6edf3; padding: .2rem 0; }}\
.out-grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(260px, 1fr)); gap: .75rem; margin-top: .7rem; }}\
.out-card {{ background: #0d1117; border: 1px solid #30363d; border-radius: 6px; padding: .7rem .8rem; display: flex; flex-direction: column; gap: .45rem; min-width: 0; }}\
.out-card[data-status='fail'] {{ border-color: #f85149; }}\
.out-card[data-status='pass'] {{ border-color: #238636; }}\
.out-head {{ display: flex; justify-content: space-between; align-items: baseline; gap: .5rem; flex-wrap: wrap; }}\
.out-lane {{ font-weight: 700; color: #e6edf3; }} .out-model {{ color: #8b949e; font-size: .8rem; }}\
.out-meta {{ color: #8b949e; font-size: .78rem; }}\
.badge {{ font-size: .72rem; font-weight: 700; padding: .1rem .45rem; border-radius: 999px; letter-spacing: .03em; }}\
.badge-pass {{ background: #12261e; color: #3fb950; border: 1px solid #238636; }}\
.badge-fail {{ background: #2d1215; color: #f85149; border: 1px solid #f85149; }}\
.badge-ok {{ background: #161b22; color: #8b949e; border: 1px solid #30363d; }}\
.out-pre {{ margin: 0; padding: .55rem; background: #161b22; border: 1px solid #21262d; border-radius: 4px; white-space: pre-wrap; word-break: break-word; font-size: .8rem; max-height: 16rem; overflow-y: auto; color: #e6edf3; }}\
.out-tool {{ font-size: .78rem; color: #79c0ff; word-break: break-word; }}\
.out-judge {{ font-size: .78rem; color: #d2a8ff; border-top: 1px solid #21262d; padding-top: .4rem; word-break: break-word; }}
</style></head><body>\
<h1>🏁 llmrace report{tag_badge}</h1>\
<p class='empty'>{} runs · max {} tokens · prompt: <code>{}{}</code> · {}{}</p>\
{body}\
<footer>generated with <a style='color:#3390ff' href='https://github.com/dfbustosus/llmrace'>llmrace</a> v{} 🦀</footer>\
</body></html>",
        runs,
        max_tokens,
        crate::util::html_escape(&label),
        if prompt.chars().count() > 120 { "…" } else { "" },
        sampling_segment,
        crate::util::today_utc(),
        env!("CARGO_PKG_VERSION"),
    )
}

/// Interactive side-by-side output & judge-diff explorer (pure HTML + CSS,
/// zero JavaScript so reports stay safe under strict CSP / offline viewers).
fn outputs_inspector_html(ranked: &[&LaneSummary]) -> String {
    const MAX_INSPECTOR_ROUNDS: usize = 40;
    const MAX_INSPECTOR_PREVIEW_BYTES: usize = 2048;
    const MAX_INSPECTOR_TOOL_ARGS_BYTES: usize = 600;

    fn run_has_inspector_content(run: &crate::bench::RunMetrics) -> bool {
        run.response_text
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
            || run.tool_name.is_some()
            || !run.tool_args.trim().is_empty()
            || run.task_ok.is_some()
            || run.judge_pass.is_some()
            || run.judge_score.is_some()
            || run
                .judge_reason
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
    }

    fn run_status(run: &crate::bench::RunMetrics) -> (&'static str, &'static str, &'static str) {
        if run.task_ok == Some(false) || run.judge_pass == Some(false) {
            ("fail", "badge-fail", "FAIL")
        } else if run.task_ok == Some(true) || run.judge_pass == Some(true) {
            ("pass", "badge-pass", "PASS")
        } else {
            ("ok", "badge-ok", "OK")
        }
    }

    let total_rounds = ranked.iter().map(|s| s.runs.len()).max().unwrap_or(0);
    if total_rounds == 0 {
        return String::new();
    }
    let shown_rounds = total_rounds.min(MAX_INSPECTOR_ROUNDS);

    let mut any_content = false;
    let mut any_graded = false;
    let mut rounds_html = String::new();

    for idx in 0..shown_rounds {
        let entries: Vec<(&LaneSummary, &crate::bench::RunMetrics)> = ranked
            .iter()
            .filter_map(|lane| {
                lane.runs
                    .get(idx)
                    .filter(|r| run_has_inspector_content(r))
                    .map(|r| (*lane, r))
            })
            .collect();
        if entries.is_empty() {
            continue;
        }
        any_content = true;

        let mut has_fail = false;
        let mut has_pass = false;
        for (_, run) in &entries {
            let (status, _, _) = run_status(run);
            if status == "fail" {
                has_fail = true;
                any_graded = true;
            } else if status == "pass" {
                has_pass = true;
                any_graded = true;
            }
        }

        let prompt_id = entries
            .iter()
            .find_map(|(_, r)| (!r.prompt_id.is_empty()).then_some(r.prompt_id.as_str()));
        let open_attr = if idx < 5 || has_fail { " open" } else { "" };
        rounds_html.push_str(&format!(
            "<details class='out-round' data-has-fail='{}' data-has-pass='{}'{open_attr}><summary>Round {}",
            u8::from(has_fail),
            u8::from(has_pass),
            idx + 1,
        ));
        if let Some(pid) = prompt_id {
            rounds_html.push_str(&format!(
                " · <code>{}</code>",
                crate::util::html_escape(pid)
            ));
        }
        rounds_html.push_str("</summary><div class='out-grid'>");

        for (lane, run) in entries {
            let (status, badge_cls, badge_txt) = run_status(run);
            rounds_html.push_str(&format!(
                "<article class='out-card' data-status='{status}'><div class='out-head'><div><span class='out-lane'>{}</span> <span class='out-model'>{}</span></div><span class='badge {badge_cls}'>{badge_txt}</span></div><div class='out-meta'>TTFT {} ms · total {:.0} ms · {} tok</div>",
                crate::util::html_escape(&lane.name),
                crate::util::html_escape(&lane.model),
                crate::util::html_escape(&fmt_ms(run.ttfb_ms)),
                run.total_ms,
                run.tokens,
            ));

            if run.tool_name.is_some() || !run.tool_args.trim().is_empty() {
                let name = run.tool_name.as_deref().unwrap_or("tool");
                let args_bounded = crate::util::truncate_utf8_bytes(
                    run.tool_args.trim(),
                    MAX_INSPECTOR_TOOL_ARGS_BYTES,
                );
                let args_suffix = if run.tool_args.trim().len() > args_bounded.len() {
                    "…"
                } else {
                    ""
                };
                rounds_html.push_str(&format!(
                    "<div class='out-tool'>Tool: <code>{}({}{})</code></div>",
                    crate::util::html_escape(name),
                    crate::util::html_escape(args_bounded),
                    args_suffix,
                ));
            }

            if let Some(text) = run
                .response_text
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                let bounded =
                    crate::util::truncate_utf8_bytes(text.trim(), MAX_INSPECTOR_PREVIEW_BYTES);
                let suffix = if text.trim().len() > bounded.len() {
                    "…"
                } else {
                    ""
                };
                rounds_html.push_str(&format!(
                    "<pre class='out-pre'>{}{}</pre>",
                    crate::util::html_escape(bounded),
                    suffix,
                ));
            }

            if run.judge_score.is_some()
                || run
                    .judge_reason
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
            {
                let score_str = run
                    .judge_score
                    .filter(|v| v.is_finite())
                    .map(|s| format!(" {s:.2}"))
                    .unwrap_or_default();
                let reason_str = run
                    .judge_reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|r| format!(" — {}", crate::util::html_escape(r)))
                    .unwrap_or_default();
                rounds_html.push_str(&format!(
                    "<div class='out-judge'>Judge{score_str}{reason_str}</div>"
                ));
            }

            rounds_html.push_str("</article>");
        }

        rounds_html.push_str("</div></details>");
    }

    if !any_content {
        return String::new();
    }

    let mut out = String::from("<section class='outputs'><h2>Outputs &amp; Judge Diff</h2>");
    if total_rounds > MAX_INSPECTOR_ROUNDS {
        out.push_str(&format!(
            "<p class='empty'>Showing first {MAX_INSPECTOR_ROUNDS} of {total_rounds} rounds.</p>"
        ));
    }
    if any_graded {
        out.push_str(
            "<input class='of-in' type='radio' name='of' id='of-all' checked>\
             <label class='of-lbl' for='of-all'>All</label>\
             <input class='of-in' type='radio' name='of' id='of-fail'>\
             <label class='of-lbl' for='of-fail'>Failed only</label>\
             <input class='of-in' type='radio' name='of' id='of-pass'>\
             <label class='of-lbl' for='of-pass'>Passed only</label>",
        );
    }
    out.push_str("<div class='out-list'>");
    out.push_str(&rounds_html);
    out.push_str("</div></section>");
    out
}

/// Horizontal per-run bars: grey TTFB segment + blue generation segment.
fn lane_bars(s: &LaneSummary) -> String {
    const WIDTH: f64 = 720.0;
    const ROW_H: f64 = 22.0;
    const MAX_BAR_ROWS: usize = 200;
    let total_runs = s.runs.len();
    let shown = total_runs.min(MAX_BAR_ROWS);
    let n = shown.max(1);
    let max_total = s
        .runs
        .iter()
        .take(shown)
        .map(|r| r.total_ms)
        .fold(1.0, f64::max);
    let height = ROW_H * n as f64 + 26.0;
    let heading = if total_runs > MAX_BAR_ROWS {
        format!(
            "{} (showing first {MAX_BAR_ROWS} of {total_runs} runs)",
            s.name
        )
    } else {
        s.name.clone()
    };
    let mut svg = format!(
        "<svg viewBox='0 0 {WIDTH} {height}'><text x='4' y='14'>{}</text>",
        crate::util::html_escape(&heading)
    );
    for (i, r) in s.runs.iter().take(shown).enumerate() {
        let y = 22.0 + ROW_H * i as f64;
        let ttfb_w = (r.ttfb_ms / max_total) * (WIDTH - 140.0);
        let gen_w = ((r.total_ms - r.ttfb_ms).max(0.0) / max_total) * (WIDTH - 140.0);
        svg.push_str(&format!(
            "<rect class='ttfb' x='60' y='{y}' width='{ttfb_w:.1}' height='12' rx='2'/>\
             <rect class='gen' x='{:.1}' y='{y}' width='{gen_w:.1}' height='12' rx='2'/>",
            60.0 + ttfb_w
        ));
        svg.push_str(&format!(
            "<text x='{WIDTH}' y='{:.1}' text-anchor='end'>{:.0} ms</text>",
            y + 10.0,
            r.total_ms
        ));
    }
    svg.push_str("</svg>");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::RunMetrics;
    use crate::provider::{JsonOutput, Sampling};

    #[test]
    fn html_report_escapes_sub_millisecond_ttfb() {
        let fast = LaneSummary {
            name: "local".into(),
            model: "m".into(),
            concurrency: 1,
            runs: vec![RunMetrics {
                total_ms: 10.0,
                ttfb_ms: 0.4,
                tokens: 5,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let html = html_report(&[fast], "hi", 1, 32, &[]);
        assert!(html.contains("<td>&lt;1</td>"), "{html}");
        assert!(!html.contains("<td><1</td>"), "{html}");
    }

    #[test]
    fn html_report_with_sampling_renders_inline_and_escapes_html() {
        let lane = LaneSummary {
            name: "p<1>".into(),
            model: "m&2".into(),
            concurrency: 1,
            runs: vec![RunMetrics {
                total_ms: 100.0,
                ttfb_ms: 20.0,
                tokens: 10,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let sampling = Sampling {
            temperature: Some(0.0),
            top_p: Some(0.9),
            seed: Some(7),
            system: Some("sys <tag>".into()),
            json_output: Some(JsonOutput::Object),
            ..Sampling::default()
        };
        let prompt = "compare <code> · <script>";
        let html = html_report_with_sampling(
            std::slice::from_ref(&lane),
            prompt,
            2,
            64,
            &[],
            Some(&sampling),
        );
        let expected_meta = format!(
            "prompt: <code>compare &lt;code&gt; · &lt;script&gt;</code> · temperature 0, top_p 0.9, seed 7, system prompt, json output · {}",
            crate::util::today_utc()
        );
        assert!(html.contains(&expected_meta), "{html}");
        assert!(!html.contains("<script>"), "{html}");
        assert!(html.contains("p&lt;1&gt;"), "{html}");
        assert!(html.contains("m&amp;2"), "{html}");

        // Unset sampling must produce the exact same output as `None` / `html_report_grouped`.
        let unset = Sampling::default();
        let html_unset = html_report_with_sampling(
            std::slice::from_ref(&lane),
            prompt,
            2,
            64,
            &[],
            Some(&unset),
        );
        let html_none = html_report_grouped(&[lane], prompt, 2, 64, &[]);
        assert_eq!(html_unset, html_none);
    }

    #[test]
    fn html_lane_bars_caps_high_volume_runs_and_escapes_truncation_heading() {
        let lane = LaneSummary {
            name: "open<loop>".into(),
            model: "m".into(),
            concurrency: 1,
            runs: (0..250)
                .map(|_| RunMetrics {
                    total_ms: 50.0,
                    ttfb_ms: 10.0,
                    tokens: 10,
                    ..RunMetrics::default()
                })
                .collect(),
            ..LaneSummary::default()
        };
        let html = html_report(&[lane], "hi", 250, 32, &[]);
        assert!(
            html.contains("open&lt;loop&gt; (showing first 200 of 250 runs)"),
            "{html}"
        );
        assert_eq!(html.matches("class='ttfb'").count(), 200);
        assert_eq!(html.matches("class='gen'").count(), 200);
    }

    #[test]
    fn html_report_renders_cost_per_pass_and_escapes_evaluation_section() {
        let mut book = crate::cost::PriceBook::new();
        book.insert(
            "p<x>/m",
            crate::cost::TokenRates {
                input: 1.0,
                output: 2.0,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        let lane = LaneSummary {
            name: "p<x>".into(),
            model: "m".into(),
            concurrency: 1,
            price_book: Some(book),
            judge_errors: 1,
            runs: vec![RunMetrics {
                total_ms: 100.0,
                ttfb_ms: 20.0,
                tokens: 500,
                prompt_tokens: 1_000,
                tool_name: Some("<script>alert(1)</script>".into()),
                tool_selected_ok: Some(true),
                task_ok: Some(true),
                judge_pass: Some(true),
                judge_score: Some(0.85),
                judge_reason: Some("<img src=x onerror=alert(1)>".into()),
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let html = html_report(&[lane], "hi", 1, 32, &[]);
        assert!(html.contains("<th>$/pass</th>"), "{html}");
        assert!(html.contains("<h2>Evaluation</h2>"), "{html}");
        assert!(html.contains("p&lt;x&gt;"), "{html}");
        assert!(!html.contains("<script>"), "{html}");
        assert!(!html.contains("<img"), "{html}");
    }

    #[test]
    fn html_outputs_inspector_renders_side_by_side_escapes_xss_and_caps_rounds() {
        let fast = LaneSummary {
            name: "fast<lane>".into(),
            model: "gpt-fast".into(),
            concurrency: 1,
            runs: vec![RunMetrics {
                total_ms: 80.0,
                ttfb_ms: 15.0,
                tokens: 24,
                prompt_id: "code<1>".into(),
                task_ok: Some(true),
                judge_pass: Some(true),
                judge_score: Some(0.95),
                judge_reason: Some("clean <script>alert(1)</script>".into()),
                response_text: Some("fn add(a: i32, b: i32) -> i32 { a + b } <!-- xss -->".into()),
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let slow = LaneSummary {
            name: "slow".into(),
            model: "m-slow".into(),
            concurrency: 1,
            runs: vec![RunMetrics {
                total_ms: 200.0,
                ttfb_ms: 50.0,
                tokens: 12,
                prompt_id: "code<1>".into(),
                tool_name: Some("calc<fn>".into()),
                tool_args: "{\"x\":\"<img src=x onerror=alert(1)>\"}".into(),
                task_ok: Some(false),
                judge_pass: Some(false),
                judge_score: Some(0.10),
                judge_reason: Some("wrong answer".into()),
                response_text: Some("bad output <svg onload=alert(1)>".into()),
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let html = html_report(&[fast, slow], "hi", 1, 64, &[]);
        assert!(html.contains("<h2>Outputs &amp; Judge Diff</h2>"), "{html}");
        assert!(html.contains("id='of-fail'"), "{html}");
        assert!(html.contains("id='of-pass'"), "{html}");
        assert!(html.contains("data-status='pass'"), "{html}");
        assert!(html.contains("data-status='fail'"), "{html}");
        assert!(html.contains("code&lt;1&gt;"), "{html}");
        assert!(html.contains("fn add(a: i32, b: i32)"), "{html}");
        assert!(html.contains("Judge 0.95"), "{html}");
        assert!(html.contains("calc&lt;fn&gt;"), "{html}");
        assert!(!html.contains("<script>"), "{html}");
        assert!(!html.contains("<img"), "{html}");
        assert!(!html.contains("<svg onload"), "{html}");

        // Verify 40-round cap keeps high-volume races bounded.
        let many = LaneSummary {
            name: "many".into(),
            model: "m".into(),
            concurrency: 1,
            runs: (0..60)
                .map(|i| RunMetrics {
                    total_ms: 40.0,
                    ttfb_ms: 10.0,
                    tokens: 8,
                    response_text: Some(format!("answer {i}")),
                    ..RunMetrics::default()
                })
                .collect(),
            ..LaneSummary::default()
        };
        let capped = html_report(&[many], "hi", 60, 32, &[]);
        assert!(
            capped.contains("Showing first 40 of 60 rounds."),
            "{capped}"
        );
        assert_eq!(capped.matches("class='out-round'").count(), 40);
        // Plain ungraded runs should not emit empty pass/fail filter toggles.
        assert!(!capped.contains("id='of-fail'"), "{capped}");
    }

    #[test]
    fn html_report_with_options_escapes_tag_and_renders_monthly_roi() {
        let mut book = crate::cost::PriceBook::new();
        book.insert(
            "openai/cheap-model",
            crate::cost::TokenRates {
                input: 0.2,
                output: 0.6,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        book.insert(
            "anthropic/pricey-model",
            crate::cost::TokenRates {
                input: 3.0,
                output: 15.0,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        let cheap = LaneSummary {
            name: "openai".into(),
            model: "cheap-model".into(),
            concurrency: 1,
            price_book: Some(book.clone()),
            runs: vec![RunMetrics {
                ttfb_ms: 80.0,
                total_ms: 250.0,
                tokens: 200,
                prompt_tokens: 500,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let pricey = LaneSummary {
            name: "anthropic".into(),
            model: "pricey-model".into(),
            concurrency: 1,
            price_book: Some(book),
            runs: vec![RunMetrics {
                ttfb_ms: 150.0,
                total_ms: 480.0,
                tokens: 200,
                prompt_tokens: 500,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let html = html_report_with_options(
            &[cheap, pricey],
            "Compare",
            1,
            256,
            &[],
            &HtmlReportOptions {
                sampling: None,
                tag: Some("M4 Max <script>alert(1)</script>"),
                monthly_requests: Some(1_000_000),
            },
        );
        assert!(
            html.contains("M4 Max &lt;script&gt;alert(1)&lt;/script&gt;"),
            "{html}"
        );
        assert!(!html.contains("<script>alert(1)</script>"), "{html}");
        assert!(
            html.contains("Monthly Cost &amp; ROI (1M req/mo)"),
            "{html}"
        );
    }
}
