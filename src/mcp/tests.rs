use super::*;

#[tokio::test]
async fn bounded_line_reader_handles_oversized_frames_and_recovers() {
    let mut input = Vec::new();
    input.extend_from_slice(b"first\r\n");
    input.extend_from_slice(&[b'x'; 20]);
    input.push(b'\n');
    input.extend_from_slice(b"after\n");
    input.extend_from_slice(&[0xff, 0xfe, b'\n']);
    input.extend_from_slice(b"tail");

    let mut reader = BufReader::with_capacity(4, input.as_slice());
    assert!(matches!(
        read_bounded_line(&mut reader, 10).await.unwrap(),
        LineRead::Line(ref s) if s == "first"
    ));
    assert!(matches!(
        read_bounded_line(&mut reader, 10).await.unwrap(),
        LineRead::TooLong
    ));
    assert!(matches!(
        read_bounded_line(&mut reader, 10).await.unwrap(),
        LineRead::Line(ref s) if s == "after"
    ));
    assert!(matches!(
        read_bounded_line(&mut reader, 10).await.unwrap(),
        LineRead::InvalidUtf8
    ));
    assert!(matches!(
        read_bounded_line(&mut reader, 10).await.unwrap(),
        LineRead::Line(ref s) if s == "tail"
    ));
    assert!(matches!(
        read_bounded_line(&mut reader, 10).await.unwrap(),
        LineRead::Eof
    ));
}

#[test]
fn parameter_extractors_reject_wrong_types_and_out_of_range() {
    assert!(opt_usize_in_range(&json!({"runs": -1}), "runs", 1, 1000).is_err());
    assert!(opt_usize_in_range(&json!({"runs": "abc"}), "runs", 1, 1000).is_err());
    assert!(opt_usize_in_range(&json!({"runs": 0}), "runs", 1, 1000).is_err());
    assert!(opt_usize_in_range(&json!({"runs": 10_000_000}), "runs", 1, 1000).is_err());
    assert!(opt_usize_in_range(&json!({"runs": null}), "runs", 1, 1000).is_err());
    assert_eq!(
        opt_usize_in_range(&json!({"runs": 1000}), "runs", 1, 1000).unwrap(),
        Some(1000)
    );
    assert_eq!(
        opt_usize_in_range(&json!({}), "runs", 1, 1000).unwrap(),
        None
    );

    assert!(opt_u64_in_range(&json!({"max_tokens": 0}), "max_tokens", 1, 131_072).is_err());
    assert!(opt_u64_in_range(&json!({"max_tokens": 200_000}), "max_tokens", 1, 131_072).is_err());
    assert_eq!(
        opt_u64_in_range(&json!({"max_tokens": 131_072}), "max_tokens", 1, 131_072).unwrap(),
        Some(131_072)
    );

    assert!(opt_f64_non_neg(&json!({"max_regression": "bad"}), "max_regression").is_err());
    assert!(opt_f64_non_neg(&json!({"max_regression": -0.1}), "max_regression").is_err());
    assert_eq!(
        opt_f64_non_neg(&json!({"max_regression": 0}), "max_regression").unwrap(),
        Some(0.0)
    );

    assert!(opt_bool(&json!({"tools": "yes"}), "tools").is_err());
    assert_eq!(
        opt_bool(&json!({"tools": true}), "tools").unwrap(),
        Some(true)
    );

    assert!(opt_str(&json!({"system": 42}), "system").is_err());
    assert_eq!(
        opt_str(&json!({"system": "ok"}), "system").unwrap(),
        Some("ok")
    );
}

