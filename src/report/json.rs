//! Machine-readable JSON report rendering and optional metadata injection.

use super::{
    citation, counted_rounds, experiment_manifest_with, hash_experiment_manifest,
    request_sha256_with_images, top_two_significance, verdict_line, SentPrompts,
};
use crate::bench::LaneSummary;

/// Optional metadata sections embedded into a JSON report in a single pass.
#[derive(Debug, Default, Clone)]
pub struct JsonReportOptions<'a> {
    /// Optional probe region tag (`--region`).
    pub region: Option<&'a str>,
    /// Optional prompt/workload citation context.
    pub sent: Option<SentPrompts<'a>>,
    /// Optional precomputed `request_sha256` override.
    pub request_sha256: Option<&'a str>,
    /// Optional sampling controls stamped under `"sampling"` when non-empty.
    pub sampling: Option<&'a crate::provider::Sampling>,
    /// Optional experiment config and resolved `(variant_name, prompt)` pairs.
    pub experiment: Option<(&'a crate::bench::BenchConfig, &'a [(&'a str, &'a str)])>,
    /// Optional regression gate verdict stamped under `"regression"`.
    pub regression: Option<&'a serde_json::Value>,
    /// Optional total USD spent on LLM-as-judge calls; omitted when `None`.
    pub judge_cost_usd: Option<f64>,
    /// Optional declarative SLO evaluation breaches stamped under `"slo_breaches"`.
    /// Omitted when `None`; emits `[]` when an SLO policy passed with zero breaches.
    pub slo_breaches: Option<&'a [crate::gates::SloBreach]>,
}

/// JSON object of the sampling controls that were set, suitable for
/// inserting into a race report. Unset controls are omitted.
#[must_use]
pub fn sampling_json(sampling: &crate::provider::Sampling) -> Option<serde_json::Value> {
    if sampling.is_unset() {
        return None;
    }
    let mut obj = serde_json::Map::new();
    if let Some(t) = sampling.temperature {
        obj.insert("temperature".into(), serde_json::json!(t));
    }
    if let Some(p) = sampling.top_p {
        obj.insert("top_p".into(), serde_json::json!(p));
    }
    if let Some(seed) = sampling.seed {
        obj.insert("seed".into(), serde_json::json!(seed));
    }
    if let Some(sys) = sampling.system.as_deref().filter(|s| !s.is_empty()) {
        obj.insert("system".into(), serde_json::Value::String(sys.to_string()));
    }
    if let Some(json_output) = &sampling.json_output {
        obj.insert(
            "json_output".into(),
            match json_output {
                crate::provider::JsonOutput::Object => serde_json::json!("object"),
                crate::provider::JsonOutput::Schema(_) => serde_json::json!("schema"),
            },
        );
    }
    if let Some(effort) = sampling.reasoning_effort {
        obj.insert(
            "reasoning_effort".into(),
            serde_json::json!(effort.as_str()),
        );
    }
    if let Some(budget) = sampling.thinking_budget {
        obj.insert("thinking_budget".into(), serde_json::json!(budget));
    }
    if let Some(cache) = sampling.prompt_cache {
        obj.insert("prompt_cache".into(), serde_json::json!(cache.as_str()));
    }
    Some(serde_json::Value::Object(obj))
}

fn apply_sampling(
    map: &mut serde_json::Map<String, serde_json::Value>,
    sampling: &crate::provider::Sampling,
) {
    if let Some(value) = sampling_json(sampling) {
        map.insert("sampling".to_string(), value);
    }
}

fn apply_experiment<S: serde::Serialize>(
    map: &mut serde_json::Map<String, serde_json::Value>,
    config: &crate::bench::BenchConfig,
    variants: &[(S, S)],
) {
    let manifest = experiment_manifest_with(config, variants);
    let hash = hash_experiment_manifest(&manifest);
    map.insert("experiment_sha256".to_string(), serde_json::json!(hash));
    map.insert("experiment".to_string(), manifest);
    map.insert("measurement_version".to_string(), serde_json::json!(2));
}

