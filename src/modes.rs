//! Standalone informational modes: `--init`, `--init-ci`, `--doctor`,
//! `--list`, `--models`, `--version-json`, `--alert-test`, `--recommend`,
//! `--dashboard`, `--trend`, `--compare`, `--merge`, `--completions`,
//! `--man`, `--suite`. Each handler declares only the inputs it needs,
//! so mode logic stays decoupled from the full CLI surface.

use anyhow::{Context, Result};

/// `llmrace --init`
pub(crate) fn init() -> Result<()> {
    let path = std::path::Path::new("llmrace.toml");
    if path.symlink_metadata().is_ok() {
        anyhow::bail!("llmrace.toml already exists — edit it or remove it first");
    }
    crate::run::reports::write_atomic(path, include_str!("../examples/llmrace.toml").as_bytes())
        .with_context(|| "writing llmrace.toml")?;
    println!("Created llmrace.toml with example profiles (fast, overnight, saturation, repro, ci)");
    println!("Edit it, then run: llmrace --profile fast");
    Ok(())
}

/// Renders a ready-to-commit GitHub Actions CI workflow wired to
/// `dfbustosus/llmrace-action@v1` with least-privilege permissions,
/// concurrency deduplication, timeout bounds, and sticky PR comments.
/// Uses only `${{ secrets.<ENV> }}` references — never reads or embeds
/// secret values.
pub(crate) fn render_ci_workflow(detected_providers: &[(&str, &str)]) -> String {
    let mut out = String::from(
        "name: LLM Quality & Latency Gate\n\
\n\
on:\n\
  pull_request:\n\
  workflow_dispatch:\n\
\n\
permissions:\n\
  contents: read\n\
  pull-requests: write\n\
\n\
concurrency:\n\
  group: llmrace-${{ github.workflow }}-${{ github.ref }}\n\
  cancel-in-progress: true\n\
\n\
jobs:\n\
  llmrace:\n\
    runs-on: ubuntu-latest\n\
    timeout-minutes: 15\n\
    steps:\n\
      - uses: actions/checkout@v4\n\
        with:\n\
          persist-credentials: false\n\
      - uses: dfbustosus/llmrace-action@v1\n",
    );

    if detected_providers.is_empty() {
        out.push_str(
            "        # Add repository secrets and replace `mock` below when ready:\n\
        # env:\n\
        #   OPENAI_API_KEY: ${{ secrets.OPENAI_API_KEY }}\n\
        #   GROQ_API_KEY: ${{ secrets.GROQ_API_KEY }}\n\
        with:\n\
          providers: \"mock=mock-fast mock=mock-steady\"\n\
          args: \"--preset coding -n 3 --warmup 0 --slo max_ttfb_p95_ms=1500,max_error_rate=0.05 --winner --card\"\n\
          post-comment: \"true\"\n",
        );
    } else {
        out.push_str("        env:\n");
        let mut seen_envs = std::collections::BTreeSet::new();
        for (_, env_var) in detected_providers {
            if seen_envs.insert(*env_var) {
                out.push_str(&format!(
                    "          {env_var}: ${{{{ secrets.{env_var} }}}}\n"
                ));
            }
        }
        let prov_list = detected_providers
            .iter()
            .map(|(id, _)| *id)
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&format!(
            "        with:\n\
          providers: \"{prov_list}\"\n\
          args: \"--preset coding -n 5 --warmup 1 --slo max_ttfb_p95_ms=1500,max_error_rate=0.05 --winner --card\"\n\
          post-comment: \"true\"\n"
        ));
    }
    out
}

/// `llmrace --init-ci`
pub(crate) fn init_ci() -> Result<()> {
    let path = std::path::Path::new(".github/workflows/llmrace-gate.yml");
    if path.symlink_metadata().is_ok() {
        anyhow::bail!(
            ".github/workflows/llmrace-gate.yml already exists — edit it or remove it first"
        );
    }
    let registry = llmrace::provider::ProviderSpec::registry();
    let detected: Vec<(&str, &str)> = registry
        .iter()
        .filter(|spec| !spec.opt_in && !spec.experimental)
        .filter_map(|spec| {
            let env = spec.api_key_env.as_deref()?;
            std::env::var_os(env)
                .filter(|v| !v.is_empty())
                .map(|_| (spec.id.as_ref(), env))
        })
        .take(4)
        .collect();

    let yaml = render_ci_workflow(&detected);
    crate::run::reports::write_atomic(path, yaml.as_bytes())
        .with_context(|| "writing .github/workflows/llmrace-gate.yml")?;

    if detected.is_empty() {
        println!(
            "Created .github/workflows/llmrace-gate.yml (using offline mock lanes — add API key secrets when ready)"
        );
    } else {
        let names = detected
            .iter()
            .map(|(id, _)| *id)
            .collect::<Vec<_>>()
            .join(", ");
        let unique_secrets: std::collections::BTreeSet<&str> =
            detected.iter().map(|(_, env)| *env).collect();
        let secrets = unique_secrets.into_iter().collect::<Vec<_>>().join(", ");
        println!("Created .github/workflows/llmrace-gate.yml for detected providers: {names}");
        println!("Configure GitHub Actions secret(s) before opening a PR: {secrets}");
    }
    Ok(())
}