#[tokio::test]
async fn bounded_file_reader_rejects_directories_and_oversized_files() {
    let dir = std::env::temp_dir().join(format!("llmrace-mcp-unit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let dir_err = read_regular_file_with_limit(dir.to_str().unwrap(), "baseline", 64)
        .await
        .unwrap_err();
    assert!(dir_err.contains("regular file"), "{dir_err}");

    let file = dir.join("sample.txt");
    std::fs::write(&file, "a".repeat(100)).unwrap();
    let big_err = read_regular_file_with_limit(file.to_str().unwrap(), "baseline", 64)
        .await
        .unwrap_err();
    assert!(
        big_err.contains("exceeds maximum size of 64 bytes"),
        "{big_err}"
    );

    let ok = read_regular_file_with_limit(file.to_str().unwrap(), "baseline", 100)
        .await
        .unwrap();
    assert_eq!(ok.len(), 100);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn build_race_wires_all_parity_options_and_validates_warmup_mode() {
    let bad = build_race(&json!({
        "providers": ["mock"],
        "warmup_mode": "invalid"
    }))
    .await;
    assert!(bad.is_err());

    let race = build_race(&json!({
        "providers": ["mock"],
        "runs": 1,
        "warmup": 1,
        "warmup_mode": "probe",
        "max_tokens": 64,
        "concurrency": 2,
        "retries": 1,
        "timeout_secs": 30,
        "reproducible": true,
        "system": "Be concise.",
        "tools": true,
        "json_output": true
    }))
    .await
    .unwrap();
    let outcome = race.run().await.unwrap();
    let report: Value = serde_json::from_str(&outcome.json()).unwrap();
    assert_eq!(report["experiment"]["warmup_mode"], "probe");
    assert_eq!(report["experiment"]["concurrency"], 2);
    assert_eq!(report["experiment"]["retries"], 1);
    assert_eq!(report["experiment"]["timeout_secs"], 30);
    assert_eq!(report["sampling"]["temperature"], 0.0);
    assert_eq!(report["sampling"]["top_p"], 1.0);
    assert_eq!(report["sampling"]["seed"], 0);
    assert_eq!(report["sampling"]["system"], "Be concise.");
    assert_eq!(report["sampling"]["json_output"], "object");
}

#[test]
fn resolve_providers_caps_array_length() {
    let too_many: Vec<Value> = (0..=MAX_PROVIDERS).map(|_| json!("mock")).collect();
    let err = resolve_providers(&json!({"providers": too_many})).unwrap_err();
    assert!(err.contains("exceeds maximum"), "{err}");
}

#[tokio::test]
async fn build_race_response_schema_stamps_schema_and_enforces_constraints() {
    let schema = json!({
        "type": "object",
        "properties": {"answer": {"type": "string"}},
        "required": ["answer"],
        "additionalProperties": false
    });

    // response_schema alone stamps report["sampling"]["json_output"] == "schema"
    let race = build_race(&json!({
        "providers": ["mock"],
        "runs": 1,
        "warmup": 0,
        "response_schema": schema
    }))
    .await
    .unwrap();
    let outcome = race.run().await.unwrap();
    let report: Value = serde_json::from_str(&outcome.json()).unwrap();
    assert_eq!(report["sampling"]["json_output"], "schema");

    // json_output: false + response_schema is accepted cleanly
    let race_false = build_race(&json!({
        "providers": ["mock"],
        "runs": 1,
        "warmup": 0,
        "json_output": false,
        "response_schema": schema
    }))
    .await
    .unwrap();
    let outcome_false = race_false.run().await.unwrap();
    let report_false: Value = serde_json::from_str(&outcome_false.json()).unwrap();
    assert_eq!(report_false["sampling"]["json_output"], "schema");

    // json_output: true + response_schema is rejected
    let both_err = build_race(&json!({
        "providers": ["mock"],
        "json_output": true,
        "response_schema": schema
    }))
    .await
    .err()
    .unwrap();
    assert!(
        both_err.contains("json_output") && both_err.contains("response_schema"),
        "{both_err}"
    );

    // Non-object response_schema (filesystem path string or array) is rejected
    for invalid in [
        json!("/etc/passwd"),
        json!(["not", "an", "object"]),
        json!(null),
    ] {
        let err = build_race(&json!({
            "providers": ["mock"],
            "response_schema": invalid
        }))
        .await
        .err()
        .unwrap();
        assert!(err.contains("must be a JSON object"), "{err}");
    }

    // Oversized (> 256 KiB) inline response_schema is rejected via Sampling::checked()
    let huge = json!({
        "type": "object",
        "description": "x".repeat(256 * 1024 + 64)
    });
    let oversized_err = build_race(&json!({
        "providers": ["mock"],
        "response_schema": huge
    }))
    .await
    .err()
    .unwrap();
    assert!(
        oversized_err.contains("256")
            || oversized_err.contains("262144")
            || oversized_err.to_ascii_lowercase().contains("schema"),
        "{oversized_err}"
    );

    // Tool schemas expose response_schema as an inline JSON object
    let list = tools_list();
    let tools = list["tools"].as_array().unwrap();
    for tool_name in ["llmrace_race", "llmrace_gate"] {
        let tool = tools
            .iter()
            .find(|t| t["name"] == tool_name)
            .expect("tool listed");
        assert_eq!(
            tool["inputSchema"]["properties"]["response_schema"]["type"],
            "object"
        );
    }
}

#[tokio::test]
async fn build_race_reasoning_controls_stamp_sampling_and_validate() {
    let race = build_race(&json!({
        "providers": ["mock"],
        "runs": 1,
        "warmup": 0,
        "reasoning_effort": "low",
        "thinking_budget": 2048
    }))
    .await
    .unwrap();
    let outcome = race.run().await.unwrap();
    let report: Value = serde_json::from_str(&outcome.json()).unwrap();
    assert_eq!(report["sampling"]["reasoning_effort"], "low");
    assert_eq!(report["sampling"]["thinking_budget"], 2048);

    // Compatible disabled pair: off + 0
    let disabled = build_race(&json!({
        "providers": ["mock"],
        "runs": 1,
        "warmup": 0,
        "reasoning_effort": "off",
        "thinking_budget": 0
    }))
    .await
    .unwrap();
    let disabled_report: Value =
        serde_json::from_str(&disabled.run().await.unwrap().json()).unwrap();
    assert_eq!(disabled_report["sampling"]["reasoning_effort"], "off");
    assert_eq!(disabled_report["sampling"]["thinking_budget"], 0);

    // Invalid reasoning_effort string and wrong type
    let bad_effort = build_race(&json!({
        "providers": ["mock"],
        "reasoning_effort": "turbo"
    }))
    .await
    .err()
    .unwrap();
    assert!(
        bad_effort.contains("invalid reasoning_effort"),
        "{bad_effort}"
    );
    assert!(build_race(&json!({
        "providers": ["mock"],
        "reasoning_effort": 42
    }))
    .await
    .is_err());

    // Over-cap and negative thinking_budget
    assert!(build_race(&json!({
        "providers": ["mock"],
        "thinking_budget": Sampling::MAX_THINKING_BUDGET + 1
    }))
    .await
    .is_err());
    assert!(build_race(&json!({
        "providers": ["mock"],
        "thinking_budget": -1
    }))
    .await
    .is_err());

    // Contradictory combinations fail cleanly via Sampling::checked()
    assert!(build_race(&json!({
        "providers": ["mock"],
        "reasoning_effort": "off",
        "thinking_budget": 1024
    }))
    .await
    .is_err());
    assert!(build_race(&json!({
        "providers": ["mock"],
        "reasoning_effort": "high",
        "thinking_budget": 0
    }))
    .await
    .is_err());

    // Tool schemas expose reasoning_effort and thinking_budget on both race and gate
    let list = tools_list();
    let tools = list["tools"].as_array().unwrap();
    for tool_name in ["llmrace_race", "llmrace_gate"] {
        let tool = tools
            .iter()
            .find(|t| t["name"] == tool_name)
            .expect("tool listed");
        let props = &tool["inputSchema"]["properties"];
        assert_eq!(
            props["reasoning_effort"]["enum"],
            json!(["off", "minimal", "low", "medium", "high"])
        );
        assert_eq!(props["thinking_budget"]["type"], "integer");
        assert_eq!(props["thinking_budget"]["minimum"], 0);
        assert_eq!(
            props["thinking_budget"]["maximum"],
            Sampling::MAX_THINKING_BUDGET
        );
    }
}

#[tokio::test]
async fn build_race_prompt_cache_stamps_sampling_and_validates() {
    for ttl in ["5m", "1h"] {
        let race = build_race(&json!({
            "providers": ["mock"],
            "runs": 1,
            "warmup": 0,
            "prompt_cache": ttl
        }))
        .await
        .unwrap();
        let outcome = race.run().await.unwrap();
        let report: Value = serde_json::from_str(&outcome.json()).unwrap();
        assert_eq!(report["sampling"]["prompt_cache"], ttl);
    }

    let bad_ttl = build_race(&json!({
        "providers": ["mock"],
        "prompt_cache": "24h"
    }))
    .await
    .err()
    .unwrap();
    assert!(bad_ttl.contains("invalid prompt_cache"), "{bad_ttl}");

    assert!(build_race(&json!({
        "providers": ["mock"],
        "prompt_cache": 300
    }))
    .await
    .is_err());

    let list = tools_list();
    let tools = list["tools"].as_array().unwrap();
    for tool_name in ["llmrace_race", "llmrace_gate"] {
        let tool = tools
            .iter()
            .find(|t| t["name"] == tool_name)
            .expect("tool listed");
        let props = &tool["inputSchema"]["properties"];
        assert_eq!(props["prompt_cache"]["type"], "string");
        assert_eq!(props["prompt_cache"]["enum"], json!(["5m", "1h"]));
    }
}

#[tokio::test]
async fn build_race_open_loop_validates_bounds_caps_and_schema() {
    // Valid open-loop constant and poisson calls with mock succeed.
    let race = build_race(&json!({
        "providers": ["mock"],
        "runs": 2,
        "warmup": 0,
        "rps": 50.0,
        "arrival": "poisson",
        "max_in_flight": 8,
        "concurrency": 1
    }))
    .await
    .unwrap();
    let outcome = race.run().await.unwrap();
    assert_eq!(outcome.summaries.len(), 1);
    assert!(outcome.summaries[0].successful());

    // rps bounds & type validation.
    for bad in [
        json!({"providers": ["mock"], "rps": 0.0}),
        json!({"providers": ["mock"], "rps": 0.009}),
        json!({"providers": ["mock"], "rps": 100.1}),
        json!({"providers": ["mock"], "rps": -5.0}),
        json!({"providers": ["mock"], "rps": "fast"}),
        json!({"providers": ["mock"], "rps": null}),
    ] {
        assert!(
            build_race(&bad).await.is_err(),
            "must reject invalid rps: {bad}"
        );
    }

    // Schedule-duration DoS cap: 1000 runs at 0.01 rps (~27.8h) must be rejected.
    let budget_err = build_race(&json!({
        "providers": ["mock"],
        "runs": 1000,
        "rps": 0.01
    }))
    .await
    .err()
    .unwrap();
    assert!(budget_err.contains("600s MCP budget"), "{budget_err}");

    // Boundary inside budget (6 runs at 0.01 rps == 600s) is accepted.
    assert!(build_race(&json!({
        "providers": ["mock"],
        "runs": 6,
        "rps": 0.01
    }))
    .await
    .is_ok());

    // max_in_flight > 64 or 0 rejected.
    assert!(build_race(&json!({
        "providers": ["mock"],
        "rps": 10.0,
        "max_in_flight": 65
    }))
    .await
    .is_err());
    assert!(build_race(&json!({
        "providers": ["mock"],
        "rps": 10.0,
        "max_in_flight": 0
    }))
    .await
    .is_err());

    // concurrency > 1 + rps rejected.
    let conc_err = build_race(&json!({
        "providers": ["mock"],
        "rps": 10.0,
        "concurrency": 2
    }))
    .await
    .err()
    .unwrap();
    assert!(conc_err.contains("concurrency"), "{conc_err}");

    // Orphan arrival / max_in_flight without rps rejected.
    let orphan_arrival = build_race(&json!({
        "providers": ["mock"],
        "arrival": "poisson"
    }))
    .await
    .err()
    .unwrap();
    assert!(
        orphan_arrival.contains("requires 'rps'"),
        "{orphan_arrival}"
    );

    let orphan_mif = build_race(&json!({
        "providers": ["mock"],
        "max_in_flight": 16
    }))
    .await
    .err()
    .unwrap();
    assert!(orphan_mif.contains("requires 'rps'"), "{orphan_mif}");

    // Invalid arrival string rejected.
    assert!(build_race(&json!({
        "providers": ["mock"],
        "rps": 10.0,
        "arrival": "burst"
    }))
    .await
    .is_err());

    // Tool schemas expose rps, arrival, max_in_flight on both race and gate.
    let list = tools_list();
    let tools = list["tools"].as_array().unwrap();
    for tool_name in ["llmrace_race", "llmrace_gate"] {
        let tool = tools
            .iter()
            .find(|t| t["name"] == tool_name)
            .expect("tool listed");
        let props = &tool["inputSchema"]["properties"];
        assert_eq!(props["rps"]["type"], "number");
        assert_eq!(props["rps"]["minimum"], ArrivalMode::MIN_RPS);
        assert_eq!(props["rps"]["maximum"], MCP_MAX_RPS);
        assert_eq!(props["arrival"]["enum"], json!(["constant", "poisson"]));
        assert_eq!(props["max_in_flight"]["minimum"], 1);
        assert_eq!(props["max_in_flight"]["maximum"], MCP_MAX_IN_FLIGHT);
    }
}

#[tokio::test]
async fn build_race_judge_and_rubric_enforce_security_caps_and_schema() {
    // 1. Valid mock judge + rubric runs cleanly and grades responses.
    let race = build_race(&json!({
        "providers": ["mock"],
        "runs": 2,
        "warmup": 0,
        "judge": "mock",
        "rubric": "Response must be clear and concise."
    }))
    .await
    .unwrap();
    let outcome = race.run().await.unwrap();
    let report = outcome
        .judge_report()
        .expect("judge_report must be populated");
    assert_eq!(report.graded, 2);
    assert_eq!(report.passed, 2);
    assert_eq!(outcome.summaries[0].judge_pass_rate(), Some(1.0));

    // 2. mock=mock-fail model override works cleanly.
    let fail_race = build_race(&json!({
        "providers": ["mock"],
        "runs": 1,
        "warmup": 0,
        "judge": "mock=mock-fail",
        "rubric": "Strict rubric."
    }))
    .await
    .unwrap();
    let fail_outcome = fail_race.run().await.unwrap();
    let fail_report = fail_outcome.judge_report().expect("judge_report present");
    assert_eq!(fail_report.graded, 1);
    assert_eq!(fail_report.failed, 1);

    // 3. Mispaired judge without rubric and rubric without judge are rejected.
    let judge_only = build_race(&json!({
        "providers": ["mock"],
        "judge": "mock"
    }))
    .await
    .err()
    .unwrap();
    assert!(judge_only.contains("rubric"), "{judge_only}");

    let rubric_only = build_race(&json!({
        "providers": ["mock"],
        "rubric": "Must be concise."
    }))
    .await
    .err()
    .unwrap();
    assert!(rubric_only.contains("judge"), "{rubric_only}");

    // 4. SSRF guard: arbitrary URLs and unknown providers are rejected.
    for bad_judge in [
        "https://169.254.169.254/latest/meta-data",
        "http://127.0.0.1:8080/v1/chat/completions",
        "custom-unregistered",
        "openai=",
        "=gpt-4o-mini",
        "   ",
        "mock\n",
    ] {
        assert!(
            build_race(&json!({
                "providers": ["mock"],
                "judge": bad_judge,
                "rubric": "Check quality."
            }))
            .await
            .is_err(),
            "must reject judge '{bad_judge}'"
        );
    }

    // 5. Invalid rubric (blank, NUL, oversized) rejected.
    for bad_rubric in [
        "   ".to_string(),
        "bad\0rubric".to_string(),
        "x".repeat(llmrace::workload::MAX_RUBRIC_BYTES + 1),
    ] {
        assert!(
            build_race(&json!({
                "providers": ["mock"],
                "judge": "mock",
                "rubric": bad_rubric
            }))
            .await
            .is_err(),
            "must reject invalid rubric"
        );
    }

    // 6. Amplification cap: providers * runs * concurrency > 256 is rejected, == 256 accepted.
    let over_cap = build_race(&json!({
        "providers": ["mock", "mock"],
        "runs": 65,
        "concurrency": 2,
        "judge": "mock",
        "rubric": "Concise."
    }))
    .await
    .err()
    .unwrap();
    assert!(over_cap.contains("256 MCP cap"), "{over_cap}");

    assert!(build_race(&json!({
        "providers": ["mock", "mock"],
        "runs": 64,
        "concurrency": 2,
        "judge": "mock",
        "rubric": "Concise."
    }))
    .await
    .is_ok());

    // 7. Tool schemas expose judge and rubric on both llmrace_race and llmrace_gate.
    let list = tools_list();
    let tools = list["tools"].as_array().unwrap();
    for tool_name in ["llmrace_race", "llmrace_gate"] {
        let tool = tools
            .iter()
            .find(|t| t["name"] == tool_name)
            .expect("tool listed");
        let props = &tool["inputSchema"]["properties"];
        assert_eq!(props["judge"]["type"], "string");
        assert_eq!(props["rubric"]["type"], "string");
        assert_eq!(
            props["rubric"]["maxLength"],
            llmrace::workload::MAX_RUBRIC_BYTES
        );
    }
}

async fn run_mcp_frames(frames: &[Value]) -> Vec<Value> {
    let mut raw = String::new();
    for f in frames {
        raw.push_str(&f.to_string());
        raw.push('\n');
    }
    let (mut client_in, server_in) = tokio::io::duplex(64 * 1024);
    let (server_out, mut client_out) = tokio::io::duplex(64 * 1024);
    let server = tokio::spawn(async move { serve_io(BufReader::new(server_in), server_out).await });
    client_in.write_all(raw.as_bytes()).await.unwrap();
    drop(client_in);
    let mut resp_bytes = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut client_out, &mut resp_bytes)
        .await
        .unwrap();
    server.await.unwrap().unwrap();
    String::from_utf8(resp_bytes)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect()
}

#[tokio::test]
async fn mcp_format_json_and_slo_for_race_and_gate() {
    // Schema exposes format and slo on both llmrace_race and llmrace_gate.
    let list = tools_list();
    let tools = list["tools"].as_array().unwrap();
    for tool_name in ["llmrace_race", "llmrace_gate"] {
        let tool = tools
            .iter()
            .find(|t| t["name"] == tool_name)
            .expect("tool listed");
        let props = &tool["inputSchema"]["properties"];
        assert_eq!(props["format"]["enum"], json!(["markdown", "json"]));
        assert_eq!(props["slo"]["type"], "object");
        assert_eq!(props["slo"]["additionalProperties"], json!(false));
    }

    // Write a temporary passing baseline report.
    let dir = std::env::temp_dir().join(format!("llmrace-mcp-json-slo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let baseline_path = dir.join("baseline.json");
    let base_outcome = Race::new([ProviderSpec::mock()])
        .prompt(DEFAULT_PROMPT)
        .runs(1)
        .warmup(0)
        .run()
        .await
        .unwrap();
    std::fs::write(&baseline_path, base_outcome.json()).unwrap();

    let responses = run_mcp_frames(&[
        // 1. llmrace_race with format: "json" + loose passing SLO
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "llmrace_race", "arguments": {
                "providers": ["mock"], "runs": 1, "warmup": 0,
                "format": "json",
                "slo": {"max_ttfb_p95_ms": 60000, "max_error_rate": 0.5}
            }}
        }),
        // 2. llmrace_race with format: "json" + impossible SLO -> isError: true
        json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "llmrace_race", "arguments": {
                "providers": ["mock"], "runs": 1, "warmup": 0,
                "format": "json",
                "slo": {"min_goodput_tps": 1000000000.0}
            }}
        }),
        // 3. llmrace_race markdown with impossible SLO -> isError: true and no structuredContent
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "llmrace_race", "arguments": {
                "providers": ["mock"], "runs": 1, "warmup": 0,
                "slo": {"min_goodput_tps": 1000000000.0}
            }}
        }),
        // 4. llmrace_gate with format: "json" -> pure single JSON object + structuredContent
        json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "llmrace_gate", "arguments": {
                "providers": ["mock"],
                "baseline": baseline_path.to_str().unwrap(),
                "runs": 1, "warmup": 0, "max_regression": 10000.0,
                "format": "json",
                "slo": {"max_ttfb_p95_ms": 60000}
            }}
        }),
        // 5. llmrace_gate with format: "json" + breached SLO -> isError: true
        json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": {"name": "llmrace_gate", "arguments": {
                "providers": ["mock"],
                "baseline": baseline_path.to_str().unwrap(),
                "runs": 1, "warmup": 0, "max_regression": 10000.0,
                "format": "json",
                "slo": {"min_goodput_tps": 1000000000.0}
            }}
        }),
        // 6. Invalid format & unknown SLO field rejected cleanly
        json!({
            "jsonrpc": "2.0", "id": 6, "method": "tools/call",
            "params": {"name": "llmrace_race", "arguments": {
                "providers": ["mock"], "format": "yaml"
            }}
        }),
        json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": {"name": "llmrace_race", "arguments": {
                "providers": ["mock"], "slo": {"unknown_metric": 1}
            }}
        }),
    ])
    .await;

    assert_eq!(responses.len(), 7);

    // 1: race json + passing slo
    let r1 = &responses[0]["result"];
    assert_eq!(r1["isError"], json!(false));
    let text1: Value = serde_json::from_str(r1["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(r1["structuredContent"], text1);
    assert!(text1["providers"].is_array());

    // 2: race json + breaching slo
    let r2 = &responses[1]["result"];
    assert_eq!(r2["isError"], json!(true));
    let text2: Value = serde_json::from_str(r2["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(r2["structuredContent"], text2);
    assert!(!text2["slo_breaches"].as_array().unwrap().is_empty());

    // 3: race markdown + breaching slo -> no structuredContent
    let r3 = &responses[2]["result"];
    assert_eq!(r3["isError"], json!(true));
    assert!(r3.get("structuredContent").is_none());
    assert!(r3["content"][0]["text"].as_str().unwrap().contains("SLO"));

    // 4: gate json pass -> single pure JSON object {report, gate, slo_breaches}
    let r4 = &responses[3]["result"];
    assert_eq!(r4["isError"], json!(false));
    let text4: Value = serde_json::from_str(r4["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(r4["structuredContent"], text4);
    assert!(text4["report"]["providers"].is_array());
    assert_eq!(text4["gate"]["ok"], json!(true));
    assert_eq!(text4["slo_breaches"], json!([]));

    // 5: gate json breach -> isError: true, gate.ok == false, slo_breaches non-empty
    let r5 = &responses[4]["result"];
    assert_eq!(r5["isError"], json!(true));
    let text5: Value = serde_json::from_str(r5["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text5["gate"]["ok"], json!(false));
    assert!(!text5["slo_breaches"].as_array().unwrap().is_empty());

    // 6 & 7: validation errors
    assert_eq!(responses[5]["result"]["isError"], json!(true));
    assert_eq!(responses[6]["result"]["isError"], json!(true));

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn mcp_cancellation_chunked_reads_fifo_and_batch_eof() {
    // Test 1: Live cancellation for integer AND string requestIds, chunked 2-byte reads,
    // queued FIFO requests, and cancellation of a queued request.
    let (mut client_in, server_in) = tokio::io::duplex(64 * 1024);
    let (server_out, client_out) = tokio::io::duplex(64 * 1024);
    let server = tokio::spawn(async move { serve_io(BufReader::new(server_in), server_out).await });
    let mut out_lines = BufReader::new(client_out).lines();

    async fn write_chunked(writer: &mut tokio::io::DuplexStream, msg: &Value) {
        let bytes = format!("{msg}\n").into_bytes();
        for chunk in bytes.chunks(2) {
            writer.write_all(chunk).await.unwrap();
            tokio::task::yield_now().await;
        }
        writer.flush().await.unwrap();
    }

    // Start slow open-loop race with integer id=10 (~9s schedule at 1 rps, 10 runs).
    write_chunked(
        &mut client_in,
        &json!({
            "jsonrpc": "2.0", "id": 10, "method": "tools/call",
            "params": {"name": "llmrace_race", "arguments": {
                "providers": ["mock"], "runs": 10, "warmup": 0, "rps": 1.0
            }}
        }),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;

    // Enqueue ping id=11, ping id=12, cancel queued id=11, then cancel active id=10!
    write_chunked(
        &mut client_in,
        &json!({"jsonrpc": "2.0", "id": 11, "method": "ping"}),
    )
    .await;
    write_chunked(
        &mut client_in,
        &json!({"jsonrpc": "2.0", "id": 12, "method": "ping"}),
    )
    .await;
    write_chunked(
        &mut client_in,
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 11}}),
    )
    .await;
    write_chunked(
        &mut client_in,
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 10}}),
    )
    .await;

    // Expect ONLY id=12 (id=10 cancelled in-flight -> no response; id=11 cancelled in queue -> no response).
    let line1 = tokio::time::timeout(std::time::Duration::from_secs(2), out_lines.next_line())
        .await
        .expect("cancel must abort slow race promptly")
        .unwrap()
        .unwrap();
    let resp1: Value = serde_json::from_str(&line1).unwrap();
    assert_eq!(resp1["id"], json!(12));

    // Now test string requestId cancellation ("req-str-1") + follow-up ping ("req-str-2").
    write_chunked(
        &mut client_in,
        &json!({
            "jsonrpc": "2.0", "id": "req-str-1", "method": "tools/call",
            "params": {"name": "llmrace_race", "arguments": {
                "providers": ["mock"], "runs": 10, "warmup": 0, "rps": 1.0
            }}
        }),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    write_chunked(
        &mut client_in,
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": "req-str-1"}}),
    )
    .await;
    write_chunked(
        &mut client_in,
        &json!({"jsonrpc": "2.0", "id": "req-str-2", "method": "ping"}),
    )
    .await;

    let line2 = tokio::time::timeout(std::time::Duration::from_secs(2), out_lines.next_line())
        .await
        .expect("string requestId cancel must abort promptly")
        .unwrap()
        .unwrap();
    let resp2: Value = serde_json::from_str(&line2).unwrap();
    assert_eq!(resp2["id"], json!("req-str-2"));

    // Close stdin and ensure server exits cleanly.
    drop(client_in);
    assert!(out_lines.next_line().await.unwrap().is_none());
    server.await.unwrap().unwrap();

    // Test 2: Batch EOF draining — pipe race + multiple follow-up pings and close immediately.
    let batch = run_mcp_frames(&[
        json!({
            "jsonrpc": "2.0", "id": 100, "method": "tools/call",
            "params": {"name": "llmrace_race", "arguments": {
                "providers": ["mock"], "runs": 1, "warmup": 0
            }}
        }),
        json!({"jsonrpc": "2.0", "id": 101, "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": 102, "method": "ping"}),
    ])
    .await;
    let ids: Vec<Value> = batch.iter().map(|r| r["id"].clone()).collect();
    assert_eq!(ids, vec![json!(100), json!(101), json!(102)]);
}

#[tokio::test]
async fn mcp_preset_loads_builtin_workload_and_rejects_conflicts() {
    let race = build_race(&json!({
        "providers": ["mock"],
        "preset": "coding",
        "runs": 2,
        "warmup": 0
    }))
    .await
    .expect("preset coding should build");
    let outcome = race.run().await.expect("preset race runs on mock");
    assert!(outcome.json().contains("coding-v1-sql-cte"));

    assert!(
        build_race(&json!({
            "providers": ["mock"],
            "preset": "nonexistent"
        }))
        .await
        .is_err(),
        "unknown preset must be rejected"
    );
    assert!(
        build_race(&json!({
            "providers": ["mock"],
            "preset": "coding",
            "workload": "examples/workloads/short-answer.jsonl"
        }))
        .await
        .is_err(),
        "preset + workload must be mutually exclusive"
    );
}

#[tokio::test]
async fn mcp_pricing_applies_scoped_book_and_fails_closed_without_leaking_config() {
    let mut book = llmrace::cost::PriceBook::new();
    book.insert(
        "mock/mock-1",
        llmrace::cost::TokenRates {
            input: 10.0,
            output: 20.0,
            cache_read: None,
            cache_write: None,
            cache_write_1h: None,
        },
    );
    let race = build_race_with_pricing(
        &json!({
            "providers": ["mock"],
            "runs": 2,
            "warmup": 0
        }),
        &McpPricing::Ready(book),
    )
    .await
    .expect("race builds with scoped PriceBook");
    let outcome = race.run().await.expect("mock race runs");
    let parsed: Value = serde_json::from_str(&outcome.json()).unwrap();
    let cost = parsed["providers"][0]["cost_per_run_usd"]
        .as_f64()
        .expect("scoped PriceBook must price mock lane");
    assert!(cost > 0.0, "expected positive cost, got {cost}");

    let err = build_race_with_pricing(&json!({"providers": ["mock"]}), &McpPricing::ConfigError)
        .await
        .expect_err("ConfigError must fail closed");
    assert!(err.contains("llmrace --doctor"), "{err}");
    assert!(!err.contains('/'), "must not leak filesystem paths: {err}");
}

#[tokio::test]
async fn mcp_images_accept_data_uris_and_strictly_reject_filesystem_paths() {
    let png = llmrace::image::ImageAttachment::from_bytes(&[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00,
    ])
    .unwrap();
    let data_uri = png.to_data_uri();
    let b64_sentinel = png.base64().to_string();

    let text_race = build_race(&json!({
        "providers": ["mock"],
        "prompt": "Describe this image.",
        "runs": 1,
        "warmup": 0
    }))
    .await
    .unwrap();
    let text_out = text_race.run().await.unwrap();

    let img_race = build_race(&json!({
        "providers": ["mock"],
        "prompt": "Describe this image.",
        "images": [data_uri.clone()],
        "runs": 1,
        "warmup": 0
    }))
    .await
    .unwrap();
    let img_out = img_race.run().await.unwrap();

    assert_ne!(text_out.request_sha256, img_out.request_sha256);
    assert!(!img_out.json().contains(&b64_sentinel));
    assert!(!img_out.markdown().contains(&b64_sentinel));

    // Reject file paths, remote URLs, and secret sentinels without echoing them!
    let sentinel_path = "/etc/llmrace-sentinel-host-path.png";
    let path_err = build_race(&json!({
        "providers": ["mock"],
        "images": [sentinel_path]
    }))
    .await
    .err()
    .unwrap();
    assert!(
        path_err.contains("filesystem paths and remote URLs are not permitted over MCP"),
        "{path_err}"
    );
    assert!(
        !path_err.contains(sentinel_path),
        "must not echo rejected input: {path_err}"
    );

    // Reject images + preset / workload
    assert!(build_race(&json!({
        "providers": ["mock"],
        "images": [data_uri.clone()],
        "preset": "coding"
    }))
    .await
    .is_err());

    // Reject > 8 images
    let nine: Vec<String> = (0..9).map(|_| data_uri.clone()).collect();
    assert!(build_race(&json!({
        "providers": ["mock"],
        "images": nine
    }))
    .await
    .is_err());

    // Reject workload JSONL on disk that tries to use relative image file paths over MCP
    let dir = std::env::temp_dir().join(format!("llmrace-mcp-vision-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("local.png"), [0xFF, 0xD8, 0xFF, 0xE0]).unwrap();
    let wl_file = dir.join("wl.jsonl");
    std::fs::write(
        &wl_file,
        r#"{"id":"p1","prompt":"Describe","images":["local.png"]}"#,
    )
    .unwrap();
    let wl_err = build_race(&json!({
        "providers": ["mock"],
        "workload": wl_file.to_str().unwrap()
    }))
    .await
    .err()
    .unwrap();
    assert!(
        wl_err.contains("relative image file paths require loading a workload file from disk"),
        "{wl_err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
