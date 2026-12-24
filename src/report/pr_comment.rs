//! Sticky GitHub Pull Request comment Markdown renderer (`--pr-comment`).
//!
//! Produces compact, scannable GitHub-flavored Markdown prefixed with a stable
//! hidden HTML marker ([`PR_COMMENT_MARKER`]) so CI workflows and
//! `dfbustosus/llmrace-action` can create or update a single comment in place
//! across commits.

use super::{lane_label, rank, sampling_inline, significance_line, verdict_line};
use crate::bench::LaneSummary;
use crate::stats::fmt_ms;

/// Stable HTML comment marker placed at the top of every PR comment so CI
/// workflows can locate and update the same sticky comment across pushes.
pub const PR_COMMENT_MARKER: &str = "<!-- llmrace-pr-comment -->";

/// Optional gate, podium, and sampling context rendered into a PR comment.
#[derive(Debug, Default)]
pub struct PrCommentOptions<'a> {
    /// Baseline regression check tuple: `(report, max_regression_pct, require_significance)`.
    pub regression: Option<(&'a crate::regression::RegressionReport, f64, bool)>,
    /// Whether inconclusive regression checks fail the gate (`--fail-on-inconclusive`).
    pub fail_on_inconclusive: bool,
    /// Declarative multi-metric SLO breaches evaluated for this run.
    pub slo_breaches: &'a [crate::gates::SloBreach],
    /// Optional composite podium groups from `--winner`.
    pub scored: &'a [(Option<String>, Vec<crate::score::Scored>)],
    /// Optional sampling parameters stamped into the collapsible details block.
    pub sampling: Option<&'a crate::provider::Sampling>,
    /// Optional hardware/environment tag stamped into the header & details (`--tag`).
    pub tag: Option<&'a str>,
    /// Optional monthly request volume for projected ROI savings (`--monthly-requests`).
    pub monthly_requests: Option<u64>,
}

