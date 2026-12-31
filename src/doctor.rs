//! Environment diagnostics: `llmrace --doctor`.
//!
//! Checks API keys, endpoint reachability (any HTTP response counts — even
//! 401 proves egress and DNS), local Ollama, config discovery and history
//! health, and prints a decision-ready table for bug reports.

use crate::config::Config;
use crate::provider::ProviderSpec;

/// Outcome of one diagnostic check.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// Everything expected is in place.
    Pass,
    /// Optional and not set up here (e.g. no key for a provider). Nothing to fix.
    Info,
    /// Usable, but something is off (e.g. unreadable history records).
    Warn,
    /// Expected but broken (e.g. unreachable endpoint, unreadable history).
    Fail,
}

/// One diagnostic result row.
#[derive(Debug, Clone)]
pub struct Check {
    /// Short component name (e.g. `openai`, `history`).
    pub name: String,
    /// Outcome.
    pub status: Status,
    /// Human-readable explanation.
    pub detail: String,
}

/// Runs provider-level checks: key presence and endpoint egress.
///
/// Egress is probed with a 3-second GET; any HTTP status (including 401/404)
/// counts as reachable, since it proves DNS + TLS + routing work.
pub async fn check_providers(client: &reqwest::Client, specs: &[ProviderSpec]) -> Vec<Check> {
    // Probe every keyed provider concurrently — sequential 3s timeouts
    // could stall --doctor for half a minute when several endpoints are
    // blocked. Results keep registry order.
    let futures: Vec<_> = specs
        .iter()
        // opt-in providers and keyless local daemons (like ollama, covered by
        // check_ollama) are excluded so a stopped local daemon does not report
        // a misleading "key set but unreachable" failure here
        .filter(|spec| *spec.id != *"mock" && !spec.opt_in && spec.api_key_env.is_some())
        .map(|spec| async move {
            if !spec.is_available() {
                return Check {
                    name: spec.id.to_string(),
                    status: Status::Info,
                    detail: format!(
                        "set {} to race it",
                        spec.api_key_env.as_deref().unwrap_or("key")
                    ),
                };
            }
            match probe(client, &spec.endpoint).await {
                Ok(()) => Check {
                    name: spec.id.to_string(),
                    status: Status::Pass,
                    detail: format!("key set, {} reachable", host(&spec.endpoint)),
                },
                Err(e) => Check {
                    name: spec.id.to_string(),
                    status: Status::Fail,
                    detail: format!("key set but {} unreachable: {e}", host(&spec.endpoint)),
                },
            }
        })
        .collect();
    futures_util::future::join_all(futures).await
}

async fn probe(client: &reqwest::Client, endpoint: &str) -> Result<(), String> {
    let resp = client
        .get(endpoint)
        .timeout(std::time::Duration::from_secs(3))
        .send()
        .await
        .map_err(|e| crate::util::truncate(&e.without_url().to_string(), 90))?;
    let _ = resp.status();
    Ok(())
}

fn host(endpoint: &str) -> String {
    match reqwest::Url::parse(endpoint) {
        Ok(parsed) => match parsed.host_str() {
            Some(host) => match parsed.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_string(),
            },
            None => "[invalid-url]".to_string(),
        },
        Err(_) => "[invalid-url]".to_string(),
    }
}

/// Checks the local Ollama daemon via `/api/tags`.
pub async fn check_ollama(client: &reqwest::Client) -> Check {
    let resp = client
        .get("http://localhost:11434/api/tags")
        .timeout(std::time::Duration::from_secs(2))
        .send()
        .await;
    match resp {
        Ok(r) if r.status().is_success() => {
            let body = crate::util::read_body_capped(r, 64 * 1024)
                .await
                .unwrap_or_default();
            let models = body.matches("\"name\"").count();
            Check {
                name: "ollama".into(),
                status: Status::Pass,
                detail: format!("daemon reachable, ~{} model(s) pulled", models.max(1)),
            }
        }
        Ok(r) => Check {
            name: "ollama".into(),
            status: Status::Fail,
            detail: format!("daemon answered HTTP {}", r.status()),
        },
        Err(e) => Check {
            name: "ollama".into(),
            status: Status::Info,
            detail: format!(
                "not running ({})",
                crate::util::truncate(&e.without_url().to_string(), 60)
            ),
        },
    }
}

