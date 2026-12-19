//! Provider recommendation from accumulated race history.
//!
//! `llmrace --recommend` analyzes recorded races and answers the question
//! every benchmark eventually leads to: *which provider should I use?*
//! It ranks providers on four axes (speed, throughput, stability, cost)
//! and produces a plain-language recommendation.

use crate::history::HistoryRecord;
use crate::stats::Sample;

/// One provider's accumulated profile across recorded races.
#[derive(Debug, Clone)]
pub struct ProviderProfile {
    /// Estimated monthly cost at the given daily request volume, USD.
    pub monthly_cost_usd: Option<f64>,
    /// Value for money: median tokens per second divided by cost per run in USD
    /// (`tok/s per $/run`). Higher = more output per unit cost.
    pub value_for_money: Option<f64>,
    /// Provider id.
    pub name: String,
    /// Most recent model used.
    pub current_model: String,
    /// Number of recorded races.
    pub races: usize,
    /// Median mean-latency across races, ms.
    pub median_latency_ms: f64,
    /// Median TTFB across races, ms.
    pub median_ttfb_ms: f64,
    /// Median throughput across races, tokens/s.
    pub median_tokens_per_sec: f64,
    /// Coefficient of variation of latency (stddev/mean): lower = more stable.
    pub latency_cv: f64,
    /// Estimated cost per run in USD, when pricing is known.
    pub cost_per_run_usd: Option<f64>,
    /// Median goodput across races that recorded it. `None` on history
    /// written before failed rounds were kept; ranking then uses tokens/s.
    pub median_goodput: Option<f64>,
    /// Median failure rate across races that recorded it.
    pub median_failure_rate: Option<f64>,
    /// Median task-pass rate across races that recorded one.
    pub median_task_pass: Option<f64>,
}

impl ProviderProfile {
    /// Throughput used for ranking: goodput when history has it, otherwise
    /// raw tokens/s.
    #[must_use]
    pub fn rank_throughput(&self) -> f64 {
        self.median_goodput.unwrap_or(self.median_tokens_per_sec)
    }

    /// A one-line quality summary.
    #[must_use]
    pub fn headline(&self) -> String {
        let stability = if self.latency_cv < 0.10 {
            "very stable"
        } else if self.latency_cv < 0.25 {
            "stable"
        } else {
            "variable"
        };
        format!(
            "{} ({} races, {:.0} ms median, {:.0} tok/s, {stability})",
            self.name, self.races, self.median_latency_ms, self.median_tokens_per_sec,
        )
    }
}

/// Builds provider profiles from history records using built-in pricing.
#[must_use]
pub fn build_profiles(records: &[HistoryRecord]) -> Vec<ProviderProfile> {
    build_profiles_with_price_book(records, None)
}

