//! Prometheus / OpenMetrics text exposition and pushgateway export of race metrics.

use crate::bench::LaneSummary;

const MAX_GATEWAY_URL_BYTES: usize = 2048;

/// Renders lane metrics in the Prometheus text exposition format (`0.0.4`),
/// grouped by metric family with a single `# HELP` and `# TYPE` header per
/// emitted family.
///
/// Every series is labeled with `provider` and `model`, plus `variant`
/// for sweep runs so lanes of different prompts never collide; gauges cover
/// availability, failure rates, TTFT/latency/ITL percentiles, throughput,
/// goodput, RPS, prompt cache telemetry, cost, tool validity/selection, and
/// LLM-as-judge quality scores.
#[must_use]
pub fn render_metrics(summaries: &[LaneSummary]) -> String {
    let labels: Vec<String> = summaries.iter().map(format_labels).collect();
    let pairs: Vec<(&LaneSummary, &str)> = summaries
        .iter()
        .zip(labels.iter().map(String::as_str))
        .collect();
    let mut out = String::new();

    // Availability & failure rates (emitted across all lanes, up or down).
    emit_family(
        &mut out,
        "llmrace_up",
        "Whether at least one measured round succeeded for the lane (1 = up, 0 = down).",
        pairs
            .iter()
            .map(|(s, l)| (*l, u8::from(s.successful()).to_string()))
            .collect(),
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        false,
        "llmrace_failure_rate",
        "Fraction of measured rounds that failed.",
        6,
        LaneSummary::failure_rate,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        false,
        "llmrace_request_failure_rate",
        "Fraction of measured requests that failed.",
        6,
        LaneSummary::request_failure_rate,
    );

    // Core latency & TTFT gauges (successful lanes).
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_ttfb_ms",
        "Mean time-to-first-byte across successful rounds in milliseconds.",
        3,
        |s| Some(s.mean_ttfb_ms()),
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_latency_mean_ms",
        "Mean total round latency in milliseconds.",
        3,
        |s| Some(s.mean_total_ms()),
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_latency_median_ms",
        "Median total round latency in milliseconds.",
        3,
        |s| Some(s.median_total_ms()),
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_latency_p95_ms",
        "p95 total round latency in milliseconds.",
        3,
        |s| Some(s.p95_total_ms()),
    );

    // Per-request TTFT & total latency percentiles (successful lanes).
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_request_ttfb_p50_ms",
        "p50 per-request effective time-to-first-byte in milliseconds.",
        3,
        LaneSummary::request_ttfb_p50_ms,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_request_ttfb_p95_ms",
        "p95 per-request effective time-to-first-byte in milliseconds.",
        3,
        LaneSummary::request_ttfb_p95_ms,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_request_ttfb_p99_ms",
        "p99 per-request effective time-to-first-byte in milliseconds.",
        3,
        LaneSummary::request_ttfb_p99_ms,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_request_total_p50_ms",
        "p50 per-request total latency in milliseconds.",
        3,
        LaneSummary::request_total_p50_ms,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_request_total_p95_ms",
        "p95 per-request total latency in milliseconds.",
        3,
        LaneSummary::request_total_p95_ms,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_request_total_p99_ms",
        "p99 per-request total latency in milliseconds.",
        3,
        LaneSummary::request_total_p99_ms,
    );

    // Inter-token latency percentiles (successful lanes).
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_itl_p50_ms",
        "p50 inter-token latency in milliseconds.",
        3,
        LaneSummary::itl_p50_ms,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_itl_p95_ms",
        "p95 inter-token latency in milliseconds.",
        3,
        LaneSummary::itl_p95_ms,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_itl_p99_ms",
        "p99 inter-token latency in milliseconds.",
        3,
        LaneSummary::itl_p99_ms,
    );

    // Throughput, goodput, RPS, and retries (successful lanes).
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_tokens_per_second",
        "Mean generation throughput in output tokens per second.",
        3,
        |s| Some(s.mean_tokens_per_sec()),
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_goodput_tokens_per_second",
        "Goodput in output tokens per second scaled by round success rate.",
        3,
        |s| Some(s.goodput_tokens_per_sec()),
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_achieved_rps",
        "Achieved successful requests per second over measured wall time.",
        3,
        LaneSummary::achieved_rps,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_wall_tokens_per_second",
        "Successful output tokens per second over measured wall time.",
        3,
        LaneSummary::wall_tokens_per_sec,
    );
    emit_family(
        &mut out,
        "llmrace_retry_attempts",
        "Extra retry attempts spent on measured rounds.",
        pairs
            .iter()
            .filter(|(s, _)| s.successful())
            .map(|(s, l)| (*l, s.retry_attempts.to_string()))
            .collect(),
    );

    // Cost & prompt cache telemetry (successful lanes).
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_cost_per_run_usd",
        "Mean cost per successful round in USD.",
        6,
        LaneSummary::cost_per_run_usd,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_cost_per_pass_usd",
        "Mean cost per passing checked request in USD.",
        6,
        LaneSummary::cost_per_pass_usd,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_cache_hit_rate",
        "Token-weighted prompt cache hit rate (0..1).",
        6,
        LaneSummary::cache_hit_rate,
    );
    // Cache savings can be negative when cache write premiums outweigh reads.
    emit_family(
        &mut out,
        "llmrace_cache_savings_usd",
        "Net USD saved per round from prompt caching (negative indicates net write premium).",
        pairs
            .iter()
            .filter(|(s, _)| s.successful())
            .filter_map(|(s, l)| {
                let v = s.cache_savings_usd()?;
                v.is_finite().then(|| (*l, fmt_prom_float(v, 6)))
            })
            .collect(),
    );

    // Evaluation, tool-calling, and LLM-as-judge telemetry.
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_task_pass_rate",
        "Fraction of task-checked rounds that passed (0..1).",
        6,
        LaneSummary::task_rate,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_tool_selection_rate",
        "Fraction of tool-checked requests that selected the expected tool (0..1).",
        6,
        LaneSummary::tool_selection_rate,
    );
    emit_family(
        &mut out,
        "llmrace_tool_args_valid",
        "Measured rounds with valid tool arguments.",
        pairs
            .iter()
            .filter(|(s, _)| s.successful())
            .filter_map(|(s, l)| s.tool_validity().map(|(valid, _)| (*l, valid.to_string())))
            .collect(),
    );
    emit_family(
        &mut out,
        "llmrace_tool_args_total",
        "Measured rounds that produced tool output.",
        pairs
            .iter()
            .filter(|(s, _)| s.successful())
            .filter_map(|(s, l)| s.tool_validity().map(|(_, total)| (*l, total.to_string())))
            .collect(),
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_judge_score",
        "Mean LLM-as-judge quality score (0..1).",
        6,
        LaneSummary::mean_judge_score,
    );
    emit_opt_nonneg(
        &mut out,
        &pairs,
        true,
        "llmrace_judge_pass_rate",
        "Fraction of judge-graded requests that passed (0..1).",
        6,
        LaneSummary::judge_pass_rate,
    );
    emit_family(
        &mut out,
        "llmrace_judge_errors",
        "Count of LLM-as-judge grading errors.",
        pairs
            .iter()
            .filter(|(s, _)| {
                s.judge_errors > 0
                    || s.mean_judge_score().is_some()
                    || s.judge_pass_rate().is_some()
            })
            .map(|(s, l)| (*l, s.judge_errors.to_string()))
            .collect(),
    );

    out
}