/// Compares this build with the latest release. A build ahead of the release
/// (from source, or just before publishing) has nothing to update.
fn version_check(current: &str, latest: &str) -> Check {
    let parts = |v: &str| -> Vec<u64> { v.split('.').map_while(|n| n.parse().ok()).collect() };
    let (status, detail) = if parts(latest) > parts(current) {
        (
            Status::Warn,
            format!("llmrace {latest} is available (you are on {current})"),
        )
    } else {
        (Status::Pass, format!("up to date ({current})"))
    };
    Check {
        name: "version".into(),
        status,
        detail,
    }
}

/// Checks for a newer llmrace release on crates.io.
///
/// One user-initiated GET from `--doctor`; the race path never phones
/// home. `Warn` when a newer version exists or the check is offline.
pub async fn check_version(client: &reqwest::Client) -> Check {
    const CURRENT: &str = env!("CARGO_PKG_VERSION");
    let resp = client
        // The empty `include` drops the per-version list. With it the body is
        // over 150 KB and still growing, which overflows the cap below.
        .get("https://crates.io/api/v1/crates/llmrace?include=")
        // crates.io requires a user agent
        .header("user-agent", format!("llmrace/{CURRENT} (doctor check)"))
        .timeout(std::time::Duration::from_secs(3))
        .send()
        .await;
    match resp {
        Ok(r) if r.status().is_success() => {
            let latest = crate::util::read_body_capped(r, 64 * 1024)
                .await
                .ok()
                .and_then(|body| {
                    serde_json::from_str::<serde_json::Value>(&body)
                        .ok()
                        .and_then(|v| {
                            v.pointer("/crate/max_stable_version")
                                .and_then(|s| s.as_str())
                                .map(str::to_string)
                        })
                })
                .unwrap_or_default();
            if latest.is_empty() {
                return Check {
                    name: "version".into(),
                    status: Status::Warn,
                    detail: "could not parse crates.io response".into(),
                };
            }
            version_check(CURRENT, &latest)
        }
        _ => Check {
            name: "version".into(),
            status: Status::Warn,
            detail: "could not reach crates.io (offline?)".into(),
        },
    }
}

/// Checks an opt-in local OpenAI-compatible daemon (LM Studio, llama.cpp
/// llama-server): `Info` when it is not running, because these
/// providers only race when named explicitly. The endpoint comes from the
/// provider spec, so ports live in exactly one place.
pub async fn check_local_daemon(client: &reqwest::Client, name: &str, endpoint: &str) -> Check {
    // probe the sibling /models path of the chat-completions endpoint
    let models_url = endpoint.replace("/chat/completions", "/models");
    let resp = client
        .get(&models_url)
        .timeout(std::time::Duration::from_secs(2))
        .send()
        .await;
    let host_label = host(&models_url);
    match resp {
        Ok(r) if r.status().is_success() => Check {
            name: name.into(),
            status: Status::Pass,
            detail: format!("daemon reachable at {host_label}"),
        },
        Ok(r) => Check {
            name: name.into(),
            status: Status::Warn,
            detail: format!("answered HTTP {} at {host_label}", r.status()),
        },
        Err(_) => Check {
            name: name.into(),
            status: Status::Info,
            detail: format!("not running at {host_label}"),
        },
    }
}

fn format_config_detail(config: &Config) -> String {
    let mut parts = Vec::new();
    if !config.profiles.is_empty() {
        parts.push(format!(
            "{} profile(s): {}",
            config.profiles.len(),
            config.available()
        ));
    }
    if !config.providers.is_empty() {
        let names: Vec<&str> = config.providers.keys().map(String::as_str).collect();
        parts.push(format!(
            "{} custom provider(s): {}",
            config.providers.len(),
            names.join(", ")
        ));
    }
    if !config.variants.is_empty() {
        parts.push(format!("{} variant(s)", config.variants.len()));
    }
    if !config.pricing.is_empty() {
        parts.push(format!("{} price override(s)", config.pricing.len()));
    }
    parts.join("; ")
}

/// Checks config discovery: which file wins and how many profiles/providers it holds.
pub fn check_config() -> Check {
    match Config::discover() {
        Ok(config) if config.is_empty() => Check {
            name: "config".into(),
            status: Status::Info,
            detail: "no llmrace.toml found".into(),
        },
        Ok(config) => Check {
            name: "config".into(),
            status: Status::Pass,
            detail: format_config_detail(&config),
        },
        Err(e) => Check {
            name: "config".into(),
            status: Status::Fail,
            detail: e.to_string(),
        },
    }
}

