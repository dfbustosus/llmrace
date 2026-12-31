#![cfg(feature = "cli")]

use llmrace::provider::split_model_override;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_TEMP_ID: AtomicUsize = AtomicUsize::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let n = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("llmrace-{label}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn completions_generate_for_every_shell() {
    for shell in ["bash", "zsh", "fish", "powershell", "elvish"] {
        let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .arg("--completions")
            .arg(shell)
            .output()
            .expect("spawn llmrace");
        assert!(
            out.status.success(),
            "{shell} should succeed (status={:?}, stderr={})",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.len() > 200,
            "{shell} output too small: {}",
            stdout.len()
        );
    }
}

#[test]
fn completions_reject_unknown_shell() {
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--completions")
        .arg("ksh")
        .output()
        .expect("spawn llmrace");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("unknown shell"), "{stderr}");
}

#[test]
fn man_page_is_roff() {
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--man")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "status={:?}, stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let man = String::from_utf8_lossy(&out.stdout);
    assert!(man.contains(".TH llmrace 1"));
    assert!(man.contains(".SH NAME"));
    assert!(man.contains("baseline"));
}

#[test]
fn price_overrides_parse_and_apply() {
    let ok = llmrace::cost::parse_override("openai/gpt-4o-mini=1.25:5").unwrap();
    assert_eq!(ok, ("openai/gpt-4o-mini".into(), 1.25, 5.0));

    for bad in ["nope", "a=b", "a=1:x", "a=-1:2", "a=1:-2"] {
        assert!(llmrace::cost::parse_override(bad).is_err(), "{bad}");
    }

    llmrace::cost::set_overrides(vec![("custom/unlisted".into(), 3.0, 9.0)]);
    assert_eq!(
        llmrace::cost::pricing("custom", "unlisted"),
        Some((3.0, 9.0))
    );
    assert!(llmrace::cost::parse_override("openai/gpt-4o-mini=0.15:0.60:0.075").is_err());

    let cached = llmrace::cost::parse_price_override("openai/gpt-4o-mini=0.15:0.60:0.075").unwrap();
    assert_eq!(cached.rates.cache_read, Some(0.075));
    assert!(cached.rates.cache_write.is_none());
    let full =
        llmrace::cost::parse_price_override("anthropic/claude-sonnet-4-5=3:15:0.3:3.75:6").unwrap();
    assert_eq!(full.rates.cache_write, Some(3.75));
    assert_eq!(full.rates.cache_write_1h, Some(6.0));
    assert!(llmrace::cost::parse_price_override("a=1:2:3:4:5:6").is_err());
    assert!(llmrace::cost::parse_price_override("a=1:2::4").is_err());
    assert!(llmrace::cost::parse_price_override("a=nan:1").is_err());
}

#[test]
fn subms_ttfb_renders_as_less_than_one() {
    assert_eq!(llmrace::stats::fmt_ms(0.4), "<1");
    assert_eq!(llmrace::stats::fmt_ms(0.0), "0");
    assert_eq!(llmrace::stats::fmt_ms(14.2), "14");
}

#[test]
fn list_json_and_doctor_json_are_valid_json() {
    let list = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args(["--list", "--json"])
        .output()
        .unwrap();
    assert!(list.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
    let ids: Vec<&str> = parsed
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"openai"));
    assert!(ids.contains(&"ollama"));
    assert!(ids.len() >= 14);

    let doctor = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args(["--doctor", "--json"])
        .output()
        .unwrap();
    assert!(doctor.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&doctor.stdout).unwrap();
    let names: Vec<&str> = parsed
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"config"));
    assert!(names.contains(&"history"));
}

#[test]
fn model_overrides_parse_correctly() {
    assert_eq!(
        split_model_override("ollama=llama3.2:1b"),
        Some(("ollama".into(), "llama3.2:1b".into()))
    );
    assert_eq!(split_model_override("gpt-4o-mini"), None);
    assert_eq!(split_model_override("ollama="), None);
    assert_eq!(split_model_override("=model"), None);
}