/// Builds provider profiles from history records, consulting `book` (when
/// provided) before built-in pricing for older entries that lack a stored
/// `cost_per_run_usd`.
#[must_use]
pub fn build_profiles_with_price_book(
    records: &[HistoryRecord],
    book: Option<&crate::cost::PriceBook>,
) -> Vec<ProviderProfile> {
    // group by provider (using the most recent model per provider)
    let mut providers: Vec<String> = Vec::new();
    for r in records {
        if !providers.contains(&r.provider) {
            providers.push(r.provider.clone());
        }
    }

    providers
        .into_iter()
        .filter_map(|name| {
            let latest = records
                .iter()
                .filter(|r| r.provider == name)
                .max_by_key(|r| r.timestamp_unix)?;
            if latest.failure_rate == Some(1.0) {
                return None;
            }
            let races: Vec<&HistoryRecord> = records
                .iter()
                .filter(|r| {
                    r.provider == name
                        && r.model == latest.model
                        && r.variant == latest.variant
                        && r.concurrency == latest.concurrency
                        && r.request_sha256 == latest.request_sha256
                })
                .collect();
            if races.is_empty() {
                return None;
            }
            let latencies: Vec<f64> = races
                .iter()
                .filter(|r| r.failure_rate != Some(1.0))
                .map(|r| r.mean_total_ms)
                .collect();
            let ttfbs: Vec<f64> = races
                .iter()
                .filter(|r| r.failure_rate != Some(1.0))
                .map(|r| r.mean_ttfb_ms)
                .collect();
            let tps: Vec<f64> = races
                .iter()
                .filter(|r| r.failure_rate != Some(1.0))
                .map(|r| r.mean_tokens_per_sec)
                .collect();
            let goodputs: Vec<f64> = races
                .iter()
                .filter_map(|r| r.goodput_tokens_per_sec)
                .collect();
            let rates: Vec<f64> = races.iter().filter_map(|r| r.failure_rate).collect();
            let tasks: Vec<f64> = races.iter().filter_map(|r| r.task_pass_rate).collect();
            let recorded_costs: Vec<f64> =
                races.iter().filter_map(|r| r.cost_per_run_usd).collect();
            let sample = Sample::from_values(latencies.clone());
            let estimated = (!tps.is_empty() && !latencies.is_empty())
                .then(|| crate::cost::validated_token_rates_for(book, &name, &latest.model))
                .flatten()
                .map(|rates| {
                    let avg_tokens = tps.iter().sum::<f64>() / tps.len() as f64
                        * (latencies.iter().sum::<f64>() / latencies.len() as f64 / 1000.0);
                    avg_tokens * rates.output / 1_000_000.0
                })
                .filter(|v| v.is_finite() && *v >= 0.0);
            // A recorded bill beats the token estimate. History written
            // before cost was stored still uses the estimate.
            let cost = if recorded_costs.is_empty() {
                estimated
            } else {
                Some(Sample::from_values(recorded_costs).median())
            };
            let monthly_cost = cost.map(|per_run| per_run * 1000.0 * 30.0);
            let median_tps = Sample::from_values(tps.clone()).median();
            let vfm = cost.map(|per_run| {
                if per_run > 0.0 && per_run.is_finite() {
                    median_tps / per_run
                } else {
                    0.0
                }
            });
            Some(ProviderProfile {
                monthly_cost_usd: monthly_cost,
                value_for_money: vfm,
                name,
                current_model: latest.model.clone(),
                races: races.len(),
                median_latency_ms: sample.median(),
                median_ttfb_ms: Sample::from_values(ttfbs).median(),
                median_tokens_per_sec: Sample::from_values(tps).median(),
                latency_cv: if sample.mean() > 0.0 {
                    sample.stddev() / sample.mean()
                } else {
                    0.0
                },
                cost_per_run_usd: cost,
                median_goodput: (!goodputs.is_empty())
                    .then(|| Sample::from_values(goodputs).median()),
                median_failure_rate: (!rates.is_empty())
                    .then(|| Sample::from_values(rates).median()),
                median_task_pass: (!tasks.is_empty()).then(|| Sample::from_values(tasks).median()),
            })
        })
        .collect()
}