fn worse_status(a: Status, b: Status) -> Status {
    match (a, b) {
        (Status::Fail, _) | (_, Status::Fail) => Status::Fail,
        (Status::Warn, _) | (_, Status::Warn) => Status::Warn,
        (Status::Info, _) | (_, Status::Info) => Status::Info,
        (Status::Pass, Status::Pass) => Status::Pass,
    }
}

fn check_jsonl_history(path: &std::path::Path) -> (Status, String) {
    match std::fs::read_to_string(path) {
        Ok(raw) => {
            let total = raw.lines().filter(|l| !l.trim().is_empty()).count();
            let valid = crate::history::load(path).len();
            let status = if valid == total {
                Status::Pass
            } else {
                Status::Warn
            };
            (
                status,
                format!("{valid}/{total} valid record(s) in {}", path.display()),
            )
        }
        Err(e) => (Status::Fail, format!("{} unreadable: {e}", path.display())),
    }
}

fn check_sqlite_history(path: &std::path::Path) -> (Status, String) {
    #[cfg(feature = "sqlite")]
    match crate::sqlite::count_records(path) {
        Ok(n) => (Status::Pass, format!("{n} record(s) in {}", path.display())),
        Err(e) => (
            Status::Fail,
            format!(
                "{} unreadable: {}",
                path.display(),
                crate::util::truncate(&e.to_string(), 120)
            ),
        ),
    }
    #[cfg(not(feature = "sqlite"))]
    (
        Status::Warn,
        format!(
            "{} present (rebuild with --features sqlite to inspect)",
            path.display()
        ),
    )
}

fn check_history_at(jsonl: &std::path::Path, sqlite: &std::path::Path) -> Check {
    let has_jsonl = jsonl.exists();
    let has_sqlite = sqlite.exists();
    if !has_jsonl && !has_sqlite {
        return Check {
            name: "history".into(),
            status: Status::Info,
            detail: format!("no history yet at {}", jsonl.display()),
        };
    }

    let mut status = Status::Pass;
    let mut details = Vec::new();
    if has_jsonl {
        let (s, d) = check_jsonl_history(jsonl);
        status = worse_status(status, s);
        details.push(d);
    }
    if has_sqlite {
        let (s, d) = check_sqlite_history(sqlite);
        status = worse_status(status, s);
        details.push(d);
    }
    Check {
        name: "history".into(),
        status,
        detail: details.join("; "),
    }
}

/// Checks history readability and size.
pub fn check_history() -> Check {
    check_history_at(
        &crate::history::history_path(),
        &crate::history::sqlite_history_path(),
    )
}