/// Renders a sticky GitHub PR comment in GitHub-flavored Markdown.
///
/// Always begins with [`PR_COMMENT_MARKER`], summarizes gate pass/fail status,
/// renders a compact ranked table (showing failed lanes explicitly), appends
/// the Welch significance verdict, puts verbose regression diffs and SLO
/// breaches in collapsible `<details>` sections (expanded automatically when
/// failing), and closes with an attribution footer.
#[must_use]
pub fn pr_comment_markdown(
    summaries: &[LaneSummary],
    prompt: &str,
    runs: usize,
    max_tokens: u64,
    opts: &PrCommentOptions<'_>,
) -> String {
    let mut out = String::with_capacity(2048);
    out.push_str(PR_COMMENT_MARKER);
    out.push('\n');

    let all_failed = !summaries.is_empty() && summaries.iter().all(|s| !s.successful());
    let reg_failed = opts.regression.is_some_and(|(r, _, req_sig)| {
        r.gate_failed_with_policy(req_sig, opts.fail_on_inconclusive)
    });
    let reg_inconclusive = opts
        .regression
        .is_some_and(|(r, _, req_sig)| !reg_failed && r.inconclusive(req_sig));
    let slo_failed = !opts.slo_breaches.is_empty();
    let gate_failed = all_failed || reg_failed || slo_failed;

    let clean_tag = super::clean_tag(opts.tag);
    let tag_suffix = clean_tag
        .as_deref()
        .map(|t| format!(" \u{00b7} {}", crate::util::md_code_span(t, false)))
        .unwrap_or_default();

    if gate_failed {
        out.push_str(&format!("### \u{274c} llmrace gate failed{tag_suffix}\n\n"));
    } else if reg_inconclusive {
        out.push_str(&format!(
            "### \u{26a0}\u{fe0f} llmrace gate inconclusive{tag_suffix}\n\n"
        ));
    } else {
        out.push_str(&format!("### \u{2705} llmrace race passed{tag_suffix}\n\n"));
    }

    let mut ordered: Vec<&LaneSummary> = rank(summaries);
    ordered.extend(summaries.iter().filter(|s| !s.successful()));

    let any_task = ordered.iter().any(|s| s.task_pass().is_some());
    let any_cost = ordered.iter().any(|s| {
        s.cost_per_run_usd()
            .is_some_and(|v| v.is_finite() && v >= 0.0)
    });
    let any_cpp = ordered.iter().any(|s| {
        s.cost_per_pass_usd()
            .is_some_and(|v| v.is_finite() && v >= 0.0)
    });
    let any_podium = opts.scored.iter().any(|(_, lanes)| !lanes.is_empty());

    if ordered.is_empty() {
        out.push_str("_No lanes recorded._\n\n");
    } else {
        let mut head = String::from("| # | Lane | Model | TTFT | p95 | Goodput");
        let mut sep = String::from("|---|---|---|---:|---:|---:");
        if any_task {
            head.push_str(" | Pass");
            sep.push_str("|---:");
        }
        if any_cost {
            head.push_str(" | Cost/run");
            sep.push_str("|---:");
        }
        if any_cpp {
            head.push_str(" | $/pass");
            sep.push_str("|---:");
        }
        if any_podium {
            head.push_str(" | Podium");
            sep.push_str("|---:");
        }
        head.push_str(" |\n");
        sep.push_str("|\n");
        out.push_str(&head);
        out.push_str(&sep);

        let medals = ["\u{1f947}", "\u{1f948}", "\u{1f949}"];
        for (i, s) in ordered.iter().enumerate() {
            let base = lane_label(s, summaries);
            let display_lane = match &s.variant {
                Some(v) => format!("{base} [{v}]"),
                None => base,
            };
            let lane_cell = crate::util::md_escape_cell(&display_lane);
            let model_cell = crate::util::md_escape_cell(&s.model);

            if s.successful() {
                let rank_cell = medals
                    .get(i)
                    .map(|m| (*m).to_string())
                    .unwrap_or_else(|| format!("{}", i + 1));
                let ttfb = format!("{} ms", fmt_ms(finite_nonneg(s.mean_ttfb_ms())));
                let p95 = format!("{:.0} ms", finite_nonneg(s.p95_total_ms()));
                let goodput = format!("{:.1} tok/s", finite_nonneg(s.goodput_tokens_per_sec()));

                out.push_str(&format!(
                    "| {rank_cell} | {lane_cell} | `{model_cell}` | {ttfb} | {p95} | {goodput}"
                ));
                if any_task {
                    let pass = match s.task_pass() {
                        Some((ok, n)) => format!("{ok}/{n}"),
                        None => "\u{2014}".to_string(),
                    };
                    out.push_str(&format!(" | {pass}"));
                }
                if any_cost {
                    let cost = s
                        .cost_per_run_usd()
                        .filter(|v| v.is_finite() && *v >= 0.0)
                        .map(crate::cost::format_usd)
                        .unwrap_or_else(|| "\u{2014}".to_string());
                    out.push_str(&format!(" | {cost}"));
                }
                if any_cpp {
                    let cpp = s
                        .cost_per_pass_usd()
                        .filter(|v| v.is_finite() && *v >= 0.0)
                        .map(crate::cost::format_usd)
                        .unwrap_or_else(|| "\u{2014}".to_string());
                    out.push_str(&format!(" | {cpp}"));
                }
                if any_podium {
                    let score = find_podium_score(opts.scored, s, summaries)
                        .map(|v| format!("{v:.1}"))
                        .unwrap_or_else(|| "\u{2014}".to_string());
                    out.push_str(&format!(" | {score}"));
                }
                out.push_str(" |\n");
            } else {
                let err_text =
                    crate::util::md_escape_cell(s.error.as_deref().unwrap_or("all rounds failed"));
                out.push_str(&format!(
                    "| \u{274c} | {lane_cell} | `{model_cell}` | \u{2014} | \u{2014} | failed ({err_text})"
                ));
                if any_task {
                    out.push_str(" | \u{2014}");
                }
                if any_cost {
                    out.push_str(" | \u{2014}");
                }
                if any_cpp {
                    out.push_str(" | \u{2014}");
                }
                if any_podium {
                    out.push_str(" | \u{2014}");
                }
                out.push_str(" |\n");
            }
        }
        out.push('\n');
    }

    if let Some(v) = verdict_line(summaries) {
        out.push_str(&format!("> {}\n\n", crate::util::md_escape_cell(&v)));
    } else if let Some(sig) = significance_line(summaries) {
        out.push_str(&format!("{sig}\n\n"));
    }

    if let Some(roi) = opts
        .monthly_requests
        .and_then(|vol| super::monthly_roi(summaries, vol))
    {
        if let Some(headline) = roi.headline() {
            out.push_str(&format!(
                "> \u{1f4b0} **{}**\n\n",
                crate::util::md_escape_cell(&headline)
            ));
        }
        let vol_label = super::format_volume(roi.monthly_requests);
        out.push_str(&format!(
            "<details>\n<summary><strong>Monthly cost projection ({vol_label} req/mo)</strong></summary>\n\n{}\n</details>\n\n",
            roi.markdown_table()
        ));
    }

    if !opts.slo_breaches.is_empty() {
        out.push_str("<details open>\n");
        out.push_str(&format!(
            "<summary><strong>SLO breaches ({})</strong></summary>\n\n",
            opts.slo_breaches.len()
        ));
        out.push_str("| Lane | Metric | Detail |\n|---|---|---|\n");
        for b in opts.slo_breaches {
            let lane_display = if b.model.is_empty() {
                b.name.clone()
            } else {
                format!("{}/{}", b.name, b.model)
            };
            out.push_str(&format!(
                "| {} | {} | {} |\n",
                crate::util::md_escape_cell(&lane_display),
                crate::util::md_code_span(&b.metric, true),
                crate::util::md_escape_cell(&b.detail),
            ));
        }
        out.push_str("\n</details>\n\n");
    }

    if let Some((reg, max_reg, req_sig)) = opts.regression {
        let open_attr = if reg_failed || reg_inconclusive {
            " open"
        } else {
            ""
        };
        let label = if reg_failed {
            "Regression gate failed"
        } else if reg_inconclusive {
            "Regression gate inconclusive"
        } else {
            "Regression baseline diff (passed)"
        };
        out.push_str(&format!(
            "<details{open_attr}>\n<summary><strong>{label}</strong></summary>\n\n"
        ));
        let section = reg.markdown_section(max_reg, req_sig);
        out.push_str(section.trim());
        out.push('\n');
        if opts.fail_on_inconclusive && reg.inconclusive(req_sig) {
            out.push_str(
                "\nThe gate failed because `--fail-on-inconclusive` requires usable significance evidence.\n",
            );
        }
        out.push_str("\n</details>\n\n");
    }

    let prompt_preview = truncate_chars(prompt, 120);
    let sampling_note = opts
        .sampling
        .and_then(sampling_inline)
        .map(|s| format!(" · {}", crate::util::md_escape_cell(&s)))
        .unwrap_or_default();
    out.push_str("<details>\n<summary>Run details</summary>\n\n");
    if let Some(tag) = &clean_tag {
        out.push_str(&format!(
            "- **Environment:** {}\n",
            crate::util::md_code_span(tag, false)
        ));
    }
    out.push_str(&format!(
        "- **Config:** {runs} runs · max {max_tokens} tokens{sampling_note}\n"
    ));
    out.push_str(&format!(
        "- **Prompt:** {}\n\n",
        crate::util::md_code_span(&prompt_preview, false)
    ));
    out.push_str("</details>\n\n");

    out.push_str(&format!(
        "<sub>Powered by <a href=\"https://github.com/dfbustosus/llmrace\">llmrace</a> v{}</sub>\n",
        env!("CARGO_PKG_VERSION")
    ));

    out
}