/// Renders the recommendation report.
#[must_use]
pub fn render_recommendation(profiles: &[ProviderProfile]) -> String {
    if profiles.is_empty() {
        return "no recorded history — run `llmrace ... --record` to start recording".into();
    }

    let mut out = String::from("🧭 llmrace provider recommendation\n\n");

    // best on each axis
    if let Some(fastest) = profiles
        .iter()
        .min_by(|a, b| a.median_latency_ms.total_cmp(&b.median_latency_ms))
    {
        out.push_str(&format!(
            "  ⚡ Fastest:  {} — {:.0} ms median latency ({})\n",
            fastest.name, fastest.median_latency_ms, fastest.current_model
        ));
    }
    if let Some(throughput) = profiles
        .iter()
        .max_by(|a, b| a.rank_throughput().total_cmp(&b.rank_throughput()))
    {
        let label = if throughput.median_goodput.is_some() {
            "goodput"
        } else {
            "tokens/s"
        };
        out.push_str(&format!(
            "  🚀 Highest throughput:  {} — {:.0} {label} ({})\n",
            throughput.name,
            throughput.rank_throughput(),
            throughput.current_model
        ));
    }
    if let (Some(raw), Some(good)) = (
        profiles
            .iter()
            .max_by(|a, b| a.median_tokens_per_sec.total_cmp(&b.median_tokens_per_sec)),
        profiles
            .iter()
            .max_by(|a, b| a.rank_throughput().total_cmp(&b.rank_throughput())),
    ) {
        if raw.name != good.name {
            if let Some(rate) = raw.median_failure_rate {
                out.push_str(&format!(
                    "  {} leads on tokens/s ({:.0}) but loses on goodput because its failure rate is {:.0}%.\n",
                    raw.name,
                    raw.median_tokens_per_sec,
                    rate * 100.0
                ));
            }
        }
    }
    if let (Some(fast), Some(careful)) = (
        profiles
            .iter()
            .max_by(|a, b| a.rank_throughput().total_cmp(&b.rank_throughput())),
        profiles.iter().max_by(|a, b| {
            a.median_task_pass
                .unwrap_or(0.0)
                .total_cmp(&b.median_task_pass.unwrap_or(0.0))
        }),
    ) {
        if fast.name != careful.name {
            if let (Some(rate), Some(best)) = (fast.median_task_pass, careful.median_task_pass) {
                if best > rate {
                    out.push_str(&format!(
                        "  {} leads on goodput ({:.0}) but loses on task success because its pass rate is {:.0}%.\n",
                        fast.name,
                        fast.rank_throughput(),
                        rate * 100.0
                    ));
                }
            }
        }
    }
    if let Some(stable) = profiles
        .iter()
        .filter(|p| p.races >= 3)
        .min_by(|a, b| a.latency_cv.total_cmp(&b.latency_cv))
    {
        out.push_str(&format!(
            "  🎯 Most stable:  {} — {:.1}% latency variance across {} races\n",
            stable.name,
            stable.latency_cv * 100.0,
            stable.races
        ));
    }
    if let Some(cheapest) = profiles
        .iter()
        .filter_map(|p| p.cost_per_run_usd.map(|c| (p, c)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
    {
        out.push_str(&format!(
            "  💰 Cheapest:  {} — ~${:.5}/run\n",
            cheapest.0.name, cheapest.1
        ));
    }

    out.push_str("\nProvider profiles:\n");
    let mut sorted = profiles.to_vec();
    sorted.sort_by(|a, b| a.median_latency_ms.total_cmp(&b.median_latency_ms));
    for p in &sorted {
        out.push_str(&format!("  {}\n", p.headline()));
        if let Some(vfm) = p.value_for_money {
            out.push_str(&format!("    value: {vfm:.0} tok/s per $/run\n"));
        }
        if let Some(cost) = p.cost_per_run_usd {
            out.push_str(&format!("    cost: ~${cost:.5}/run"));
            if let Some(monthly) = p.monthly_cost_usd {
                out.push_str(&format!(" (\u{2248}${monthly:.0}/mo at 1k req/day)"));
            }
            out.push('\n');
        }
    }

    // overall recommendation: goodput, with latency called out separately
    let mut by_goodput = profiles.to_vec();
    by_goodput.sort_by(|a, b| b.rank_throughput().total_cmp(&a.rank_throughput()));
    if let Some(best) = sorted.first() {
        out.push_str(&format!(
            "\n▸ For latency-sensitive workloads: use {}.\n",
            best.name
        ));
    }
    if let Some(best) = by_goodput.first() {
        out.push_str(&format!(
            "▸ For throughput: use {} ({:.0} goodput).\n",
            best.name,
            best.rank_throughput()
        ));
    }

    // note unpriced providers
    let unpriced: Vec<&ProviderProfile> = profiles
        .iter()
        .filter(|p| p.cost_per_run_usd.is_none())
        .collect();
    if !unpriced.is_empty() {
        out.push_str("\n  ℹ No pricing data for: ");
        for (i, p) in unpriced.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!("{} ({})", p.name, p.current_model));
        }
        out.push_str(
            "\n    pass `--price provider/model=in:out`, `--price-file`, or `[pricing]` in llmrace.toml to add cost data\n",
        );
    }

    out.push_str(
        "\n> Based on recorded history; run `llmrace --record` to add more data points.\n",
    );
    out
}

