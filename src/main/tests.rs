use super::*;

#[test]
fn repeat_flag_is_bounded_and_conflicts_with_gates_and_other_modes() {
    let ok = Cli::try_parse_from(["llmrace", "mock", "--repeat", "5"]).unwrap();
    assert_eq!(ok.repeat, Some(5));
    assert!(Cli::try_parse_from(["llmrace", "mock"])
        .unwrap()
        .repeat
        .is_none());
    for bad in ["0", "1", "21", "256", "x"] {
        assert!(
            Cli::try_parse_from(["llmrace", "mock", "--repeat", bad]).is_err(),
            "--repeat {bad} must be rejected"
        );
    }
    for conflict in [
        ["--ramp", "1,2"],
        ["--duration", "5"],
        ["--max-ttfb", "100"],
        ["--baseline", "b.json"],
        ["--judge", "mock"],
        ["--slo", "max_error_rate=0.1"],
        ["--weights", "speed=1"],
    ] {
        assert!(
            Cli::try_parse_from(["llmrace", "mock", "--repeat", "2", conflict[0], conflict[1]])
                .is_err(),
            "--repeat must conflict with {}",
            conflict[0]
        );
    }
    for conflict in [
        "--json",
        "--record",
        "--card",
        "--watch",
        "--doctor",
        "--require-significance",
    ] {
        assert!(
            Cli::try_parse_from(["llmrace", "mock", "--repeat", "2", conflict]).is_err(),
            "--repeat must conflict with {conflict}"
        );
    }
    // Options that do not change what is repeated stay allowed.
    assert!(Cli::try_parse_from([
        "llmrace", "mock", "--repeat", "2", "-n", "3", "--tag", "m5", "-c", "2"
    ])
    .is_ok());
}

#[test]
fn repeat_conflict_catches_profile_supplied_options() {
    let mut cli = Cli::try_parse_from(["llmrace", "mock", "--repeat", "2"]).unwrap();
    assert_eq!(repeat_conflict(&cli, false), None);
    assert_eq!(repeat_conflict(&cli, true), Some("--slo / profile slo"));
    // A profile can set these after clap has already validated the CLI.
    cli.json = true;
    assert_eq!(repeat_conflict(&cli, false), Some("--json"));
    cli.json = false;
    cli.max_ttfb = Some(100.0);
    assert_eq!(repeat_conflict(&cli, false), Some("--max-ttfb"));
    cli.max_ttfb = None;
    cli.duration = Some(5);
    assert_eq!(repeat_conflict(&cli, false), Some("--duration"));
}