fn apply_regression(
    map: &mut serde_json::Map<String, serde_json::Value>,
    verdict: &serde_json::Value,
) {
    map.insert("regression".to_string(), verdict.clone());
}

/// Inserts a `sampling` object into an already-rendered JSON report.
///
/// Returns the input unchanged when sampling is unset or the document is
/// not an object, so older call sites keep their bytes.
#[must_use]
pub fn insert_sampling_json(json: &str, sampling: &crate::provider::Sampling) -> String {
    if sampling.is_unset() {
        return json.to_string();
    }
    let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(json) else {
        return json.to_string();
    };
    if let Some(map) = doc.as_object_mut() {
        apply_sampling(map, sampling);
    }
    serde_json::to_string_pretty(&doc).unwrap_or_else(|_| json.to_string())
}

/// Inserts the baseline-gate verdict into a JSON report.
///
/// Present only when the race was compared to a `--baseline`. An older
/// report omits the key and still validates.
#[must_use]
pub fn insert_regression_json(json: &str, verdict: &serde_json::Value) -> String {
    let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(json) else {
        return json.to_string();
    };
    if let Some(map) = doc.as_object_mut() {
        apply_regression(map, verdict);
    }
    serde_json::to_string_pretty(&doc).unwrap_or_else(|_| json.to_string())
}

/// Adds the execution identity used for baseline compatibility checks.
pub fn insert_experiment_json(
    json: &str,
    config: &crate::bench::BenchConfig,
    variants: &[(String, String)],
) -> String {
    let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(json) else {
        return json.to_string();
    };
    if let Some(map) = doc.as_object_mut() {
        apply_experiment(map, config, variants);
    }
    serde_json::to_string_pretty(&doc).unwrap_or_else(|_| json.to_string())
}

/// Renders the full machine-readable JSON report.
pub fn json_report(
    summaries: &[LaneSummary],
    prompt: &str,
    runs: usize,
    max_tokens: u64,
) -> String {
    render_json_report(
        summaries,
        prompt,
        runs,
        max_tokens,
        &JsonReportOptions::default(),
    )
}

/// Renders the JSON report with an optional region tag (`--region`), used
/// by distributed probes so merged reports stay attributable.
pub fn json_report_with_region(
    summaries: &[LaneSummary],
    prompt: &str,
    runs: usize,
    max_tokens: u64,
    region: Option<&str>,
) -> String {
    render_json_report(
        summaries,
        prompt,
        runs,
        max_tokens,
        &JsonReportOptions {
            region,
            ..JsonReportOptions::default()
        },
    )
}

/// Renders the JSON report for a race that may have drawn a workload.
///
/// `prompt` stays the header label. [`SentPrompts`] is what each measured
/// round actually sent.
#[must_use]
pub fn json_report_cited(
    summaries: &[LaneSummary],
    prompt: &str,
    runs: usize,
    max_tokens: u64,
    region: Option<&str>,
    sent: &SentPrompts<'_>,
    request_sha256: &str,
) -> String {
    render_json_report(
        summaries,
        prompt,
        runs,
        max_tokens,
        &JsonReportOptions {
            region,
            sent: Some(sent.clone()),
            request_sha256: Some(request_sha256),
            ..JsonReportOptions::default()
        },
    )
}