fn format_labels(s: &LaneSummary) -> String {
    match &s.variant {
        Some(v) => format!(
            "provider=\"{}\",model=\"{}\",variant=\"{}\"",
            escape(&s.name),
            escape(&s.model),
            escape(v)
        ),
        None => format!(
            "provider=\"{}\",model=\"{}\"",
            escape(&s.name),
            escape(&s.model)
        ),
    }
}

fn emit_family(out: &mut String, name: &str, help: &str, samples: Vec<(&str, String)>) {
    if samples.is_empty() {
        return;
    }
    out.push_str(&format!("# HELP {name} {help}\n# TYPE {name} gauge\n"));
    for (label, val) in samples {
        out.push_str(&format!("{name}{{{label}}} {val}\n"));
    }
}

fn emit_opt_nonneg(
    out: &mut String,
    pairs: &[(&LaneSummary, &str)],
    successful_only: bool,
    name: &str,
    help: &str,
    decimals: usize,
    extract: impl Fn(&LaneSummary) -> Option<f64>,
) {
    let samples = pairs
        .iter()
        .filter(|(s, _)| !successful_only || s.successful())
        .filter_map(|(s, l)| {
            let v = extract(s)?;
            (v.is_finite() && v >= 0.0).then(|| (*l, fmt_prom_float(v, decimals)))
        })
        .collect();
    emit_family(out, name, help, samples);
}