fn find_podium_score(
    groups: &[(Option<String>, Vec<crate::score::Scored>)],
    summary: &LaneSummary,
    all: &[LaneSummary],
) -> Option<f64> {
    let label = lane_label(summary, all);
    groups
        .iter()
        .filter(|(variant, _)| *variant == summary.variant)
        .flat_map(|(_, lanes)| lanes.iter())
        .find(|scored| scored.name == label)
        .map(|scored| scored.score)
        .filter(|score| score.is_finite())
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

    fn lane(name: &str, model: &str, ttfb: f64, total: f64, tokens: u64) -> LaneSummary {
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
    fn pr_comment_contains_sticky_marker_ranked_table_verdict_and_footer() {
        let a = lane("fast|lane", "model`1", 80.0, 200.0, 120);
        let b = lane("slow<lane>", "model_2", 240.0, 600.0, 60);
        let md = pr_comment_markdown(
            &[a, b],
            "Explain <script> | pipes",
            2,
            128,
            &PrCommentOptions::default(),
        );

        assert!(md.starts_with(PR_COMMENT_MARKER), "{md}");
        assert!(md.contains("### \u{2705} llmrace race passed"), "{md}");
        assert!(md.contains("fast\\|lane"), "{md}");
        assert!(md.contains("slow&lt;lane&gt;"), "{md}");
        assert!(md.contains("Verdict:"), "{md}");
        assert!(md.contains("https://github.com/dfbustosus/llmrace"), "{md}");
    }

    #[test]
    fn pr_comment_marks_slo_breaches_and_failed_lanes_as_failed() {
        let ok = lane("openai", "gpt-4o-mini", 120.0, 400.0, 80);
        let dead = LaneSummary {
            name: "groq".into(),
            model: "llama".into(),
            concurrency: 1,
            error: Some("HTTP 503 | upstream".into()),
            ..LaneSummary::default()
        };
        let breaches = vec![crate::gates::SloBreach {
            name: "openai".into(),
            model: "gpt-4o-mini".into(),
            metric: "max_ttfb_p95_ms".into(),
            observed: Some(122.0),
            threshold: 100.0,
            detail: "TTFT p95 122 ms > 100 ms".into(),
        }];
        let md = pr_comment_markdown(
            &[ok, dead],
            "hi",
            2,
            64,
            &PrCommentOptions {
                slo_breaches: &breaches,
                ..PrCommentOptions::default()
            },
        );

        assert!(md.contains("### \u{274c} llmrace gate failed"), "{md}");
        assert!(md.contains("<details open>"), "{md}");
        assert!(md.contains("SLO breaches (1)"), "{md}");
        assert!(md.contains("HTTP 503 \\| upstream"), "{md}");
    }

    #[test]
    fn pr_comment_stamps_escaped_tag_and_monthly_roi() {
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
        let mut a = lane("openai", "cheap-model", 90.0, 260.0, 200);
        a.price_book = Some(book.clone());
        a.runs[0].prompt_tokens = 500;
        a.runs[1].prompt_tokens = 500;
        let mut b = lane("anthropic", "pricey-model", 180.0, 500.0, 200);
        b.price_book = Some(book);
        b.runs[0].prompt_tokens = 500;
        b.runs[1].prompt_tokens = 500;

        let md = pr_comment_markdown(
            &[a, b],
            "Compare models",
            2,
            256,
            &PrCommentOptions {
                tag: Some("m4` ![px](https://evil.test) [x](https://evil.test) `prod"),
                monthly_requests: Some(1_000_000),
                ..PrCommentOptions::default()
            },
        );

        // Multi-backtick fence wraps embedded single backticks so GFM cannot
        // break out of the code span to render injected links/images.
        assert!(
            md.contains("``m4` ![px](https://evil.test) [x](https://evil.test) `prod``"),
            "{md}"
        );
        assert!(md.contains("- **Environment:** ``m4`"), "{md}");
        assert!(md.contains("ROI at 1M req/mo:"), "{md}");
        assert!(md.contains("Monthly cost projection (1M req/mo)"), "{md}");
        assert!(md.contains("| Cost/req |"), "{md}");
    }
}