/// Renders checks as a terminal table with a summary line. Optional parts
/// that are not set up are listed apart, so a warning always needs a look.
pub fn render(checks: &[Check]) -> String {
    let rule = format!("{}\n", "-".repeat(64));
    let count = |status: Status| checks.iter().filter(|c| c.status == status).count();
    let row = |mark: &str, c: &Check| format!(" {mark} {:<12} {}\n", c.name, c.detail);

    let mut out = format!("🩺 llmrace doctor\n{rule}");
    for c in checks {
        match c.status {
            Status::Pass => out.push_str(&row("✓", c)),
            Status::Warn => out.push_str(&row("!", c)),
            Status::Fail => out.push_str(&row("✗", c)),
            Status::Info => {}
        }
    }
    let optional = count(Status::Info);
    if optional > 0 {
        out.push_str("\nNot set up (optional):\n");
        for c in checks.iter().filter(|c| c.status == Status::Info) {
            out.push_str(&row("·", c));
        }
    }
    out.push_str(&rule);
    out.push_str(&format!(
        "summary: {} fail, {} warn, {} pass, {optional} not set up\n",
        count(Status::Fail),
        count(Status::Warn),
        count(Status::Pass),
    ));
    out.push_str("attach this output when filing bugs\n");
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::history::HistoryRecord;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unique_temp_dir(label: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "llmrace-doctor-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_record() -> HistoryRecord {
        HistoryRecord {
            timestamp_unix: 1_700_000_000,
            provider: "mock".into(),
            model: "mock-1".into(),
            variant: None,
            concurrency: 1,
            mean_total_ms: 100.0,
            p95_total_ms: 110.0,
            mean_ttfb_ms: 10.0,
            mean_tokens_per_sec: 50.0,
            itl_p95_ms: None,
            reasoning_tokens: None,
            thinking_ms_estimate: None,
            failure_rate: None,
            goodput_tokens_per_sec: None,
            retry_attempts: 0,
            cost_per_run_usd: None,
            task_pass_rate: None,
            request_sha256: None,
        }
    }

    #[test]
    fn check_history_at_is_optional_when_neither_exists_without_creating_files() {
        let dir = unique_temp_dir("neither");
        let nested = dir.join("missing");
        let jsonl = nested.join("history.jsonl");
        let sqlite = nested.join("history.sqlite3");

        let check = check_history_at(&jsonl, &sqlite);
        assert_eq!(check.name, "history");
        assert_eq!(check.status, Status::Info);
        assert_eq!(
            check.detail,
            format!("no history yet at {}", jsonl.display())
        );
        assert!(!nested.exists());
        assert!(!jsonl.exists());
        assert!(!sqlite.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_history_at_checks_jsonl_only_without_creating_sqlite() {
        let dir = unique_temp_dir("jsonl-only");
        let jsonl = dir.join("history.jsonl");
        let sqlite = dir.join("history.sqlite3");
        crate::history::append(&jsonl, &[sample_record()]).unwrap();

        let check = check_history_at(&jsonl, &sqlite);
        assert_eq!(check.status, Status::Pass);
        assert_eq!(
            check.detail,
            format!("1/1 valid record(s) in {}", jsonl.display())
        );
        assert!(!sqlite.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_history_at_handles_sqlite_only() {
        let dir = unique_temp_dir("sqlite-only");
        let jsonl = dir.join("history.jsonl");
        let sqlite = dir.join("history.sqlite3");

        #[cfg(feature = "sqlite")]
        {
            let conn = crate::sqlite::open(&sqlite).unwrap();
            crate::sqlite::save(&conn, &[sample_record(), sample_record()]).unwrap();
        }
        #[cfg(not(feature = "sqlite"))]
        std::fs::write(&sqlite, b"placeholder").unwrap();

        let check = check_history_at(&jsonl, &sqlite);
        #[cfg(feature = "sqlite")]
        {
            assert_eq!(check.status, Status::Pass);
            assert_eq!(check.detail, format!("2 record(s) in {}", sqlite.display()));
        }
        #[cfg(not(feature = "sqlite"))]
        {
            assert_eq!(check.status, Status::Warn);
            assert_eq!(
                check.detail,
                format!(
                    "{} present (rebuild with --features sqlite to inspect)",
                    sqlite.display()
                )
            );
        }
        assert!(!jsonl.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_history_at_combines_jsonl_and_sqlite() {
        let dir = unique_temp_dir("both");
        let jsonl = dir.join("history.jsonl");
        let sqlite = dir.join("history.sqlite3");
        crate::history::append(&jsonl, &[sample_record()]).unwrap();

        #[cfg(feature = "sqlite")]
        {
            let conn = crate::sqlite::open(&sqlite).unwrap();
            crate::sqlite::save(&conn, &[sample_record()]).unwrap();
        }
        #[cfg(not(feature = "sqlite"))]
        std::fs::write(&sqlite, b"placeholder").unwrap();

        let check = check_history_at(&jsonl, &sqlite);
        assert!(
            check.detail.contains("1/1 valid record(s)"),
            "{}",
            check.detail
        );
        assert!(check.detail.contains("; "), "{}", check.detail);
        #[cfg(feature = "sqlite")]
        {
            assert_eq!(check.status, Status::Pass);
            assert!(check.detail.contains("1 record(s) in"), "{}", check.detail);
        }
        #[cfg(not(feature = "sqlite"))]
        {
            assert_eq!(check.status, Status::Warn);
            assert!(
                check
                    .detail
                    .contains("rebuild with --features sqlite to inspect"),
                "{}",
                check.detail
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_history_at_reports_corrupt_sqlite() {
        let dir = unique_temp_dir("corrupt-sqlite");
        let jsonl = dir.join("history.jsonl");
        let sqlite = dir.join("history.sqlite3");
        crate::history::append(&jsonl, &[sample_record()]).unwrap();
        std::fs::write(&sqlite, b"corrupt garbage bytes").unwrap();

        let check = check_history_at(&jsonl, &sqlite);
        #[cfg(feature = "sqlite")]
        {
            assert_eq!(check.status, Status::Fail);
            assert!(
                check
                    .detail
                    .contains(&format!("{} unreadable:", sqlite.display())),
                "{}",
                check.detail
            );
        }
        #[cfg(not(feature = "sqlite"))]
        {
            assert_eq!(check.status, Status::Warn);
            assert!(
                check
                    .detail
                    .contains("rebuild with --features sqlite to inspect"),
                "{}",
                check.detail
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn check_providers_skips_keyless_and_opt_in_specs_and_includes_keyed() {
        let client =
            crate::provider::benchmark_client(std::time::Duration::from_secs(1), 1).unwrap();
        let mut sambanova = ProviderSpec::sambanova();
        assert!(sambanova.api_key_env.is_some());
        assert!(!sambanova.opt_in);
        // Use an unset env var so the test stays strictly offline even if
        // SAMBANOVA_API_KEY is exported in the caller's environment.
        sambanova.api_key_env = Some(std::sync::Arc::from("LLMRACE_TEST_UNSET_SAMBANOVA_KEY"));

        let specs = vec![
            ProviderSpec::mock(),
            ProviderSpec::ollama(),
            ProviderSpec::openai_responses(),
            sambanova,
        ];
        let checks = check_providers(&client, &specs).await;
        let names: Vec<&str> = checks.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["sambanova"]);
        assert_eq!(checks[0].status, Status::Info);
    }

    #[test]
    fn version_check_only_warns_when_the_release_is_newer() {
        assert_eq!(version_check("1.9.0", "1.10.0").status, Status::Warn);
        assert_eq!(version_check("1.62.0", "1.62.0").status, Status::Pass);
        assert_eq!(version_check("1.62.0", "1.61.0").status, Status::Pass);
    }

    #[test]
    fn render_lists_optional_parts_apart_from_warnings() {
        let check = |name: &str, status: Status| Check {
            name: name.into(),
            status,
            detail: "detail".into(),
        };
        let text = render(&[
            check("groq", Status::Info),
            check("history", Status::Warn),
            check("openai", Status::Pass),
        ]);
        let (main, optional) = text.split_once("Not set up (optional):").unwrap();
        assert!(
            main.contains("! history") && main.contains("✓ openai"),
            "{text}"
        );
        assert!(
            !main.contains("groq") && optional.contains("· groq"),
            "{text}"
        );
        assert!(
            text.contains("0 fail, 1 warn, 1 pass, 1 not set up"),
            "{text}"
        );
        assert!(!render(&[check("openai", Status::Pass)]).contains("Not set up"));
    }

    #[test]
    fn host_strips_userinfo_preserves_port_and_handles_invalid_urls() {
        assert_eq!(
            host("https://user:secret@api.example.com:8443/v1/chat/completions?k=1"),
            "api.example.com:8443"
        );
        assert_eq!(
            host("https://api.openai.com/v1/chat/completions"),
            "api.openai.com"
        );
        assert_eq!(host("http://127.0.0.1:11434/api/chat"), "127.0.0.1:11434");
        assert_eq!(host("not a valid url"), "[invalid-url]");
        assert_eq!(host("file:///etc/passwd"), "[invalid-url]");
    }

    #[test]
    fn format_config_detail_includes_profiles_custom_providers_and_variants() {
        let mut config = Config::default();
        config.providers.insert(
            "my-vllm".into(),
            crate::config::CustomProviderConfig {
                endpoint: "http://localhost:8000/v1/chat/completions".into(),
                ..Default::default()
            },
        );
        assert_eq!(
            format_config_detail(&config),
            "1 custom provider(s): my-vllm"
        );

        config.profiles.insert("fast".into(), Default::default());
        config.variants.insert("tiny".into(), "hi".into());
        assert_eq!(
            format_config_detail(&config),
            "1 profile(s): fast; 1 custom provider(s): my-vllm; 1 variant(s)"
        );

        let mut pricing_only = Config::default();
        pricing_only.pricing.insert(
            "openai/gpt-5".into(),
            crate::cost::TokenRates {
                input: 1.0,
                output: 8.0,
                cache_read: None,
                cache_write: None,
                cache_write_1h: None,
            },
        );
        assert!(!pricing_only.is_empty());
        assert_eq!(format_config_detail(&pricing_only), "1 price override(s)");
    }
}