fn yaml_quote(raw: &str) -> String {
    let cleaned = crate::util::sanitize_control_chars(raw);
    serde_json::to_string(cleaned.trim()).unwrap_or_else(|_| "\"\"".to_string())
}

fn litellm_model_id(provider: &str, model: &str) -> (String, Option<String>) {
    let model = model.trim();
    let spec = crate::provider::ProviderSpec::find(provider);
    let prefix = match provider {
        "openai" | "openai-responses" => Some("openai"),
        "anthropic" => Some("anthropic"),
        "gemini" => Some("gemini"),
        "groq" => Some("groq"),
        "openrouter" => Some("openrouter"),
        "deepseek" => Some("deepseek"),
        "mistral" => Some("mistral"),
        "cohere" => Some("cohere_chat"),
        "xai" => Some("xai"),
        "perplexity" => Some("perplexity"),
        "together" => Some("together_ai"),
        "fireworks" => Some("fireworks_ai"),
        "cerebras" => Some("cerebras"),
        "sambanova" => Some("sambanova"),
        "deepinfra" => Some("deepinfra"),
        "bedrock" => Some("bedrock"),
        "vertex" => Some("vertex_ai"),
        "ollama" | "ollama-native" => Some("ollama"),
        _ => None,
    };

    if let Some(p) = prefix {
        let already_prefixed = model
            .split_once('/')
            .is_some_and(|(head, _)| head.eq_ignore_ascii_case(p));
        let full = if already_prefixed {
            model.to_string()
        } else {
            format!("{p}/{model}")
        };
        let api_base = matches!(provider, "ollama" | "ollama-native")
            .then_some("http://localhost:11434".to_string());
        return (full, api_base);
    }

    let api_base = spec.and_then(|s| {
        let ep = s.endpoint.trim();
        if ep.is_empty() {
            return None;
        }
        let stripped = ep
            .strip_suffix("/chat/completions")
            .or_else(|| ep.strip_suffix("/responses"))
            .unwrap_or(ep);
        Some(stripped.to_string())
    });
    let full = if model.starts_with("openai/") {
        model.to_string()
    } else {
        format!("openai/{model}")
    };
    (full, api_base)
}

