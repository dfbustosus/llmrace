//! Provider/profile resolution and run-config building extracted from the CLI root.

use super::*;

/// Pre-flight credential check for experimental providers (Bedrock, Vertex),
/// shared by `--suite` and standard race builds.
pub(crate) fn check_provider_credentials(selected: &[ProviderSpec]) -> Result<()> {
    for spec in selected {
        if spec.experimental {
            match spec.wire {
                llmrace::provider::Wire::Bedrock => {
                    if llmrace::provider::sigv4_credential_check().is_none() {
                        anyhow::bail!(
                            "bedrock requires AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY (AWS_REGION defaults to us-east-1)"
                        );
                    }
                }
                llmrace::provider::Wire::Vertex
                    if std::env::var("GOOGLE_APPLICATION_CREDENTIALS").is_err() =>
                {
                    anyhow::bail!(
                        "vertex requires GOOGLE_APPLICATION_CREDENTIALS (service-account JSON), GOOGLE_CLOUD_PROJECT and GOOGLE_CLOUD_REGION"
                    );
                }
                llmrace::provider::Wire::Vertex => {}
                _ => {}
            }
        }
    }
    Ok(())
}

pub(crate) fn discover_config_if_missing(
    config: Option<&llmrace::config::Config>,
) -> Result<Option<llmrace::config::Config>> {
    match config {
        Some(_) => Ok(None),
        None => Ok(Some(
            llmrace::config::Config::discover().with_context(|| "loading llmrace.toml")?,
        )),
    }
}

/// Resolves the CLI into the plain data the race path needs.
#[cfg(test)]
pub(crate) fn build_run_config(
    cli: Cli,
    config: Option<&llmrace::config::Config>,
) -> Result<RunConfig> {
    build_run_config_with_prices(cli, config, None)
}