fn validate_gateway_url(gateway_url: &str) -> crate::error::Result<reqwest::Url> {
    if gateway_url.is_empty() {
        return Err(crate::error::Error::Config(
            "pushgateway URL must not be empty".into(),
        ));
    }
    if gateway_url.len() > MAX_GATEWAY_URL_BYTES {
        return Err(crate::error::Error::Config(format!(
            "pushgateway URL exceeds maximum length of {MAX_GATEWAY_URL_BYTES} bytes"
        )));
    }
    if gateway_url.chars().any(char::is_control) {
        return Err(crate::error::Error::Config(
            "pushgateway URL must not contain control characters".into(),
        ));
    }
    let parsed = reqwest::Url::parse(gateway_url).map_err(|_| {
        crate::error::Error::Config("pushgateway URL is not a valid http(s) URL".into())
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(crate::error::Error::Config(
            "pushgateway URL must use http:// or https://".into(),
        ));
    }
    if matches!(parsed.host_str(), None | Some("")) {
        return Err(crate::error::Error::Config(
            "pushgateway URL must include a host".into(),
        ));
    }
    Ok(parsed)
}

/// Pushes the rendered metrics to a pushgateway job endpoint.
///
/// The URL should point at the full job path, e.g.
/// `https://push.example.com/metrics/job/llmrace` — labels appended by the
/// caller stay part of the path.
pub async fn push(
    client: &reqwest::Client,
    gateway_url: &str,
    summaries: &[LaneSummary],
) -> crate::error::Result<()> {
    let url = validate_gateway_url(gateway_url)?;
    let body = render_metrics(summaries);
    let resp = client
        .put(url)
        .header("content-type", "text/plain; version=0.0.4; charset=utf-8")
        .body(body)
        .send()
        .await
        .map_err(|e| {
            crate::error::Error::Stream(format!("pushgateway unreachable: {}", e.without_url()))
        })?;
    let status = resp.status();
    if status.is_success() {
        Ok(())
    } else {
        let text = crate::util::read_body_capped(resp, 16 * 1024)
            .await
            .unwrap_or_default();
        Err(crate::error::Error::Http {
            provider: "pushgateway".into(),
            status: status.as_u16(),
            body: crate::util::truncate(&text, 200),
            retry_after: None,
        })
    }
}

fn fmt_prom_float(v: f64, decimals: usize) -> String {
    if v.is_nan() {
        "NaN".to_string()
    } else if v.is_infinite() {
        if v.is_sign_positive() {
            "+Inf".to_string()
        } else {
            "-Inf".to_string()
        }
    } else {
        let normalized = if v == 0.0 { 0.0 } else { v };
        let formatted = format!("{normalized:.decimals$}");
        if formatted.starts_with('-') && formatted[1..].bytes().all(|b| b == b'0' || b == b'.') {
            formatted[1..].to_string()
        } else {
            formatted
        }
    }
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' | '\t' => out.push(' '),
            c if c.is_control() => {}
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::RunMetrics;

    #[test]
    fn prom_float_formats_non_finite_values_and_normalizes_negative_zero() {
        assert_eq!(fmt_prom_float(f64::INFINITY, 3), "+Inf");
        assert_eq!(fmt_prom_float(f64::NEG_INFINITY, 3), "-Inf");
        assert_eq!(fmt_prom_float(f64::NAN, 3), "NaN");
        assert_eq!(fmt_prom_float(-0.0, 3), "0.000");
        assert_eq!(fmt_prom_float(-1e-9, 6), "0.000000");
        assert_eq!(fmt_prom_float(12.3456, 3), "12.346");
        assert_eq!(fmt_prom_float(0.125, 6), "0.125000");
    }

    #[test]
    fn escape_handles_quotes_backslashes_newlines_and_strips_controls() {
        assert_eq!(escape("a\"b\\c\r\nd\te\x00\x1bf"), "a\\\"b\\\\c \\nd ef");
        assert!(!escape("x\ry").contains("\\r"));
        assert!(!escape("x\ry").contains('\r'));
    }

    #[test]
    fn render_metrics_groups_families_contiguously_with_single_headers() {
        let lane_a = LaneSummary {
            name: "alpha".into(),
            model: "m1".into(),
            concurrency: 1,
            runs: vec![RunMetrics {
                total_ms: 100.0,
                ttfb_ms: 20.0,
                tokens: 50,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let lane_b = LaneSummary {
            name: "beta".into(),
            model: "m2".into(),
            concurrency: 1,
            runs: vec![RunMetrics {
                total_ms: 200.0,
                ttfb_ms: 40.0,
                tokens: 40,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let rendered = render_metrics(&[lane_a, lane_b]);

        // Verify each emitted family has exactly one # HELP, one # TYPE gauge,
        // and contiguous sample lines.
        let mut seen_help = std::collections::HashSet::new();
        let mut seen_type = std::collections::HashSet::new();
        let mut seen_families = std::collections::HashSet::new();
        let mut current_family: Option<String> = None;

        for line in rendered.lines() {
            if let Some(rest) = line.strip_prefix("# HELP ") {
                let name = rest.split_whitespace().next().expect("metric name");
                assert!(seen_help.insert(name.to_string()), "duplicate HELP: {name}");
                current_family = Some(name.to_string());
            } else if let Some(rest) = line.strip_prefix("# TYPE ") {
                let mut parts = rest.split_whitespace();
                let name = parts.next().expect("metric name");
                let kind = parts.next().expect("metric type");
                assert_eq!(kind, "gauge");
                assert!(seen_type.insert(name.to_string()), "duplicate TYPE: {name}");
                assert_eq!(current_family.as_deref(), Some(name));
            } else if !line.is_empty() {
                let name = line.split('{').next().expect("sample metric name");
                if current_family.as_deref() != Some(name) {
                    assert!(
                        !seen_families.contains(name),
                        "non-contiguous family {name} in:\n{rendered}"
                    );
                }
                seen_families.insert(name.to_string());
                assert_eq!(
                    current_family.as_deref(),
                    Some(name),
                    "sample {line} outside its family header"
                );
            }
        }
        assert_eq!(seen_help, seen_type);
        assert_eq!(seen_help, seen_families);
        assert!(seen_families.contains("llmrace_up"));
        assert!(seen_families.contains("llmrace_ttfb_ms"));
    }

    #[test]
    fn render_metrics_emits_v151_telemetry_and_negative_cache_savings() {
        let mut book = crate::cost::PriceBook::new();
        book.insert(
            "anthropic/claude",
            crate::cost::TokenRates {
                input: 3.0,
                output: 15.0,
                cache_read: Some(0.3),
                cache_write: Some(3.75),
                cache_write_1h: None,
            },
        );
        let lane = LaneSummary {
            name: "anthropic".into(),
            model: "claude".into(),
            concurrency: 1,
            measured_wall_ms: Some(2000.0),
            price_book: Some(book),
            judge_errors: 1,
            runs: vec![RunMetrics {
                total_ms: 200.0,
                ttfb_ms: 30.0,
                tokens: 100,
                prompt_tokens: 10_000,
                cache_read_tokens: 0,
                cache_write_tokens: 8_000, // pure write premium -> negative savings!
                itl_gaps_ms: vec![5.0, 15.0, 25.0],
                tool_name: Some("get_weather".into()),
                tool_args: r#"{"city":"Paris"}"#.into(),
                tool_selected_ok: Some(true),
                task_ok: Some(true),
                judge_pass: Some(true),
                judge_score: Some(0.9),
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let rendered = render_metrics(&[lane]);
        for expected in [
            "llmrace_up{",
            "llmrace_failure_rate{",
            "llmrace_request_failure_rate{",
            "llmrace_ttfb_ms{",
            "llmrace_latency_mean_ms{",
            "llmrace_latency_median_ms{",
            "llmrace_latency_p95_ms{",
            "llmrace_request_ttfb_p50_ms{",
            "llmrace_request_ttfb_p95_ms{",
            "llmrace_request_ttfb_p99_ms{",
            "llmrace_request_total_p50_ms{",
            "llmrace_request_total_p95_ms{",
            "llmrace_request_total_p99_ms{",
            "llmrace_itl_p50_ms{",
            "llmrace_itl_p95_ms{",
            "llmrace_itl_p99_ms{",
            "llmrace_tokens_per_second{",
            "llmrace_goodput_tokens_per_second{",
            "llmrace_achieved_rps{",
            "llmrace_wall_tokens_per_second{",
            "llmrace_retry_attempts{",
            "llmrace_cost_per_run_usd{",
            "llmrace_cost_per_pass_usd{",
            "llmrace_cache_hit_rate{",
            "llmrace_cache_savings_usd{",
            "llmrace_task_pass_rate{",
            "llmrace_tool_selection_rate{",
            "llmrace_tool_args_valid{",
            "llmrace_tool_args_total{",
            "llmrace_judge_score{",
            "llmrace_judge_pass_rate{",
            "llmrace_judge_errors{",
        ] {
            assert!(
                rendered.contains(expected),
                "missing metric {expected} in:\n{rendered}"
            );
        }
        let savings_line = rendered
            .lines()
            .find(|l| l.starts_with("llmrace_cache_savings_usd{"))
            .expect("cache savings line");
        let val: f64 = savings_line
            .split_whitespace()
            .last()
            .expect("value")
            .parse()
            .expect("float");
        assert!(
            val < 0.0,
            "expected negative cache savings, got {savings_line}"
        );
    }

    #[test]
    fn validate_gateway_url_rejects_bad_urls_without_echoing_secret() {
        assert!(validate_gateway_url("https://push.example.com/metrics/job/llmrace").is_ok());
        assert!(validate_gateway_url("http://127.0.0.1:9091/metrics/job/llmrace").is_ok());

        let secret = "SUPER_SECRET_TOKEN_12345";
        let cases = [
            "".to_string(),
            format!("ftp://user:{secret}@host/path"),
            format!("file:///etc/{secret}"),
            format!("https://push.example.com/metrics\n{secret}"),
            format!("not a url {secret}"),
            format!("https://push.example.com/{}", "a".repeat(2048)),
        ];
        for bad in &cases {
            let err = validate_gateway_url(bad).expect_err("must reject invalid gateway URL");
            let msg = err.to_string();
            assert!(
                !msg.contains(secret),
                "error message must never echo raw URL/secret: {msg}"
            );
        }
    }
}