/// Renders a production-ready LiteLLM proxy router YAML config from recorded
/// [`ProviderProfile`] history.
///
/// Profiles are ranked by task pass rate (highest first), reliability (lowest
/// failure rate), goodput (highest first), and median latency (lowest first).
/// Credentials are referenced strictly via `os.environ/<ENV_VAR>` — raw API
/// keys are never read or emitted.
#[must_use]
pub fn render_litellm_config(profiles: &[ProviderProfile]) -> String {
    if profiles.is_empty() {
        return "# no recorded history — run `llmrace ... --record` to build a LiteLLM router config\n"
            .into();
    }

    let mut ranked = profiles.to_vec();
    ranked.sort_by(|a, b| {
        b.median_task_pass
            .unwrap_or(1.0)
            .total_cmp(&a.median_task_pass.unwrap_or(1.0))
            .then_with(|| {
                a.median_failure_rate
                    .unwrap_or(0.0)
                    .total_cmp(&b.median_failure_rate.unwrap_or(0.0))
            })
            .then_with(|| b.rank_throughput().total_cmp(&a.rank_throughput()))
            .then_with(|| a.median_latency_ms.total_cmp(&b.median_latency_ms))
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut out = String::from(
        "# Generated by llmrace --recommend --export litellm\n\
         # Ranked from recorded race history (task pass rate -> reliability -> goodput -> latency).\n\
         # Never stores raw secrets: API keys reference os.environ/<VAR>.\n\n\
         model_list:\n",
    );

    let mut alias_names: Vec<String> = Vec::with_capacity(ranked.len());
    for (idx, p) in ranked.iter().enumerate() {
        let alias = if idx == 0 {
            "llmrace-primary".to_string()
        } else {
            format!("llmrace-fallback-{idx}")
        };
        alias_names.push(alias.clone());

        let (litellm_model, api_base) = litellm_model_id(&p.name, &p.current_model);
        let api_key_env = crate::provider::ProviderSpec::find(&p.name)
            .and_then(|s| s.api_key_env.map(|e| e.to_string()));

        out.push_str(&format!(
            "  # #{}: {} ({} races, {:.0} ms median, {:.1} goodput",
            idx + 1,
            crate::util::sanitize_control_chars(&p.name),
            p.races,
            p.median_latency_ms,
            p.rank_throughput(),
        ));
        if let Some(pass) = p.median_task_pass {
            out.push_str(&format!(", {:.0}% pass", pass * 100.0));
        }
        out.push_str(")\n");
        out.push_str(&format!("  - model_name: {}\n", yaml_quote(&alias)));
        out.push_str("    litellm_params:\n");
        out.push_str(&format!("      model: {}\n", yaml_quote(&litellm_model)));
        if let Some(env_var) = api_key_env {
            let env_ref = format!("os.environ/{env_var}");
            out.push_str(&format!("      api_key: {}\n", yaml_quote(&env_ref)));
        }
        if let Some(base) = api_base {
            out.push_str(&format!("      api_base: {}\n", yaml_quote(&base)));
        }
    }

    out.push_str("\nrouter_settings:\n");
    out.push_str("  routing_strategy: \"latency-based-routing\"\n");
    out.push_str("  num_retries: 2\n");
    if alias_names.len() > 1 {
        out.push_str("  fallbacks:\n");
        out.push_str(&format!("    - {}:\n", yaml_quote(&alias_names[0])));
        for fb in &alias_names[1..] {
            out.push_str(&format!("        - {}\n", yaml_quote(fb)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::{LaneSummary, RunMetrics};

    #[test]
    fn tps_excludes_total_failure_records_and_vfm_matches_unit() {
        let mut ok = crate::history::record_from_summary(
            &LaneSummary {
                name: "a".into(),
                model: "m".into(),
                concurrency: 1,
                runs: vec![RunMetrics {
                    total_ms: 1100.0,
                    ttfb_ms: 100.0,
                    tokens: 100,
                    ..RunMetrics::default()
                }],
                ..LaneSummary::default()
            },
            10,
        );
        ok.timestamp_unix = 200;
        ok.cost_per_run_usd = Some(0.01);
        ok.failure_rate = Some(0.0);

        let mut failed = ok.clone();
        failed.timestamp_unix = 100;
        failed.mean_tokens_per_sec = 0.0;
        failed.failure_rate = Some(1.0);

        let profiles = build_profiles(&[ok, failed]);
        assert_eq!(profiles.len(), 1);
        assert!((profiles[0].median_tokens_per_sec - 100.0).abs() < 1e-6);
        assert!((profiles[0].value_for_money.expect("vfm") - 10_000.0).abs() < 1e-6);

        let rendered = render_recommendation(&profiles);
        assert!(rendered.contains("10000 tok/s per $/run"), "{rendered}");
    }

    #[test]
    fn litellm_export_ranks_by_pass_rate_then_goodput_and_uses_env_refs() {
        let fast_broken = ProviderProfile {
            name: "groq".into(),
            current_model: "llama-3.3-70b-versatile".into(),
            races: 5,
            median_latency_ms: 200.0,
            median_ttfb_ms: 50.0,
            median_tokens_per_sec: 400.0,
            latency_cv: 0.05,
            cost_per_run_usd: Some(0.0001),
            median_goodput: Some(400.0),
            median_failure_rate: Some(0.0),
            median_task_pass: Some(0.5),
            monthly_cost_usd: None,
            value_for_money: None,
        };
        let accurate = ProviderProfile {
            name: "openai".into(),
            current_model: "gpt-4o-mini".into(),
            races: 5,
            median_latency_ms: 450.0,
            median_ttfb_ms: 120.0,
            median_tokens_per_sec: 90.0,
            latency_cv: 0.08,
            cost_per_run_usd: Some(0.0002),
            median_goodput: Some(90.0),
            median_failure_rate: Some(0.0),
            median_task_pass: Some(1.0),
            monthly_cost_usd: None,
            value_for_money: None,
        };
        let local_mlx = ProviderProfile {
            name: "mlx".into(),
            current_model: "mlx-community/Llama-3.2-3B\ninjected: true".into(),
            races: 2,
            median_latency_ms: 600.0,
            median_ttfb_ms: 100.0,
            median_tokens_per_sec: 70.0,
            latency_cv: 0.04,
            cost_per_run_usd: None,
            median_goodput: Some(70.0),
            median_failure_rate: Some(0.0),
            median_task_pass: Some(1.0),
            monthly_cost_usd: None,
            value_for_money: None,
        };

        let yaml = render_litellm_config(&[fast_broken, accurate, local_mlx]);
        let primary_pos = yaml.find("openai/gpt-4o-mini").expect("openai present");
        let mlx_pos = yaml
            .find("openai/mlx-community/Llama-3.2-3B")
            .expect("mlx present");
        let groq_pos = yaml
            .find("groq/llama-3.3-70b-versatile")
            .expect("groq present");
        assert!(primary_pos < mlx_pos && mlx_pos < groq_pos, "{yaml}");
        assert!(
            yaml.contains("api_key: \"os.environ/OPENAI_API_KEY\""),
            "{yaml}"
        );
        assert!(
            yaml.contains("api_key: \"os.environ/GROQ_API_KEY\""),
            "{yaml}"
        );
        assert!(
            yaml.contains("api_base: \"http://localhost:8080/v1\""),
            "{yaml}"
        );
        assert!(
            yaml.contains("fallbacks:\n    - \"llmrace-primary\":"),
            "{yaml}"
        );
        // Newline injection inside model name must be neutralized, never breaking out to a YAML key.
        assert!(!yaml.contains("\ninjected: true"), "{yaml}");

        let empty = render_litellm_config(&[]);
        assert!(empty.contains("no recorded history"), "{empty}");
    }

    #[test]
    fn build_profiles_with_price_book_prices_legacy_records_without_stored_cost() {
        let mut legacy = crate::history::record_from_summary(
            &LaneSummary {
                name: "vllm".into(),
                model: "qwen3-32b".into(),
                concurrency: 1,
                runs: vec![RunMetrics {
                    total_ms: 1000.0,
                    ttfb_ms: 100.0,
                    tokens: 100,
                    ..RunMetrics::default()
                }],
                ..LaneSummary::default()
            },
            10,
        );
        legacy.cost_per_run_usd = None;
        legacy.failure_rate = Some(0.0);
        assert!(build_profiles(&[legacy.clone()])[0]
            .cost_per_run_usd
            .is_none());

        let mut book = crate::cost::PriceBook::new();
        book.insert(
            "vllm/qwen3-32b",
            crate::cost::TokenRates {
                input: 1.0,
                output: 10.0,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        let priced = build_profiles_with_price_book(&[legacy], Some(&book));
        let est = priced[0]
            .cost_per_run_usd
            .expect("scoped PriceBook must price legacy record");
        assert!(est > 0.0 && est.is_finite(), "got {est}");
    }
}
