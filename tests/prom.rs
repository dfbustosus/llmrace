use llmrace::bench::{spawn_lane, BenchConfig};
use llmrace::prom::{push, render_metrics};
use llmrace::provider::ProviderSpec;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn test_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap()
}

#[tokio::test]
async fn metrics_render_in_prometheus_text_format() {
    let config = BenchConfig {
        prompt: "demo".into(),
        runs: 2,
        warmup: 0,
        ..BenchConfig::default()
    };
    let (handle, _p) = spawn_lane(test_client(), ProviderSpec::mock(), "mock-1".into(), config);
    let summary = handle.await.unwrap();
    let metrics = render_metrics(std::slice::from_ref(&summary));
    assert!(metrics.contains("llmrace_ttfb_ms{provider=\"mock\",model=\"mock-1\"}"));
    assert!(metrics.contains("llmrace_tokens_per_second{"));
    assert!(metrics.contains("llmrace_latency_p95_ms{"));
}

#[tokio::test]
async fn push_sends_put_with_text_body_and_handles_errors() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let cap = std::sync::Arc::clone(&captured);
    let server = tokio::spawn(async move {
        let (mut socket, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
            .await
            .expect("timed out waiting for test client connection")
            .unwrap();
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        loop {
            let n = socket.read(&mut tmp).await.unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
                if let Some(cl) = headers
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse::<usize>().ok())
                {
                    if buf.len() >= pos + 4 + cl {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        *cap.lock().unwrap() = String::from_utf8_lossy(&buf).to_string();
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        socket.shutdown().await.ok();
    });

    let config = BenchConfig {
        prompt: "demo".into(),
        runs: 1,
        warmup: 0,
        ..BenchConfig::default()
    };
    let (handle, _p) = spawn_lane(test_client(), ProviderSpec::mock(), "mock-1".into(), config);
    let summary = handle.await.unwrap();

    let url = format!("http://{addr}/metrics/job/llmrace");
    push(&test_client(), &url, std::slice::from_ref(&summary))
        .await
        .unwrap();
    server.await.unwrap();

    let raw = captured.lock().unwrap().clone();
    let lower = raw.to_ascii_lowercase();
    assert!(lower.starts_with("put /metrics/job/llmrace"), "{raw}");
    assert!(lower.contains("content-type: text/plain"), "{raw}");
    assert!(raw.contains("llmrace_ttfb_ms{provider=\"mock\""), "{raw}");

    let err = push(
        &test_client(),
        &format!("http://{addr}/nothing-listening-anymore"),
        &[],
    )
    .await;
    assert!(err.is_err());
}

#[test]
fn sweep_variants_get_their_own_series() {
    use llmrace::bench::{LaneSummary, RunMetrics};
    let mut lane = LaneSummary {
        name: "groq".into(),
        model: "m".into(),
        runs: vec![RunMetrics {
            total_ms: 100.0,
            ttfb_ms: 20.0,
            tokens: 10,
            ..RunMetrics::default()
        }],
        failures: Vec::new(),
        retry_attempts: 0,
        error: None,
        prompt: String::new(),
        concurrency: 1,
        variant: Some("short".into()),
        ..LaneSummary::default()
    };
    let metrics = render_metrics(std::slice::from_ref(&lane));
    assert!(
        metrics.contains("variant=\"short\""),
        "variant label missing: {metrics}"
    );

    lane.variant = None;
    let plain = render_metrics(std::slice::from_ref(&lane));
    assert!(!plain.contains("variant="), "{plain}");
}

#[test]
fn render_metrics_groups_two_lanes_per_family_with_v151_gauges() {
    use llmrace::bench::{LaneSummary, RunMetrics};
    use llmrace::cost::{PriceBook, TokenRates};
    use std::collections::{HashMap, HashSet};

    let mut book = PriceBook::new();
    book.insert(
        "anthropic/claude-sonnet-4-6",
        TokenRates {
            input: 3.0,
            output: 15.0,
            cache_read: Some(0.3),
            cache_write: Some(3.75),
            cache_write_1h: None,
        },
    );
    book.insert(
        "openai/gpt-4o-mini",
        TokenRates {
            input: 0.15,
            output: 0.60,
            cache_read: Some(0.075),
            cache_write: None,
            cache_write_1h: None,
        },
    );

    let lane_a = LaneSummary {
        name: "anthropic".into(),
        model: "claude-sonnet-4-6".into(),
        concurrency: 1,
        measured_wall_ms: Some(2_000.0),
        price_book: Some(book.clone()),
        judge_errors: 1,
        runs: vec![RunMetrics {
            total_ms: 220.0,
            ttfb_ms: 35.0,
            tokens: 120,
            prompt_tokens: 10_000,
            cache_read_tokens: 0,
            cache_write_tokens: 8_000, // net write premium -> negative cache_savings_usd
            itl_gaps_ms: vec![4.0, 9.0, 18.0],
            tool_name: Some("get_weather".into()),
            tool_args: r#"{"city":"Paris"}"#.into(),
            tool_selected_ok: Some(true),
            task_ok: Some(true),
            judge_pass: Some(true),
            judge_score: Some(0.92),
            ..RunMetrics::default()
        }],
        ..LaneSummary::default()
    };
    let lane_b = LaneSummary {
        name: "openai".into(),
        model: "gpt-4o-mini".into(),
        concurrency: 1,
        measured_wall_ms: Some(1_500.0),
        price_book: Some(book),
        judge_errors: 0,
        runs: vec![RunMetrics {
            total_ms: 140.0,
            ttfb_ms: 25.0,
            tokens: 90,
            prompt_tokens: 10_000,
            cache_read_tokens: 6_000,
            cache_write_tokens: 0,
            itl_gaps_ms: vec![3.0, 6.0, 11.0],
            tool_name: Some("get_weather".into()),
            tool_args: r#"{"city":"Tokyo"}"#.into(),
            tool_selected_ok: Some(true),
            task_ok: Some(true),
            judge_pass: Some(true),
            judge_score: Some(0.88),
            ..RunMetrics::default()
        }],
        ..LaneSummary::default()
    };

    let rendered = render_metrics(&[lane_a, lane_b]);

    let mut help_counts: HashMap<String, usize> = HashMap::new();
    let mut type_counts: HashMap<String, usize> = HashMap::new();
    let mut sample_counts: HashMap<String, usize> = HashMap::new();
    let mut closed_families: HashSet<String> = HashSet::new();
    let mut active_family: Option<String> = None;

    for line in rendered.lines() {
        if let Some(rest) = line.strip_prefix("# HELP ") {
            let name = rest.split_whitespace().next().unwrap().to_string();
            if let Some(prev) = active_family.take() {
                closed_families.insert(prev);
            }
            *help_counts.entry(name.clone()).or_insert(0) += 1;
            active_family = Some(name);
        } else if let Some(rest) = line.strip_prefix("# TYPE ") {
            let mut parts = rest.split_whitespace();
            let name = parts.next().unwrap().to_string();
            assert_eq!(parts.next(), Some("gauge"));
            assert_eq!(active_family.as_deref(), Some(name.as_str()));
            *type_counts.entry(name).or_insert(0) += 1;
        } else if !line.is_empty() {
            let name = line.split('{').next().unwrap().to_string();
            assert!(
                !closed_families.contains(&name),
                "non-contiguous family {name} in:\n{rendered}"
            );
            assert_eq!(
                active_family.as_deref(),
                Some(name.as_str()),
                "sample outside active family: {line}"
            );
            *sample_counts.entry(name).or_insert(0) += 1;
        }
    }

    let expected_families = [
        "llmrace_up",
        "llmrace_request_ttfb_p95_ms",
        "llmrace_request_total_p95_ms",
        "llmrace_itl_p95_ms",
        "llmrace_achieved_rps",
        "llmrace_wall_tokens_per_second",
        "llmrace_task_pass_rate",
        "llmrace_tool_selection_rate",
        "llmrace_judge_score",
        "llmrace_judge_pass_rate",
        "llmrace_judge_errors",
        "llmrace_cost_per_pass_usd",
        "llmrace_cache_savings_usd",
    ];
    for family in expected_families {
        assert_eq!(
            help_counts.get(family),
            Some(&1),
            "expected exactly one # HELP for {family}"
        );
        assert_eq!(
            type_counts.get(family),
            Some(&1),
            "expected exactly one # TYPE for {family}"
        );
        assert_eq!(
            sample_counts.get(family),
            Some(&2),
            "expected contiguous samples for both lanes in {family}"
        );
    }

    // Verify negative cache savings is preserved for the write-heavy Anthropic lane.
    let anthropic_savings = rendered
        .lines()
        .find(|l| l.starts_with("llmrace_cache_savings_usd{provider=\"anthropic\""))
        .expect("anthropic cache savings line");
    let savings_val: f64 = anthropic_savings
        .split_whitespace()
        .last()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        savings_val < 0.0,
        "expected negative cache_savings_usd, got {anthropic_savings}"
    );
}

#[tokio::test]
async fn push_rejects_non_http_schemes() {
    let client = test_client();
    for bad_url in ["file:///etc/passwd", "ftp://example.com/metrics"] {
        let err = push(&client, bad_url, &[])
            .await
            .expect_err("non-HTTP gateway scheme must be rejected");
        assert!(
            matches!(err, llmrace::error::Error::Config(_)),
            "expected Config error for {bad_url}, got {err:?}"
        );
    }
}