#[test]
fn per_provider_model_flag_targets_one_lane() {
    let dir = unique_temp_dir("pm");
    let out_path = dir.join("pm.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "-m",
            "mock=custom-model-9",
            "--json",
            "--out",
        ])
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json_path = out_path.with_extension("json");
    let raw = std::fs::read_to_string(&json_path)
        .unwrap_or_else(|_| panic!("expected json report at {}", json_path.display()));
    let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed["providers"][0]["model"], "custom-model-9");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn global_model_flag_applies_to_all_lanes() {
    let dir = unique_temp_dir("gm");
    let out_path = dir.join("gm.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "-m",
            "gpt-4o-mini",
            "--json",
            "--out",
        ])
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "status={:?}, stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let json_path = out_path.with_extension("json");
    let raw = std::fs::read_to_string(&json_path).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(parsed["providers"][0]["model"], "gpt-4o-mini");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn init_creates_config_and_fails_on_existing() {
    let dir = unique_temp_dir("init");

    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--init")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dir.join("llmrace.toml").exists());
    let config = std::fs::read_to_string(dir.join("llmrace.toml")).unwrap();
    assert!(config.contains("[profiles.fast]"));
    assert!(config.contains("[profiles.ci]"));

    let dup = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--init")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!dup.status.success());
    assert!(String::from_utf8_lossy(&dup.stderr).contains("already exists"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn init_ci_creates_github_workflow_and_fails_on_existing() {
    let dir = unique_temp_dir("init-ci");

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_llmrace"));
    cmd.arg("--init-ci").current_dir(&dir);
    for spec in llmrace::provider::ProviderSpec::registry() {
        if let Some(env_name) = &spec.api_key_env {
            cmd.env_remove(env_name.as_ref());
        }
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let wf_path = dir.join(".github/workflows/llmrace-gate.yml");
    assert!(wf_path.exists());
    let yaml = std::fs::read_to_string(&wf_path).unwrap();
    assert!(yaml.contains("dfbustosus/llmrace-action@v1"), "{yaml}");
    assert!(
        yaml.contains("providers: \"mock=mock-fast mock=mock-steady\""),
        "{yaml}"
    );
    assert!(yaml.contains("pull-requests: write"), "{yaml}");

    // Second call refuses to overwrite existing workflow.
    let dup = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--init-ci")
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!dup.status.success());
    assert!(String::from_utf8_lossy(&dup.stderr).contains("already exists"));

    // With a cloud API key set, emits secret reference (never raw key value).
    let dir_key = unique_temp_dir("init-ci-key");
    let mut cmd_key = Command::new(env!("CARGO_BIN_EXE_llmrace"));
    cmd_key.arg("--init-ci").current_dir(&dir_key);
    for spec in llmrace::provider::ProviderSpec::registry() {
        if let Some(env_name) = &spec.api_key_env {
            cmd_key.env_remove(env_name.as_ref());
        }
    }
    cmd_key.env("OPENAI_API_KEY", "sk-test-never-write-this");
    let out_key = cmd_key.output().unwrap();
    assert!(
        out_key.status.success(),
        "{}",
        String::from_utf8_lossy(&out_key.stderr)
    );
    let yaml_key =
        std::fs::read_to_string(dir_key.join(".github/workflows/llmrace-gate.yml")).unwrap();
    assert!(yaml_key.contains("providers: \"openai\""), "{yaml_key}");
    assert!(
        yaml_key.contains("OPENAI_API_KEY: ${{ secrets.OPENAI_API_KEY }}"),
        "{yaml_key}"
    );
    assert!(!yaml_key.contains("sk-test-never-write-this"), "{yaml_key}");

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir_key);
}

#[test]
fn import_workload_csv_cli_converts_to_valid_jsonl() {
    let dir = unique_temp_dir("import-csv");
    let csv_path = dir.join("evals.csv");
    let out_path = dir.join("workload.jsonl");
    std::fs::write(
        &csv_path,
        "id,prompt,expect,match\nmath,What is 2+2?,4,exact\ncode,\"Say, hello\",hello,contains\n",
    )
    .unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args(["--import-workload"])
        .arg(&csv_path)
        .args(["--out"])
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let jsonl = std::fs::read_to_string(&out_path).unwrap();
    let parsed = llmrace::workload::parse(&jsonl).unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].id, "math");
    assert_eq!(parsed[1].prompt, "Say, hello");
    assert_eq!(
        parsed[1].expect_match,
        llmrace::workload::ExpectMatch::Contains
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quiet_mode_suppresses_output() {
    let dir = unique_temp_dir("quiet");
    let out_path = dir.join("quiet.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock", "--no-tui", "--quiet", "-n", "1", "--warmup", "0", "--out",
        ])
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "status={:?}, stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stdout.contains("🏁"),
        "quiet must suppress banner: {stdout}"
    );
    assert!(
        !stdout.contains("✓ mock"),
        "quiet must suppress progress: {stdout}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn max_ttfb_gate_fails_and_passes() {
    let dir = unique_temp_dir("max-ttfb");
    let fail = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "--quiet",
            "-n",
            "1",
            "--warmup",
            "0",
            "--max-ttfb",
            "1",
        ])
        .output()
        .unwrap();
    assert!(!fail.status.success(), "TTFB ~14ms must fail a 1ms gate");
    let stderr = String::from_utf8_lossy(&fail.stderr);
    assert!(stderr.contains("TTFB GATE FAILED"), "{stderr}");
    assert!(stderr.contains("mock"), "{stderr}");

    let pass = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "--quiet",
            "-n",
            "1",
            "--warmup",
            "0",
            "--max-ttfb",
            "1000",
        ])
        .output()
        .unwrap();
    assert!(pass.status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn provider_model_positional_races_named_model() {
    let dir = unique_temp_dir("positional");
    let out_path = dir.join("positional.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock=demo-model")
        .arg("--no-tui")
        .arg("-n")
        .arg("1")
        .arg("--warmup")
        .arg("0")
        .arg("--json")
        .arg("--out")
        .arg(&out_path)
        .output()
        .expect("spawn llmrace");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json =
        std::fs::read_to_string(out_path.with_extension("json")).expect("json report written");
    assert!(json.contains("demo-model"), "{json}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn same_provider_twice_races_two_models() {
    let dir = unique_temp_dir("twice");
    let out_path = dir.join("twice.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock=model-a")
        .arg("mock=model-b")
        .arg("--no-tui")
        .arg("-n")
        .arg("1")
        .arg("--warmup")
        .arg("0")
        .arg("--json")
        .arg("--out")
        .arg(&out_path)
        .output()
        .expect("spawn llmrace");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json =
        std::fs::read_to_string(out_path.with_extension("json")).expect("json report written");
    assert!(json.contains("model-a"), "{json}");
    assert!(json.contains("model-b"), "{json}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn positional_with_unknown_provider_errors() {
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("bogus=model-x")
        .arg("--no-tui")
        .output()
        .expect("spawn llmrace");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("unknown provider"), "{stderr}");
}

#[test]
fn api_keys_never_leak_into_reports() {
    // A distinctive fake key: if any output path ever echoes environment
    // values, this test catches it.
    const MARKER: &str = "sk-LEAK-MARKER-do-not-print";
    let dir = unique_temp_dir("leak");
    let out_path = dir.join("leak.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .env("OPENAI_API_KEY", MARKER)
        .arg("mock")
        .arg("--no-tui")
        .arg("-n")
        .arg("1")
        .arg("--warmup")
        .arg("0")
        .arg("--json")
        .arg("--csv")
        .arg("--html")
        .arg("--out")
        .arg(&out_path)
        .output()
        .expect("spawn llmrace");
    assert!(
        out.status.success(),
        "status={:?}, stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains(MARKER), "key leaked to stdout");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains(MARKER), "key leaked to stderr");
    for ext in ["md", "json", "csv", "html"] {
        let path = out_path.with_extension(ext);
        if let Ok(content) = std::fs::read_to_string(&path) {
            assert!(!content.contains(MARKER), "key leaked into {ext} report");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn man_page_renders() {
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--man")
        .output()
        .expect("spawn llmrace");
    assert!(
        out.status.success(),
        "status={:?}, stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains(".TH"),
        "roff header expected: {} bytes",
        stdout.len()
    );
    assert!(stdout.contains("llmrace"));
}

#[test]
fn doctor_json_is_structured() {
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--doctor")
        .arg("--json")
        .output()
        .expect("spawn llmrace");
    assert!(
        out.status.success(),
        "status={:?}, stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
    let checks = parsed.as_array().expect("array of checks");
    assert!(!checks.is_empty());
    assert!(checks
        .iter()
        .all(|c| c.get("name").is_some() && c.get("status").is_some()));
}

#[test]
fn trend_with_empty_history_renders_hint() {
    // XDG_DATA_HOME pointed at an empty temp dir — no history exists there
    let dir = unique_temp_dir("empty");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .env("XDG_DATA_HOME", &dir)
        .arg("--trend")
        .output()
        .expect("spawn llmrace");
    assert!(
        out.status.success(),
        "status={:?}, stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("no history yet"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compare_with_missing_file_errors() {
    let dir = unique_temp_dir("missing-compare");
    let arg = format!(
        "{},{}",
        dir.join("does-not-exist-a.json").display(),
        dir.join("does-not-exist-b.json").display()
    );
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--compare")
        .arg(&arg)
        .output()
        .expect("spawn llmrace");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("reading"), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn watch_mode_runs_records_and_exits_cleanly_on_sigint() {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let dir = unique_temp_dir("watch-test");
    let data_dir = dir.join("data");
    let out_path = dir.join("watch.md");

    let mut child = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock")
        .arg("--watch")
        .arg("--every")
        .arg("1")
        .arg("-n")
        .arg("1")
        .arg("--warmup")
        .arg("0")
        .arg("--record")
        .env("XDG_DATA_HOME", &data_dir)
        .arg("--out")
        .arg(&out_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn llmrace --watch");

    // let at least one round finish, then interrupt
    std::thread::sleep(Duration::from_secs(3));
    let status = Command::new("kill")
        .arg("-INT")
        .arg(child.id().to_string())
        .status()
        .expect("send SIGINT");

    assert!(status.success(), "kill -INT should succeed");
    let deadline = Instant::now() + Duration::from_secs(25);
    let out = loop {
        if let Ok(Some(_)) = child.try_wait() {
            break child.wait_with_output().expect("collect output");
        }
        assert!(
            Instant::now() < deadline,
            "watch did not exit after SIGINT (watchdog)"
        );
        std::thread::sleep(Duration::from_millis(300));
        if Instant::now() > deadline - Duration::from_secs(20) {
            let _ = Command::new("kill")
                .arg("-9")
                .arg(child.id().to_string())
                .status();
        }
    };

    assert!(
        out.status.success(),
        "graceful exit expected, got {:?} — {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("session:"), "{stdout}");
    assert!(stdout.contains("interrupted"), "{stdout}");

    let report = std::fs::read_to_string(&out_path).expect("final report written");
    assert!(report.contains("llmrace report"), "{report}");

    let history_path = data_dir.join("llmrace/history.jsonl");
    let mut history = String::new();
    std::fs::File::open(&history_path)
        .expect("history recorded")
        .read_to_string(&mut history)
        .unwrap();
    assert!(history.contains("\"provider\":\"mock\""), "{history}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tools_conflicts_with_sweep() {
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock")
        .arg("--tools")
        .arg("--sweep")
        .arg("short,json")
        .arg("--no-tui")
        .output()
        .expect("spawn llmrace");
    assert!(!out.status.success(), "conflicting flags must be rejected");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("cannot be used with"), "{stderr}");
}

#[test]
fn schema_is_valid_json_and_matches_reports() {
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--schema")
        .output()
        .expect("spawn llmrace");
    assert!(
        out.status.success(),
        "status={:?}, stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let schema: serde_json::Value = serde_json::from_str(&stdout).expect("schema is valid JSON");
    assert_eq!(
        schema["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );

    // every top-level required property exists in the schema, and every
    // top-level key a real report emits is described by it
    let dir = unique_temp_dir("schema");
    let out_path = dir.join("schema.md");
    let report = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock")
        .arg("--no-tui")
        .arg("-n")
        .arg("1")
        .arg("--warmup")
        .arg("0")
        .arg("--json")
        .arg("--out")
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(report.status.success());
    let json_path = out_path.with_extension("json");
    let generated: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    for key in generated.as_object().unwrap().keys() {
        assert!(
            schema["properties"].as_object().unwrap().contains_key(key),
            "schema is missing report key '{key}'"
        );
    }
    for key in schema["required"].as_array().unwrap() {
        assert!(
            generated
                .as_object()
                .unwrap()
                .contains_key(key.as_str().unwrap()),
            "report is missing required key '{}'",
            key
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ramp_runs_phases_and_writes_curve() {
    let dir = unique_temp_dir("ramp");
    let out_path = dir.join("ramp.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock")
        .arg("--ramp")
        .arg("1,2")
        .arg("--no-tui")
        .arg("-n")
        .arg("1")
        .arg("--warmup")
        .arg("0")
        .arg("--json")
        .arg("--out")
        .arg(&out_path)
        .output()
        .expect("spawn llmrace");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let md = std::fs::read_to_string(&out_path).unwrap();
    assert!(md.contains("Saturation curve"), "{md}");
    assert!(md.contains("c=1"), "{md}");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_path.with_extension("json")).unwrap())
            .unwrap();
    assert_eq!(json["mode"], "ramp");
    let ramp = json["ramp"].as_array().unwrap();
    assert_eq!(ramp[0]["provider"], "mock");
    // mock concurrency scales linearly: c=2 roughly doubles c=1
    let tps = ramp[0]["tokens_per_sec_by_concurrency"]
        .as_object()
        .unwrap();
    let one = tps["1"].as_f64().unwrap();
    let two = tps["2"].as_f64().unwrap();
    assert!(two > one * 1.8, "expected ~2x scaling: {one} -> {two}");
    assert_eq!(ramp[0]["peak_concurrency"], 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn repeat_runs_n_times_and_writes_a_markdown_summary() {
    let dir = unique_temp_dir("repeat");
    let out_path = dir.join("repeat.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock", "--repeat", "3", "--no-tui", "-n", "2", "--warmup", "0",
        ])
        .arg("--out")
        .arg(&out_path)
        .output()
        .expect("spawn llmrace");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let md = std::fs::read_to_string(&out_path).unwrap();
    assert!(md.contains("Repeat summary"), "{md}");
    assert!(md.contains("3 of 3"), "{md}");
    let lane = md
        .lines()
        .find(|l| l.starts_with("| mock"))
        .unwrap_or_else(|| panic!("no mock lane row in {md}"));
    assert!(lane.contains("| 3/3 |"), "{lane}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn repeat_refuses_to_overwrite_non_markdown_files_and_caps_planned_requests() {
    let dir = unique_temp_dir("repeat-guard");
    for name in ["llmrace.toml", "history.jsonl", "baseline"] {
        let path = dir.join(name);
        std::fs::write(&path, "precious").unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .args([
                "mock", "--repeat", "2", "--no-tui", "-n", "1", "--warmup", "0",
            ])
            .arg("--out")
            .arg(&path)
            .output()
            .expect("spawn llmrace");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "precious",
            "{name}"
        );
    }
    let capped = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock", "--repeat", "20", "--no-tui", "-n", "20000", "--warmup", "0",
        ])
        .output()
        .expect("spawn llmrace");
    assert!(!capped.status.success());
    assert!(
        String::from_utf8_lossy(&capped.stderr).contains("limit 50000"),
        "{}",
        String::from_utf8_lossy(&capped.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn repeat_never_overwrites_a_structured_out_path() {
    let dir = unique_temp_dir("repeat-out");
    let json_path = dir.join("keep.json");
    std::fs::write(&json_path, "{\"keep\":true}").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock", "--repeat", "2", "--no-tui", "-n", "1", "--warmup", "0",
        ])
        .arg("--out")
        .arg(&json_path)
        .output()
        .expect("spawn llmrace");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&json_path).unwrap(),
        "{\"keep\":true}"
    );
    let md = std::fs::read_to_string(dir.join("keep.md")).unwrap();
    assert!(md.contains("Repeat summary"), "{md}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn repeat_rejects_out_of_range_and_conflicting_options() {
    for args in [
        vec!["--repeat", "1"],
        vec!["--repeat", "21"],
        vec!["--repeat", "2", "--json"],
        vec!["--repeat", "2", "--max-ttfb", "1"],
        vec!["--repeat", "2", "--duration", "5"],
        vec!["--repeat", "2", "--baseline", "x.json"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .arg("mock")
            .args(&args)
            .arg("--no-tui")
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?} must be rejected");
    }
}

#[test]
fn repeat_exits_nonzero_when_every_lane_fails() {
    let dir = unique_temp_dir("repeat-dead");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "--endpoint",
            "http://127.0.0.1:9/v1/chat/completions",
            "--provider-name",
            "dead",
            "--repeat",
            "2",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--timeout",
            "2",
            "--retries",
            "0",
        ])
        .arg("--out")
        .arg(dir.join("dead.md"))
        .output()
        .expect("spawn llmrace");
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ramp_conflicts_and_validation() {
    let conflict = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock")
        .arg("--ramp")
        .arg("1,2")
        .arg("-c")
        .arg("4")
        .arg("--no-tui")
        .output()
        .unwrap();
    assert!(!conflict.status.success());

    for bad in ["0,2", "1", "1,x"] {
        let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .arg("mock")
            .arg("--ramp")
            .arg(bad)
            .arg("--no-tui")
            .output()
            .unwrap();
        assert!(!out.status.success(), "--ramp {bad} must be rejected");
    }
}

#[test]
fn json_report_carries_the_gate_verdict() {
    let dir = unique_temp_dir("verdict");
    let baseline = dir.join("baseline.md");
    let again = dir.join("again.md");
    let record = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock", "--no-tui", "-n", "2", "--warmup", "0", "--quiet", "--json", "--out",
        ])
        .arg(&baseline)
        .output()
        .unwrap();
    assert!(
        record.status.success(),
        "{}",
        String::from_utf8_lossy(&record.stderr)
    );
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(baseline.with_extension("json")).unwrap())
            .unwrap();
    assert!(recorded.get("regression").is_none());

    let gate = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock",
            "--no-tui",
            "-n",
            "2",
            "--warmup",
            "0",
            "--quiet",
            "--json",
            "--max-regression",
            "10000",
            "--baseline",
        ])
        .arg(baseline.with_extension("json"))
        .arg("--out")
        .arg(&again)
        .output()
        .unwrap();
    assert!(
        gate.status.success(),
        "{}",
        String::from_utf8_lossy(&gate.stderr)
    );
    let body: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(again.with_extension("json")).unwrap())
            .unwrap();
    assert_eq!(body["regression"]["ok"], true);
    assert_eq!(body["regression"]["request_mismatch"], false);
    assert!(body["regression"]["failures"]
        .as_array()
        .unwrap()
        .is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn baseline_gate_end_to_end_passes_on_stable_provider() {
    // mock is deterministic: a baseline recorded now gates a replay cleanly
    let dir = unique_temp_dir("baseline-e2e");
    let baseline_path = dir.join("baseline.json");
    let md_path = dir.join("report.md");

    let record = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock")
        .arg("--no-tui")
        .arg("-n")
        .arg("3")
        .arg("--warmup")
        .arg("0")
        .arg("--json")
        .arg("--out")
        .arg(&md_path)
        .output()
        .unwrap();
    assert!(record.status.success());
    let baseline_json = md_path.with_extension("json");
    std::fs::rename(&baseline_json, &baseline_path).unwrap();

    // This test exercises gate MECHANICS (record → replay → verdict), not
    // statistics: under CI load the mock's timing varies across processes,
    // and a threshold of 15% can be breached *significantly*. A threshold
    // no measurement can reach keeps the test deterministic while still
    // proving p-value rendering and the pass verdict.
    let gate = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock")
        .arg("--no-tui")
        .arg("-n")
        .arg("3")
        .arg("--warmup")
        .arg("0")
        .arg("--baseline")
        .arg(&baseline_path)
        .arg("--max-regression")
        .arg("10000")
        .arg("--require-significance")
        .arg("--quiet")
        .arg("--out")
        .arg(&md_path)
        .output()
        .unwrap();
    assert!(
        gate.status.success(),
        "gate mechanics must pass with an unreachable threshold: {}",
        String::from_utf8_lossy(&gate.stderr)
    );
    let stdout = String::from_utf8_lossy(&gate.stdout);
    assert!(
        stdout.contains("no regressions beyond threshold"),
        "gate must print the pass verdict: {stdout}"
    );
    assert!(stdout.contains("p="), "p-values rendered: {stdout}");
    let md = std::fs::read_to_string(&md_path).unwrap();
    assert!(
        md.contains("## Regression"),
        "the markdown report carries the gate verdict: {md}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn watch_resolves_model_per_lane() {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let dir = unique_temp_dir("watch-models");
    let data_dir = dir.join("data");
    let out_path = dir.join("watch-models.md");

    let mut child = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock=model-a")
        .arg("mock=model-b")
        .arg("--watch")
        .arg("--every")
        .arg("1")
        .arg("-n")
        .arg("1")
        .arg("--warmup")
        .arg("0")
        .arg("--record")
        .env("XDG_DATA_HOME", &data_dir)
        .arg("--out")
        .arg(&out_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn llmrace --watch");

    std::thread::sleep(Duration::from_secs(3));
    let _ = Command::new("kill")
        .arg("-INT")
        .arg(child.id().to_string())
        .status();
    let deadline = Instant::now() + Duration::from_secs(25);
    let out = loop {
        if let Ok(Some(_)) = child.try_wait() {
            break child.wait_with_output().expect("collect output");
        }
        assert!(Instant::now() < deadline, "watchdog: watch did not exit");
        std::thread::sleep(Duration::from_millis(300));
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // both lanes must have raced (and recorded) their OWN model
    let history = std::fs::read_to_string(data_dir.join("llmrace/history.jsonl")).unwrap();
    assert!(history.contains("\"model\":\"model-a\""), "{history}");
    assert!(history.contains("\"model\":\"model-b\""), "{history}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn out_dash_streams_markdown_to_stdout() {
    let dir = unique_temp_dir("out-dash-stdout");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .arg("mock")
        .arg("--no-tui")
        .arg("-n")
        .arg("1")
        .arg("--warmup")
        .arg("0")
        .arg("--quiet")
        .arg("--out")
        .arg("-")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "status={:?}, stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("# 🏁 llmrace report"), "{stdout}");
    assert!(stdout.contains("| 1 | mock |"), "{stdout}");
    // no report file named '-' left behind
    assert!(!dir.join("-").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn non_tty_stdout_falls_back_to_headless() {
    // cargo test pipes stdout, so the TUI is impossible here: without the
    // fallback this invocation used to garble or fail on a pipe
    let dir = unique_temp_dir("tty");
    let out_path = dir.join("tty.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock")
        .arg("-n")
        .arg("1")
        .arg("--warmup")
        .arg("0")
        .arg("--out")
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "piped stdout must run headless: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("headless"), "note expected: {stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn short_help_lists_common_options_and_points_to_the_rest() {
    let help = |flag: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .arg(flag)
            .output()
            .expect("spawn llmrace help");
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let short = help("-h");
    for flag in [
        "--prompt",
        "--workload",
        "--preset",
        "--demo",
        "--local",
        "--runs",
        "--concurrency",
        "--model",
        "--max-tokens",
        "--ui",
        "--winner",
        "--judge",
        "--rubric",
        "--no-tui",
        "--json",
        "--html",
        "--card",
        "--out",
        "--baseline",
        "--slo",
        "--init-ci",
        "--record",
        "--mcp",
        "--list",
        "--list-presets",
        "--doctor",
    ] {
        assert!(
            short.split_whitespace().any(|word| word == flag),
            "-h must list {flag}:\n{short}"
        );
    }
    assert!(!short.contains("--ramp-rps"), "{short}");
    assert!(short.contains("llmrace --help"), "{short}");
    assert!(short.contains("llmrace --demo"), "{short}");
    let long = help("--help");
    assert!(long.contains("--ramp-rps"), "{long}");
    assert!(!long.contains("These are the common options"), "{long}");
}

#[test]
fn missing_keys_stop_the_race_early_unless_a_report_is_expected() {
    let dir = std::env::temp_dir().join(format!("llmrace-nokey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let race = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .current_dir(&dir)
            .env_remove("GROQ_API_KEY")
            .args(args)
            .args(["--no-tui", "-n", "1", "--warmup", "0"])
            .output()
            .expect("spawn llmrace");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    let (code, stdout, stderr) = race(&["groq"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("nothing to race"), "{stderr}");
    assert!(stderr.contains("GROQ_API_KEY is not set"), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(!dir.join("llmrace-report.md").exists());

    // CI reads the JUnit file even when nothing could run.
    let (code, _, stderr) = race(&["groq", "--junit"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("GROQ_API_KEY is not set"), "{stderr}");
    assert!(dir.join("llmrace-report.xml").exists());

    // One lane without a key does not stop the others, but says so up front.
    let (code, stdout, stderr) = race(&["groq", "mock"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        stderr.contains("GROQ_API_KEY is not set, so groq will fail"),
        "{stderr}"
    );
    assert!(stdout.contains("2 providers \u{d7} 1 round "), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_contract_every_documented_flag_exists() {
    // The README stability policy declares CLI flags a contract. This test
    // is that contract, mechanically: removing or renaming any flag below
    // fails CI. Add new flags here when they are documented.
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--help")
        .output()
        .unwrap();
    let help = String::from_utf8_lossy(&out.stdout);
    let flags = [
        "--prompt",
        "--prompt-file",
        "--runs",
        "--warmup",
        "--warmup-mode",
        "--wire",
        "--duration",
        "--concurrency",
        "--model",
        "--max-tokens",
        "--temperature",
        "--top-p",
        "--seed",
        "--reproducible",
        "--system",
        "--json-output",
        "--response-schema",
        "--timeout",
        "--retries",
        "--ramp",
        "--repeat",
        "--endpoint",
        "--provider-name",
        "--api-key-env",
        "--no-tui",
        "--json",
        "--csv",
        "--html",
        "--junit",
        "--sarif",
        "--baseline",
        "--max-regression",
        "--require-significance",
        "--max-ttfb",
        "--out",
        "--record",
        "--storage",
        "--trend",
        "--dashboard",
        "--days",
        "--histogram",
        "--tools",
        "--push-gateway",
        "--watch",
        "--every",
        "--alert-rounds",
        "--sweep",
        "--profile",
        "--list",
        "--doctor",
        "--quiet",
        "--init",
        "--price",
        "--price-file",
        "--completions",
        "--man",
        "--schema",
        "--models",
        "--compare",
        "--merge",
        "--mcp",
        "--region",
        "--winner",
        "--weights",
        "--recommend",
        "--suite",
        "--prom-output",
        "--alert-webhook",
        "--notify-desktop",
        "--alert-test",
        "--version-json",
    ];
    let missing: Vec<&str> = flags
        .iter()
        .filter(|f| !help.contains(*f))
        .copied()
        .collect();
    assert!(
        missing.is_empty(),
        "CLI contract broken, missing: {missing:?}"
    );
}

#[test]
fn prom_output_writes_text_format_file() {
    let dir = unique_temp_dir("prom-output");
    let path = dir.join("metrics.prom");
    let out_md = dir.join("report.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .arg("mock")
        .arg("--no-tui")
        .arg("-n")
        .arg("1")
        .arg("--warmup")
        .arg("0")
        .arg("--quiet")
        .arg("--out")
        .arg(&out_md)
        .arg("--prom-output")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "status={:?}, stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let body = std::fs::read_to_string(&path).unwrap();
    assert!(body.contains("llmrace_ttfb_ms{provider=\"mock\""), "{body}");
    assert!(body.contains("llmrace_tokens_per_second{"), "{body}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn suite_runs_multiple_races_and_writes_combined_report() {
    let dir = unique_temp_dir("suite");
    let suite_path = dir.join("suite-test.toml");
    let out_path = dir.join("suite-out.md");
    std::fs::write(
        &suite_path,
        r#"
[[suite]]
name = "quick"
description = "fast check"
providers = ["mock"]
runs = 1
warmup = 0
prompt = "hello"

[[suite]]
name = "sat"
description = "concurrent"
providers = ["mock"]
runs = 1
warmup = 0
concurrency = 4
prompt = "count"
"#,
    )
    .unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--suite")
        .arg(&suite_path)
        .arg("--quiet")
        .arg("--out")
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let suite_report = dir.join("suite-out-suite.md");
    let body = std::fs::read_to_string(&suite_report).unwrap();
    assert!(body.contains("## quick"), "{body}");
    assert!(body.contains("## sat"), "{body}");
    assert!(body.contains("fast check"), "{body}");
    assert!(body.contains("concurrent"), "{body}");
    assert!(
        !body.contains("1 failed"),
        "no suite failures expected: {body}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn recommend_json_is_structured() {
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--recommend")
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "status={:?}, stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
    assert_eq!(parsed["mode"], "recommend");
    assert!(parsed["providers"].as_array().is_some());
}

#[test]
fn sampling_flags_are_stamped_and_out_of_range_values_fail() {
    let dir = unique_temp_dir("sampling");
    let path = dir.join("sampling.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("mock")
        .arg("--no-tui")
        .arg("-n")
        .arg("1")
        .arg("--warmup")
        .arg("0")
        .arg("--quiet")
        .arg("--json")
        .arg("--html")
        .arg("--temperature")
        .arg("0")
        .arg("--top-p")
        .arg("1")
        .arg("--seed")
        .arg("7")
        .arg("--system")
        .arg("Be brief.")
        .arg("--out")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json_path = path.with_extension("json");
    let body = std::fs::read_to_string(&json_path).unwrap();
    assert!(body.contains("\"temperature\": 0.0"), "{body}");
    assert!(body.contains("\"top_p\": 1.0"), "{body}");
    assert!(body.contains("\"seed\": 7"), "{body}");
    assert!(body.contains("Be brief."), "{body}");
    let md = std::fs::read_to_string(&path).unwrap();
    assert!(md.contains("**Sampling**:"), "{md}");
    assert!(md.contains("temperature 0"), "{md}");
    let html = std::fs::read_to_string(path.with_extension("html")).unwrap();
    assert!(html.contains("temperature 0"), "{html}");
    let _ = std::fs::remove_dir_all(&dir);

    let bad = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock",
            "--temperature",
            "9",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
        ])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    let err = String::from_utf8_lossy(&bad.stderr);
    assert!(err.contains("temperature"), "{err}");
}

#[test]
fn reproducible_fills_only_the_sampling_controls_still_unset() {
    let dir = unique_temp_dir("repro");
    let report = dir.join("race.json");
    let run = |extra: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_llmrace"));
        cmd.current_dir(&dir).args([
            "mock", "--no-tui", "-n", "1", "--warmup", "0", "--quiet", "--json", "--out",
        ]);
        cmd.arg(&report);
        cmd.args(extra);
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::read_to_string(report.with_extension("json")).unwrap()
    };
    let pinned_body = run(&["--reproducible"]);
    assert!(
        pinned_body.contains("\"temperature\": 0.0"),
        "{pinned_body}"
    );
    assert!(pinned_body.contains("\"top_p\": 1.0"), "{pinned_body}");
    assert!(pinned_body.contains("\"seed\": 0"), "{pinned_body}");

    let plain_body = run(&[]);
    assert!(!plain_body.contains("\"temperature\""), "{plain_body}");
    let pinned_hash = serde_json::from_str::<serde_json::Value>(&pinned_body).unwrap();
    let plain_hash = serde_json::from_str::<serde_json::Value>(&plain_body).unwrap();
    assert_ne!(pinned_hash["request_sha256"], plain_hash["request_sha256"]);

    let kept_body = run(&["--reproducible", "--temperature", "0.2"]);
    assert!(kept_body.contains("\"temperature\": 0.2"), "{kept_body}");
    assert!(kept_body.contains("\"seed\": 0"), "{kept_body}");

    std::fs::write(
        dir.join("llmrace.toml"),
        "[profiles.p]\nproviders = [\"mock\"]\nruns = 1\nwarmup = 0\ntemperature = 0.4\n",
    )
    .unwrap();
    let profile_body = run(&["--profile", "p", "--reproducible"]);
    assert!(
        profile_body.contains("\"temperature\": 0.4"),
        "{profile_body}"
    );
    assert!(profile_body.contains("\"top_p\": 1.0"), "{profile_body}");
    assert!(profile_body.contains("\"seed\": 0"), "{profile_body}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn response_schema_is_loaded_checked_and_stamped() {
    let dir = unique_temp_dir("response-schema");
    let schema_path = dir.join("answer.schema.json");
    std::fs::write(
        &schema_path,
        r#"{"type":"object","required":["city"],"properties":{"city":{"type":"string"}}}"#,
    )
    .unwrap();
    let md_path = dir.join("race.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--quiet",
            "--json",
            "--response-schema",
        ])
        .arg(&schema_path)
        .arg("--out")
        .arg(&md_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json = std::fs::read_to_string(dir.join("race.json")).unwrap();
    assert!(json.contains("\"json_output\": \"schema\""), "{json}");

    std::fs::write(&schema_path, r#"["not","an","object"]"#).unwrap();
    let bad = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--response-schema",
        ])
        .arg(&schema_path)
        .output()
        .unwrap();
    assert!(!bad.status.success(), "a non-object schema must fail");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn alert_test_requires_webhook() {
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--alert-test")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--alert-webhook"), "{stderr}");
}

#[test]
fn out_dash_with_json_and_unquiet_keeps_stdout_pure_markdown() {
    let dir = unique_temp_dir("out-dash");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock", "mock", "--no-tui", "-n", "1", "--warmup", "0", "--winner", "--json", "--out",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stdout.starts_with("# 🏁 llmrace report"),
        "stdout must start with markdown header: {stdout}"
    );
    assert!(
        !stdout.contains("json report saved"),
        "status lines must not pollute stdout markdown: {stdout}"
    );
    assert!(
        !stdout.contains("🏁 llmrace v"),
        "banner must go to stderr when --out - is set: {stdout}"
    );
    assert!(
        stderr.contains("json report saved"),
        "status line expected on stderr: {stderr}"
    );
    let json_raw = std::fs::read_to_string(dir.join("llmrace-report.json")).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_raw).unwrap();
    assert_eq!(parsed["tool"], "llmrace");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn out_json_extension_writes_valid_json_without_json_flag() {
    let dir = unique_temp_dir("out-json");
    let target = dir.join("only.json");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock", "--no-tui", "-n", "1", "--warmup", "0", "--quiet", "--out",
        ])
        .arg(&target)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json_raw = std::fs::read_to_string(&target).unwrap();
    let parsed: serde_json::Value =
        serde_json::from_str(&json_raw).expect("only.json must contain JSON, not markdown");
    assert_eq!(parsed["tool"], "llmrace");
    let md_raw = std::fs::read_to_string(dir.join("only.md")).unwrap();
    assert!(md_raw.contains("# 🏁 llmrace report"), "{md_raw}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sarif_flag_writes_code_scanning_results_for_gate_failures() {
    let dir = unique_temp_dir("sarif");
    let md_path = dir.join("race.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--quiet",
            "--max-ttfb",
            "1",
            "--sarif",
            "--out",
        ])
        .arg(&md_path)
        .output()
        .unwrap();
    assert!(!out.status.success(), "the 1 ms TTFB gate must fail");
    let raw = std::fs::read_to_string(dir.join("race.sarif")).unwrap();
    let log: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(log["version"], "2.1.0");
    assert_eq!(log["runs"][0]["tool"]["driver"]["name"], "llmrace");
    let results = log["runs"][0]["results"].as_array().unwrap();
    assert_eq!(results[0]["ruleId"], "llmrace/ttfb-gate");
    assert!(
        results[0]["message"]["text"]
            .as_str()
            .unwrap()
            .contains("mock"),
        "{raw}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn junit_flag_writes_a_test_report_next_to_the_markdown() {
    let dir = unique_temp_dir("junit");
    let md_path = dir.join("race.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock", "mock", "--no-tui", "-n", "2", "--warmup", "0", "--quiet", "--junit", "--out",
        ])
        .arg(&md_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let xml = std::fs::read_to_string(dir.join("race.xml")).unwrap();
    assert!(xml.contains("<testsuite name=\"mock/mock-1\""), "{xml}");
    assert!(xml.contains("name=\"completion\""), "{xml}");
    assert!(xml.contains("failures=\"0\""), "{xml}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn duration_html_report_uses_actual_runs_not_sentinel() {
    let dir = unique_temp_dir("dur-html");
    let md_path = dir.join("dur.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args([
            "mock",
            "mock",
            "--no-tui",
            "--duration",
            "1",
            "--warmup",
            "0",
            "--quiet",
            "--winner",
            "--html",
            "--out",
        ])
        .arg(&md_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let html = std::fs::read_to_string(dir.join("dur.html")).unwrap();
    assert!(
        !html.contains("100000"),
        "duration sentinel must not leak into HTML report: {html}"
    );
    assert!(html.contains("Podium"), "{html}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn list_json_and_doctor_json_cover_ollama_native_sambanova_and_vllm() {
    let list = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args(["--list", "--json"])
        .output()
        .expect("spawn llmrace --list --json");
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    let providers: serde_json::Value = serde_json::from_slice(&list.stdout).expect("valid json");
    let list_arr = providers.as_array().expect("providers array");

    let find = |id: &str| {
        list_arr
            .iter()
            .find(|p| p["id"] == id)
            .unwrap_or_else(|| panic!("missing provider '{id}' in --list --json"))
    };

    let ollama_native = find("ollama-native");
    assert_eq!(ollama_native["opt_in"], true);
    assert!(ollama_native["api_key_env"].is_null());
    assert_eq!(ollama_native["default_model"], "llama3.2");
    assert_eq!(ollama_native["endpoint"], "http://localhost:11434/api/chat");

    let sambanova = find("sambanova");
    assert_eq!(sambanova["opt_in"], false);
    assert_eq!(sambanova["api_key_env"], "SAMBANOVA_API_KEY");
    assert_eq!(sambanova["default_model"], "gpt-oss-120b");

    let vllm = find("vllm");
    assert_eq!(vllm["opt_in"], true);
    assert!(vllm["api_key_env"].is_null());
    assert_eq!(vllm["default_model"], "default");

    let sglang = find("sglang");
    assert_eq!(sglang["opt_in"], true);
    assert!(sglang["api_key_env"].is_null());
    assert_eq!(sglang["default_model"], "default");

    let mlx = find("mlx");
    assert_eq!(mlx["opt_in"], true);
    assert!(mlx["api_key_env"].is_null());
    assert_eq!(mlx["default_model"], "default_model");

    let doctor = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args(["--doctor", "--json"])
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("GROQ_API_KEY")
        .env_remove("SAMBANOVA_API_KEY")
        .output()
        .expect("spawn llmrace --doctor --json");
    assert!(
        doctor.status.success(),
        "{}",
        String::from_utf8_lossy(&doctor.stderr)
    );
    let checks: serde_json::Value = serde_json::from_slice(&doctor.stdout).expect("valid json");
    let names: Vec<&str> = checks
        .as_array()
        .expect("checks array")
        .iter()
        .map(|c| c["name"].as_str().expect("check name"))
        .collect();
    assert!(
        !names.contains(&"openai-responses"),
        "doctor must not emit an openai-responses check: {names:?}"
    );
    assert_eq!(
        names.iter().filter(|&&n| n == "ollama").count(),
        1,
        "doctor must emit exactly one ollama check: {names:?}"
    );
    assert!(
        !names.contains(&"ollama-native"),
        "doctor must not duplicate ollama as ollama-native: {names:?}"
    );
    assert!(
        names.contains(&"sambanova"),
        "doctor should check sambanova: {names:?}"
    );
    assert!(
        names.contains(&"vllm"),
        "doctor should check local vllm daemon: {names:?}"
    );
    assert!(
        names.contains(&"sglang"),
        "doctor should check local sglang daemon: {names:?}"
    );
    assert!(
        names.contains(&"mlx"),
        "doctor should check local mlx daemon: {names:?}"
    );
}

#[test]
fn wire_ollama_flag_parses_cleanly_on_custom_endpoint() {
    let dir = unique_temp_dir("wire-ollama");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--endpoint",
            "http://127.0.0.1:1/api/chat",
            "--provider-name",
            "local",
            "--wire",
            "ollama",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--timeout",
            "1",
        ])
        .output()
        .expect("spawn llmrace --wire ollama");
    // Clap rejects invalid arguments with exit code 2 and a Usage block;
    // accepting `--wire ollama` proceeds to runtime execution against the closed port.
    assert_ne!(
        out.status.code(),
        Some(2),
        "clap must accept --wire ollama: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("invalid value") && !stderr.contains("Usage:"),
        "unexpected clap parse error: {stderr}"
    );

    // Invalid wire value must still be rejected by clap, listing `ollama`.
    let bad = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--endpoint",
            "http://127.0.0.1:1/api/chat",
            "--provider-name",
            "local",
            "--wire",
            "bogus",
        ])
        .output()
        .expect("spawn llmrace --wire bogus");
    assert_eq!(bad.status.code(), Some(2));
    let bad_stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(bad_stderr.contains("ollama"), "{bad_stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn header_and_auth_header_require_endpoint_and_parse_with_endpoint() {
    let dir = unique_temp_dir("custom-headers-cli");

    // --header without --endpoint must be rejected by clap.
    let no_ep_header = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args(["mock", "--header", "X-Foo:bar"])
        .output()
        .expect("spawn llmrace --header");
    assert_eq!(no_ep_header.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&no_ep_header.stderr);
    assert!(stderr.contains("--endpoint"), "{stderr}");

    // --auth-header without --endpoint must be rejected by clap.
    let no_ep_auth = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args(["mock", "--auth-header", "api-key"])
        .output()
        .expect("spawn llmrace --auth-header");
    assert_eq!(no_ep_auth.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&no_ep_auth.stderr);
    assert!(stderr.contains("--endpoint"), "{stderr}");

    // Valid --endpoint + --provider-name + --auth-header api-key + --header parses cleanly (--help).
    let help = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--endpoint",
            "http://127.0.0.1:1/v1/chat/completions",
            "--provider-name",
            "gw",
            "--auth-header",
            "api-key",
            "--header",
            "X-Route: canary",
            "--help",
        ])
        .output()
        .expect("spawn llmrace --help with custom endpoint flags");
    assert!(
        help.status.success(),
        "{}",
        String::from_utf8_lossy(&help.stderr)
    );
    let help_stdout = String::from_utf8_lossy(&help.stdout);
    assert!(help_stdout.contains("--auth-header"), "{help_stdout}");
    assert!(help_stdout.contains("--header"), "{help_stdout}");

    // Invalid header syntax (missing colon) fails cleanly without leaking the raw secret value.
    let missing_colon = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--endpoint",
            "http://127.0.0.1:1/v1/chat/completions",
            "--provider-name",
            "gw",
            "--auth-header",
            "api-key",
            "--header",
            "missing-colon-secret-token",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
        ])
        .output()
        .expect("spawn llmrace invalid header");
    assert!(!missing_colon.status.success());
    let stderr = String::from_utf8_lossy(&missing_colon.stderr);
    assert!(stderr.contains("invalid header format"), "{stderr}");
    assert!(
        !stderr.contains("missing-colon-secret-token"),
        "invalid header error must not leak raw input: {stderr}"
    );

    // Forbidden framing header (`Host: ...`) fails cleanly without leaking its value.
    let forbidden = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--endpoint",
            "http://127.0.0.1:1/v1/chat/completions",
            "--provider-name",
            "gw",
            "--header",
            "Host: evil.com",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
        ])
        .output()
        .expect("spawn llmrace forbidden header");
    assert!(!forbidden.status.success());
    let stderr = String::from_utf8_lossy(&forbidden.stderr);
    assert!(
        stderr.to_ascii_lowercase().contains("host"),
        "forbidden header error should name header: {stderr}"
    );
    assert!(
        !stderr.contains("evil.com"),
        "forbidden header error must not leak value: {stderr}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn profile_banner_goes_to_stderr_and_respects_quiet() {
    let dir = unique_temp_dir("profile-banner");
    std::fs::write(
        dir.join("llmrace.toml"),
        "[profiles.demo]\nproviders = [\"mock\"]\nruns = 1\nwarmup = 0\n",
    )
    .expect("write llmrace.toml");

    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args(["--profile", "demo", "--no-tui", "--out", "-"])
        .output()
        .expect("spawn llmrace --profile demo");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stdout.contains("llmrace report"), "{stdout}");
    assert!(
        !stdout.contains("profile 'demo' loaded"),
        "profile banner must not pollute stdout: {stdout}"
    );
    assert!(
        stderr.contains("profile 'demo' loaded"),
        "profile banner must appear on stderr: {stderr}"
    );

    let quiet = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args(["--profile", "demo", "--quiet", "--no-tui", "--out", "-"])
        .output()
        .expect("spawn llmrace --profile demo --quiet");
    assert!(
        quiet.status.success(),
        "{}",
        String::from_utf8_lossy(&quiet.stderr)
    );
    let quiet_stdout = String::from_utf8_lossy(&quiet.stdout);
    let quiet_stderr = String::from_utf8_lossy(&quiet.stderr);
    assert!(quiet_stdout.contains("llmrace report"), "{quiet_stdout}");
    assert!(
        !quiet_stdout.contains("profile 'demo' loaded"),
        "quiet mode must not print profile banner to stdout: {quiet_stdout}"
    );
    assert!(
        !quiet_stderr.contains("profile 'demo' loaded"),
        "quiet mode must suppress profile banner on stderr: {quiet_stderr}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn toml_custom_provider_shadowing_builtin_fails_cleanly() {
    let dir = unique_temp_dir("shadow-builtin");
    std::fs::write(
        dir.join("llmrace.toml"),
        "[providers.openai]\nendpoint = \"https://gateway.example.com/v1/chat/completions\"\n",
    )
    .expect("write llmrace.toml");

    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("HTTPS_PROXY", "http://127.0.0.1:1")
        .args(["--doctor", "--json"])
        .output()
        .expect("spawn llmrace --doctor --json");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let checks: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid doctor json");
    let config_check = checks
        .as_array()
        .expect("checks array")
        .iter()
        .find(|c| c["name"] == "config")
        .expect("config check present");
    assert_eq!(config_check["status"], "fail", "{config_check}");
    let detail = config_check["detail"].as_str().unwrap_or_default();
    assert!(
        detail.contains("conflicts with a built-in provider"),
        "expected built-in conflict detail, got: {detail}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reasoning_effort_and_thinking_budget_stamp_reports_validate_and_hash() {
    let dir = unique_temp_dir("reasoning-cli");

    // 1. Valid flags stamp race.json and Markdown report.
    let out_md = dir.join("race.md");
    let ok = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--reasoning-effort",
            "low",
            "--thinking-budget",
            "2048",
            "--json",
            "--out",
        ])
        .arg(&out_md)
        .output()
        .expect("spawn llmrace with reasoning flags");
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let json_raw = std::fs::read_to_string(out_md.with_extension("json")).expect("read race.json");
    let report: serde_json::Value = serde_json::from_str(&json_raw).expect("parse race.json");
    assert_eq!(report["sampling"]["reasoning_effort"], "low");
    assert_eq!(report["sampling"]["thinking_budget"], 2048);
    let md = std::fs::read_to_string(&out_md).expect("read race.md");
    assert!(
        md.contains("reasoning low"),
        "Markdown must include reasoning effort: {md}"
    );
    assert!(
        md.contains("thinking_budget 2048"),
        "Markdown must include thinking_budget: {md}"
    );

    // 2. Contradictory combinations fail with non-zero exit and a clear error message.
    for (effort, budget) in [("off", "1024"), ("high", "0")] {
        let bad = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .current_dir(&dir)
            .args([
                "mock",
                "--no-tui",
                "-n",
                "1",
                "--warmup",
                "0",
                "--reasoning-effort",
                effort,
                "--thinking-budget",
                budget,
            ])
            .output()
            .expect("spawn llmrace with contradictory reasoning flags");
        assert!(
            !bad.status.success(),
            "expected failure for --reasoning-effort {effort} --thinking-budget {budget}"
        );
        let stderr = String::from_utf8_lossy(&bad.stderr);
        assert!(
            stderr.contains("conflicts with thinking_budget"),
            "expected clear conflict error for {effort}/{budget}, got: {stderr}"
        );
    }

    // 3. --reasoning-effort off changes request_sha256 compared to an unset run.
    let unset_md = dir.join("unset.md");
    let off_md = dir.join("off.md");
    let unset = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock", "--no-tui", "-n", "1", "--warmup", "0", "--json", "--out",
        ])
        .arg(&unset_md)
        .output()
        .expect("spawn unset run");
    assert!(
        unset.status.success(),
        "{}",
        String::from_utf8_lossy(&unset.stderr)
    );
    let off = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--reasoning-effort",
            "off",
            "--json",
            "--out",
        ])
        .arg(&off_md)
        .output()
        .expect("spawn off run");
    assert!(
        off.status.success(),
        "{}",
        String::from_utf8_lossy(&off.stderr)
    );
    let unset_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(unset_md.with_extension("json")).expect("read unset.json"),
    )
    .expect("parse unset.json");
    let off_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(off_md.with_extension("json")).expect("read off.json"),
    )
    .expect("parse off.json");
    assert_eq!(off_json["sampling"]["reasoning_effort"], "off");
    assert_ne!(
        unset_json["request_sha256"], off_json["request_sha256"],
        "--reasoning-effort off must differ in request_sha256 from unset"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prompt_cache_flag_and_alias_stamp_reports_hash_and_validate() {
    let dir = unique_temp_dir("prompt-cache-cli");

    let unset_md = dir.join("unset.md");
    let unset = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock", "--no-tui", "-n", "1", "--warmup", "0", "--json", "--out",
        ])
        .arg(&unset_md)
        .output()
        .expect("spawn unset run");
    assert!(
        unset.status.success(),
        "{}",
        String::from_utf8_lossy(&unset.stderr)
    );
    let unset_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(unset_md.with_extension("json")).expect("read unset.json"),
    )
    .expect("parse unset.json");

    // 1. --prompt-cache 5m stamps race.json, Markdown, and changes request_sha256.
    let cache_5m_md = dir.join("cache-5m.md");
    let run_5m = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--prompt-cache",
            "5m",
            "--json",
            "--out",
        ])
        .arg(&cache_5m_md)
        .output()
        .expect("spawn llmrace --prompt-cache 5m");
    assert!(
        run_5m.status.success(),
        "{}",
        String::from_utf8_lossy(&run_5m.stderr)
    );
    let json_5m: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(cache_5m_md.with_extension("json")).expect("read cache-5m.json"),
    )
    .expect("parse cache-5m.json");
    assert_eq!(json_5m["sampling"]["prompt_cache"], "5m");
    assert_ne!(
        unset_json["request_sha256"], json_5m["request_sha256"],
        "--prompt-cache 5m must change request_sha256 vs unset"
    );
    let md_5m = std::fs::read_to_string(&cache_5m_md).expect("read cache-5m.md");
    assert!(
        md_5m.contains("cache 5m"),
        "Markdown must include 'cache 5m': {md_5m}"
    );

    // 2. --cache-prefix 1h alias stamps 1h in race.json and Markdown with a distinct request_sha256.
    let cache_1h_md = dir.join("cache-1h.md");
    let run_1h = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--cache-prefix",
            "1h",
            "--json",
            "--out",
        ])
        .arg(&cache_1h_md)
        .output()
        .expect("spawn llmrace --cache-prefix 1h");
    assert!(
        run_1h.status.success(),
        "{}",
        String::from_utf8_lossy(&run_1h.stderr)
    );
    let json_1h: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(cache_1h_md.with_extension("json")).expect("read cache-1h.json"),
    )
    .expect("parse cache-1h.json");
    assert_eq!(json_1h["sampling"]["prompt_cache"], "1h");
    assert_ne!(
        json_5m["request_sha256"], json_1h["request_sha256"],
        "--cache-prefix 1h must produce a distinct request_sha256 from 5m"
    );
    let md_1h = std::fs::read_to_string(&cache_1h_md).expect("read cache-1h.md");
    assert!(
        md_1h.contains("cache 1h"),
        "Markdown must include 'cache 1h': {md_1h}"
    );

    // 3. Invalid TTL fails cleanly via clap.
    let bad = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--prompt-cache",
            "24h",
        ])
        .output()
        .expect("spawn llmrace --prompt-cache 24h");
    assert!(
        !bad.status.success(),
        "--prompt-cache 24h must fail cleanly"
    );
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(
        stderr.contains("24h") || stderr.contains("5m"),
        "unexpected clap error for invalid --prompt-cache: {stderr}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_loop_cli_reports_experiment_manifest_and_tail_metrics() {
    let dir = unique_temp_dir("open-loop-cli");

    // 1. Open-loop constant arrival with explicit max-in-flight.
    let const_md = dir.join("const.md");
    let const_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "--warmup",
            "0",
            "--rps",
            "50",
            "--arrival",
            "constant",
            "--max-in-flight",
            "4",
            "--runs",
            "6",
            "--json",
            "--out",
        ])
        .arg(&const_md)
        .output()
        .expect("spawn llmrace --rps constant");
    assert!(
        const_out.status.success(),
        "{}",
        String::from_utf8_lossy(&const_out.stderr)
    );
    let const_doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(const_md.with_extension("json")).expect("read const.json"),
    )
    .expect("parse const.json");
    assert_eq!(const_doc["experiment"]["arrival_mode"], "constant");
    assert_eq!(const_doc["experiment"]["target_rps"], 50.0);
    assert_eq!(const_doc["experiment"]["max_in_flight"], 4);

    let provider = &const_doc["providers"][0];
    for key in [
        "achieved_rps",
        "request_total_p50_ms",
        "request_total_p95_ms",
        "request_total_p99_ms",
        "request_ttfb_p99_ms",
        "itl_p99_ms",
    ] {
        assert!(
            provider[key].as_f64().is_some(),
            "expected numeric {key} in open-loop report, got: {}",
            provider[key]
        );
    }

    // 2. Open-loop Poisson arrival emits arrival_mode == "poisson" and a distinct experiment_sha256.
    let poisson_md = dir.join("poisson.md");
    let poisson_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "--warmup",
            "0",
            "--rps",
            "50",
            "--arrival",
            "poisson",
            "--runs",
            "4",
            "--json",
            "--out",
        ])
        .arg(&poisson_md)
        .output()
        .expect("spawn llmrace --rps poisson");
    assert!(
        poisson_out.status.success(),
        "{}",
        String::from_utf8_lossy(&poisson_out.stderr)
    );
    let poisson_doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(poisson_md.with_extension("json")).expect("read poisson.json"),
    )
    .expect("parse poisson.json");
    assert_eq!(poisson_doc["experiment"]["arrival_mode"], "poisson");
    assert_eq!(poisson_doc["experiment"]["target_rps"], 50.0);
    assert_ne!(
        const_doc["experiment_sha256"], poisson_doc["experiment_sha256"],
        "poisson arrival must produce a distinct experiment_sha256 from constant"
    );

    // 3. Closed-loop baseline omits open-loop experiment fields for compatibility.
    let closed_md = dir.join("closed.md");
    let closed_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock", "--no-tui", "--warmup", "0", "--runs", "2", "--json", "--out",
        ])
        .arg(&closed_md)
        .output()
        .expect("spawn closed-loop llmrace");
    assert!(
        closed_out.status.success(),
        "{}",
        String::from_utf8_lossy(&closed_out.stderr)
    );
    let closed_doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(closed_md.with_extension("json")).expect("read closed.json"),
    )
    .expect("parse closed.json");
    let exp_obj = closed_doc["experiment"]
        .as_object()
        .expect("experiment object");
    assert!(!exp_obj.contains_key("arrival_mode"));
    assert!(!exp_obj.contains_key("target_rps"));
    assert!(!exp_obj.contains_key("max_in_flight"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ramp_rps_cli_emits_curve_json_report() {
    let dir = unique_temp_dir("ramp-rps-cli");
    let ramp_md = dir.join("ramp.md");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "--warmup",
            "0",
            "--ramp-rps",
            "50,100",
            "--arrival",
            "constant",
            "--max-in-flight",
            "4",
            "--runs",
            "4",
            "--json",
            "--out",
        ])
        .arg(&ramp_md)
        .output()
        .expect("spawn llmrace --ramp-rps");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(ramp_md.with_extension("json")).expect("read ramp.json"),
    )
    .expect("parse ramp.json");
    assert_eq!(doc["mode"], "ramp_rps");
    assert_eq!(doc["arrival_mode"], "constant");
    assert_eq!(doc["max_in_flight"], 4);
    assert_eq!(doc["rps_levels"], serde_json::json!([50.0, 100.0]));

    let provider = &doc["providers"][0];
    assert_eq!(provider["provider"], "mock");
    let wall_tps = provider["wall_tokens_per_sec_by_target_rps"]
        .as_object()
        .expect("wall_tokens_per_sec_by_target_rps map");
    let achieved = provider["achieved_rps_by_target_rps"]
        .as_object()
        .expect("achieved_rps_by_target_rps map");
    for level in ["50", "100"] {
        assert!(
            wall_tps.get(level).and_then(|v| v.as_f64()).is_some(),
            "missing wall_tokens_per_sec for {level}: {wall_tps:?}"
        );
        assert!(
            achieved.get(level).and_then(|v| v.as_f64()).is_some(),
            "missing achieved_rps for {level}: {achieved:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_loop_cli_rejects_invalid_flag_combinations() {
    let cases: &[&[&str]] = &[
        &["mock", "--no-tui", "--arrival", "poisson"],
        &["mock", "--no-tui", "--max-in-flight", "4"],
        &["mock", "--no-tui", "--rps", "0"],
        &["mock", "--no-tui", "--rps", "10", "-c", "2"],
        &["mock", "--no-tui", "--rps", "10", "--max-in-flight", "0"],
        &["mock", "--no-tui", "--ramp-rps", "50"],
        &["mock", "--no-tui", "--duration", "0"],
    ];
    for args in cases {
        let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .args(*args)
            .output()
            .expect("spawn llmrace invalid open-loop args");
        assert!(
            !out.status.success(),
            "expected failure for args {args:?}, stdout={}, stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn open_loop_profile_merge_and_cli_overrides() {
    let dir = unique_temp_dir("open-loop-profile");
    std::fs::write(
        dir.join("llmrace.toml"),
        r#"
[profiles.closed]
providers = ["mock"]
runs = 2
warmup = 0
concurrency = 4

[profiles.open]
providers = ["mock"]
runs = 2
warmup = 0
rps = 50
arrival = "constant"
max_in_flight = 4
"#,
    )
    .expect("write llmrace.toml");

    // 1. Profile with concurrency = 4 overridden cleanly by CLI --rps 50.
    let p1_md = dir.join("p1.md");
    let p1 = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--profile",
            "closed",
            "--rps",
            "50",
            "--no-tui",
            "--json",
            "--out",
        ])
        .arg(&p1_md)
        .output()
        .expect("spawn profile closed + --rps");
    assert!(
        p1.status.success(),
        "{}",
        String::from_utf8_lossy(&p1.stderr)
    );
    let p1_doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(p1_md.with_extension("json")).expect("read p1.json"),
    )
    .expect("parse p1.json");
    assert_eq!(p1_doc["experiment"]["arrival_mode"], "constant");
    assert_eq!(p1_doc["experiment"]["target_rps"], 50.0);
    assert_eq!(p1_doc["experiment"]["concurrency"], 1);

    // 2. Profile with rps = 50 + arrival = "constant" overridden by CLI --arrival poisson.
    let p2_md = dir.join("p2.md");
    let p2 = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--profile",
            "open",
            "--arrival",
            "poisson",
            "--no-tui",
            "--json",
            "--out",
        ])
        .arg(&p2_md)
        .output()
        .expect("spawn profile open + --arrival poisson");
    assert!(
        p2.status.success(),
        "{}",
        String::from_utf8_lossy(&p2.stderr)
    );
    let p2_doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(p2_md.with_extension("json")).expect("read p2.json"),
    )
    .expect("parse p2.json");
    assert_eq!(p2_doc["experiment"]["arrival_mode"], "poisson");
    assert_eq!(p2_doc["experiment"]["target_rps"], 50.0);
    assert_eq!(p2_doc["experiment"]["max_in_flight"], 4);

    // 3. Profile with rps = 50 + arrival = "constant" overridden cleanly by CLI -c 2.
    let p3_md = dir.join("p3.md");
    let p3 = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--profile",
            "open",
            "-c",
            "2",
            "--no-tui",
            "--json",
            "--out",
        ])
        .arg(&p3_md)
        .output()
        .expect("spawn profile open + -c 2");
    assert!(
        p3.status.success(),
        "{}",
        String::from_utf8_lossy(&p3.stderr)
    );
    let p3_doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(p3_md.with_extension("json")).expect("read p3.json"),
    )
    .expect("parse p3.json");
    assert_eq!(p3_doc["experiment"]["concurrency"], 2);
    let p3_exp = p3_doc["experiment"].as_object().expect("experiment object");
    assert!(!p3_exp.contains_key("arrival_mode"));
    assert!(!p3_exp.contains_key("target_rps"));
    assert!(!p3_exp.contains_key("max_in_flight"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn judge_pass_fail_error_and_cost_per_pass_cli_reports() {
    let dir = unique_temp_dir("judge-cli");

    // 1. Passing judge + priced mock lane -> $/pass + Judge: + experiment manifest.
    let pass_md = dir.join("pass.md");
    let pass_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock=mock-fast",
            "--no-tui",
            "--warmup",
            "0",
            "--runs",
            "2",
            "--judge",
            "mock",
            "--rubric",
            "Must contain text",
            "--price",
            "mock/mock-fast=10:20",
            "--json",
            "--out",
        ])
        .arg(&pass_md)
        .output()
        .expect("spawn llmrace --judge mock");
    assert!(
        pass_out.status.success(),
        "{}",
        String::from_utf8_lossy(&pass_out.stderr)
    );
    let pass_md_text = std::fs::read_to_string(&pass_md).expect("read pass.md");
    assert!(
        pass_md_text.contains("$/pass"),
        "missing $/pass column:\n{pass_md_text}"
    );
    assert!(
        pass_md_text.contains("Judge:"),
        "missing Judge: footer:\n{pass_md_text}"
    );
    let pass_doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(pass_md.with_extension("json")).expect("read pass.json"),
    )
    .expect("parse pass.json");
    assert_eq!(pass_doc["experiment"]["judge_provider"], "mock");
    assert_eq!(pass_doc["experiment"]["judge_model"], "mock-1");
    let rubric_sha = pass_doc["experiment"]["rubric_sha256"]
        .as_str()
        .expect("rubric_sha256 string");
    assert_eq!(rubric_sha.len(), 64, "rubric_sha256={rubric_sha}");
    let p = &pass_doc["providers"][0];
    assert_eq!(p["judge_score"], 1.0);
    assert_eq!(p["judge_pass_rate"], 1.0);
    assert_eq!(p["judge_errors"], 0);
    assert_eq!(p["task_pass_rate"], 1.0);
    let cpp = p["cost_per_pass_usd"].as_f64().expect("cost_per_pass_usd");
    assert!(cpp > 0.0, "expected cost_per_pass_usd > 0.0, got {cpp}");

    // 2. Failing judge -> judge_pass_rate == 0.0, task_pass_rate == 0.0, cost_per_pass_usd == null.
    let fail_md = dir.join("fail.md");
    let fail_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock=mock-fast",
            "--no-tui",
            "--warmup",
            "0",
            "--runs",
            "2",
            "--judge",
            "mock=mock-fail",
            "--rubric",
            "strict",
            "--price",
            "mock/mock-fast=10:20",
            "--json",
            "--out",
        ])
        .arg(&fail_md)
        .output()
        .expect("spawn llmrace --judge mock=mock-fail");
    assert!(
        fail_out.status.success(),
        "{}",
        String::from_utf8_lossy(&fail_out.stderr)
    );
    let fail_doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(fail_md.with_extension("json")).expect("read fail.json"),
    )
    .expect("parse fail.json");
    let fp = &fail_doc["providers"][0];
    assert_eq!(fp["judge_pass_rate"], 0.0);
    assert_eq!(fp["task_pass_rate"], 0.0);
    assert!(
        fp["cost_per_pass_usd"].is_null(),
        "zero-pass lane must have null cost_per_pass_usd: {fp}"
    );

    // 3. Erroring judge -> fail-closed judge_errors == 2, task_pass_rate == 0.0.
    let err_md = dir.join("err.md");
    let err_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "--warmup",
            "0",
            "--runs",
            "2",
            "--judge",
            "mock=mock-error",
            "--rubric",
            "strict",
            "--json",
            "--out",
        ])
        .arg(&err_md)
        .output()
        .expect("spawn llmrace --judge mock=mock-error");
    assert!(
        err_out.status.success(),
        "{}",
        String::from_utf8_lossy(&err_out.stderr)
    );
    let err_doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(err_md.with_extension("json")).expect("read err.json"),
    )
    .expect("parse err.json");
    let ep = &err_doc["providers"][0];
    assert_eq!(ep["judge_errors"], 2);
    assert_eq!(ep["task_pass_rate"], 0.0);

    // 4. --weights cost_per_pass=30 runs cleanly and produces valid JSON report.
    let wt_md = dir.join("weights.md");
    let wt_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock=a",
            "mock=b",
            "--no-tui",
            "--warmup",
            "0",
            "--runs",
            "1",
            "--winner",
            "--weights",
            "cost_per_pass=30",
            "--json",
            "--out",
        ])
        .arg(&wt_md)
        .output()
        .expect("spawn llmrace --weights cost_per_pass=30");
    assert!(
        wt_out.status.success(),
        "{}",
        String::from_utf8_lossy(&wt_out.stderr)
    );
    let wt_doc: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(wt_md.with_extension("json")).expect("read weights.json"),
    )
    .expect("parse weights.json");
    assert_eq!(wt_doc["tool"], "llmrace");

    // 5. Unjudged closed-loop race omits judge_* keys from experiment and judge_cost_usd top-level.
    let plain_exp = wt_doc["experiment"].as_object().expect("experiment object");
    assert!(!plain_exp.contains_key("judge_provider"));
    assert!(!plain_exp.contains_key("judge_model"));
    assert!(!plain_exp.contains_key("rubric_sha256"));
    let plain_root = wt_doc.as_object().expect("root object");
    assert!(!plain_root.contains_key("judge_cost_usd"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn judge_and_multi_tool_cli_reject_invalid_inputs() {
    let dir = unique_temp_dir("judge-invalid-cli");

    let both_tools_path = dir.join("both_tools.jsonl");
    std::fs::write(
        &both_tools_path,
        r#"{"id":"bad1","prompt":"hi","tool":{"name":"a","description":"a","parameters":{"type":"object"}},"tools":[{"name":"b","description":"b","parameters":{"type":"object"}}],"expect_tool":"b"}"#,
    )
    .expect("write both_tools.jsonl");

    let missing_expect_path = dir.join("missing_expect.jsonl");
    std::fs::write(
        &missing_expect_path,
        r#"{"id":"bad2","prompt":"hi","tools":[{"name":"a","description":"a","parameters":{"type":"object"}},{"name":"b","description":"b","parameters":{"type":"object"}}]}"#,
    )
    .expect("write missing_expect.jsonl");

    let both_str = both_tools_path.to_str().expect("utf8 path");
    let missing_str = missing_expect_path.to_str().expect("utf8 path");

    let cases: &[(&str, &[&str])] = &[
        (
            "judge without rubric",
            &[
                "mock", "--no-tui", "--warmup", "0", "-n", "1", "--judge", "mock",
            ],
        ),
        (
            "judge with --ramp",
            &[
                "mock", "--no-tui", "--ramp", "1,2", "--judge", "mock", "--rubric", "ok",
            ],
        ),
        (
            "judge with --ramp-rps",
            &[
                "mock",
                "--no-tui",
                "--ramp-rps",
                "10,20",
                "--judge",
                "mock",
                "--rubric",
                "ok",
            ],
        ),
        (
            "judge with --watch",
            &[
                "mock", "--no-tui", "--watch", "--judge", "mock", "--rubric", "ok",
            ],
        ),
        (
            "rubric without judge",
            &[
                "mock", "--no-tui", "--warmup", "0", "-n", "1", "--rubric", "x",
            ],
        ),
        (
            "unknown judge provider",
            &[
                "mock",
                "--no-tui",
                "--warmup",
                "0",
                "-n",
                "1",
                "--judge",
                "nonexistent-judge-provider",
                "--rubric",
                "x",
            ],
        ),
        (
            "workload tool and tools both set",
            &[
                "mock",
                "--no-tui",
                "--warmup",
                "0",
                "-n",
                "1",
                "--workload",
                both_str,
            ],
        ),
        (
            "workload multi-tool without expect_tool",
            &[
                "mock",
                "--no-tui",
                "--warmup",
                "0",
                "-n",
                "1",
                "--workload",
                missing_str,
            ],
        ),
    ];

    for (label, args) in cases {
        let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .current_dir(&dir)
            .args(*args)
            .output()
            .expect("spawn llmrace invalid args");
        assert!(
            !out.status.success(),
            "expected failure for {label}, stdout={}, stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn slo_gate_passes_and_fails_with_json_junit_sarif_and_profile_overlay() {
    let dir = unique_temp_dir("slo-gate");

    // 1. Passing SLO emits empty slo_breaches array and 0 SARIF slo-breach results.
    let pass_out = dir.join("pass.md");
    let pass = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "-n",
            "2",
            "--warmup",
            "0",
            "--slo",
            "max_ttfb_p95_ms=5000,max_error_rate=0.05",
            "--json",
            "--junit",
            "--sarif",
            "--out",
            pass_out.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run passing slo gate");
    assert!(
        pass.status.success(),
        "expected SLO pass, stdout={}, stderr={}",
        String::from_utf8_lossy(&pass.stdout),
        String::from_utf8_lossy(&pass.stderr)
    );
    let pass_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("pass.json")).expect("read pass.json"),
    )
    .expect("parse pass.json");
    assert_eq!(pass_json["slo_breaches"], serde_json::json!([]));
    let pass_sarif: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("pass.sarif")).expect("read pass.sarif"),
    )
    .expect("parse pass.sarif");
    let pass_slo_results = pass_sarif["runs"][0]["results"]
        .as_array()
        .expect("sarif results array")
        .iter()
        .filter(|r| r["ruleId"] == "llmrace/slo-breach")
        .count();
    assert_eq!(
        pass_slo_results, 0,
        "unexpected SARIF slo-breach: {pass_sarif}"
    );
    let pass_xml = std::fs::read_to_string(dir.join("pass.xml")).expect("read pass.xml");
    assert!(
        !pass_xml.contains("<testsuite name=\"slo\""),
        "passing SLO must not emit failing slo suite: {pass_xml}"
    );

    // 2. Failing SLO exits 1 with JSON slo_breaches, SARIF rule + result, and JUnit slo suite.
    let fail_out = dir.join("fail.md");
    let fail = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "-n",
            "2",
            "--warmup",
            "0",
            "--slo",
            "min_goodput_tps=999999",
            "--json",
            "--junit",
            "--sarif",
            "--out",
            fail_out.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run failing slo gate");
    assert_eq!(
        fail.status.code(),
        Some(1),
        "expected exit 1 on SLO breach, stdout={}, stderr={}",
        String::from_utf8_lossy(&fail.stdout),
        String::from_utf8_lossy(&fail.stderr)
    );
    let fail_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("fail.json")).expect("read fail.json"),
    )
    .expect("parse fail.json");
    let breaches = fail_json["slo_breaches"]
        .as_array()
        .expect("slo_breaches array");
    assert!(!breaches.is_empty(), "expected non-empty slo_breaches");
    assert_eq!(breaches[0]["metric"], "min_goodput_tps");

    let fail_sarif: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("fail.sarif")).expect("read fail.sarif"),
    )
    .expect("parse fail.sarif");
    let rules = fail_sarif["runs"][0]["tool"]["driver"]["rules"]
        .as_array()
        .expect("sarif driver rules");
    assert!(
        rules.iter().any(|r| r["id"] == "llmrace/slo-breach"),
        "missing llmrace/slo-breach rule in driver.rules: {rules:?}"
    );
    let results = fail_sarif["runs"][0]["results"]
        .as_array()
        .expect("sarif results");
    assert!(
        results.iter().any(|r| r["ruleId"] == "llmrace/slo-breach"),
        "missing llmrace/slo-breach result: {results:?}"
    );

    let fail_xml = std::fs::read_to_string(dir.join("fail.xml")).expect("read fail.xml");
    assert!(
        fail_xml.contains("<testsuite name=\"slo\""),
        "missing slo testsuite in JUnit XML: {fail_xml}"
    );
    assert!(
        fail_xml.contains("<failure "),
        "missing failure element in JUnit XML: {fail_xml}"
    );

    // 3. min_task_pass_rate on a plain (no-task) run fails closed with "unavailable".
    let unavail_out = dir.join("unavail.json");
    let unavail = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--slo",
            "min_task_pass_rate=0.95",
            "--json",
            "--out",
            unavail_out.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run unavailable task slo");
    assert_eq!(
        unavail.status.code(),
        Some(1),
        "expected fail-closed exit 1 for unavailable task rate"
    );
    let unavail_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&unavail_out).expect("read unavail.json"))
            .expect("parse unavail.json");
    let unavail_detail = unavail_json["slo_breaches"][0]["detail"]
        .as_str()
        .expect("breach detail");
    assert!(
        unavail_detail.to_ascii_lowercase().contains("unavailable"),
        "expected 'unavailable' in breach detail, got: {unavail_detail}"
    );

    // 4. [profiles.ci.slo] in llmrace.toml merged and overridden field-by-field by CLI --slo.
    std::fs::write(
        dir.join("llmrace.toml"),
        r#"[profiles.ci]
providers = ["mock"]
runs = 1
warmup = 0

[profiles.ci.slo]
max_ttfb_p95_ms = 5000
min_goodput_tps = 999999
"#,
    )
    .expect("write llmrace.toml");

    // Without CLI override, profile's impossible min_goodput_tps fails.
    let prof_fail = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--profile",
            "ci",
            "--no-tui",
            "--json",
            "--out",
            dir.join("prof_fail.json").to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run profile slo fail");
    assert_eq!(prof_fail.status.code(), Some(1));

    // Overriding min_goodput_tps via CLI relaxes it while keeping max_ttfb_p95_ms from profile -> passes!
    let prof_override_ok = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--profile",
            "ci",
            "--no-tui",
            "--slo",
            "min_goodput_tps=1",
            "--json",
            "--out",
            dir.join("prof_ok.json").to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run profile slo override pass");
    assert!(
        prof_override_ok.status.success(),
        "expected CLI overlay pass, stderr={}",
        String::from_utf8_lossy(&prof_override_ok.stderr)
    );
    let prof_ok_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("prof_ok.json")).expect("read prof_ok.json"),
    )
    .expect("parse prof_ok.json");
    assert_eq!(prof_ok_json["slo_breaches"], serde_json::json!([]));

    // Overriding max_ttfb_p95_ms to 0 while keeping min_goodput_tps=999999 from profile -> both breach!
    let prof_both_out = dir.join("prof_both.json");
    let prof_both = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--profile",
            "ci",
            "--no-tui",
            "--slo",
            "max_ttfb_p95_ms=0",
            "--json",
            "--out",
            prof_both_out.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run profile slo both breach");
    assert_eq!(prof_both.status.code(), Some(1));
    let prof_both_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&prof_both_out).expect("read prof_both.json"),
    )
    .expect("parse prof_both.json");
    let metrics: Vec<&str> = prof_both_json["slo_breaches"]
        .as_array()
        .expect("slo_breaches array")
        .iter()
        .filter_map(|b| b["metric"].as_str())
        .collect();
    assert!(
        metrics.contains(&"max_ttfb_p95_ms") && metrics.contains(&"min_goodput_tps"),
        "expected merged profile + CLI breaches, got: {metrics:?}"
    );

    // 5. --suite rejects both CLI --slo and profile.slo (never silently drops SLO).
    let suite_path = dir.join("suite.toml");
    std::fs::write(
        &suite_path,
        r#"
[[races]]
name = "quick"
prompt = "hello"
runs = 1
"#,
    )
    .expect("write suite.toml");
    let suite_str = suite_path.to_str().expect("utf8 suite path");
    for args in [
        vec![
            "mock",
            "--no-tui",
            "--suite",
            suite_str,
            "--slo",
            "min_goodput_tps=999999",
        ],
        vec!["--profile", "ci", "--no-tui", "--suite", suite_str],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .current_dir(&dir)
            .args(&args)
            .output()
            .expect("spawn --suite with slo");
        assert!(
            !out.status.success(),
            "expected failure for --suite + slo args {args:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn split_job_compare_gate_emits_artifacts_and_rejects_invalid_invocations() {
    let dir = unique_temp_dir("split-compare-gate");

    let a_path = dir.join("a.json");
    let b_ok_path = dir.join("b_ok.json");
    let b_reg_path = dir.join("b_reg.json");
    let b_mismatch_path = dir.join("b_mismatch.json");

    // Generate a real baseline report with mock provider.
    let gen = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "-n",
            "2",
            "--warmup",
            "0",
            "--json",
            "--out",
            a_path.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("generate a.json");
    assert!(gen.status.success(), "generate a.json failed");

    let a_raw = std::fs::read_to_string(&a_path).expect("read a.json");
    std::fs::write(&b_ok_path, &a_raw).expect("write b_ok.json");

    // Construct a regressed current report (5x slower latency and TTFB).
    let mut reg_doc: serde_json::Value = serde_json::from_str(&a_raw).expect("parse a.json");
    let prov = &mut reg_doc["providers"][0];
    let orig_total = prov["mean_total_ms"].as_f64().unwrap_or(50.0).max(10.0);
    let orig_p95 = prov["p95_total_ms"].as_f64().unwrap_or(50.0).max(10.0);
    let orig_ttfb = prov["mean_ttfb_ms"].as_f64().unwrap_or(10.0).max(5.0);
    prov["mean_total_ms"] = serde_json::json!(orig_total * 5.0);
    prov["p95_total_ms"] = serde_json::json!(orig_p95 * 5.0);
    prov["mean_ttfb_ms"] = serde_json::json!(orig_ttfb * 5.0);
    prov["mean_tokens_per_sec"] = serde_json::json!(1.0);
    if let Some(runs) = prov["runs"].as_array_mut() {
        for r in runs {
            r["total_ms"] = serde_json::json!(orig_total * 5.0);
            r["ttfb_ms"] = serde_json::json!(orig_ttfb * 5.0);
        }
    }
    std::fs::write(
        &b_reg_path,
        serde_json::to_string_pretty(&reg_doc).expect("serialize b_reg"),
    )
    .expect("write b_reg.json");

    // Construct a request-mismatched current report.
    let mut mismatch_doc: serde_json::Value = serde_json::from_str(&a_raw).expect("parse a.json");
    mismatch_doc["request_sha256"] = serde_json::json!("0".repeat(64));
    std::fs::write(
        &b_mismatch_path,
        serde_json::to_string_pretty(&mismatch_doc).expect("serialize b_mismatch"),
    )
    .expect("write b_mismatch.json");

    // 1. Non-regressed --compare --gate exits 0 and emits JSON, JUnit (tests=1 failures=0), SARIF (0 results).
    let pass_out = dir.join("cmp_pass.json");
    let cmp_pass = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--compare",
            &format!("{},{}", a_path.display(), b_ok_path.display()),
            "--gate",
            "--json",
            "--junit",
            "--sarif",
            "--out",
            pass_out.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run passing compare gate");
    assert!(
        cmp_pass.status.success(),
        "expected exit 0, stdout={}, stderr={}",
        String::from_utf8_lossy(&cmp_pass.stdout),
        String::from_utf8_lossy(&cmp_pass.stderr)
    );
    let pass_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&pass_out).expect("read cmp_pass.json"))
            .expect("parse cmp_pass.json");
    assert_eq!(pass_json["gate_failed"], serde_json::json!(false));
    assert_eq!(pass_json["request_mismatch"], serde_json::json!(false));
    let pass_xml = std::fs::read_to_string(dir.join("cmp_pass.xml")).expect("read cmp_pass.xml");
    assert!(
        pass_xml.contains("tests=\"1\" failures=\"0\""),
        "expected passing single-case junit: {pass_xml}"
    );
    assert!(
        pass_xml.contains("regression gate"),
        "expected 'regression gate' testcase: {pass_xml}"
    );
    let pass_sarif: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("cmp_pass.sarif")).expect("read cmp_pass.sarif"),
    )
    .expect("parse cmp_pass.sarif");
    assert_eq!(
        pass_sarif["runs"][0]["results"]
            .as_array()
            .expect("sarif results")
            .len(),
        0
    );

    // 2. Regressed current report exits 1 with gate_failed=true, JUnit failure, SARIF llmrace/regression.
    let reg_out = dir.join("cmp_reg.json");
    let cmp_reg = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--compare",
            &format!("{},{}", a_path.display(), b_reg_path.display()),
            "--gate",
            "--json",
            "--junit",
            "--sarif",
            "--out",
            reg_out.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run regressed compare gate");
    assert_eq!(
        cmp_reg.status.code(),
        Some(1),
        "expected exit 1 on regression"
    );
    let reg_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&reg_out).expect("read cmp_reg.json"))
            .expect("parse cmp_reg.json");
    assert_eq!(reg_json["gate_failed"], serde_json::json!(true));
    let reg_xml = std::fs::read_to_string(dir.join("cmp_reg.xml")).expect("read cmp_reg.xml");
    assert!(
        reg_xml.contains("<failure "),
        "expected JUnit failure for regression: {reg_xml}"
    );
    let reg_sarif: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("cmp_reg.sarif")).expect("read cmp_reg.sarif"),
    )
    .expect("parse cmp_reg.sarif");
    assert!(
        reg_sarif["runs"][0]["results"]
            .as_array()
            .expect("sarif results")
            .iter()
            .any(|r| r["ruleId"] == "llmrace/regression"),
        "expected llmrace/regression SARIF result: {reg_sarif}"
    );

    // 3. Request-mismatched report exits 1 with request_mismatch=true.
    let mm_out = dir.join("cmp_mismatch.json");
    let cmp_mm = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--compare",
            &format!("{},{}", a_path.display(), b_mismatch_path.display()),
            "--gate",
            "--json",
            "--out",
            mm_out.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run request-mismatch compare gate");
    assert_eq!(
        cmp_mm.status.code(),
        Some(1),
        "expected exit 1 on request mismatch"
    );
    let mm_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&mm_out).expect("read cmp_mismatch.json"))
            .expect("parse cmp_mismatch.json");
    assert_eq!(mm_json["gate_failed"], serde_json::json!(true));
    assert_eq!(mm_json["request_mismatch"], serde_json::json!(true));

    // 4. Reject invalid invocations.
    let pair = format!("{},{}", a_path.display(), b_ok_path.display());
    let triple = format!(
        "{},{},{}",
        a_path.display(),
        b_ok_path.display(),
        b_reg_path.display()
    );
    let a_str = a_path.to_str().expect("utf8 path");
    let invalid_cases: &[(&str, &[&str])] = &[
        ("--gate without --compare", &["mock", "--no-tui", "--gate"]),
        ("--compare with 3 paths", &["--compare", &triple]),
        (
            "--slo combined with --compare",
            &["--slo", "max_error_rate=0.1", "--compare", &pair],
        ),
        (
            "--compare overwriting input report",
            &["--compare", &pair, "--gate", "--json", "--out", a_str],
        ),
    ];
    for (label, args) in invalid_cases {
        let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .current_dir(&dir)
            .args(*args)
            .output()
            .expect("spawn invalid compare invocation");
        assert!(
            !out.status.success(),
            "expected failure for {label}, stdout={}, stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn card_flag_and_svg_extension_write_valid_svg_and_html_includes_pareto() {
    let dir = unique_temp_dir("svg-card-pareto");

    // 1. `--card` + `--html` + `--winner` alongside default markdown output
    let out_md = dir.join("race.md");
    let run = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "mock",
            "--no-tui",
            "-n",
            "2",
            "--warmup",
            "0",
            "--winner",
            "--card",
            "--html",
            "--out",
            out_md.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("spawn llmrace --card --html");
    assert!(
        run.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&run.stderr)
    );

    let svg_path = dir.join("race.svg");
    let svg = std::fs::read_to_string(&svg_path).expect("read sibling race.svg");
    assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
    assert!(svg.trim_end().ends_with("</svg>"));
    assert!(svg.contains("github.com/dfbustosus/llmrace"), "{svg}");
    assert!(!svg.contains("NaN"), "{svg}");

    let html_path = dir.join("race.html");
    let html = std::fs::read_to_string(&html_path).expect("read sibling race.html");
    assert!(html.contains("<h2>Pareto frontier</h2>"), "{html}");
    assert!(html.contains("Speed frontier:"), "{html}");
    assert!(!html.contains("NaN"), "{html}");

    // 2. `--out custom.svg` auto-enables SVG card output and writes sibling markdown
    let direct_svg = dir.join("custom.svg");
    let run2 = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--out",
            direct_svg.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("spawn llmrace --out custom.svg");
    assert!(
        run2.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&run2.stderr)
    );
    let direct_body = std::fs::read_to_string(&direct_svg).expect("read custom.svg");
    assert!(direct_body.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
    assert!(
        dir.join("custom.md").exists(),
        "sibling markdown report should be written alongside --out custom.svg"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn presets_list_run_and_pr_comment_output_work_end_to_end() {
    let dir = unique_temp_dir("presets-and-pr-comment");

    // 1. `--list-presets --json` exposes all five built-in presets.
    let list = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args(["--list-presets", "--json"])
        .output()
        .expect("spawn llmrace --list-presets --json");
    assert!(
        list.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&list.stderr)
    );
    let arr: serde_json::Value = serde_json::from_slice(&list.stdout).expect("valid preset json");
    let ids: Vec<&str> = arr
        .as_array()
        .expect("array")
        .iter()
        .map(|entry| entry["id"].as_str().expect("id"))
        .collect();
    assert_eq!(
        ids,
        vec![
            "coding",
            "reasoning",
            "tool-use",
            "json-strict",
            "rag-cache"
        ]
    );

    // 2. `--preset coding` runs end-to-end and writes a sticky PR comment + JSON.
    let comment_path = dir.join("pr-comment.md");
    let out_md = dir.join("preset-race.md");
    let run = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "mock",
            "--no-tui",
            "--preset",
            "coding",
            "-n",
            "2",
            "--warmup",
            "0",
            "--winner",
            "--json",
            "--pr-comment",
            comment_path.to_str().expect("utf8 path"),
            "--out",
            out_md.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("spawn llmrace --preset coding --pr-comment");
    assert!(
        run.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&run.stderr)
    );
    let comment = std::fs::read_to_string(&comment_path).expect("read pr-comment.md");
    assert!(comment.starts_with("<!-- llmrace-pr-comment -->"));
    assert!(
        comment.contains("### \u{2705} llmrace race passed"),
        "{comment}"
    );
    assert!(comment
        .contains("Powered by <a href=\"https://github.com/dfbustosus/llmrace\">llmrace</a>"));

    let json_text =
        std::fs::read_to_string(dir.join("preset-race.json")).expect("read preset-race.json");
    assert!(json_text.contains("coding-v1-sql-cte"), "{json_text}");

    // 3. `--pr-comment -` with a failing SLO prints the failed marker + SLO details to stdout.
    let fail = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "-n",
            "1",
            "--warmup",
            "0",
            "--slo",
            "min_goodput_tps=9999999",
            "--pr-comment",
            "-",
            "--out",
            dir.join("slo-fail.md").to_str().expect("utf8 path"),
        ])
        .output()
        .expect("spawn llmrace --pr-comment - --slo");
    assert!(!fail.status.success(), "strict SLO should exit non-zero");
    let stdout = String::from_utf8_lossy(&fail.stdout);
    assert!(stdout.contains("<!-- llmrace-pr-comment -->"), "{stdout}");
    assert!(
        stdout.contains("### \u{274c} llmrace gate failed"),
        "{stdout}"
    );
    assert!(stdout.contains("SLO breaches (1)"), "{stdout}");

    // 4. Reject unknown preset and `--preset` combined with `--workload`.
    let bad_preset = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args(["mock", "--no-tui", "--preset", "unknown-pack"])
        .output()
        .expect("spawn unknown preset");
    assert!(!bad_preset.status.success());

    let conflict = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "--preset",
            "coding",
            "--workload",
            "examples/workloads/short-answer.jsonl",
        ])
        .output()
        .expect("spawn preset + workload conflict");
    assert!(!conflict.status.success());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_workload_and_context_tokens_sweep_work_end_to_end() {
    let dir = unique_temp_dir("import-and-context");

    // 1. Import Promptfoo YAML to JSONL and run it immediately with `--workload`.
    let pf_path = dir.join("promptfooconfig.yaml");
    std::fs::write(
        &pf_path,
        "prompts:\n  - \"Capital of {{country}}?\"\ntests:\n  - description: \"France\"\n    vars:\n      country: \"France\"\n    assert:\n      - type: contains\n        value: \"Paris\"\n",
    )
    .expect("write promptfoo yaml");
    let imported_path = dir.join("imported.jsonl");
    let imp = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--import-workload",
            pf_path.to_str().expect("utf8"),
            "--out",
            imported_path.to_str().expect("utf8"),
        ])
        .output()
        .expect("spawn --import-workload");
    assert!(
        imp.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&imp.stderr)
    );
    let imported = std::fs::read_to_string(&imported_path).expect("read imported.jsonl");
    assert!(imported.contains("\"id\":\"france\""), "{imported}");
    assert!(imported.contains("Capital of France?"), "{imported}");

    let race_imp = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "--workload",
            imported_path.to_str().expect("utf8"),
            "-n",
            "1",
            "--warmup",
            "0",
            "--out",
            dir.join("imp-report.md").to_str().expect("utf8"),
        ])
        .output()
        .expect("race imported workload");
    assert!(
        race_imp.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&race_imp.stderr)
    );

    // 2. `--context-tokens 500,1k` emits per-context variant lanes in JSON.
    let ctx_md = dir.join("ctx.md");
    let ctx_run = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--no-tui",
            "--context-tokens",
            "500,1k",
            "-n",
            "1",
            "--warmup",
            "0",
            "--json",
            "--out",
            ctx_md.to_str().expect("utf8"),
        ])
        .output()
        .expect("spawn --context-tokens");
    assert!(
        ctx_run.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&ctx_run.stderr)
    );
    let ctx_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("ctx.json")).expect("read ctx.json"),
    )
    .expect("valid json");
    let variants: Vec<&str> = ctx_json["providers"]
        .as_array()
        .expect("providers array")
        .iter()
        .map(|p| p["variant"].as_str().expect("variant"))
        .collect();
    assert_eq!(variants, vec!["ctx-500", "ctx-1k"]);

    // 3. Invalid `--context-tokens` fails loudly.
    let bad_ctx = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args(["mock", "--no-tui", "--context-tokens", "0"])
        .output()
        .expect("spawn bad --context-tokens");
    assert!(!bad_ctx.status.success());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn html_inspector_litellm_export_and_zero_key_onboarding_work_end_to_end() {
    let dir = unique_temp_dir("growth-pack");

    // 1. Race with --html --json --record populates the Outputs & Judge Diff
    //    inspector in HTML while keeping response_text strictly absent from JSON.
    let out_md = dir.join("race.md");
    let race = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .env("XDG_DATA_HOME", &dir)
        .env("APPDATA", &dir)
        .args([
            "mock=mock-alpha",
            "mock=mock-beta",
            "--no-tui",
            "-n",
            "2",
            "--warmup",
            "0",
            "--max-tokens",
            "16",
            "--html",
            "--json",
            "--record",
            "--out",
            out_md.to_str().expect("utf8"),
        ])
        .output()
        .expect("spawn mock race with --html --record");
    assert!(
        race.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&race.stderr)
    );
    let html = std::fs::read_to_string(dir.join("race.html")).expect("read race.html");
    assert!(html.contains("<h2>Outputs &amp; Judge Diff</h2>"), "{html}");
    assert!(html.contains("class='out-pre'"), "{html}");
    assert!(!html.contains("<script>"), "{html}");
    let json = std::fs::read_to_string(dir.join("race.json")).expect("read race.json");
    assert!(!json.contains("response_text"), "{json}");

    // 2. `--recommend --export litellm` prints valid LiteLLM YAML from recorded history
    //    and supports atomic `--out <file>` writing.
    let litellm_stdout = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .env("XDG_DATA_HOME", &dir)
        .env("APPDATA", &dir)
        .args(["--recommend", "--export", "litellm"])
        .output()
        .expect("spawn --recommend --export litellm");
    assert!(
        litellm_stdout.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&litellm_stdout.stderr)
    );
    let yaml = String::from_utf8_lossy(&litellm_stdout.stdout);
    assert!(yaml.contains("model_list:"), "{yaml}");
    assert!(yaml.contains("model_name: \"llmrace-primary\""), "{yaml}");
    assert!(yaml.contains("router_settings:"), "{yaml}");

    let yaml_file = dir.join("litellm_config.yaml");
    let litellm_file = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .env("XDG_DATA_HOME", &dir)
        .env("APPDATA", &dir)
        .args([
            "--recommend",
            "--export",
            "litellm",
            "--out",
            yaml_file.to_str().expect("utf8"),
        ])
        .output()
        .expect("spawn --recommend --export litellm --out");
    assert!(
        litellm_file.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&litellm_file.stderr)
    );
    let written = std::fs::read_to_string(&yaml_file).expect("read litellm_config.yaml");
    assert!(written.contains("model_list:"), "{written}");

    // 3. Invalid `--export` usage fails loudly.
    let bad_export = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args(["--export", "litellm"])
        .output()
        .expect("spawn --export without --recommend");
    assert!(!bad_export.status.success());

    let bad_fmt = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .env("XDG_DATA_HOME", &dir)
        .env("APPDATA", &dir)
        .args(["--recommend", "--export", "unknown"])
        .output()
        .expect("spawn invalid --export format");
    assert!(!bad_fmt.status.success());

    // 4. Zero-key run surfaces friendly onboarding demo command.
    let mut zero_cmd = Command::new(env!("CARGO_BIN_EXE_llmrace"));
    zero_cmd.current_dir(&dir).arg("--no-tui");
    for spec in llmrace::provider::ProviderSpec::registry() {
        if let Some(env) = &spec.api_key_env {
            zero_cmd.env_remove(env.as_ref());
        }
        for (_, env) in &spec.header_envs {
            zero_cmd.env_remove(env);
        }
    }
    let zero_out = zero_cmd.output().expect("spawn zero-key llmrace");
    assert!(!zero_out.status.success());
    let zero_err = String::from_utf8_lossy(&zero_out.stderr);
    assert!(
        zero_err.contains("no providers configured") || zero_err.contains("every provider failed"),
        "{zero_err}"
    );
    assert!(zero_err.contains("llmrace --demo"), "{zero_err}");
    assert!(zero_err.contains("llmrace --doctor"), "{zero_err}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn demo_runs_offline_and_ranks_the_correct_lane_above_the_fastest() {
    let dir = std::env::temp_dir().join(format!("llmrace-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args(["--demo", "--no-tui", "--json"])
        .output()
        .expect("spawn llmrace --demo");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    let first_place = stdout
        .lines()
        .find(|line| line.contains('\u{1f947}'))
        .expect("podium line");
    assert!(first_place.contains("demo-balanced"), "{stdout}");
    assert!(stderr.contains("These lanes are simulated"), "{stderr}");

    let raw = std::fs::read_to_string(dir.join("llmrace-report.json")).expect("demo json");
    let report: serde_json::Value = serde_json::from_str(&raw).expect("valid report");
    assert_eq!(report["providers"].as_array().map(Vec::len), Some(3));
    let markdown = std::fs::read_to_string(dir.join("llmrace-report.md")).expect("demo report");
    assert!(markdown.contains(llmrace::demo::TAG), "{markdown}");

    let keyless = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .env_remove("GROQ_API_KEY")
        .args(["groq", "--no-tui", "-n", "1", "--warmup", "0"])
        .output()
        .expect("spawn keyless race");
    assert!(!keyless.status.success());
    let keyless_err = String::from_utf8_lossy(&keyless.stderr);
    assert!(
        keyless_err.contains("GROQ_API_KEY is not set"),
        "{keyless_err}"
    );

    let conflict = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args(["--demo", "openai"])
        .output()
        .expect("spawn conflicting demo");
    assert!(!conflict.status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tag_and_monthly_requests_stamp_all_reports_and_reject_invalid_inputs() {
    let dir = std::env::temp_dir().join(format!("llmrace-tag-roi-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let out_md = dir.join("race.md");
    let pr_md = dir.join("pr.md");

    // 1. Valid `--tag` and `--monthly-requests 1m` stamp terminal, Markdown,
    //    HTML, SVG `--card`, and `--pr-comment` using deterministic `--price` rates.
    let output = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock=cheap",
            "mock=pricey",
            "--price",
            "mock/cheap=0.2:0.6",
            "--price",
            "mock/pricey=5.0:15.0",
            "--runs",
            "2",
            "--warmup",
            "0",
            "--no-tui",
            "--winner",
            "--tag",
            "Apple M4 Max · 64GB",
            "--monthly-requests",
            "1m",
            "--html",
            "--card",
            "--pr-comment",
            pr_md.to_str().expect("utf8"),
            "--out",
            out_md.to_str().expect("utf8"),
        ])
        .output()
        .expect("spawn llmrace with --tag and --monthly-requests");
    assert!(
        output.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("ROI at 1M req/mo:"), "{stdout}");

    let md = std::fs::read_to_string(&out_md).expect("read race.md");
    assert!(
        md.contains("- **Environment**: `Apple M4 Max · 64GB`"),
        "{md}"
    );
    assert!(md.contains("## Monthly Cost & ROI (1M req/mo)"), "{md}");
    assert!(md.contains("| Cost/req |"), "{md}");

    let html = std::fs::read_to_string(dir.join("race.html")).expect("read race.html");
    assert!(html.contains("Apple M4 Max · 64GB"), "{html}");
    assert!(
        html.contains("Monthly Cost &amp; ROI (1M req/mo)"),
        "{html}"
    );

    let svg = std::fs::read_to_string(dir.join("race.svg")).expect("read race.svg");
    assert!(svg.contains("class=\"tag-pill\""), "{svg}");
    assert!(svg.contains("Apple M4 Max · 64GB"), "{svg}");
    assert!(svg.contains("class=\"roi-box\""), "{svg}");
    assert!(svg.contains("ROI at 1M req/mo:"), "{svg}");

    let pr = std::fs::read_to_string(&pr_md).expect("read pr.md");
    assert!(pr.contains("Apple M4 Max · 64GB"), "{pr}");
    assert!(pr.contains("ROI at 1M req/mo:"), "{pr}");
    assert!(pr.contains("Monthly cost projection (1M req/mo)"), "{pr}");

    // 2. Blank `--tag` and zero `--monthly-requests` fail fast with clear errors.
    let bad_tag = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock", "--runs", "1", "--warmup", "0", "--no-tui", "--tag", "   ",
        ])
        .output()
        .expect("spawn llmrace with blank --tag");
    assert!(!bad_tag.status.success());

    let bad_vol = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--runs",
            "1",
            "--warmup",
            "0",
            "--no-tui",
            "--monthly-requests",
            "0",
        ])
        .output()
        .expect("spawn llmrace with --monthly-requests 0");
    assert!(!bad_vol.status.success());

    // 3. `--local` conflicts with `--ui` and `--suite` cleanly at parse time.
    let local_ui = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args(["--local", "--ui"])
        .output()
        .expect("spawn llmrace --local --ui");
    assert!(!local_ui.status.success());

    let local_suite = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args(["--local", "--suite", "suite.toml"])
        .output()
        .expect("spawn llmrace --local --suite");
    assert!(!local_suite.status.success());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pricing_precedence_config_price_file_cli_suite_and_conflicts() {
    let dir =
        std::env::temp_dir().join(format!("llmrace-pricing-precedence-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 1. llmrace.toml [pricing] applies on standard races (lowest override tier).
    std::fs::write(
        dir.join("llmrace.toml"),
        r#"
[pricing]
"mock/mock-1" = { input = 10, output = 20 }
"#,
    )
    .unwrap();
    let cfg_md = dir.join("cfg.md");
    let cfg_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--runs",
            "1",
            "--warmup",
            "0",
            "--no-tui",
            "--quiet",
            "--json",
            "--out",
            cfg_md.to_str().unwrap(),
        ])
        .output()
        .expect("run with llmrace.toml [pricing]");
    assert!(
        cfg_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&cfg_out.stderr)
    );
    let cfg_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("cfg.json")).unwrap()).unwrap();
    let cfg_cost = cfg_json["providers"][0]["cost_per_run_usd"]
        .as_f64()
        .expect("[pricing] must price mock lane");
    assert!(cfg_cost > 0.0, "expected positive cost, got {cfg_cost}");

    // 2. --price-file (JSON) overrides llmrace.toml [pricing] (10x higher -> ~10x cost).
    let price_json = dir.join("team-prices.json");
    std::fs::write(
        &price_json,
        r#"{"pricing": {"mock/mock-1": {"input": 100, "output": 200}}}"#,
    )
    .unwrap();
    let file_md = dir.join("file.md");
    let file_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--runs",
            "1",
            "--warmup",
            "0",
            "--no-tui",
            "--quiet",
            "--price-file",
            price_json.to_str().unwrap(),
            "--json",
            "--out",
            file_md.to_str().unwrap(),
        ])
        .output()
        .expect("run with --price-file");
    assert!(
        file_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&file_out.stderr)
    );
    let file_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("file.json")).unwrap()).unwrap();
    let file_cost = file_json["providers"][0]["cost_per_run_usd"]
        .as_f64()
        .expect("--price-file must price mock lane");
    assert!(
        (file_cost / cfg_cost - 10.0).abs() < 0.05,
        "expected ~10x cost from --price-file ({file_cost} vs {cfg_cost})"
    );

    // 3. --price overrides --price-file (another 2x higher -> ~20x config cost).
    let cli_md = dir.join("cli.md");
    let cli_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--runs",
            "1",
            "--warmup",
            "0",
            "--no-tui",
            "--quiet",
            "--price-file",
            price_json.to_str().unwrap(),
            "--price",
            "mock/mock-1=200:400",
            "--json",
            "--out",
            cli_md.to_str().unwrap(),
        ])
        .output()
        .expect("run with --price over --price-file");
    assert!(cli_out.status.success());
    let cli_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("cli.json")).unwrap()).unwrap();
    let cli_cost = cli_json["providers"][0]["cost_per_run_usd"]
        .as_f64()
        .expect("--price must override --price-file");
    assert!(
        (cli_cost / file_cost - 2.0).abs() < 0.05,
        "expected ~2x cost from --price ({cli_cost} vs {file_cost})"
    );

    // 4. --suite inherits --price-file cleanly.
    let suite_toml = dir.join("suite.toml");
    std::fs::write(
        &suite_toml,
        r#"
[[suite]]
name = "priced"
description = "verify suite pricing"
providers = ["mock"]
prompt = "hi"
runs = 1
warmup = 0
max_tokens = 32
"#,
    )
    .unwrap();
    let suite_md = dir.join("suite.md");
    let suite_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "--suite",
            suite_toml.to_str().unwrap(),
            "--price-file",
            price_json.to_str().unwrap(),
            "--no-tui",
            "--quiet",
            "--json",
            "--out",
            suite_md.to_str().unwrap(),
        ])
        .output()
        .expect("run --suite with --price-file");
    assert!(
        suite_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&suite_out.stderr)
    );
    let suite_entry_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("suite-priced.json")).unwrap())
            .unwrap();
    assert!(
        suite_entry_json["providers"][0]["cost_per_run_usd"]
            .as_f64()
            .is_some_and(|c| c > 0.0),
        "suite entry must receive --price-file pricing"
    );

    // 5. --mcp rejects --price-file and --price at parse time.
    for args in [
        vec!["--mcp", "--price-file", price_json.to_str().unwrap()],
        vec!["--mcp", "--price", "mock/mock-fast=1:2"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
            .current_dir(&dir)
            .args(&args)
            .output()
            .expect("spawn --mcp with pricing flag");
        assert!(!out.status.success(), "expected failure for {args:?}");
    }

    // 6. Malformed --price-file containing a secret must fail without echoing the secret.
    let secret = "sk-test-SECRET-VALUE-99999";
    let bad_file = dir.join("bad.toml");
    std::fs::write(&bad_file, format!("API_KEY={secret}\n[broken\n")).unwrap();
    let bad_out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .current_dir(&dir)
        .args([
            "mock",
            "--runs",
            "1",
            "--warmup",
            "0",
            "--no-tui",
            "--price-file",
            bad_file.to_str().unwrap(),
        ])
        .output()
        .expect("spawn with malformed --price-file");
    assert!(!bad_out.status.success());
    let stderr = String::from_utf8_lossy(&bad_out.stderr);
    assert!(
        !stderr.contains(secret),
        "secret leaked in stderr: {stderr}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
