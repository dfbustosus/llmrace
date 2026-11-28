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
        tool_task: None,
        price_book: None,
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
