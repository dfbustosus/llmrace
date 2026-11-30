#![no_main]

use libfuzzer_sys::fuzz_target;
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
            let _ = llmrace::report::request_sha256("fuzz", &[], &sampling, 64, None);
            let _ = sampling.checked();
        }
        for name in cfg.providers.keys() {
            let spec = cfg
                .provider_spec(name)
                .expect("validated custom provider must resolve")
                .expect("provider key from cfg.providers must exist");
            assert_redacted_debug(&spec);
        }
    }

    let _ = llmrace::suite::parse(text);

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