/// Renders a JSON report in a single serialization pass with any requested
/// optional sections (`sampling`, `experiment`, `regression`).
#[must_use]
pub fn render_json_report(
    summaries: &[LaneSummary],
    prompt: &str,
    runs: usize,
    max_tokens: u64,
    opts: &JsonReportOptions<'_>,
) -> String {
    let default_sent = SentPrompts {
        prompt,
        workload: &[],
        warmup: 0,
    };
    let sent = opts.sent.as_ref().unwrap_or(&default_sent);
    let default_sampling = crate::provider::Sampling::default();
    let request_sha: std::borrow::Cow<'_, str> = match opts.request_sha256 {
        Some(hash) => std::borrow::Cow::Borrowed(hash),
        None => {
            let sampling = opts
                .sampling
                .or_else(|| opts.experiment.map(|(cfg, _)| &cfg.sampling))
                .unwrap_or(&default_sampling);
            let tools = opts
                .experiment
                .and_then(|(cfg, _)| cfg.tools.then_some(cfg.tool_task.as_str()));
            let images = opts
                .experiment
                .map(|(cfg, _)| cfg.images.as_slice())
                .unwrap_or(&[]);
            std::borrow::Cow::Owned(request_sha256_with_images(
                sent.prompt,
                images,
                sent.workload,
                sampling,
                max_tokens,
                tools,
            ))
        }
    };
    let (workload_ids, prompt_sha256) = citation(sent, counted_rounds(summaries, runs));
    let providers: Vec<serde_json::Value> = summaries
        .iter()
        .map(|s| {
            let tpot = s.tpot_ms();
            let mut value = serde_json::json!({
                "provider": s.name,
                "model": s.model,
                "variant": s.variant,
                "concurrency": s.concurrency,
                "successful": s.successful(),
                "error": s.error,
                "measured_rounds": s.measured_rounds(),
                "failed_rounds": s.failed_rounds(),
                "failure_rate": s.failure_rate(),
                "retry_attempts": s.retry_attempts,
                "goodput_tokens_per_sec": s.goodput_tokens_per_sec(),
                "failures": s.failures,
                "runs": s.runs.iter().map(run_json).collect::<Vec<_>>(),
                "mean_total_ms": s.mean_total_ms(),
                "median_total_ms": s.median_total_ms(),
                "p95_total_ms": s.p95_total_ms(),
                "ci95_total_ms": s.ci95_total_ms(),
                "mean_ttfb_ms": s.mean_ttfb_ms(),
                "ttfb_p50_ms": s.ttfb_p50_ms(),
                "ttfb_p95_ms": s.ttfb_p95_ms(),
                "mean_tokens_per_sec": s.mean_tokens_per_sec(),
                "outlier_runs": s.outlier_runs(),
                "cost_per_run_usd": s.cost_per_run_usd(),
                "prompt_tokens": s.mean_prompt_tokens(),
                "prompt_tokens_measured": s.prompt_tokens_measured(),
                "cache_read_tokens": s.mean_cache_read_tokens(),
                "cache_write_tokens": s.mean_cache_write_tokens(),
                "cache_write_1h_tokens": s.mean_cache_write_1h_tokens(),
                "cache_discount_applied": s.cache_discount_applied(),
                "cache_hit_rounds": s.cache_hit_rounds(),
                "server_ms": s.median_server_ms(),
                "network_overhead_ms": s.network_overhead_ms(),
                "itl_p50_ms": s.itl_p50_ms(),
                "itl_p95_ms": s.itl_p95_ms(),
                "stutters": s.stutters(),
                "visible_tokens": s.visible_tokens(),
                "reasoning_tokens": s.reasoning_tokens(),
                "thinking_ms_estimate": s.thinking_ms_estimate(),
                "request_id": s.last_request_id(),
                "tool_validity": s.tool_validity(),
            });
            value["measured_requests"] = serde_json::json!(s.measured_requests());
            value["failed_requests"] = serde_json::json!(s.failed_requests());
            value["request_failure_rate"] = serde_json::json!(s.request_failure_rate());
            value["end_to_end_tokens_per_sec"] = serde_json::json!(s.end_to_end_tokens_per_sec());
            value["achieved_rps"] = serde_json::json!(s.achieved_rps());
            value["request_ttfb_p50_ms"] = serde_json::json!(s.request_ttfb_p50_ms());
            value["request_ttfb_p95_ms"] = serde_json::json!(s.request_ttfb_p95_ms());
            value["request_ttfb_p99_ms"] = serde_json::json!(s.request_ttfb_p99_ms());
            value["request_total_p50_ms"] = serde_json::json!(s.request_total_p50_ms());
            value["request_total_p95_ms"] = serde_json::json!(s.request_total_p95_ms());
            value["request_total_p99_ms"] = serde_json::json!(s.request_total_p99_ms());
            value["itl_p99_ms"] = serde_json::json!(s.itl_p99_ms());
            value["server_total_ms"] = serde_json::json!(s.median_server_total_ms());
            let cold_warm = s.cold_vs_warm_ttfb_ms();
            value["cache_hit_rate"] = serde_json::json!(s.cache_hit_rate());
            value["cold_ttfb_ms"] = serde_json::json!(cold_warm.map(|(cold, _)| cold));
            value["warm_ttfb_ms"] = serde_json::json!(cold_warm.map(|(_, warm)| warm));
            value["cache_savings_usd"] = serde_json::json!(s.cache_savings_usd());
            let prompts: Vec<serde_json::Value> = s
                .prompt_rows()
                .into_iter()
                .map(|row| {
                    serde_json::json!({
                        "id": row.id,
                        "rounds": row.rounds,
                        "failed_rounds": row.failed_rounds,
                        "mean_total_ms": (row.rounds > 0).then_some(row.total_ms),
                        "mean_ttfb_ms": (row.rounds > 0).then_some(row.ttfb_ms),
                        "mean_tokens_per_sec": (row.rounds > 0).then_some(row.tokens_per_sec),
                        "task_pass": row.task_pass.map(|(ok, n)| serde_json::json!([ok, n])),
                        "task_pass_rate": row.task_pass.map(|(ok, n)| {
                            if n == 0 { 0.0 } else { ok as f64 / n as f64 }
                        }),
                    })
                })
                .collect();
            if !prompts.is_empty() {
                value["prompts"] = serde_json::Value::Array(prompts);
            }
            value["task_pass"] = match s.task_pass() {
                Some((ok, n)) => serde_json::json!([ok, n]),
                None => serde_json::Value::Null,
            };
            value["task_pass_rate"] = serde_json::json!(s.task_rate());
            value["cost_per_pass_usd"] = serde_json::json!(s.cost_per_pass_usd());
            value["tool_selection_rate"] = serde_json::json!(s.tool_selection_rate());
            value["judge_score"] = serde_json::json!(s.mean_judge_score());
            value["judge_pass_rate"] = serde_json::json!(s.judge_pass_rate());
            value["judge_errors"] = serde_json::json!(s.judge_errors);
            value["ttft_ms"] = serde_json::json!(s.mean_ttfb_ms());
            value["tpot_p50_ms"] = serde_json::json!(tpot.map(|(p50, _)| p50));
            value["tpot_p95_ms"] = serde_json::json!(tpot.map(|(_, p95)| p95));
            value
        })
        .collect();
    let mut doc = serde_json::json!({
        "tool": "llmrace",
        "version": env!("CARGO_PKG_VERSION"),
        "region": opts.region,
        "prompt": prompt,
        "pricing_as_of": crate::cost::PRICING_AS_OF,
        "workload": workload_ids,
        "prompt_sha256": prompt_sha256,
        "request_sha256": request_sha.as_ref(),
        "runs": runs,
        "max_tokens": max_tokens,
        "verdict": verdict_line(summaries),
        "significance": top_two_significance(summaries).map(
            |(a, b, delta_ms, p, significant)| {
                serde_json::json!({
                    "a": a,
                    "b": b,
                    "delta_ms": delta_ms,
                    "p_value": p,
                    "significant": significant,
                })
            },
        ),
        "providers": providers,
    });
    if let Some(map) = doc.as_object_mut() {
        if let Some(sampling) = opts.sampling {
            apply_sampling(map, sampling);
        }
        if let Some((config, variants)) = opts.experiment {
            apply_experiment(map, config, variants);
        }
        if let Some(regression) = opts.regression {
            apply_regression(map, regression);
        }
        if let Some(judge_cost) = opts.judge_cost_usd.filter(|v| v.is_finite() && *v >= 0.0) {
            map.insert("judge_cost_usd".to_string(), serde_json::json!(judge_cost));
        }
        if let Some(breaches) = opts.slo_breaches {
            map.insert("slo_breaches".to_string(), serde_json::json!(breaches));
        }
    }
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