pub(crate) fn build_run_config_with_prices(
    cli: Cli,
    config: Option<&llmrace::config::Config>,
    preloaded_cli_prices: Option<&llmrace::cost::PriceBook>,
) -> Result<RunConfig> {
    let discovered = discover_config_if_missing(config)?;
    let effective_config = config.or(discovered.as_ref());
    let owned_cli_prices;
    let cli_prices = match preloaded_cli_prices {
        Some(book) => book,
        None => {
            owned_cli_prices = build_cli_price_overrides(cli.price_file.as_deref(), &cli.prices)?;
            &owned_cli_prices
        }
    };
    let price_book = merge_config_pricing(effective_config, cli_prices)?;
    let selected = resolve_providers(&cli, effective_config)?;
    let mut custom_variants = effective_config
        .map(|c| c.variants.clone())
        .unwrap_or_default();
    let mut sweep = cli.sweep.clone();
    if let Some(spec) = &cli.context_tokens {
        if cli.workload.is_some() || cli.preset.is_some() {
            anyhow::bail!("--context-tokens cannot be combined with --workload or --preset");
        }
        let sizes = llmrace::context::parse_sizes(spec).map_err(|e| anyhow::anyhow!("{e}"))?;
        let question = if cli.prompt == llmrace::race::DEFAULT_PROMPT {
            llmrace::context::DEFAULT_CONTEXT_QUESTION
        } else {
            cli.prompt.as_str()
        };
        let generated = llmrace::context::build_variants(&sizes, question);
        let mut names = Vec::with_capacity(generated.len());
        for (name, prompt) in generated {
            names.push(name.clone());
            custom_variants.insert(name, prompt);
        }
        sweep = Some(names.join(","));
    }

    // pre-flight: fail fast on experimental providers missing credentials
    // (better than starting the race and failing on the first request)
    check_provider_credentials(&selected)?;
    let sampling = sampling_from_cli(&cli)?;
    let (arrival_mode, max_in_flight) = resolve_arrival_from_cli(&cli)?;
    let slo = resolve_slo_from_cli(&cli)?;
    if slo.is_some() && (cli.ramp.is_some() || cli.ramp_rps.is_some() || cli.suite.is_some()) {
        anyhow::bail!("--slo / profile slo cannot be combined with --ramp, --ramp-rps, or --suite");
    }

    let runs = if cli.duration.is_some() {
        100_000
    } else {
        cli.runs
    };
    if cli.warmup.checked_add(runs.max(1)).is_none() {
        anyhow::bail!("round count overflow: warmup + runs exceeds maximum");
    }
    if cli.workload.is_some() && cli.preset.is_some() {
        anyhow::bail!("--preset and --workload are mutually exclusive");
    }
    if !cli.images.is_empty()
        && (cli.workload.is_some()
            || cli.preset.is_some()
            || cli.context_tokens.is_some()
            || cli.suite.is_some()
            || cli.import_workload.is_some())
    {
        anyhow::bail!(
            "--image cannot be combined with --workload, --preset, --context-tokens, --suite, or --import-workload"
        );
    }
    if cli.images.len() > llmrace::image::MAX_IMAGES_PER_PROMPT {
        anyhow::bail!(
            "prompt attaches {} images (maximum {})",
            cli.images.len(),
            llmrace::image::MAX_IMAGES_PER_PROMPT
        );
    }
    let mut images = Vec::with_capacity(cli.images.len());
    for raw_img in &cli.images {
        let img = llmrace::image::ImageAttachment::from_cli_arg(raw_img)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        images.push(img);
    }
    llmrace::image::validate_prompt_images(&images).map_err(|e| anyhow::anyhow!("{e}"))?;
    let workload = if let Some(path) = &cli.workload {
        llmrace::workload::load(std::path::Path::new(path)).map_err(|e| anyhow::anyhow!("{e}"))?
    } else if let Some(preset_name) = &cli.preset {
        llmrace::presets::load(preset_name).map_err(|e| anyhow::anyhow!("{e}"))?
    } else {
        Vec::new()
    };
    if let Some(rubric) = &cli.rubric {
        llmrace::judge::validate_rubric(rubric)
            .map_err(|msg| anyhow::anyhow!("invalid --rubric: {msg}"))?;
    }
    let any_rubric = cli.rubric.is_some() || workload.iter().any(|w| w.rubric.is_some());
    if (cli.judge.is_some() || any_rubric)
        && (cli.ramp.is_some() || cli.ramp_rps.is_some() || cli.watch)
    {
        anyhow::bail!("--judge / --rubric cannot be combined with --ramp, --ramp-rps, or --watch");
    }
    if any_rubric && cli.judge.is_none() {
        anyhow::bail!("rubric requires --judge <provider[=model]>");
    }
    if cli.judge.is_some() && !any_rubric {
        anyhow::bail!("--judge requires --rubric <TEXT> or a workload with per-prompt rubrics");
    }
    let judge = match &cli.judge {
        Some(raw) => Some(resolve_judge_arg(raw, effective_config)?),
        None => None,
    };
    let (judge_provider, judge_model) = match &judge {
        Some(j) => (Some(j.spec.id.to_string()), Some(j.model.clone())),
        None => (None, None),
    };
    let prompt_label = if let Some(path) = &cli.workload {
        format!("workload {path} ({} prompts)", workload.len())
    } else if let Some(preset_name) = &cli.preset {
        format!("preset {preset_name} ({} prompts)", workload.len())
    } else if let Some(spec) = &cli.context_tokens {
        format!("context sweep ({spec})")
    } else {
        cli.prompt.clone()
    };
    let bench_prompt = if let Some(first) = workload.first() {
        first.prompt.clone()
    } else {
        match &cli.tools {
            Some(task) => {
                let t = llmrace::tools::find(task).with_context(|| {
                    format!("unknown tool task '{task}' (weather, math, lookup)")
                })?;
                t.prompt.to_string()
            }
            None => cli.prompt.clone(),
        }
    };
    let bench = BenchConfig {
        prompt: bench_prompt,
        workload,
        images,
        max_tokens: cli.max_tokens,
        runs: runs.max(1),
        warmup: cli.warmup,
        concurrency: cli.concurrency.max(1),
        timeout_secs: cli.timeout,
        tools: cli.tools.is_some(),
        tool_task: cli.tools.clone().unwrap_or_else(|| "weather".to_string()),
        variant: None,
        duration_secs: cli.duration,
        retries: cli.retries,
        sampling,
        price_book: Some(price_book),
        warmup_mode: cli.warmup_mode(),
        arrival_mode,
        max_in_flight,
        rubric: cli.rubric,
        judge_provider,
        judge_model,
    };
    bench
        .validate_arrival()
        .map_err(|msg| anyhow::anyhow!("{msg}"))?;
    let pool_size = bench
        .effective_pool_size()
        .max(judge.as_ref().map_or(1, |j| j.concurrency));
    let client_timeout_secs = cli
        .timeout
        .max(judge.as_ref().map_or(0, |j| j.timeout_secs));
    let client = llmrace::provider::benchmark_client(
        std::time::Duration::from_secs(client_timeout_secs),
        pool_size,
    )?;
    let weights = match &cli.weights {
        Some(spec) => llmrace::score::Weights::parse(spec)
            .map_err(|e| anyhow::anyhow!("invalid --weights '{spec}': {e}"))?,
        None => llmrace::score::Weights::default(),
    };
    let tag = match cli.tag.as_deref() {
        Some(raw) => Some(
            llmrace::report::normalize_tag(raw)
                .map_err(|msg| anyhow::anyhow!("invalid --tag: {msg}"))?,
        ),
        None if cli.local => Some(host_hardware_label()),
        None => None,
    };
    let ramp_rps_arrival = cli
        .ramp_rps
        .as_ref()
        .and_then(|_| cli.arrival.map(ArrivalArg::as_str));
    let ramp_rps_max_in_flight = cli.ramp_rps.as_ref().and(cli.max_in_flight);
    Ok(RunConfig {
        client,
        providers: selected,
        model_overrides: cli.model,
        bench,
        prompt: prompt_label,
        sweep,
        custom_variants,
        ramp: cli.ramp,
        ramp_rps: cli.ramp_rps,
        ramp_rps_arrival,
        ramp_rps_max_in_flight,
        quiet: cli.quiet,
        no_tui: cli.no_tui,
        winner: cli.winner,
        weights,
        histogram: cli.histogram,
        json: cli.json,
        csv: cli.csv,
        html: cli.html,
        card: cli.card,
        pr_comment: cli.pr_comment,
        junit: cli.junit,
        sarif: cli.sarif,
        out: cli.out,
        region: cli.region,
        tag,
        monthly_requests: cli.monthly_requests,
        push_gateway: cli.push_gateway,
        prom_output: cli.prom_output,
        alert_webhook: cli.alert_webhook,
        notify_desktop: cli.notify_desktop,
        record: cli.record,
        storage: cli.storage,
        max_ttfb: cli.max_ttfb,
        slo,
        baseline: cli.baseline,
        max_regression: cli.max_regression,
        require_significance: cli.require_significance,
        fail_on_inconclusive: cli.fail_on_inconclusive,
        watch: cli.watch,
        every_secs: cli.every,
        alert_rounds: cli.alert_rounds.max(1),
        judge,
    })
}