/// `llmrace --doctor [--json]`
pub(crate) async fn doctor(json: bool) -> Result<()> {
    let client = llmrace::provider::benchmark_client(std::time::Duration::from_secs(5), 1)?;
    let mut checks = vec![
        llmrace::doctor::check_config(),
        llmrace::doctor::check_history(),
    ];
    checks.push(llmrace::doctor::check_ollama(&client).await);
    for spec in llmrace::provider::ProviderSpec::registry()
        .iter()
        .filter(|p| {
            p.opt_in && p.api_key_env.is_none() && p.wire == llmrace::provider::Wire::OpenAiCompat
        })
    {
        checks.push(llmrace::doctor::check_local_daemon(&client, &spec.id, &spec.endpoint).await);
    }
    checks.extend(
        llmrace::doctor::check_providers(&client, &llmrace::provider::ProviderSpec::registry())
            .await,
    );
    checks.push(llmrace::doctor::check_version(&client).await);
    if json {
        let payload: Vec<serde_json::Value> = checks
            .iter()
            .map(|c| {
                serde_json::json!({
                    "name": c.name,
                    "status": match c.status {
                        llmrace::doctor::Status::Pass => "pass",
                        llmrace::doctor::Status::Fail => "fail",
                        // Scripts already read "warn" for parts that are not set up.
                        _ => "warn",
                    },
                    "detail": c.detail,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }
    print!("{}", llmrace::doctor::render(&checks));
    Ok(())
}

/// `llmrace --completions <shell>`
pub(crate) fn completions(shell: &str, cmd: &mut clap::Command) -> Result<()> {
    let shell: clap_complete::Shell = shell
        .parse()
        .map_err(|e| anyhow::anyhow!("unknown shell '{shell}': {e}"))?;
    let name = cmd.get_name().to_string();
    clap_complete::generate(shell, cmd, name, &mut std::io::stdout());
    Ok(())
}

/// `llmrace --man`
pub(crate) fn man(cmd: clap::Command) -> Result<()> {
    let man = clap_mangen::Man::new(cmd);
    let mut buffer: Vec<u8> = Default::default();
    man.render(&mut buffer)?;
    use std::io::Write;
    std::io::stdout().write_all(&buffer)?;
    Ok(())
}

/// `llmrace --list [--json]`
pub(crate) fn list(json: bool) -> Result<()> {
    use llmrace::provider::ProviderSpec;
    if json {
        let providers: Vec<serde_json::Value> = ProviderSpec::registry()
            .iter()
            .map(|p| {
                serde_json::json!({
                    "id": p.id.as_ref(),
                    "endpoint": p.endpoint.as_ref(),
                    "api_key_env": p.api_key_env.as_deref(),
                    "default_model": p.default_model.as_ref(),
                    "available": p.is_available(),
                    "opt_in": p.opt_in,
                    "experimental": p.experimental,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&providers)?);
        return Ok(());
    }
    let registry = ProviderSpec::registry();
    let id_width = registry.iter().map(|p| p.id.len()).max().unwrap_or(0);
    let model_width = registry
        .iter()
        .map(|p| p.default_model.len())
        .max()
        .unwrap_or(0);
    println!(
        "{:<id_width$}  {:<model_width$}  NEEDS",
        "PROVIDER", "DEFAULT MODEL"
    );
    for p in &registry {
        let needs = match (p.api_key_env.as_deref(), p.opt_in) {
            (Some(env), _) => env.to_string(),
            (None, true) => "nothing (opt-in local)".to_string(),
            (None, false) => "nothing (local)".to_string(),
        };
        let marker = if p.experimental {
            " [experimental]"
        } else {
            ""
        };
        println!(
            "{:<id_width$}  {:<model_width$}  {}{}",
            p.id, p.default_model, needs, marker
        );
    }
    Ok(())
}

/// `llmrace --list-presets [--json]`
pub(crate) fn list_presets(json: bool) -> Result<()> {
    let presets = llmrace::presets::list();
    if json {
        let payload: Vec<serde_json::Value> = presets
            .iter()
            .map(|p| {
                serde_json::json!({
                    "id": p.id,
                    "version": p.version,
                    "prompt_count": p.prompt_count,
                    "description": p.description,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }
    println!("{:<14} {:<6} {:<8} DESCRIPTION", "PRESET", "VER", "PROMPTS");
    for p in presets {
        println!(
            "{:<14} v{:<5} {:<8} {}",
            p.id, p.version, p.prompt_count, p.description
        );
    }
    Ok(())
}

/// `llmrace --import-workload <file> [--import-format auto|promptfoo|openai-evals|huggingface|csv] [--out file.jsonl|-]`
pub(crate) fn import_workload(path: &str, format: &str, out: &str) -> Result<()> {
    let fmt = llmrace::import::ImportFormat::parse(format).ok_or_else(|| {
        anyhow::anyhow!(
            "invalid --import-format '{format}' (expected auto, promptfoo, openai-evals, huggingface, or csv)"
        )
    })?;
    let prompts = llmrace::import::import_file(std::path::Path::new(path), fmt)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let jsonl = llmrace::import::to_jsonl(&prompts).map_err(|e| anyhow::anyhow!("{e}"))?;
    if out == "-" {
        print!("{jsonl}");
        return Ok(());
    }
    let dest = if out == "llmrace-report.md" {
        std::path::PathBuf::from("workload.jsonl")
    } else {
        std::path::PathBuf::from(out)
    };
    crate::run::reports::write_atomic(&dest, jsonl.as_bytes())?;
    println!(
        "\u{2713} imported {} prompt(s) from {} \u{2192} {}",
        prompts.len(),
        path,
        dest.display()
    );
    Ok(())
}

/// `llmrace --dashboard [--out file.html]`
pub(crate) fn dashboard(days: u64, out: &str, storage: &str) -> Result<()> {
    let records = crate::run::reports::load_history_entries(storage)?;
    let now = unix_now();
    let html = llmrace::dashboard::render_html(&records, days, now);
    let path = if out == "llmrace-report.md" {
        std::path::PathBuf::from("llmrace-dashboard.html")
    } else {
        std::path::PathBuf::from(out)
    };
    crate::run::reports::write_atomic(&path, html.as_bytes())?;
    println!("\u{1f5a5} dashboard written to {}", path.display());
    Ok(())
}

/// `llmrace --trend [--days N] [providers…]`
pub(crate) fn trend(days: u64, providers: &[String], storage: &str) -> Result<()> {
    let records = crate::run::reports::load_history_entries(storage)?;
    let trends = llmrace::history::build_trends(&records, days, unix_now(), providers);
    print!("{}", llmrace::history::render_trend_table(&trends, days));
    Ok(())
}

/// Options controlling `llmrace --compare a.json,b.json`.
pub(crate) struct CompareOptions<'a> {
    /// Maximum tolerated regression in percent.
    pub max_regression_pct: f64,
    /// Exit non-zero when the regression gate fails (`--gate`).
    pub gate: bool,
    /// Require statistical significance (Welch/bootstrap p < 0.05) for latency/throughput breaches.
    pub require_significance: bool,
    /// Fail breached metrics lacking a usable significance test.
    pub fail_on_inconclusive: bool,
    /// Emit structured comparison JSON.
    pub json: bool,
    /// Emit JUnit XML report.
    pub junit: bool,
    /// Emit SARIF 2.1.0 report.
    pub sarif: bool,
    /// Output path (`-` writes JSON to stdout when `--json` is set).
    pub out: &'a str,
}

fn paths_refer_to_same_file(candidate: &std::path::Path, input: &std::path::Path) -> bool {
    if candidate == input {
        return true;
    }
    if let (Ok(c), Ok(i)) = (
        std::fs::canonicalize(candidate),
        std::fs::canonicalize(input),
    ) {
        return c == i;
    }
    if let (Ok(cwd), Ok(i)) = (std::env::current_dir(), std::fs::canonicalize(input)) {
        let abs_candidate = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            cwd.join(candidate)
        };
        if abs_candidate == i {
            return true;
        }
        if let (Some(c_parent), Some(c_name)) = (abs_candidate.parent(), abs_candidate.file_name())
        {
            if let Ok(canon_parent) = std::fs::canonicalize(c_parent) {
                return canon_parent.join(c_name) == i;
            }
        }
    }
    false
}

fn check_compare_output_path(dest: &std::path::Path, inputs: &[String]) -> Result<()> {
    for input in inputs {
        if paths_refer_to_same_file(dest, std::path::Path::new(input)) {
            anyhow::bail!(
                "refusing to overwrite input report '{}' with output '{}'",
                input,
                dest.display()
            );
        }
    }
    Ok(())
}

/// `llmrace --compare a.json,b.json [--gate] [--json] [--junit] [--sarif] [--out path]`
pub(crate) fn compare(paths: &[String], opts: &CompareOptions<'_>) -> Result<i32> {
    const MAX_BASELINE_BYTES: usize = 10 * 1024 * 1024;
    let (a_raw, b_raw) = (
        llmrace::util::read_regular_file_bounded(
            std::path::Path::new(&paths[0]),
            MAX_BASELINE_BYTES,
            "baseline report",
        )
        .with_context(|| format!("reading {}", paths[0]))?,
        llmrace::util::read_regular_file_bounded(
            std::path::Path::new(&paths[1]),
            MAX_BASELINE_BYTES,
            "baseline report",
        )
        .with_context(|| format!("reading {}", paths[1]))?,
    );
    let a = llmrace::regression::BaselineReport::from_json_str(&a_raw)
        .with_context(|| format!("parsing {}", paths[0]))?;
    let b = llmrace::regression::BaselineReport::from_json_str(&b_raw)
        .with_context(|| format!("parsing {}", paths[1]))?;
    let report = llmrace::regression::compare_baselines(&b, &a, opts.max_regression_pct);
    let failed =
        report.gate_failed_with_policy(opts.require_significance, opts.fail_on_inconclusive);

    let out_ext = if opts.out == "-" {
        None
    } else {
        std::path::Path::new(opts.out)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
    };
    let want_json = opts.json || out_ext.as_deref() == Some("json");
    let want_junit = opts.junit || out_ext.as_deref() == Some("xml");
    let want_sarif = opts.sarif || out_ext.as_deref() == Some("sarif");
    let json_to_stdout = want_json && opts.out == "-";

    let emit_line = |line: &str| {
        if json_to_stdout {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    };

    emit_line(&format!(
        "\u{2696}  comparing {} (baseline) vs {} (current)\n",
        llmrace::util::sanitize_control_chars(&paths[0]),
        llmrace::util::sanitize_control_chars(&paths[1]),
    ));
    emit_line(&report.terminal_table(opts.max_regression_pct));

    if opts.gate {
        if report.inconclusive(opts.require_significance) {
            emit_line(
                "inconclusive: a breached metric has no usable significance test; this is not evidence of equivalence",
            );
        } else if opts.require_significance
            && report.any_regressed()
            && !report.any_regressed_significant()
        {
            emit_line(
                "\u{2705} threshold breached but no regression is statistically significant — treating as noise (--require-significance)",
            );
        }
        if failed {
            eprintln!(
                "\n\u{2717} COMPARE GATE FAILED (threshold {:.0}%)",
                opts.max_regression_pct
            );
        } else {
            emit_line(&format!(
                "\n\u{2713} Compare gate passed (threshold {:.0}%)",
                opts.max_regression_pct
            ));
        }
    }

    // Pre-flight all requested artifact output paths before writing any file so
    // a collision on a secondary artifact never leaves partial outputs behind.
    let json_path = (want_json && !json_to_stdout).then(|| crate::report_sibling(opts.out, "json"));
    let junit_path = want_junit.then(|| crate::report_sibling(opts.out, "xml"));
    let sarif_path = want_sarif.then(|| crate::report_sibling(opts.out, "sarif"));
    for path in [&json_path, &junit_path, &sarif_path].into_iter().flatten() {
        check_compare_output_path(std::path::Path::new(path), paths)?;
    }

    if want_json {
        let comparisons_json: Vec<serde_json::Value> = report
            .comparisons
            .iter()
            .map(|c| {
                let metrics: Vec<serde_json::Value> = c
                    .metrics
                    .iter()
                    .map(|m| {
                        serde_json::json!({
                            "label": m.label,
                            "baseline": m.baseline,
                            "current": m.current,
                            "delta_pct": m.delta_pct,
                            "regressed": m.regressed,
                            "fails_gate": m.fails_the_gate(opts.require_significance),
                            "inconclusive": m.inconclusive(opts.require_significance),
                            "p_value": m.p_value,
                            "prompt_id": m.prompt_id,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "provider": c.name,
                    "variant": c.variant,
                    "baseline_model": c.baseline_model,
                    "current_model": c.current_model,
                    "metrics": metrics,
                })
            })
            .collect();
        let payload = serde_json::json!({
            "tool": "llmrace",
            "version": env!("CARGO_PKG_VERSION"),
            "mode": "compare",
            "baseline": paths[0],
            "current": paths[1],
            "max_regression_pct": opts.max_regression_pct,
            "require_significance": opts.require_significance,
            "fail_on_inconclusive": opts.fail_on_inconclusive,
            "gate_failed": failed,
            "request_mismatch": report.request_mismatch,
            "comparisons": comparisons_json,
            "new_providers": report.new_providers,
            "skipped_providers": report.skipped_providers,
        });
        let serialized = serde_json::to_string_pretty(&payload)?;
        if json_to_stdout {
            println!("{serialized}");
        } else if let Some(path) = &json_path {
            crate::run::reports::write_atomic(std::path::Path::new(path), serialized.as_bytes())?;
            emit_line(&format!("\u{1f4ca} compare json report saved to {path}"));
        }
    }
    if let Some(path) = &junit_path {
        let xml = llmrace::report::junit_xml_with_gate(
            &[],
            Some(&report),
            opts.require_significance,
            opts.fail_on_inconclusive,
        );
        crate::run::reports::write_atomic(std::path::Path::new(path), xml.as_bytes())?;
        emit_line(&format!("\u{1f9ea} compare junit report saved to {path}"));
    }
    if let Some(path) = &sarif_path {
        let sarif = llmrace::sarif::sarif_with_policy(
            &[],
            Some((&report, opts.max_regression_pct, opts.require_significance)),
            None,
            opts.fail_on_inconclusive,
        );
        crate::run::reports::write_atomic(std::path::Path::new(path), sarif.as_bytes())?;
        emit_line(&format!("\u{1f6e1} compare sarif report saved to {path}"));
    }

    Ok(if opts.gate && failed { 1 } else { 0 })
}

/// `llmrace --merge a.json,b.json,… [--json --out path]`
pub(crate) fn merge(paths: &[String], json: bool, out: &str) -> Result<()> {
    let paths: Vec<std::path::PathBuf> = paths.iter().map(Into::into).collect();
    let lanes = llmrace::merge::load_files(&paths)?;
    println!("{}", llmrace::merge::render_table(&lanes));
    if json {
        let merged = serde_json::json!({
            "tool": "llmrace",
            "version": env!("CARGO_PKG_VERSION"),
            "merged": lanes,
        });
        let path = crate::report_sibling(out, "json");
        let serialized = serde_json::to_string_pretty(&merged)?;
        crate::run::reports::write_atomic(std::path::Path::new(&path), serialized.as_bytes())?;
        println!("\u{1f30d} merged report saved to {path}");
    }
    Ok(())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `llmrace --models [provider]`
async fn models(providers: Vec<llmrace::provider::ProviderSpec>) -> Result<()> {
    let client = llmrace::provider::benchmark_client(std::time::Duration::from_secs(10), 1)?;
    for spec in providers {
        match llmrace::provider::list_models(&client, &spec).await {
            Ok(ids) if ids.is_empty() => println!("{}: no models reported", spec.id),
            Ok(ids) => {
                println!("{} ({}):", spec.id, ids.len());
                for id in ids {
                    println!("  {}", llmrace::util::sanitize_control_chars(&id));
                }
            }
            Err(e) => println!(
                "{}: {}",
                spec.id,
                llmrace::util::sanitize_control_chars(&e.to_string())
            ),
        }
    }
    Ok(())
}

/// `llmrace --models [provider]` resolved from CLI endpoint/provider flags.
pub(crate) async fn models_for_cli(
    target: &str,
    custom: Option<&crate::CustomEndpointArgs<'_>>,
    cli_models: &[String],
    config: Option<&llmrace::config::Config>,
) -> Result<()> {
    use llmrace::provider::ProviderSpec;
    // a custom endpoint takes precedence when named explicitly or
    // when listing "everything available"
    let custom_spec = match custom {
        Some(args) => {
            let model = crate::run::resolve_model(cli_models, "custom", "default");
            Some(crate::build_custom_provider(args, &model)?)
        }
        None => None,
    };
    let providers = if target == "*" {
        let mut list: Vec<ProviderSpec> = ProviderSpec::registry()
            .into_iter()
            .filter(|p| *p.id != *"mock" && p.is_available() && !p.opt_in)
            .collect();
        list.extend(custom_spec);
        list
    } else if let Some(spec) = custom_spec.filter(|c| *c.id == *target) {
        vec![spec]
    } else {
        let discovered = match config {
            Some(_) => None,
            None => {
                Some(llmrace::config::Config::discover().with_context(|| "loading llmrace.toml")?)
            }
        };
        let effective_config = config.or(discovered.as_ref());
        vec![crate::resolve_provider_arg(target, effective_config)?]
    };
    if providers.is_empty() {
        anyhow::bail!("no providers available; set an API key or name one explicitly");
    }
    models(providers).await
}

/// `llmrace --version-json`
pub(crate) fn version_json() -> Result<()> {
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "name": "llmrace",
            "version": env!("CARGO_PKG_VERSION"),
            "rustc": option_env!("LLMRACE_RUSTC").unwrap_or("unknown"),
            "providers": llmrace::provider::ProviderSpec::registry().len(),
            "sqlite_enabled": cfg!(feature = "sqlite"),
        }))?
    );
    Ok(())
}

/// `llmrace --alert-test --alert-webhook <url>`
pub(crate) async fn alert_test(webhook: Option<&str>, notify_desktop: bool) -> Result<()> {
    let Some(url) = webhook else {
        anyhow::bail!("--alert-test requires --alert-webhook <url>");
    };
    let redacted = llmrace::util::redact_url(url);
    let test_alert = llmrace::watch::Alert {
        round: 0,
        provider: "test".into(),
        metric: "alert-test",
        baseline: 100.0,
        current: 200.0,
        delta_pct: 100.0,
    };
    let client = llmrace::provider::benchmark_client(std::time::Duration::from_secs(10), 1)?;
    llmrace::notify::post_webhook(&client, url, &test_alert)
        .await
        .with_context(|| format!("sending test alert to {redacted}"))?;
    println!("✓ test alert sent to {redacted} — check your Slack/Discord");
    if notify_desktop {
        llmrace::notify::desktop_notification(
            "llmrace alert-test",
            "If you can read this, desktop notifications work",
        );
    }
    Ok(())
}

/// `llmrace --recommend [--json] [--export litellm] [--out path]`
pub(crate) fn recommend(
    json: bool,
    export: Option<&str>,
    out: &str,
    storage: &str,
    price_book: Option<&llmrace::cost::PriceBook>,
) -> Result<()> {
    let records = crate::run::reports::load_history_entries(storage)?;
    let profiles = llmrace::recommend::build_profiles_with_price_book(&records, price_book);
    if let Some(fmt) = export {
        if json {
            anyhow::bail!("--export cannot be combined with --json");
        }
        if !fmt.eq_ignore_ascii_case("litellm") {
            anyhow::bail!("invalid --export '{fmt}' (supported: litellm)");
        }
        let yaml = llmrace::recommend::render_litellm_config(&profiles);
        if out == "-" || out == "llmrace-report.md" {
            print!("{yaml}");
        } else {
            let dest = std::path::Path::new(out);
            crate::run::reports::write_atomic(dest, yaml.as_bytes())?;
            println!(
                "\u{2713} LiteLLM router config written to {}",
                dest.display()
            );
        }
        return Ok(());
    }
    if json {
        let payload: Vec<serde_json::Value> = profiles
            .iter()
            .map(|p| {
                serde_json::json!({
                    "provider": p.name,
                    "model": p.current_model,
                    "races": p.races,
                    "median_latency_ms": p.median_latency_ms,
                    "median_ttfb_ms": p.median_ttfb_ms,
                    "median_tokens_per_sec": p.median_tokens_per_sec,
                    "latency_cv": p.latency_cv,
                    "cost_per_run_usd": p.cost_per_run_usd,
                    "monthly_cost_usd": p.monthly_cost_usd,
                    "value_for_money": p.value_for_money,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "tool": "llmrace",
                "mode": "recommend",
                "version": env!("CARGO_PKG_VERSION"),
                "providers": payload,
            }))?
        );
    } else {
        print!("{}", llmrace::recommend::render_recommendation(&profiles));
    }
    Ok(())
}

/// Sanitizes a suite entry name into a safe filename slug without path
/// separators or leading dots/hyphens.
fn sanitize_suite_slug(name: &str, idx: usize) -> String {
    let replaced: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = replaced.trim_start_matches(['.', '-']);
    if trimmed.is_empty() {
        format!("suite-{}", idx + 1)
    } else {
        trimmed.to_string()
    }
}

/// `llmrace --suite <file>`: run each suite entry sequentially and return the
/// process exit code.
pub(crate) async fn run_suite(
    suite: llmrace::suite::SuiteFile,
    cli: &crate::Cli,
    config: Option<&llmrace::config::Config>,
    preloaded_cli_prices: Option<&llmrace::cost::PriceBook>,
) -> anyhow::Result<i32> {
    let mut results: Vec<llmrace::suite::SuiteResult> = Vec::new();
    let discovered = crate::discover_config_if_missing(config)?;
    let effective_config = config.or(discovered.as_ref());

    // Shared race configuration, built once by the same builder the race
    // path uses. Entries clone it and override what they define.
    let mut base_cli = cli.clone();
    base_cli.judge = None;
    base_cli.rubric = None;
    base_cli.preset = None;
    base_cli.context_tokens = None;
    base_cli.images.clear();
    base_cli.pr_comment = None;
    base_cli.slo.clear();
    base_cli.profile_slo = None;
    if base_cli.providers.is_empty() {
        base_cli.providers = suite
            .suites
            .first()
            .map(|entry| entry.providers.clone())
            .unwrap_or_default();
    }
    let base =
        crate::build_run_config_with_prices(base_cli, effective_config, preloaded_cli_prices)?;

    // Validate every suite entry up front before executing any requests.
    let mut resolved_specs: Vec<Vec<llmrace::provider::ProviderSpec>> =
        Vec::with_capacity(suite.suites.len());
    for entry in &suite.suites {
        if entry.max_tokens == 0 {
            anyhow::bail!("suite entry '{}': max_tokens must be positive", entry.name);
        }
        let runs = entry.runs.max(1);
        if entry.warmup.checked_add(runs).is_none() {
            anyhow::bail!("suite entry '{}': round count overflow", entry.name);
        }
        let providers: Vec<String> = if !cli.providers.is_empty() {
            cli.providers.clone()
        } else {
            entry.providers.clone()
        };
        let mut specs: Vec<llmrace::provider::ProviderSpec> = Vec::with_capacity(providers.len());
        for name in &providers {
            specs.push(crate::resolve_provider_arg(name, effective_config)?);
        }
        if specs.is_empty() {
            anyhow::bail!("suite entry '{}' has no providers", entry.name);
        }
        crate::check_provider_credentials(&specs)?;
        resolved_specs.push(specs);
    }

    let signal_guard = crate::run::SignalGuard::install(
        "\u{23f9} interrupt received — finishing in-flight suite entry, then writing reports…",
    );
    let stop = signal_guard.flag();

    for ((idx, entry), specs) in suite.suites.iter().enumerate().zip(resolved_specs) {
        if stop.load(std::sync::atomic::Ordering::Relaxed) && idx > 0 {
            break;
        }
        println!(
            "\n▸ suite {}/{} — {} ({})",
            idx + 1,
            suite.suites.len(),
            entry.name,
            entry.description
        );

        // resolve the prompt. A workload or preset replaces the single string.
        let workload = if let Some(path) = &entry.workload {
            llmrace::workload::load(std::path::Path::new(path))
                .map_err(|e| anyhow::anyhow!("{e}"))?
        } else if let Some(preset_name) = &entry.preset {
            llmrace::presets::load(preset_name).map_err(|e| anyhow::anyhow!("{e}"))?
        } else {
            Vec::new()
        };
        let prompt = if let Some(first) = workload.first() {
            first.prompt.clone()
        } else if let Some(p) = &entry.prompt {
            p.clone()
        } else if let Some(pf) = &entry.prompt_file {
            llmrace::util::read_regular_file_bounded(
                std::path::Path::new(pf),
                4 * 1024 * 1024,
                "prompt file",
            )
            .with_context(|| format!("reading prompt file {pf}"))?
        } else {
            cli.prompt.clone()
        };
        let prompt_label = if let Some(path) = &entry.workload {
            format!("workload {path} ({} prompts)", workload.len())
        } else {
            prompt.clone()
        };

        // per-suite output file so each race's reports are preserved:
        // race.md becomes race-<sanitized-suite-name>.md
        let suite_out = {
            let stem = cli
                .out
                .strip_suffix(".md")
                .unwrap_or(cli.out.trim_end_matches('.'));
            let slug = sanitize_suite_slug(&entry.name, idx);
            format!("{stem}-{slug}.md")
        };

        // one builder for the whole RunConfig: the suite only overrides
        // what the entry itself defines, so a flag added to the race path
        // (weights, warmup mode, retries, gates, new report formats)
        // reaches suites automatically instead of drifting
        let mut cfg = base.clone();
        cfg.client = llmrace::provider::benchmark_client(
            std::time::Duration::from_secs(cli.timeout),
            entry.concurrency,
        )?;
        cfg.providers = specs;
        cfg.prompt = prompt_label;
        cfg.bench.prompt = prompt;
        cfg.bench.workload = workload;
        cfg.bench.images = Vec::new();
        cfg.bench.runs = entry.runs.max(1);
        cfg.bench.warmup = entry.warmup;
        cfg.bench.concurrency = entry.concurrency.max(1);
        cfg.bench.max_tokens = entry.max_tokens;
        cfg.bench.tools = entry.tools;
        cfg.bench.tool_task = entry
            .tool_task
            .clone()
            .unwrap_or_else(|| "weather".to_string());
        cfg.bench.duration_secs = None;
        cfg.bench.arrival_mode = llmrace::bench::ArrivalMode::ClosedLoop;
        cfg.bench.max_in_flight = None;
        cfg.bench.rubric = None;
        cfg.bench.judge_provider = None;
        cfg.bench.judge_model = None;
        cfg.judge = None;
        cfg.slo = None;
        cfg.sweep = entry.sweep.clone();
        cfg.ramp = None;
        cfg.ramp_rps = None;
        cfg.ramp_rps_arrival = None;
        cfg.ramp_rps_max_in_flight = None;
        cfg.watch = false;
        cfg.no_tui = true;
        cfg.out = suite_out;

        // run headless, collect results
        let (exit, lane_summaries) =
            crate::run::run_race_with_stop(cfg, std::sync::Arc::clone(&stop)).await?;
        let failed = exit != 0;
        results.push(llmrace::suite::SuiteResult {
            name: entry.name.clone(),
            description: entry.description.clone(),
            summaries: lane_summaries,
            failed,
        });
    }
    drop(signal_guard);

    // combined report
    let report = llmrace::suite::combined_report(&results);
    let path = if cli.out.ends_with(".md") {
        cli.out.replace(".md", "-suite.md")
    } else {
        format!("{}-suite.md", cli.out)
    };
    crate::run::reports::write_atomic(std::path::Path::new(&path), report.as_bytes())?;
    println!("\n📄 suite report saved to {path}");

    if results.iter().any(|r| r.failed) {
        return Ok(1);
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::{compare, sanitize_suite_slug, CompareOptions};

    #[test]
    fn sanitize_suite_slug_blocks_path_traversal_and_falls_back() {
        assert_eq!(sanitize_suite_slug("../../etc/passwd", 0), "etc-passwd");
        assert_eq!(sanitize_suite_slug("..", 0), "suite-1");
        assert_eq!(sanitize_suite_slug("...---", 2), "suite-3");
        assert_eq!(sanitize_suite_slug("latency short", 0), "latency-short");
        assert_eq!(
            sanitize_suite_slug(".hidden/sub\\name", 1),
            "hidden-sub-name"
        );
        assert_eq!(sanitize_suite_slug("fast_v1.2", 0), "fast_v1.2");
    }

    #[test]
    fn compare_gate_exits_and_writes_only_requested_artifacts_without_overwriting_inputs() {
        let dir =
            std::env::temp_dir().join(format!("llmrace-compare-gate-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let base_path = dir.join("base.json");
        let curr_path = dir.join("curr.json");
        let base_json = serde_json::json!({
            "providers": [{
                "provider": "mock",
                "model": "mock-1",
                "mean_total_ms": 100.0,
                "p95_total_ms": 120.0,
                "mean_ttfb_ms": 20.0,
                "mean_tokens_per_sec": 100.0
            }]
        });
        let curr_regressed_json = serde_json::json!({
            "providers": [{
                "provider": "mock",
                "model": "mock-1",
                "mean_total_ms": 250.0,
                "p95_total_ms": 300.0,
                "mean_ttfb_ms": 60.0,
                "mean_tokens_per_sec": 40.0
            }]
        });
        std::fs::write(&base_path, serde_json::to_string(&base_json).unwrap()).unwrap();
        std::fs::write(
            &curr_path,
            serde_json::to_string(&curr_regressed_json).unwrap(),
        )
        .unwrap();
        let paths = vec![
            base_path.to_string_lossy().into_owned(),
            curr_path.to_string_lossy().into_owned(),
        ];

        // 1. Without --gate, regressed comparison still exits 0 and writes no unsolicited .md.
        let out_base = dir.join("compare-out.md");
        let code_no_gate = compare(
            &paths,
            &CompareOptions {
                max_regression_pct: 15.0,
                gate: false,
                require_significance: false,
                fail_on_inconclusive: false,
                json: false,
                junit: false,
                sarif: false,
                out: out_base.to_str().unwrap(),
            },
        )
        .unwrap();
        assert_eq!(code_no_gate, 0);
        assert!(
            !out_base.exists(),
            "compare must not write unsolicited markdown report"
        );

        // 2. With --gate and --json/--junit/--sarif, regressed comparison exits 1 and writes artifacts.
        let code_gate_fail = compare(
            &paths,
            &CompareOptions {
                max_regression_pct: 15.0,
                gate: true,
                require_significance: false,
                fail_on_inconclusive: false,
                json: true,
                junit: true,
                sarif: true,
                out: out_base.to_str().unwrap(),
            },
        )
        .unwrap();
        assert_eq!(code_gate_fail, 1);
        assert!(!out_base.exists());
        let json_doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("compare-out.json")).unwrap())
                .unwrap();
        assert_eq!(json_doc["mode"], "compare");
        assert_eq!(json_doc["gate_failed"], true);
        assert!(std::fs::read_to_string(dir.join("compare-out.xml"))
            .unwrap()
            .contains("<failure"));
        let sarif_doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("compare-out.sarif")).unwrap())
                .unwrap();
        assert!(!sarif_doc["runs"][0]["results"]
            .as_array()
            .unwrap()
            .is_empty());

        // 3. Refuses to overwrite either input path.
        let overwrite_err = compare(
            &paths,
            &CompareOptions {
                max_regression_pct: 15.0,
                gate: false,
                require_significance: false,
                fail_on_inconclusive: false,
                json: true,
                junit: false,
                sarif: false,
                out: base_path.to_str().unwrap(),
            },
        )
        .unwrap_err()
        .to_string();
        assert!(
            overwrite_err.contains("refusing to overwrite input report"),
            "{overwrite_err}"
        );

        // 4. Passing comparison with --gate exits 0.
        let identical = vec![
            base_path.to_string_lossy().into_owned(),
            base_path.to_string_lossy().into_owned(),
        ];
        let code_pass = compare(
            &identical,
            &CompareOptions {
                max_regression_pct: 15.0,
                gate: true,
                require_significance: false,
                fail_on_inconclusive: false,
                json: false,
                junit: false,
                sarif: false,
                out: out_base.to_str().unwrap(),
            },
        )
        .unwrap();
        assert_eq!(code_pass, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_ci_workflow_dedups_secrets_and_includes_hardening() {
        let mock_yaml = super::render_ci_workflow(&[]);
        assert!(mock_yaml.contains("timeout-minutes: 15"));
        assert!(mock_yaml.contains("persist-credentials: false"));
        assert!(mock_yaml.contains("cancel-in-progress: true"));
        assert!(mock_yaml.contains("providers: \"mock=mock-fast mock=mock-steady\""));

        let cloud_yaml = super::render_ci_workflow(&[
            ("openai", "OPENAI_API_KEY"),
            ("openai-responses", "OPENAI_API_KEY"),
            ("groq", "GROQ_API_KEY"),
        ]);
        assert_eq!(
            cloud_yaml
                .matches("OPENAI_API_KEY: ${{ secrets.OPENAI_API_KEY }}")
                .count(),
            1
        );
        assert!(cloud_yaml.contains("GROQ_API_KEY: ${{ secrets.GROQ_API_KEY }}"));
        assert!(cloud_yaml.contains("providers: \"openai openai-responses groq\""));
    }
}
