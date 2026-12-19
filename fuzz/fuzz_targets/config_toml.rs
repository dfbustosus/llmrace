#![no_main]

use libfuzzer_sys::fuzz_target;
use llmrace::bench::{ArrivalMode, BenchConfig};
use llmrace::provider::{PromptCache, ProviderSpec, ReasoningEffort, Sampling};

const MAX_INPUT_BYTES: usize = 16 * 1024;

fn assert_redacted_debug(spec: &ProviderSpec) {
    assert!(spec.opt_in);
    let dbg = format!("{spec:?}");
    let mut scrubbed = spec.clone();
    for (_, val) in &mut scrubbed.headers {
        val.clear();
    }
    let scrubbed_dbg = format!("{scrubbed:?}");
    assert_eq!(dbg, scrubbed_dbg);

    if !spec.headers.is_empty() {
        assert!(dbg.contains("[REDACTED]"));
        for (_, val) in &spec.headers {
            if val.len() >= 16
                && !spec.id.contains(val.as_str())
                && !spec.display_name.contains(val.as_str())
                && !spec.endpoint.contains(val.as_str())
                && !spec.default_model.contains(val.as_str())
                && !spec
                    .api_key_env
                    .as_deref()
                    .is_some_and(|env| env.contains(val.as_str()))
                && !spec.headers.iter().any(|(k, _)| k.contains(val.as_str()))
                && !spec
                    .header_envs
                    .iter()
                    .any(|(k, e)| k.contains(val.as_str()) || e.contains(val.as_str()))
                && !scrubbed_dbg.contains(val.as_str())
            {
                assert!(!dbg.contains(val.as_str()));
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_INPUT_BYTES {
        return;
    }
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };

    if let Ok(cfg) = llmrace::config::Config::from_toml_str(text) {
        for profile in cfg.profiles.values() {
            let reasoning_effort = profile.reasoning_effort.as_deref().map(|raw| {
                ReasoningEffort::parse(raw).expect("validated profile reasoning_effort must parse")
            });
            assert!(profile
                .thinking_budget
                .is_none_or(|b| b <= Sampling::MAX_THINKING_BUDGET));
            if let (Some(effort), Some(budget)) = (reasoning_effort, profile.thinking_budget) {
                assert!(
                    !effort.conflicts_with_budget(budget),
                    "validated profile must not have conflicting reasoning_effort and thinking_budget"
                );
            }
            let prompt_cache = profile.prompt_cache.as_deref().map(|raw| {
                PromptCache::parse(raw).expect("validated profile prompt_cache must parse")
            });
            let sampling = Sampling {
                temperature: profile.temperature,
                top_p: profile.top_p,
                seed: profile.seed,
                system: profile.system.clone(),
                json_output: None,
                reasoning_effort,
                thinking_budget: profile.thinking_budget,
                prompt_cache,
            };
            if prompt_cache.is_some() {
                assert!(!sampling.is_unset());
            }
            let arrival_mode = if let Some(rps) = profile.rps {
                assert!(
                    rps.is_finite() && (ArrivalMode::MIN_RPS..=ArrivalMode::MAX_RPS).contains(&rps),
                    "validated profile rps must be finite and in bounds"
                );
                assert!(
                    !profile.concurrency.is_some_and(|c| c > 1),
                    "validated profile with rps must not have concurrency > 1"
                );
                assert!(
                    profile
                        .arrival
                        .as_deref()
                        .is_none_or(|a| matches!(a, "constant" | "poisson")),
                    "validated profile arrival must be constant or poisson"
                );
                assert!(
                    profile
                        .max_in_flight
                        .is_none_or(|mif| (1..=ArrivalMode::MAX_IN_FLIGHT).contains(&mif)),
                    "validated profile max_in_flight must be in 1..=MAX_IN_FLIGHT"
                );
                ArrivalMode::from_kind_and_rps(profile.arrival.as_deref(), rps)
                    .expect("validated profile arrival_mode must parse")
            } else {
                assert!(
                    profile.arrival.is_none(),
                    "validated profile without rps must not set arrival"
                );
                assert!(
                    profile.max_in_flight.is_none(),
                    "validated profile without rps must not set max_in_flight"
                );
                ArrivalMode::ClosedLoop
            };
            if let Some(rubric) = profile.rubric.as_deref() {
                llmrace::judge::validate_rubric(rubric)
                    .expect("validated profile rubric must pass validate_rubric");
            }
            if let Some(slo) = profile.slo {
                slo.validate()
                    .expect("validated profile slo must pass SloPolicy::validate");
            }
            let (judge_provider, judge_model) = if let Some(judge) = profile.judge.as_deref() {
                assert!(
                    !judge.chars().any(char::is_control),
                    "validated profile judge must not contain control characters"
                );
                let trimmed = judge.trim();
                assert!(
                    !trimmed.is_empty(),
                    "validated profile judge must not be empty"
                );
                let (prov, model) = match trimmed.split_once('=') {
                    Some((p, m)) => {
                        assert!(
                            !p.is_empty() && !m.trim().is_empty(),
                            "validated profile judge provider=model must be non-empty"
                        );
                        (p, Some(m.to_string()))
                    }
                    None => (trimmed, None),
                };
                let resolved_model = if let Some(spec) = ProviderSpec::find(prov) {
                    model.unwrap_or_else(|| spec.default_model.to_string())
                } else {
                    let custom = cfg.providers.get(prov).expect(
                        "validated profile judge provider must resolve to ProviderSpec::find or cfg.providers",
                    );
                    model
                        .unwrap_or_else(|| custom.model.clone().unwrap_or_else(|| "default".into()))
                };
                (Some(prov.to_string()), Some(resolved_model))
            } else {
                (None, None)
            };
            let _ = llmrace::report::request_sha256("fuzz", &[], &sampling, 64, None);
            let _ = sampling.clone().checked();
            let bench_cfg = BenchConfig {
                prompt: "fuzz".into(),
                concurrency: if arrival_mode.is_open_loop() {
                    1
                } else {
                    profile.concurrency.unwrap_or(1)
                },
                sampling,
                arrival_mode,
                max_in_flight: profile.max_in_flight,
                rubric: profile.rubric.clone(),
                judge_provider,
                judge_model,
                ..BenchConfig::default()
            };
            bench_cfg
                .validate_arrival()
                .expect("validated profile arrival config must pass BenchConfig::validate_arrival");
            let hash = llmrace::report::experiment_sha256(&bench_cfg, &[]);
            assert_eq!(hash.len(), 64);
        }
        for name in cfg.providers.keys() {
            let spec = cfg
                .provider_spec(name)
                .expect("validated custom provider must resolve")
                .expect("provider key from cfg.providers must exist");
            assert_redacted_debug(&spec);
        }
        let book = cfg
            .price_book()
            .expect("validated cfg.pricing must build a PriceBook");
        assert!(book.len() <= llmrace::cost::MAX_PRICE_ENTRIES);
    }

    if let Ok(book) = llmrace::cost::PriceBook::from_toml_str(text) {
        assert!(book.len() <= llmrace::cost::MAX_PRICE_ENTRIES);
    }
    if let Ok(book) = llmrace::cost::PriceBook::from_json_str(text) {
        assert!(book.len() <= llmrace::cost::MAX_PRICE_ENTRIES);
    }
    if let Ok(over) = llmrace::cost::parse_price_override(text) {
        over.rates
            .validate()
            .expect("parsed price override must pass TokenRates::validate");
    }

    let _ = llmrace::suite::parse(text);
    if let Ok(slo) = llmrace::gates::SloPolicy::parse_spec(text) {
        slo.validate()
            .expect("parsed SLO spec must pass SloPolicy::validate");
    }

    // Exercise build_custom_provider_spec URL, header, wire, and auth validation.
    let _ = llmrace::config::build_custom_provider_spec(&llmrace::config::CustomEndpointSpec {
        name: "fuzz",
        endpoint: text,
        api_key_env: None,
        model: "m",
        wire: None,
        auth: None,
        raw_headers: &[],
    });
    let header_slice = [text.to_string()];
    let _ = llmrace::config::build_custom_provider_spec(&llmrace::config::CustomEndpointSpec {
        name: "fuzz",
        endpoint: "https://example.com/v1/chat/completions",
        api_key_env: None,
        model: "m",
        wire: None,
        auth: None,
        raw_headers: &header_slice,
    });
    let mut lines = text.lines();
    let name = lines.next().unwrap_or("");
    let endpoint = lines.next().unwrap_or("");
    let api_key_env = lines.next().filter(|s| !s.is_empty());
    let model = lines.next().unwrap_or("default");
    let wire = lines.next().filter(|s| !s.is_empty());
    let auth = lines.next().filter(|s| !s.is_empty());
    let raw_headers: Vec<String> = lines.take(40).map(str::to_string).collect();
    if let Ok(spec) =
        llmrace::config::build_custom_provider_spec(&llmrace::config::CustomEndpointSpec {
            name,
            endpoint,
            api_key_env,
            model,
            wire,
            auth,
            raw_headers: &raw_headers,
        })
    {
        assert_redacted_debug(&spec);
    }
});