pub(crate) fn report_sibling(out: &str, ext: &str) -> String {
    if out == "-" {
        return format!("llmrace-report.{ext}");
    }
    let path = std::path::Path::new(out);
    if path.extension().is_some() {
        // `--out race.md` → race.json; `--out probe-eu.json` stays probe-eu.json
        path.with_extension(ext).to_string_lossy().into_owned()
    } else {
        format!("{out}.{ext}")
    }
}

/// Borrowed custom endpoint CLI arguments shared across race and `--models`.
pub(crate) struct CustomEndpointArgs<'a> {
    pub(crate) endpoint: &'a str,
    pub(crate) name: &'a str,
    pub(crate) api_key_env: Option<&'a str>,
    pub(crate) wire: Option<&'a str>,
    pub(crate) auth_header: Option<&'a str>,
    pub(crate) headers: &'a [String],
}

pub(crate) fn build_custom_provider(
    args: &CustomEndpointArgs<'_>,
    model: &str,
) -> Result<ProviderSpec> {
    llmrace::config::build_custom_provider_spec(&llmrace::config::CustomEndpointSpec {
        name: args.name,
        endpoint: args.endpoint,
        api_key_env: args.api_key_env,
        model,
        wire: args.wire,
        auth: args.auth_header,
        raw_headers: args.headers,
    })
    .map_err(|e| anyhow::anyhow!("{e}"))
}