fn run_json(run: &crate::bench::RunMetrics) -> serde_json::Value {
    let mut value = serde_json::to_value(run).unwrap_or_else(|_| serde_json::json!({}));
    value["tokens_per_sec"] = serde_json::json!(run.tokens_per_sec());
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::{BenchConfig, RequestAttempt, RequestOutcome, RunMetrics};
    use crate::provider::{JsonOutput, Sampling};

    #[test]
    fn json_and_markdown_surface_request_ttfb_and_server_total_ms() {
        let lane = LaneSummary {
            name: "bedrock".into(),
            model: "claude".into(),
            concurrency: 2,
            runs: vec![RunMetrics {
                requests: vec![
                    RequestOutcome {
                        elapsed_ms: 200.0,
                        attempts: vec![RequestAttempt::Success(RunMetrics {
                            total_ms: 200.0,
                            ttfb_ms: 30.0,
                            tokens: 10,
                            server_total_ms: Some(180.0),
                            ..RunMetrics::default()
                        })],
                    },
                    RequestOutcome {
                        elapsed_ms: 350.0,
                        attempts: vec![RequestAttempt::Success(RunMetrics {
                            total_ms: 350.0,
                            ttfb_ms: 130.0,
                            tokens: 10,
                            server_total_ms: Some(320.0),
                            ..RunMetrics::default()
                        })],
                    },
                ],
                total_ms: 350.0,
                ttfb_ms: 30.0,
                tokens: 20,
                server_total_ms: Some(250.0),
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };

        let raw = json_report(std::slice::from_ref(&lane), "hi", 1, 32);
        let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        let p = &doc["providers"][0];
        assert_eq!(p["request_ttfb_p50_ms"].as_f64(), Some(80.0));
        assert_eq!(p["request_ttfb_p95_ms"].as_f64(), Some(125.0));
        assert_eq!(p["server_total_ms"].as_f64(), Some(250.0));
        assert_eq!(p["runs"][0]["server_total_ms"].as_f64(), Some(250.0));

        let md = super::super::markdown(&[lane], "hi", 1, 32);
        assert!(
            md.contains("Per-request TTFT under concurrency: bedrock (p50 80 ms, p95 125 ms)."),
            "{md}"
        );
    }

    #[test]
    fn render_json_report_matches_legacy_insert_chain_byte_for_byte() {
        let lane = LaneSummary {
            name: "mock".into(),
            model: "mock-v1".into(),
            concurrency: 1,
            runs: vec![RunMetrics {
                total_ms: 120.0,
                ttfb_ms: 25.0,
                tokens: 30,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let sampling = Sampling {
            temperature: Some(0.0),
            top_p: Some(1.0),
            seed: Some(42),
            system: Some("Be brief.".into()),
            json_output: Some(JsonOutput::Object),
            ..Sampling::default()
        };
        let bench = BenchConfig {
            prompt: "hi".into(),
            runs: 1,
            warmup: 0,
            max_tokens: 64,
            sampling: sampling.clone(),
            ..BenchConfig::default()
        };
        let sent = SentPrompts {
            prompt: &bench.prompt,
            workload: &bench.workload,
            warmup: bench.warmup,
        };
        use crate::report::request_sha256;
        let req = request_sha256(&bench.prompt, &bench.workload, &bench.sampling, 64, None);
        let variants_owned = vec![
            ("short".to_string(), "Reply briefly.".to_string()),
            ("json".to_string(), "Reply in JSON.".to_string()),
        ];
        let variants_borrowed: Vec<(&str, &str)> = variants_owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let verdict = serde_json::json!({
            "ok": true,
            "status": "pass",
            "threshold_pct": 15.0,
        });

        let legacy = insert_regression_json(
            &insert_experiment_json(
                &insert_sampling_json(
                    &json_report_cited(
                        std::slice::from_ref(&lane),
                        "hi",
                        1,
                        64,
                        Some("us-east-1"),
                        &sent,
                        &req,
                    ),
                    &sampling,
                ),
                &bench,
                &variants_owned,
            ),
            &verdict,
        );

        let single_pass = render_json_report(
            std::slice::from_ref(&lane),
            "hi",
            1,
            64,
            &JsonReportOptions {
                region: Some("us-east-1"),
                sent: Some(sent),
                request_sha256: Some(&req),
                sampling: Some(&sampling),
                experiment: Some((&bench, &variants_borrowed)),
                regression: Some(&verdict),
                judge_cost_usd: None,
                slo_breaches: None,
            },
        );

        assert_eq!(single_pass, legacy);
    }

    #[test]
    fn render_json_report_omits_unset_optional_sections() {
        let lane = LaneSummary {
            name: "mock".into(),
            model: "mock-v1".into(),
            concurrency: 1,
            runs: vec![RunMetrics {
                total_ms: 100.0,
                ttfb_ms: 20.0,
                tokens: 15,
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let unset = Sampling::default();
        let raw = render_json_report(
            &[lane],
            "hi",
            1,
            32,
            &JsonReportOptions {
                sampling: Some(&unset),
                ..JsonReportOptions::default()
            },
        );
        let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        let obj = doc.as_object().expect("json object");
        assert!(!obj.contains_key("sampling"), "must not emit null sampling");
        assert!(
            !obj.contains_key("regression"),
            "must not emit null regression"
        );
        assert!(
            !obj.contains_key("experiment"),
            "must not emit null experiment"
        );
        assert!(
            !obj.contains_key("experiment_sha256"),
            "must not emit experiment_sha256 without experiment"
        );
        assert!(
            !obj.contains_key("measurement_version"),
            "must not emit measurement_version without experiment"
        );
        assert!(
            !obj.contains_key("slo_breaches"),
            "must not emit slo_breaches when None"
        );
    }

    #[test]
    fn sampling_json_stamps_reasoning_effort_and_thinking_budget() {
        use crate::provider::ReasoningEffort;

        let off = Sampling {
            reasoning_effort: Some(ReasoningEffort::Off),
            ..Sampling::default()
        };
        let off_val = sampling_json(&off).expect("Some(Off) emits sampling object");
        assert_eq!(off_val["reasoning_effort"], "off");
        assert!(off_val.get("thinking_budget").is_none(), "{off_val}");

        let zero = Sampling {
            thinking_budget: Some(0),
            ..Sampling::default()
        };
        let zero_val = sampling_json(&zero).expect("Some(0) emits sampling object");
        assert_eq!(zero_val["thinking_budget"], 0);
        assert!(zero_val.get("reasoning_effort").is_none(), "{zero_val}");

        let both = Sampling {
            reasoning_effort: Some(ReasoningEffort::High),
            thinking_budget: Some(4096),
            ..Sampling::default()
        };
        let both_val = sampling_json(&both).expect("both set");
        assert_eq!(both_val["reasoning_effort"], "high");
        assert_eq!(both_val["thinking_budget"], 4096);
    }

    #[test]
    fn json_report_and_sampling_surface_prompt_cache_telemetry() {
        use crate::provider::PromptCache;

        let sampling_5m = Sampling {
            prompt_cache: Some(PromptCache::Ephemeral5m),
            ..Sampling::default()
        };
        let val_5m = sampling_json(&sampling_5m).expect("5m sampling");
        assert_eq!(val_5m["prompt_cache"], "5m");

        let sampling_1h = Sampling {
            prompt_cache: Some(PromptCache::Ephemeral1h),
            ..Sampling::default()
        };
        let val_1h = sampling_json(&sampling_1h).expect("1h sampling");
        assert_eq!(val_1h["prompt_cache"], "1h");

        let lane = LaneSummary {
            name: "anthropic".into(),
            model: "claude-sonnet-4-5".into(),
            concurrency: 1,
            runs: vec![
                RunMetrics {
                    total_ms: 400.0,
                    ttfb_ms: 300.0,
                    tokens: 50,
                    prompt_tokens: 10_000,
                    cache_read_tokens: 0,
                    cache_write_tokens: 8_000,
                    ..RunMetrics::default()
                },
                RunMetrics {
                    total_ms: 200.0,
                    ttfb_ms: 100.0,
                    tokens: 50,
                    prompt_tokens: 10_000,
                    cache_read_tokens: 8_000,
                    cache_write_tokens: 0,
                    ..RunMetrics::default()
                },
            ],
            ..LaneSummary::default()
        };
        let raw = render_json_report(
            &[lane],
            "hi",
            2,
            64,
            &JsonReportOptions {
                sampling: Some(&sampling_1h),
                ..JsonReportOptions::default()
            },
        );
        let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(doc["sampling"]["prompt_cache"], "1h");
        let p = &doc["providers"][0];
        assert_eq!(p["cache_hit_rate"].as_f64(), Some(0.4));
        assert_eq!(p["cold_ttfb_ms"].as_f64(), Some(300.0));
        assert_eq!(p["warm_ttfb_ms"].as_f64(), Some(100.0));
        let savings = p["cache_savings_usd"].as_f64().expect("savings");
        assert!(
            savings > 0.0,
            "expected net positive savings, got {savings}"
        );
    }

    #[test]
    fn json_report_emits_request_tail_latency_and_achieved_rps_and_open_loop_manifest() {
        use crate::bench::ArrivalMode;

        let lane = LaneSummary {
            name: "mock".into(),
            model: "mock-1".into(),
            concurrency: 1,
            measured_wall_ms: Some(2000.0),
            runs: vec![
                RunMetrics {
                    total_ms: 100.0,
                    ttfb_ms: 20.0,
                    tokens: 20,
                    itl_gaps_ms: vec![5.0, 15.0],
                    ..RunMetrics::default()
                },
                RunMetrics {
                    total_ms: 300.0,
                    ttfb_ms: 60.0,
                    tokens: 20,
                    itl_gaps_ms: vec![50.0],
                    ..RunMetrics::default()
                },
            ],
            ..LaneSummary::default()
        };
        let cfg = BenchConfig {
            prompt: "hi".into(),
            runs: 2,
            warmup: 0,
            max_tokens: 32,
            arrival_mode: ArrivalMode::PoissonRps(5.0),
            max_in_flight: Some(16),
            ..BenchConfig::default()
        };
        let raw = render_json_report(
            &[lane],
            "hi",
            2,
            32,
            &JsonReportOptions {
                experiment: Some((&cfg, &[])),
                ..JsonReportOptions::default()
            },
        );
        let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(doc["experiment"]["arrival_mode"], "poisson");
        assert_eq!(doc["experiment"]["target_rps"], 5.0);
        assert_eq!(doc["experiment"]["max_in_flight"], 16);

        let p = &doc["providers"][0];
        assert_eq!(p["achieved_rps"].as_f64(), Some(1.0));
        assert_eq!(p["request_total_p50_ms"].as_f64(), Some(200.0));
        assert!(p["request_total_p95_ms"]
            .as_f64()
            .is_some_and(|v| v > 280.0));
        assert!(p["request_total_p99_ms"]
            .as_f64()
            .is_some_and(|v| v > 295.0));
        assert!(p["request_ttfb_p99_ms"].as_f64().is_some_and(|v| v > 59.0));
        assert!(p["itl_p99_ms"].as_f64().is_some_and(|v| v > 49.0));

        // Schema document itself must parse as valid JSON.
        let schema: serde_json::Value =
            serde_json::from_str(&crate::schema::race_report_schema()).expect("valid schema json");
        assert!(schema["properties"]["experiment"]["properties"]
            .get("arrival_mode")
            .is_some());
        assert!(schema["properties"]["providers"]["items"]["properties"]
            .get("achieved_rps")
            .is_some());
    }

    #[test]
    fn json_report_surfaces_cost_per_pass_tool_selection_and_judge_fields() {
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
        let lane = LaneSummary {
            name: "p".into(),
            model: "m".into(),
            concurrency: 1,
            price_book: Some(book),
            judge_errors: 1,
            runs: vec![RunMetrics {
                total_ms: 100.0,
                ttfb_ms: 20.0,
                tokens: 500,
                prompt_tokens: 1_000,
                tool_name: Some("get_weather".into()),
                tool_selected_ok: Some(true),
                task_ok: Some(true),
                judge_pass: Some(true),
                judge_score: Some(0.95),
                judge_reason: Some("Accurate".into()),
                response_text: Some("SECRET_INTERNAL_RESPONSE_NEVER_SERIALIZED".into()),
                ..RunMetrics::default()
            }],
            ..LaneSummary::default()
        };
        let raw = render_json_report(
            &[lane],
            "hi",
            1,
            64,
            &JsonReportOptions {
                judge_cost_usd: Some(0.0012),
                ..JsonReportOptions::default()
            },
        );
        assert!(
            !raw.contains("SECRET_INTERNAL_RESPONSE_NEVER_SERIALIZED"),
            "response_text must never serialize to JSON"
        );
        let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(doc["judge_cost_usd"].as_f64(), Some(0.0012));
        let p = &doc["providers"][0];
        assert!((p["cost_per_pass_usd"].as_f64().expect("cpp") - 0.002).abs() < 1e-12);
        assert_eq!(p["tool_selection_rate"].as_f64(), Some(1.0));
        assert_eq!(p["judge_score"].as_f64(), Some(0.95));
        assert_eq!(p["judge_pass_rate"].as_f64(), Some(1.0));
        assert_eq!(p["judge_errors"].as_u64(), Some(1));
        assert_eq!(p["runs"][0]["tool_name"], "get_weather");
        assert_eq!(p["runs"][0]["tool_selected_ok"], true);
        assert_eq!(p["runs"][0]["judge_pass"], true);
        assert_eq!(p["runs"][0]["judge_score"], 0.95);
        assert_eq!(p["runs"][0]["judge_reason"], "Accurate");

        // Omitting judge_cost_usd omits the key entirely
        let no_judge_cost = render_json_report(&[], "hi", 1, 64, &JsonReportOptions::default());
        let doc2: serde_json::Value = serde_json::from_str(&no_judge_cost).expect("valid json");
        assert!(doc2.get("judge_cost_usd").is_none());
    }

    #[test]
    fn json_report_surfaces_slo_breaches_and_schema_defines_it() {
        let passed_raw = render_json_report(
            &[],
            "hi",
            1,
            32,
            &JsonReportOptions {
                slo_breaches: Some(&[]),
                ..JsonReportOptions::default()
            },
        );
        let passed_doc: serde_json::Value = serde_json::from_str(&passed_raw).expect("valid json");
        assert_eq!(passed_doc["slo_breaches"], serde_json::json!([]));

        let breach = crate::gates::SloBreach {
            name: "openai".into(),
            model: "gpt-4o-mini".into(),
            metric: "max_ttfb_p95_ms".into(),
            observed: Some(610.0),
            threshold: 500.0,
            detail: "610.0 ms exceeds max 500.0 ms".into(),
        };
        let failed_raw = render_json_report(
            &[],
            "hi",
            1,
            32,
            &JsonReportOptions {
                slo_breaches: Some(std::slice::from_ref(&breach)),
                ..JsonReportOptions::default()
            },
        );
        let failed_doc: serde_json::Value = serde_json::from_str(&failed_raw).expect("valid json");
        assert_eq!(failed_doc["slo_breaches"][0]["name"], "openai");
        assert_eq!(failed_doc["slo_breaches"][0]["model"], "gpt-4o-mini");
        assert_eq!(failed_doc["slo_breaches"][0]["metric"], "max_ttfb_p95_ms");
        assert_eq!(failed_doc["slo_breaches"][0]["observed"], 610.0);
        assert_eq!(failed_doc["slo_breaches"][0]["threshold"], 500.0);
        assert_eq!(
            failed_doc["slo_breaches"][0]["detail"],
            "610.0 ms exceeds max 500.0 ms"
        );

        let schema: serde_json::Value =
            serde_json::from_str(&crate::schema::race_report_schema()).expect("valid schema json");
        let item = &schema["properties"]["slo_breaches"]["items"];
        assert_eq!(item["additionalProperties"], false);
        assert!(item["properties"].get("observed").is_some());
        assert!(item["properties"].get("threshold").is_some());
    }
}