#[test]
fn read_response_schema_file_rejects_directories_and_oversized_files() {
    let dir = std::env::temp_dir().join(format!("llmrace-main-schema-unit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let dir_err = read_response_schema_file(dir.to_str().unwrap())
        .unwrap_err()
        .to_string();
    assert!(dir_err.contains("regular file"), "{dir_err}");

    let ok_file = dir.join("ok.json");
    let ok_body = r#"{"type":"object"}"#;
    std::fs::write(&ok_file, ok_body).unwrap();
    assert_eq!(
        read_response_schema_file(ok_file.to_str().unwrap()).unwrap(),
        ok_body
    );

    let exact_file = dir.join("exact.json");
    let exact_body = " ".repeat(MAX_RESPONSE_SCHEMA_BYTES);
    std::fs::write(&exact_file, &exact_body).unwrap();
    assert_eq!(
        read_response_schema_file(exact_file.to_str().unwrap())
            .unwrap()
            .len(),
        MAX_RESPONSE_SCHEMA_BYTES
    );

    let big_file = dir.join("big.json");
    std::fs::write(&big_file, "a".repeat(MAX_RESPONSE_SCHEMA_BYTES + 1)).unwrap();
    let big_err = read_response_schema_file(big_file.to_str().unwrap())
        .unwrap_err()
        .to_string();
    assert!(big_err.contains("256 KiB"), "{big_err}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn build_custom_provider_maps_wire_auth_and_headers() {
    let default_spec = build_custom_provider(
        &CustomEndpointArgs {
            endpoint: "http://localhost:8000/v1/chat/completions",
            name: "local",
            api_key_env: None,
            wire: None,
            auth_header: None,
            headers: &[],
        },
        "m",
    )
    .unwrap();
    assert_eq!(default_spec.wire, llmrace::provider::Wire::OpenAiCompat);
    assert_eq!(default_spec.auth, llmrace::provider::AuthKind::Bearer);

    let chat = build_custom_provider(
        &CustomEndpointArgs {
            endpoint: "http://localhost:8000/v1/chat/completions",
            name: "local",
            api_key_env: None,
            wire: Some("chat"),
            auth_header: Some("api-key"),
            headers: &["X-Org: acme".to_string()],
        },
        "m",
    )
    .unwrap();
    assert_eq!(chat.wire, llmrace::provider::Wire::OpenAiCompat);
    assert_eq!(chat.auth, llmrace::provider::AuthKind::ApiKeyHeader);
    assert_eq!(
        chat.headers,
        vec![("X-Org".to_string(), "acme".to_string())]
    );

    let responses = build_custom_provider(
        &CustomEndpointArgs {
            endpoint: "https://api.example.com/v1/responses",
            name: "resp",
            api_key_env: Some("KEY"),
            wire: Some("responses"),
            auth_header: None,
            headers: &[],
        },
        "m",
    )
    .unwrap();
    assert_eq!(responses.wire, llmrace::provider::Wire::OpenAiResponses);

    let ollama = build_custom_provider(
        &CustomEndpointArgs {
            endpoint: "http://localhost:11434/api/chat",
            name: "my-ollama",
            api_key_env: None,
            wire: Some("ollama"),
            auth_header: None,
            headers: &[],
        },
        "llama3.2",
    )
    .unwrap();
    assert_eq!(ollama.wire, llmrace::provider::Wire::Ollama);

    // Bad URL and bad/forbidden header are rejected.
    assert!(build_custom_provider(
        &CustomEndpointArgs {
            endpoint: "file:///etc/passwd",
            name: "bad",
            api_key_env: None,
            wire: None,
            auth_header: None,
            headers: &[],
        },
        "m",
    )
    .is_err());

    assert!(build_custom_provider(
        &CustomEndpointArgs {
            endpoint: "https://api.example.com/v1/chat/completions",
            name: "bad",
            api_key_env: None,
            wire: None,
            auth_header: None,
            headers: &["Host: evil.com".to_string()],
        },
        "m",
    )
    .is_err());
}

#[test]
fn resolve_provider_arg_prefers_config_custom_providers_then_builtins() {
    let cfg = llmrace::config::Config::from_toml_str(
        r#"
        [providers.local-gw]
        endpoint = "http://localhost:8000/v1/chat/completions"
        model = "llama3"
        "#,
    )
    .unwrap();

    let custom = resolve_provider_arg("local-gw=qwen3", Some(&cfg)).unwrap();
    assert_eq!(custom.id.as_ref(), "local-gw");
    assert_eq!(custom.default_model.as_ref(), "qwen3");

    let builtin = resolve_provider_arg("mock", Some(&cfg)).unwrap();
    assert_eq!(builtin.id.as_ref(), "mock");

    assert!(resolve_provider_arg("does-not-exist", Some(&cfg)).is_err());
}

#[test]
fn apply_profile_fields_merges_expanded_options_and_respects_conflict_guards() {
    let profile = llmrace::config::Profile {
        warmup_mode: Some("probe".into()),
        reproducible: Some(true),
        response_schema: Some("schema.json".into()),
        workload: Some("tasks.jsonl".into()),
        tools: Some("math".into()),
        max_ttfb: Some(250.0),
        max_regression: Some(10.0),
        require_significance: Some(true),
        fail_on_inconclusive: Some(true),
        weights: Some("ttfb=50,tps=50".into()),
        ..Default::default()
    };

    // Without explicit CLI overrides, all profile fields apply.
    let mut cli = Cli::parse_from(["llmrace", "mock"]);
    apply_profile_fields(&mut cli, &profile, &|_| false);
    assert_eq!(cli.warmup_mode, "probe");
    assert!(cli.reproducible);
    assert_eq!(cli.response_schema.as_deref(), Some("schema.json"));
    assert_eq!(cli.workload.as_deref(), Some("tasks.jsonl"));
    assert_eq!(cli.tools.as_deref(), Some("math"));
    assert_eq!(cli.max_ttfb, Some(250.0));
    assert_eq!(cli.max_regression, 10.0);
    assert!(cli.require_significance);
    assert!(cli.fail_on_inconclusive);
    assert_eq!(cli.weights.as_deref(), Some("ttfb=50,tps=50"));

    // Explicit --prompt-file blocks profile.workload; explicit --json-output blocks profile.response_schema.
    let mut guarded =
        Cli::parse_from(["llmrace", "--prompt-file", "p.txt", "--json-output", "mock"]);
    apply_profile_fields(&mut guarded, &profile, &|id| {
        matches!(id, "prompt_file" | "json_output")
    });
    assert!(guarded.workload.is_none());
    assert!(guarded.json_output);
    assert!(guarded.response_schema.is_none());
}

#[test]
fn apply_profile_fields_merges_reasoning_controls_conflict_aware() {
    // 1. profile reasoning_effort="off" + CLI --thinking-budget 1024 -> suppresses profile effort
    let profile_off = llmrace::config::Profile {
        reasoning_effort: Some("off".into()),
        ..Default::default()
    };
    let mut cli = Cli::parse_from(["llmrace", "--thinking-budget", "1024", "mock"]);
    apply_profile_fields(&mut cli, &profile_off, &|id| id == "thinking_budget");
    assert!(cli.reasoning_effort.is_none());
    assert_eq!(cli.thinking_budget, Some(1024));
    let sampling = sampling_from_cli(&cli).unwrap();
    assert_eq!(sampling.reasoning_effort, None);
    assert_eq!(sampling.thinking_budget, Some(1024));

    // 2. profile thinking_budget=2048 + CLI --reasoning-effort off -> suppresses profile budget
    let profile_budget = llmrace::config::Profile {
        thinking_budget: Some(2048),
        ..Default::default()
    };
    let mut cli = Cli::parse_from(["llmrace", "--reasoning-effort", "off", "mock"]);
    apply_profile_fields(&mut cli, &profile_budget, &|id| id == "reasoning_effort");
    assert_eq!(cli.reasoning_effort.as_deref(), Some("off"));
    assert!(cli.thinking_budget.is_none());
    let sampling = sampling_from_cli(&cli).unwrap();
    assert_eq!(
        sampling.reasoning_effort,
        Some(llmrace::provider::ReasoningEffort::Off)
    );
    assert_eq!(sampling.thinking_budget, None);

    // 3. profile reasoning_effort="high" + CLI --thinking-budget 0 -> suppresses profile effort
    let profile_high = llmrace::config::Profile {
        reasoning_effort: Some("high".into()),
        ..Default::default()
    };
    let mut cli = Cli::parse_from(["llmrace", "--thinking-budget", "0", "mock"]);
    apply_profile_fields(&mut cli, &profile_high, &|id| id == "thinking_budget");
    assert!(cli.reasoning_effort.is_none());
    assert_eq!(cli.thinking_budget, Some(0));
    let sampling = sampling_from_cli(&cli).unwrap();
    assert_eq!(sampling.reasoning_effort, None);
    assert_eq!(sampling.thinking_budget, Some(0));

    // 4. profile thinking_budget=0 + CLI --reasoning-effort low -> suppresses profile budget
    let profile_zero = llmrace::config::Profile {
        thinking_budget: Some(0),
        ..Default::default()
    };
    let mut cli = Cli::parse_from(["llmrace", "--reasoning-effort", "low", "mock"]);
    apply_profile_fields(&mut cli, &profile_zero, &|id| id == "reasoning_effort");
    assert_eq!(cli.reasoning_effort.as_deref(), Some("low"));
    assert!(cli.thinking_budget.is_none());
    let sampling = sampling_from_cli(&cli).unwrap();
    assert_eq!(
        sampling.reasoning_effort,
        Some(llmrace::provider::ReasoningEffort::Low)
    );
    assert_eq!(sampling.thinking_budget, None);

    // 5. Compatible override: profile reasoning_effort="high" + CLI --thinking-budget 1024 -> preserves both
    let mut cli = Cli::parse_from(["llmrace", "--thinking-budget", "1024", "mock"]);
    apply_profile_fields(&mut cli, &profile_high, &|id| id == "thinking_budget");
    assert_eq!(cli.reasoning_effort.as_deref(), Some("high"));
    assert_eq!(cli.thinking_budget, Some(1024));
    let sampling = sampling_from_cli(&cli).unwrap();
    assert_eq!(
        sampling.reasoning_effort,
        Some(llmrace::provider::ReasoningEffort::High)
    );
    assert_eq!(sampling.thinking_budget, Some(1024));

    // 6. Both explicit on CLI and conflicting -> neither suppressed, sampling_from_cli fails loudly
    let mut cli = Cli::parse_from([
        "llmrace",
        "--reasoning-effort",
        "off",
        "--thinking-budget",
        "1024",
        "mock",
    ]);
    apply_profile_fields(&mut cli, &profile_high, &|id| {
        matches!(id, "reasoning_effort" | "thinking_budget")
    });
    assert!(sampling_from_cli(&cli).is_err());
}

#[test]
fn apply_profile_fields_merges_prompt_cache_and_preserves_cli_override_and_alias() {
    let profile = llmrace::config::Profile {
        prompt_cache: Some("5m".into()),
        ..Default::default()
    };

    // 1. CLI omits --prompt-cache -> profile value applies.
    let matches = <Cli as clap::CommandFactory>::command()
        .try_get_matches_from(["llmrace", "mock"])
        .unwrap();
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    let mut cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
    apply_profile_fields(&mut cli, &profile, &explicit);
    assert_eq!(cli.prompt_cache.as_deref(), Some("5m"));
    assert_eq!(
        sampling_from_cli(&cli).unwrap().prompt_cache,
        Some(llmrace::provider::PromptCache::Ephemeral5m)
    );

    // 2. Explicit --prompt-cache overrides profile.
    let matches = <Cli as clap::CommandFactory>::command()
        .try_get_matches_from(["llmrace", "--prompt-cache", "1h", "mock"])
        .unwrap();
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    let mut cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
    apply_profile_fields(&mut cli, &profile, &explicit);
    assert_eq!(cli.prompt_cache.as_deref(), Some("1h"));
    assert_eq!(
        sampling_from_cli(&cli).unwrap().prompt_cache,
        Some(llmrace::provider::PromptCache::Ephemeral1h)
    );

    // 3. Explicit --cache-prefix alias overrides profile (same clap id "prompt_cache").
    let matches = <Cli as clap::CommandFactory>::command()
        .try_get_matches_from(["llmrace", "--cache-prefix", "1h", "mock"])
        .unwrap();
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    let mut cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
    apply_profile_fields(&mut cli, &profile, &explicit);
    assert_eq!(cli.prompt_cache.as_deref(), Some("1h"));
    assert_eq!(
        sampling_from_cli(&cli).unwrap().prompt_cache,
        Some(llmrace::provider::PromptCache::Ephemeral1h)
    );
}

#[test]
fn cli_open_loop_flags_profile_merging_and_validation() {
    let parse_with_explicit = |args: &[&str]| {
        let matches = <Cli as clap::CommandFactory>::command()
            .try_get_matches_from(args)
            .unwrap();
        let cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
        (cli, matches)
    };

    // Clap rejects conflicting flag pairs.
    for bad_args in [
        vec!["llmrace", "--rps", "5", "-c", "2", "mock"],
        vec!["llmrace", "--rps", "5", "--ramp", "1,2", "mock"],
        vec!["llmrace", "--rps", "5", "--ramp-rps", "1,2", "mock"],
        vec!["llmrace", "--rps", "5", "--suite", "s.toml"],
        vec!["llmrace", "--ramp-rps", "1,2", "--ramp", "1,2", "mock"],
        vec!["llmrace", "--ramp-rps", "1,2", "-c", "2", "mock"],
        vec!["llmrace", "--ramp-rps", "1,2", "--sweep", "short", "mock"],
        vec!["llmrace", "--ramp-rps", "1,2", "--watch", "mock"],
        vec!["llmrace", "--ramp-rps", "1,2", "--suite", "s.toml"],
    ] {
        assert!(
            <Cli as clap::CommandFactory>::command()
                .try_get_matches_from(&bad_args)
                .is_err(),
            "must reject conflicting args: {bad_args:?}"
        );
    }

    // Profile with rps/arrival/max_in_flight merges cleanly and accepts --arrival override.
    let load_profile = llmrace::config::Profile {
        rps: Some(5.0),
        arrival: Some("constant".into()),
        max_in_flight: Some(32),
        ..Default::default()
    };
    let (mut cli, matches) = parse_with_explicit(&["llmrace", "--arrival", "poisson", "mock"]);
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    apply_profile_fields(&mut cli, &load_profile, &explicit);
    assert_eq!(cli.rps, Some(5.0));
    assert_eq!(cli.arrival, Some(ArrivalArg::Poisson));
    assert_eq!(cli.max_in_flight, Some(32));
    let (mode, mif) = resolve_arrival_from_cli(&cli).unwrap();
    assert_eq!(mode, ArrivalMode::PoissonRps(5.0));
    assert_eq!(mif, Some(32));

    // Explicit -c suppresses profile rps/arrival/max_in_flight.
    let (mut cli, matches) = parse_with_explicit(&["llmrace", "-c", "4", "mock"]);
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    apply_profile_fields(&mut cli, &load_profile, &explicit);
    assert_eq!(cli.concurrency, 4);
    assert!(cli.rps.is_none());
    assert!(cli.arrival.is_none());
    assert!(cli.max_in_flight.is_none());
    assert_eq!(
        resolve_arrival_from_cli(&cli).unwrap(),
        (ArrivalMode::ClosedLoop, None)
    );

    // Explicit --ramp suppresses profile open-loop settings.
    let (mut cli, matches) = parse_with_explicit(&["llmrace", "--ramp", "1,2,4", "mock"]);
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    apply_profile_fields(&mut cli, &load_profile, &explicit);
    assert!(cli.rps.is_none());
    assert!(cli.arrival.is_none());
    assert!(cli.max_in_flight.is_none());

    // Explicit --rps or --ramp-rps suppresses profile concurrency.
    let heavy_profile = llmrace::config::Profile {
        concurrency: Some(8),
        ..Default::default()
    };
    let (mut cli, matches) = parse_with_explicit(&["llmrace", "--rps", "2.5", "mock"]);
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    apply_profile_fields(&mut cli, &heavy_profile, &explicit);
    assert_eq!(cli.concurrency, 1);
    assert_eq!(
        resolve_arrival_from_cli(&cli).unwrap(),
        (ArrivalMode::ConstantRps(2.5), None)
    );

    let (mut cli, matches) = parse_with_explicit(&["llmrace", "--ramp-rps", "0.5,1,2", "mock"]);
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    apply_profile_fields(&mut cli, &heavy_profile, &explicit);
    assert_eq!(cli.concurrency, 1);
    assert_eq!(
        resolve_arrival_from_cli(&cli).unwrap(),
        (ArrivalMode::ClosedLoop, None)
    );

    // Orphan --arrival and --max-in-flight fail post-merge validation.
    let (orphan_arrival, _) = parse_with_explicit(&["llmrace", "--arrival", "poisson", "mock"]);
    assert!(resolve_arrival_from_cli(&orphan_arrival)
        .unwrap_err()
        .to_string()
        .contains("--arrival requires"));

    let (orphan_mif, _) = parse_with_explicit(&["llmrace", "--max-in-flight", "16", "mock"]);
    assert!(resolve_arrival_from_cli(&orphan_mif)
        .unwrap_err()
        .to_string()
        .contains("--max-in-flight requires"));

    // Out-of-range --rps and --max-in-flight fail validation.
    let (bad_rps, _) = parse_with_explicit(&["llmrace", "--rps", "0", "mock"]);
    assert!(resolve_arrival_from_cli(&bad_rps).is_err());

    let (bad_mif, _) =
        parse_with_explicit(&["llmrace", "--rps", "5", "--max-in-flight", "0", "mock"]);
    assert!(resolve_arrival_from_cli(&bad_mif).is_err());
}

#[test]
fn cli_judge_and_rubric_parsing_profile_merging_and_validation() {
    let parse_with_explicit = |args: &[&str]| {
        let matches = <Cli as clap::CommandFactory>::command()
            .try_get_matches_from(args)
            .unwrap();
        let cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
        (cli, matches)
    };

    // 1. Valid --judge mock + --rubric builds RunConfig and stamps BenchConfig.
    let (cli, _) = parse_with_explicit(&[
        "llmrace",
        "mock",
        "--judge",
        "mock=mock-default",
        "--rubric",
        "Response must be concise.",
    ]);
    let run_cfg = build_run_config(cli, None).unwrap();
    let judge = run_cfg.judge.as_ref().expect("judge must be configured");
    assert_eq!(judge.spec.id.as_ref(), "mock");
    assert_eq!(judge.model, "mock-default");
    assert_eq!(run_cfg.bench.judge_provider.as_deref(), Some("mock"));
    assert_eq!(run_cfg.bench.judge_model.as_deref(), Some("mock-default"));
    assert_eq!(
        run_cfg.bench.rubric.as_deref(),
        Some("Response must be concise.")
    );

    // 2. Colon-containing model IDs (ollama=llama3.2:1b) resolve cleanly.
    let ollama_judge = resolve_judge_arg("ollama=llama3.2:1b", None).unwrap();
    assert_eq!(ollama_judge.spec.id.as_ref(), "ollama");
    assert_eq!(ollama_judge.model, "llama3.2:1b");

    // 3. Custom [providers.<name>] in llmrace.toml resolves for --judge.
    let custom_cfg = llmrace::config::Config::from_toml_str(
        r#"
        [providers.local-judge]
        endpoint = "http://localhost:8000/v1/chat/completions"
        model = "qwen3:8b"
        "#,
    )
    .unwrap();
    let custom_default = resolve_judge_arg("local-judge", Some(&custom_cfg)).unwrap();
    assert_eq!(custom_default.spec.id.as_ref(), "local-judge");
    assert_eq!(custom_default.model, "qwen3:8b");
    let custom_override = resolve_judge_arg("local-judge=qwen3:32b", Some(&custom_cfg)).unwrap();
    assert_eq!(custom_override.spec.id.as_ref(), "local-judge");
    assert_eq!(custom_override.model, "qwen3:32b");

    // 4. Profile merging applies judge/rubric unless overridden on CLI.
    let profile = llmrace::config::Profile {
        judge: Some("mock".into()),
        rubric: Some("Profile rubric.".into()),
        ..Default::default()
    };
    let (mut cli, matches) = parse_with_explicit(&["llmrace", "mock"]);
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    apply_profile_fields(&mut cli, &profile, &explicit);
    assert_eq!(cli.judge.as_deref(), Some("mock"));
    assert_eq!(cli.rubric.as_deref(), Some("Profile rubric."));

    let (mut cli_override, matches) = parse_with_explicit(&[
        "llmrace",
        "mock",
        "--judge",
        "mock=mock-fail",
        "--rubric",
        "CLI rubric.",
    ]);
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    apply_profile_fields(&mut cli_override, &profile, &explicit);
    assert_eq!(cli_override.judge.as_deref(), Some("mock=mock-fail"));
    assert_eq!(cli_override.rubric.as_deref(), Some("CLI rubric."));

    // 5. Mispaired --judge without --rubric and --rubric without --judge fail cleanly.
    let (judge_only, _) = parse_with_explicit(&["llmrace", "mock", "--judge", "mock"]);
    let err = build_run_config(judge_only, None).unwrap_err().to_string();
    assert!(err.contains("--rubric"), "{err}");

    let (rubric_only, _) =
        parse_with_explicit(&["llmrace", "mock", "--rubric", "Must be accurate."]);
    let err = build_run_config(rubric_only, None).unwrap_err().to_string();
    assert!(err.contains("--judge"), "{err}");

    // 6. Malformed --judge and invalid --rubric are rejected.
    for bad_judge in [
        "",
        "   ",
        "openai=",
        "=gpt-4o-mini",
        "unknown-prov",
        "mock\n",
    ] {
        assert!(
            resolve_judge_arg(bad_judge, None).is_err(),
            "must reject invalid --judge '{bad_judge}'"
        );
    }
    let (blank_rubric, _) =
        parse_with_explicit(&["llmrace", "mock", "--judge", "mock", "--rubric", "   "]);
    assert!(build_run_config(blank_rubric, None).is_err());
}

#[tokio::test]
async fn cli_slo_parsing_merging_profile_overlay_and_compare_gate_validation() {
    let parse_with_explicit = |args: &[&str]| {
        let matches = <Cli as clap::CommandFactory>::command()
            .try_get_matches_from(args)
            .unwrap();
        let cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches).unwrap();
        (cli, matches)
    };

    // 1. Multiple --slo flags overlay left-to-right on top of profile.slo.
    let profile = llmrace::config::Profile {
        slo: Some(llmrace::gates::SloPolicy {
            max_ttfb_p95_ms: Some(500.0),
            max_error_rate: Some(0.05),
            ..Default::default()
        }),
        ..Default::default()
    };
    let (mut cli, matches) = parse_with_explicit(&[
        "llmrace",
        "mock",
        "--slo",
        "max_ttfb_p95_ms=250,min_goodput_tps=40",
        "--slo",
        "min_goodput_tps=60",
    ]);
    let explicit =
        |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
    apply_profile_fields(&mut cli, &profile, &explicit);
    let run_cfg = build_run_config(cli, None).unwrap();
    let slo = run_cfg.slo.expect("merged slo present");
    assert_eq!(slo.max_ttfb_p95_ms, Some(250.0));
    assert_eq!(slo.max_error_rate, Some(0.05));
    assert_eq!(slo.min_goodput_tps, Some(60.0));

    // 2. Clap rejects --slo with --compare, --ramp, --ramp-rps.
    for bad_args in [
        vec![
            "llmrace",
            "--slo",
            "max_ttfb_p95_ms=500",
            "--compare",
            "a.json,b.json",
        ],
        vec![
            "llmrace",
            "--slo",
            "max_ttfb_p95_ms=500",
            "--ramp",
            "1,2",
            "mock",
        ],
        vec![
            "llmrace",
            "--slo",
            "max_ttfb_p95_ms=500",
            "--ramp-rps",
            "1,2",
            "mock",
        ],
    ] {
        assert!(
            <Cli as clap::CommandFactory>::command()
                .try_get_matches_from(&bad_args)
                .is_err(),
            "must reject conflicting args: {bad_args:?}"
        );
    }

    // 3. Post-profile check rejects profile.slo combined with --compare, --ramp, --ramp-rps.
    let (mut cmp_cli, _) = parse_with_explicit(&["llmrace", "--compare", "a.json,b.json"]);
    apply_profile_fields(&mut cmp_cli, &profile, &|_| false);
    let cmp_err = dispatch(cmp_cli, None, clap::Command::new("llmrace"))
        .await
        .unwrap_err()
        .to_string();
    assert!(cmp_err.contains("cannot be combined"), "{cmp_err}");

    let (mut ramp_cli, _) = parse_with_explicit(&["llmrace", "--ramp", "1,2", "mock"]);
    apply_profile_fields(&mut ramp_cli, &profile, &|_| false);
    assert!(build_run_config(ramp_cli, None).is_err());

    let (mut ramp_rps_cli, _) = parse_with_explicit(&["llmrace", "--ramp-rps", "1,2", "mock"]);
    apply_profile_fields(&mut ramp_rps_cli, &profile, &|_| false);
    assert!(build_run_config(ramp_rps_cli, None).is_err());

    // 4. --gate without --compare is rejected.
    let (orphan_gate, _) = parse_with_explicit(&["llmrace", "--gate", "mock"]);
    let gate_err = dispatch(orphan_gate, None, clap::Command::new("llmrace"))
        .await
        .unwrap_err()
        .to_string();
    assert!(gate_err.contains("--gate requires --compare"), "{gate_err}");

    // 5. --compare with 1 path or 3 paths is rejected (fixes latent len >= 3 bug).
    for bad_cmp in ["a.json", "a.json,b.json,c.json"] {
        let (cli, _) = parse_with_explicit(&["llmrace", "--compare", bad_cmp]);
        let err = dispatch(cli, None, clap::Command::new("llmrace"))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("--compare expects exactly two"),
            "expected error for --compare {bad_cmp}, got: {err}"
        );
    }

    // 6. Malformed --slo spec is rejected cleanly.
    let (bad_slo, _) = parse_with_explicit(&["llmrace", "mock", "--slo", "bogus=10"]);
    assert!(resolve_slo_from_cli(&bad_slo).is_err());
}

#[test]
fn unknown_provider_suggests_the_nearest_name() {
    let message = |arg: &str| {
        resolve_provider_arg(arg, None)
            .expect_err("unknown provider")
            .to_string()
    };
    assert!(message("opnai").contains("Did you mean 'openai'?"));
    assert!(message("antropic=some-model").contains("Did you mean 'anthropic'?"));
    assert!(message("GROQ").contains("Did you mean 'groq'?"));
    for unrelated in ["zzz", "", "a", "completely-different-name"] {
        let text = message(unrelated);
        assert!(!text.contains("Did you mean"), "{text}");
        assert!(text.contains("--list"), "{text}");
    }
}

#[test]
fn demo_flag_expands_to_simulated_lanes_and_keeps_explicit_rounds() {
    let mut cli =
        <Cli as Parser>::try_parse_from(["llmrace", "--demo", "-n", "4"]).expect("demo args");
    apply_demo(&mut cli, true, false);
    assert_eq!(
        cli.providers,
        ["mock=demo-fast", "mock=demo-balanced", "mock=demo-slow"]
    );
    assert_eq!(cli.preset.as_deref(), Some(llmrace::demo::PRESET));
    assert_eq!(cli.tag.as_deref(), Some(llmrace::demo::TAG));
    assert_eq!((cli.runs, cli.warmup), (4, 0));
    assert!(cli.winner);
}

#[test]
fn no_providers_hint_and_local_probe_behave_deterministically() {
    assert!(NO_PROVIDERS_HINT.contains("no providers configured"));
    assert!(NO_PROVIDERS_HINT.contains("llmrace --demo"));
    assert!(NO_PROVIDERS_HINT.contains("llmrace --doctor"));

    // Non-loopback, link-local metadata, private RFC1918, or malformed URLs
    // must fail closed without DNS lookups or outbound TCP connects.
    assert!(!local_endpoint_listening(
        "https://api.openai.com/v1/chat/completions"
    ));
    assert!(!local_endpoint_listening(
        "http://169.254.169.254:80/latest"
    ));
    assert!(!local_endpoint_listening(
        "http://10.0.0.1:8080/v1/chat/completions"
    ));
    assert!(!local_endpoint_listening("not-a-url"));
    assert!(!local_endpoint_listening(
        "http://127.0.0.1:0/v1/chat/completions"
    ));

    // When loopback bind is permitted, a listening socket is detected and a closed one is not.
    // Another process can take the freed port before the second probe, so one
    // closed port out of several attempts is enough.
    if std::net::TcpListener::bind("127.0.0.1:0").is_ok() {
        let saw_closed_port = (0..5).any(|_| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("loopback bind");
            let port = listener.local_addr().expect("local addr").port();
            let url = format!("http://127.0.0.1:{port}/v1/chat/completions");
            assert!(local_endpoint_listening(&url));
            drop(listener);
            !local_endpoint_listening(&url)
        });
        assert!(saw_closed_port, "a closed loopback port reads as listening");
    }

    // Local discovery only returns keyless non-mock engines matching the probe,
    // excludes `ollama-native`, deduplicates shared loopback ports (:8080, :11434),
    // and `host_hardware_label` is always a valid `--tag`.
    let registry = ProviderSpec::registry();
    let found = discover_local_providers(&registry, |_| true);
    assert!(found.iter().any(|p| *p.id == *"ollama"));
    assert!(!found.iter().any(|p| *p.id == *"ollama-native"));
    assert!(found.iter().all(is_builtin_local_provider));
    let ports: Vec<u16> = found
        .iter()
        .filter_map(|p| loopback_host_port(&p.endpoint).map(|(_, port)| port))
        .collect();
    let unique_ports: std::collections::BTreeSet<u16> = ports.iter().copied().collect();
    assert_eq!(
        ports.len(),
        unique_ports.len(),
        "duplicate ports: {ports:?}"
    );
    let none = discover_local_providers(&registry, |_| false);
    assert!(none.is_empty());
    let hw = host_hardware_label();
    assert_eq!(llmrace::report::normalize_tag(&hw), Ok(hw.clone()));
    assert!(
        hw.contains("cores"),
        "hardware label names core count: {hw}"
    );
    assert!(
        hw.chars().count() <= llmrace::report::MAX_TAG_CHARS,
        "hardware label fits --tag: {hw}"
    );
}

#[test]
fn host_hardware_label_includes_ram_when_the_os_exposes_it() {
    let hw = host_hardware_label();
    // macOS and Linux CI expose RAM; Windows falls back to OS/arch/cores.
    if cfg!(any(target_os = "macos", target_os = "linux")) {
        assert!(
            hw.contains("GB"),
            "expected RAM in hardware label on this OS: {hw}"
        );
    }
}