pub(crate) fn resolve_provider_arg(
    arg: &str,
    config: Option<&llmrace::config::Config>,
) -> Result<ProviderSpec> {
    if let Some(cfg) = config {
        if let Some(spec) = cfg.provider_spec(arg).map_err(|e| anyhow::anyhow!("{e}"))? {
            return Ok(spec);
        }
    }
    ProviderSpec::parse(arg).with_context(|| {
        let id = arg.split_once('=').map_or(arg, |(id, _)| id);
        let registry = ProviderSpec::registry();
        let known = registry.iter().map(|p| p.id.as_ref()).chain(
            config
                .into_iter()
                .flat_map(|cfg| cfg.providers.keys().map(String::as_str)),
        );
        match closest_name(id, known) {
            Some(name) => {
                format!("unknown provider '{arg}'. Did you mean '{name}'? (try --list)")
            }
            None => format!("unknown provider '{arg}' (try --list)"),
        }
    })
}

/// Nearest known name within two edits, for "did you mean" hints.
fn closest_name<'a>(input: &str, known: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    // Every provider id is short, so a long argument is not a typo of one.
    if input.len() > 32 {
        return None;
    }
    let input = input.to_ascii_lowercase();
    known
        .map(|name| (edit_distance(&input, name), name))
        .filter(|(distance, name)| *distance <= 2 && *distance < name.len().min(input.len()))
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, name)| name)
}

/// Levenshtein distance over characters.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut next = Vec::with_capacity(row.len());
        let mut left = i + 1;
        next.push(left);
        for ((cb, diagonal), above) in b.iter().zip(&row).zip(row.iter().skip(1)) {
            left = (diagonal + usize::from(ca != *cb))
                .min(above + 1)
                .min(left + 1);
            next.push(left);
        }
        row = next;
    }
    row.last().copied().unwrap_or(0)
}

/// Turns `--demo` into an ordinary race over the simulated lanes.
pub(crate) fn apply_demo(cli: &mut Cli, runs_set: bool, warmup_set: bool) {
    cli.providers = llmrace::demo::lanes()
        .iter()
        .map(|lane| format!("{}={}", lane.id, lane.default_model))
        .collect();
    cli.preset = Some(llmrace::demo::PRESET.to_string());
    cli.tag = Some(llmrace::demo::TAG.to_string());
    cli.winner = true;
    if !runs_set {
        cli.runs = llmrace::demo::RUNS;
    }
    if !warmup_set {
        cli.warmup = 0;
    }
}

pub(crate) const DEMO_NEXT_STEPS: &str = "\n\
These lanes are simulated. demo-fast streams quickest but breaks the JSON Schema on\n\
half the prompts, so with the default weights demo-balanced takes the podium.\n\n\
Now race real models:\n  \
  llmrace --local --preset coding --winner             # every local server that is running\n  \
  llmrace openai anthropic --preset coding --max-tokens 1024 --winner\n  \
  llmrace --ui                                         # race from your browser";

pub(crate) fn resolve_judge_arg(
    raw: &str,
    config: Option<&llmrace::config::Config>,
) -> Result<llmrace::judge::JudgeConfig> {
    let (prov, model_opt) =
        llmrace::judge::parse_judge_spec(raw).map_err(|msg| anyhow::anyhow!("{msg}"))?;
    let normalized = match model_opt {
        Some(m) => format!("{prov}={m}"),
        None => prov.to_string(),
    };
    let spec = resolve_provider_arg(&normalized, config)?;
    let model = spec.default_model.to_string();
    let judge = llmrace::judge::JudgeConfig::new(spec, model);
    judge.validate().map_err(|e| anyhow::anyhow!("{e}"))?;
    judge
        .check_available()
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(judge)
}

