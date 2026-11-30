//! Standalone informational modes: `--init`, `--doctor`, `--list`,
//! `--models`, `--version-json`, `--alert-test`, `--recommend`,
//! `--dashboard`, `--trend`, `--compare`, `--merge`, `--completions`,
//! `--man`, `--suite`. Each handler declares only the inputs it needs,
//! so mode logic stays decoupled from the full CLI surface.

use anyhow::{Context, Result};

/// `llmrace --init`
pub(crate) fn init() -> Result<()> {
    let path = std::path::Path::new("llmrace.toml");
    if path.exists() {
        anyhow::bail!("llmrace.toml already exists — edit it or remove it first");
    }
    crate::run::reports::write_atomic(path, include_str!("../examples/llmrace.toml").as_bytes())
        .with_context(|| "writing llmrace.toml")?;
    println!("Created llmrace.toml with example profiles (fast, overnight, saturation, repro, ci)");
    println!("Edit it, then run: llmrace --profile fast");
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
                        llmrace::doctor::Status::Warn => "warn",
                        llmrace::doctor::Status::Fail => "fail",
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
pub(crate) fn completions(shell: &str) -> Result<()> {
    let shell: clap_complete::Shell = shell
        .parse()
        .map_err(|e| anyhow::anyhow!("unknown shell '{shell}': {e}"))?;
    let mut cmd = <crate::Cli as clap::CommandFactory>::command();
    let name = cmd.get_name().to_string();
    clap_complete::generate(shell, &mut cmd, name, &mut std::io::stdout());
    Ok(())
}

/// `llmrace --man`
pub(crate) fn man() -> Result<()> {
    let cmd = <crate::Cli as clap::CommandFactory>::command();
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
    println!("{:<14} {:<30} NEEDS", "PROVIDER", "DEFAULT MODEL");
    for p in ProviderSpec::registry() {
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
        println!("{:<14} {:<30} {}{}", p.id, p.default_model, needs, marker);
    }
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

/// `llmrace --compare a.json,b.json`
pub(crate) fn compare(paths: &[String], max_regression_pct: f64) -> Result<()> {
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
    let report = llmrace::regression::compare_baselines(&b, &a, max_regression_pct);
    println!(
        "\u{2696}  comparing {} (baseline) vs {} (current)\n",
        paths[0], paths[1]
    );
    println!("{}", report.terminal_table(max_regression_pct));
    Ok(())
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

/// `llmrace --recommend [--json]`
pub(crate) fn recommend(json: bool, storage: &str) -> Result<()> {
    let records = crate::run::reports::load_history_entries(storage)?;
    let profiles = llmrace::recommend::build_profiles(&records);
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
) -> anyhow::Result<i32> {
    let mut results: Vec<llmrace::suite::SuiteResult> = Vec::new();
    let discovered = match config {
        Some(_) => None,
        None => Some(llmrace::config::Config::discover().with_context(|| "loading llmrace.toml")?),
    };
    let effective_config = config.or(discovered.as_ref());

    // Shared race configuration, built once by the same builder the race
    // path uses. Entries clone it and override what they define.
    let mut base_cli = cli.clone();
    base_cli.judge = None;
    base_cli.rubric = None;
    if base_cli.providers.is_empty() {
        base_cli.providers = suite
            .suites
            .first()
            .map(|entry| entry.providers.clone())
            .unwrap_or_default();
    }
    let base = crate::build_run_config(base_cli, effective_config)?;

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

        // resolve the prompt. A workload replaces the single string.
        let workload = if let Some(path) = &entry.workload {
            llmrace::workload::load(std::path::Path::new(path))
                .map_err(|e| anyhow::anyhow!("{e}"))?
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
    use super::sanitize_suite_slug;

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
}