pub(crate) const NO_PROVIDERS_HINT: &str = "no providers configured.\n\n\
See it work first, with no key and no network:\n  \
  llmrace --demo                   # 5-second simulated race\n  \
  llmrace --ui                     # interactive Web Studio\n\n\
Or configure an API key / local model server:\n  \
  export OPENAI_API_KEY=...        # also ANTHROPIC_API_KEY, GEMINI_API_KEY, GROQ_API_KEY, OPENROUTER_API_KEY\n  \
  llmrace ollama                   # or: mlx, vllm, sglang, lmstudio, llamacpp\n  \
  llmrace --doctor                 # inspect keys, endpoints, and local daemons";

const NO_LOCAL_PROVIDERS_HINT: &str = "no running local LLM servers found for --local.\n\n\
Start at least one local inference server, then re-run `llmrace --local --winner --card`:\n  \
  ollama serve                                  # http://localhost:11434\n  \
  mlx_lm.server --model <repo> --port 8080      # http://localhost:8080\n  \
  llama-server -m <model.gguf> --port 8080      # http://localhost:8080\n  \
  vllm serve <model> --port 8000                # http://localhost:8000\n  \
  python -m sglang.launch_server --port 30000   # http://localhost:30000\n  \
  LM Studio local server                        # http://localhost:1234\n\n\
Tip: when running both mlx and llama-server on different ports, register the second via `--endpoint` or `llmrace.toml`.\n\
Run `llmrace --doctor` to inspect local daemon reachability.";

/// Concise cross-platform host hardware summary shared by `--local` auto-tags
/// and Studio `/api/meta`. Prefers chip + RAM when the OS exposes them so
/// leaderboard cards name the rig (`Apple M5 Pro · 48GB · 18 cores`) instead
/// of a generic `macos aarch64 · 18 cores` string.
pub(crate) fn host_hardware_label() -> String {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let chip = host_chip_name();
    let ram_gb = host_ram_gb();
    let mut parts: Vec<String> = Vec::with_capacity(3);
    match chip {
        Some(name) => parts.push(name),
        None => parts.push(format!(
            "{} {}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )),
    }
    if let Some(gb) = ram_gb {
        parts.push(format!("{gb}GB"));
    }
    parts.push(format!("{cpus} cores"));
    let label = parts.join(" \u{00b7} ");
    llmrace::report::normalize_tag(&label).unwrap_or_else(|_| {
        format!(
            "{} {} \u{00b7} {} cores",
            std::env::consts::OS,
            std::env::consts::ARCH,
            cpus
        )
    })
}

/// Best-effort CPU/SoC marketing name. Failures fall back to OS/arch.
fn host_chip_name() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        bounded_cmd_stdout("sysctl", &["-n", "machdep.cpu.brand_string"])
    }
    #[cfg(target_os = "linux")]
    {
        let text = read_small_file("/proc/cpuinfo")?;
        for line in text.lines().take(64) {
            let Some(rest) = line
                .strip_prefix("model name")
                .or_else(|| line.strip_prefix("Model"))
            else {
                continue;
            };
            let name = rest.trim_start_matches([':', ' ', '\t']).trim();
            if !name.is_empty() {
                return sanitize_hw_fragment(name);
            }
        }
        None
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// Best-effort installed RAM in whole GiB, rounded to nearest.
fn host_ram_gb() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let raw = bounded_cmd_stdout("sysctl", &["-n", "hw.memsize"])?;
        let bytes: u64 = raw.parse().ok()?;
        bytes_to_gib(bytes)
    }
    #[cfg(target_os = "linux")]
    {
        let text = read_small_file("/proc/meminfo")?;
        for line in text.lines().take(8) {
            let Some(rest) = line.strip_prefix("MemTotal:") else {
                continue;
            };
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return bytes_to_gib(kb.saturating_mul(1024));
        }
        None
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn bytes_to_gib(bytes: u64) -> Option<u64> {
    if bytes == 0 {
        return None;
    }
    Some(bytes.saturating_add(1 << 29) / (1 << 30))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn sanitize_hw_fragment(raw: &str) -> Option<String> {
    let cleaned = llmrace::util::sanitize_control_chars(raw);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    let capped: String = trimmed.chars().take(48).collect();
    Some(capped)
}

#[cfg(target_os = "macos")]
fn bounded_cmd_stdout(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.len() > 256 {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    sanitize_hw_fragment(text.trim())
}

#[cfg(target_os = "linux")]
fn read_small_file(path: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > 64 * 1024 {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Returns `true` for built-in keyless non-mock local inference providers.
pub(crate) fn is_builtin_local_provider(spec: &ProviderSpec) -> bool {
    spec.api_key_env.is_none() && *spec.id != *"mock"
}

/// Extracts `(normalized_host, port)` strictly for loopback endpoints
/// (`localhost` or `IpAddr::is_loopback()`), never triggering DNS or SSRF.
pub(crate) fn loopback_host_port(endpoint: &str) -> Option<(String, u16)> {
    let url = reqwest::Url::parse(endpoint).ok()?;
    let host = url.host_str()?;
    let port = url.port_or_known_default()?;
    let is_loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if !is_loopback {
        return None;
    }
    Some((host.to_ascii_lowercase(), port))
}

/// Filters the built-in registry to keyless non-mock local providers whose
/// loopback endpoint responds to `probe`, excluding opt-in wire aliases
/// (`ollama-native`) and deduplicating shared loopback ports (such as `:8080`
/// between `mlx` and `llamacpp`) so one daemon is never raced concurrently
/// against itself.
pub(crate) fn discover_local_providers(
    registry: &[ProviderSpec],
    probe: impl Fn(&str) -> bool,
) -> Vec<ProviderSpec> {
    let mut candidates: Vec<&ProviderSpec> = registry
        .iter()
        .filter(|p| is_builtin_local_provider(p) && *p.id != *"ollama-native")
        .collect();
    // On Apple Silicon, prefer `mlx` when a single server is listening on :8080.
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        candidates.sort_by_key(|p| usize::from(*p.id != *"mlx"));
    }

    let mut seen_ports: std::collections::BTreeSet<u16> = std::collections::BTreeSet::new();
    let mut discovered = Vec::new();
    for spec in candidates {
        let Some((_, port)) = loopback_host_port(&spec.endpoint) else {
            continue;
        };
        if seen_ports.contains(&port) {
            continue;
        }
        if probe(&spec.endpoint) {
            seen_ports.insert(port);
            discovered.push(spec.clone());
        }
    }
    discovered
}

pub(crate) fn resolve_providers(
    cli: &Cli,
    config: Option<&llmrace::config::Config>,
) -> Result<Vec<ProviderSpec>> {
    let mut out: Vec<ProviderSpec> = Vec::new();
    if let Some(custom) = cli.custom_endpoint_args() {
        let model = resolve_model(&cli.model, "custom", "default");
        out.push(build_custom_provider(&custom, &model)?);
    }
    if cli.local {
        let locals = discover_local_providers(&ProviderSpec::registry(), local_endpoint_listening);
        if locals.is_empty() {
            anyhow::bail!("{NO_LOCAL_PROVIDERS_HINT}");
        }
        out.extend(locals);
    }
    if !cli.providers.is_empty() {
        let mut explicit_specs = Vec::with_capacity(cli.providers.len());
        for arg in &cli.providers {
            // `provider=model` entries race that provider with a specific
            // model; the same provider may appear multiple times with
            // different models.
            explicit_specs.push(resolve_provider_arg(arg, config)?);
        }
        if cli.local {
            // If an explicit provider overrides a discovered local engine
            // (e.g. `llmrace --local ollama=qwen2.5:7b`), replace the
            // auto-discovered default lane instead of double-racing it.
            let overridden_ids: std::collections::BTreeSet<&str> =
                explicit_specs.iter().map(|s| s.id.as_ref()).collect();
            out.retain(|existing| !overridden_ids.contains(existing.id.as_ref()));
        }
        out.extend(explicit_specs);
        return Ok(out);
    }
    if out.is_empty() {
        let available: Vec<ProviderSpec> = ProviderSpec::registry()
            .into_iter()
            .filter(|p| *p.id != *"mock" && !p.opt_in && p.is_available())
            .filter(|p| p.api_key_env.is_some() || local_endpoint_listening(&p.endpoint))
            .collect();
        if available.is_empty() {
            anyhow::bail!("{NO_PROVIDERS_HINT}");
        }
        return Ok(available);
    }
    Ok(out)
}

/// Fast non-DNS loopback TCP probe used during bare `llmrace` auto-detect and
/// `--local` discovery so keyless local daemons join only when listening.
pub(crate) fn local_endpoint_listening(endpoint: &str) -> bool {
    let Some((host, port)) = loopback_host_port(endpoint) else {
        return false;
    };
    let timeout = std::time::Duration::from_millis(80);
    if host == "localhost" {
        let v4 = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let v6 = std::net::SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], port));
        return std::net::TcpStream::connect_timeout(&v4, timeout).is_ok()
            || std::net::TcpStream::connect_timeout(&v6, timeout).is_ok();
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
        if !ip.is_loopback() {
            return false;
        }
        let addr = std::net::SocketAddr::new(ip, port);
        return std::net::TcpStream::connect_timeout(&addr, timeout).is_ok();
    }
    false
}

pub(crate) fn apply_profile_fields(
    cli: &mut Cli,
    profile: &llmrace::config::Profile,
    explicit: &dyn Fn(&str) -> bool,
) {
    if cli.providers.is_empty() && !profile.providers.is_empty() {
        cli.providers = profile.providers.clone();
    }
    if cli.model.is_empty() {
        if let Some(model) = &profile.model {
            cli.model = vec![model.clone()];
        }
    }
    if !explicit("prompt")
        && !explicit("prompt_file")
        && !explicit("workload")
        && !explicit("preset")
        && !explicit("context_tokens")
    {
        if let Some(prompt) = &profile.prompt {
            cli.prompt = prompt.clone();
        }
        if !explicit("images") {
            if let Some(workload) = &profile.workload {
                cli.workload = Some(workload.clone());
            }
            if let Some(preset) = &profile.preset {
                cli.preset = Some(preset.clone());
            }
        }
    }
    if !explicit("runs") {
        if let Some(v) = profile.runs {
            cli.runs = v;
        }
    }
    if !explicit("warmup") {
        if let Some(v) = profile.warmup {
            cli.warmup = v;
        }
    }
    if !explicit("warmup_mode") {
        if let Some(v) = &profile.warmup_mode {
            cli.warmup_mode = v.clone();
        }
    }
    if !explicit("concurrency") && !explicit("rps") && !explicit("ramp_rps") {
        if let Some(v) = profile.concurrency {
            cli.concurrency = v;
        }
    }
    if !explicit("concurrency") && !explicit("ramp") && !explicit("suite") {
        if !explicit("rps") && !explicit("ramp_rps") {
            if let Some(v) = profile.rps {
                cli.rps = Some(v);
            }
        }
        if !explicit("arrival") {
            if let Some(v) = &profile.arrival {
                if let Some(parsed) = ArrivalArg::parse(v) {
                    cli.arrival = Some(parsed);
                }
            }
        }
        if !explicit("max_in_flight") {
            if let Some(v) = profile.max_in_flight {
                cli.max_in_flight = Some(v);
            }
        }
    }
    if !explicit("max_tokens") {
        if let Some(v) = profile.max_tokens {
            cli.max_tokens = v;
        }
    }
    if !explicit("timeout") {
        if let Some(v) = profile.timeout {
            cli.timeout = v;
        }
    }
    if !explicit("retries") {
        if let Some(v) = profile.retries {
            cli.retries = v;
        }
    }
    if !explicit("temperature") {
        if let Some(v) = profile.temperature {
            cli.temperature = Some(v);
        }
    }
    if !explicit("top_p") {
        if let Some(v) = profile.top_p {
            cli.top_p = Some(v);
        }
    }
    if !explicit("seed") {
        if let Some(v) = profile.seed {
            cli.seed = Some(v);
        }
    }
    if !explicit("reproducible") {
        if let Some(v) = profile.reproducible {
            cli.reproducible = v;
        }
    }
    if !explicit("system") {
        if let Some(v) = &profile.system {
            cli.system = Some(v.clone());
        }
    }
    if !explicit("json_output") && !explicit("response_schema") {
        if let Some(v) = profile.json_output {
            cli.json_output = v;
        }
        if let Some(v) = &profile.response_schema {
            cli.response_schema = Some(v.clone());
        }
    }
    if !explicit("reasoning_effort") {
        if let Some(v) = &profile.reasoning_effort {
            let conflicts = cli.thinking_budget.is_some_and(|b| {
                llmrace::provider::ReasoningEffort::parse(v)
                    .is_some_and(|e| e.conflicts_with_budget(b))
            });
            if !conflicts {
                cli.reasoning_effort = Some(v.clone());
            }
        }
    }
    if !explicit("thinking_budget") {
        if let Some(b) = profile.thinking_budget {
            let conflicts = cli.reasoning_effort.as_deref().is_some_and(|v| {
                llmrace::provider::ReasoningEffort::parse(v)
                    .is_some_and(|e| e.conflicts_with_budget(b))
            });
            if !conflicts {
                cli.thinking_budget = Some(b);
            }
        }
    }
    if !explicit("prompt_cache") {
        if let Some(v) = &profile.prompt_cache {
            cli.prompt_cache = Some(v.clone());
        }
    }
    if !explicit("tools") && !explicit("sweep") {
        if let Some(v) = &profile.tools {
            cli.tools = Some(v.clone());
        }
    }
    if !explicit("max_ttfb") {
        if let Some(v) = profile.max_ttfb {
            cli.max_ttfb = Some(v);
        }
    }
    if !explicit("max_regression") {
        if let Some(v) = profile.max_regression {
            cli.max_regression = v;
        }
    }
    if !explicit("require_significance") {
        if let Some(v) = profile.require_significance {
            cli.require_significance = v;
        }
    }
    if !explicit("fail_on_inconclusive") {
        if let Some(v) = profile.fail_on_inconclusive {
            cli.fail_on_inconclusive = v;
        }
    }
    if !explicit("weights") {
        if let Some(v) = &profile.weights {
            cli.weights = Some(v.clone());
        }
    }
    if !explicit("judge") {
        if let Some(v) = &profile.judge {
            cli.judge = Some(v.clone());
        }
    }
    if !explicit("rubric") {
        if let Some(v) = &profile.rubric {
            cli.rubric = Some(v.clone());
        }
    }
    if let Some(slo) = profile.slo {
        cli.profile_slo = Some(slo);
    }
}

pub(crate) fn apply_profile(
    mut cli: Cli,
    explicit: &dyn Fn(&str) -> bool,
) -> Result<(Cli, Option<llmrace::config::Config>)> {
    let Some(name) = cli.profile.clone() else {
        return Ok((cli, None));
    };
    let config = llmrace::config::Config::discover().with_context(|| "loading llmrace.toml")?;
    let profile = config
        .profile(&name)
        .with_context(|| format!("profile '{name}'"))?
        .clone();

    apply_profile_fields(&mut cli, &profile, explicit);
    if !cli.quiet && !cli.mcp {
        eprintln!(
            "\u{2699}  profile '{}' loaded",
            llmrace::util::sanitize_control_chars(&name)
        );
    }
    Ok((cli, Some(config)))
}
