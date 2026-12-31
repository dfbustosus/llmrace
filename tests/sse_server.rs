use futures_util::StreamExt;
use llmrace::bench::{spawn_lane, BenchConfig};
use llmrace::provider::{stream_completion, CompletionRequest, ProviderSpec, Wire};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const TEST_TIMEOUT: Duration = Duration::from_secs(5);

async fn accept_with_timeout(listener: &TcpListener) -> tokio::net::TcpStream {
    let (socket, _) = tokio::time::timeout(TEST_TIMEOUT, listener.accept())
        .await
        .expect("timed out waiting for test client connection")
        .expect("accept");
    socket
}

fn test_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(TEST_TIMEOUT)
        .build()
        .expect("test client")
}

enum Script {
    Sse {
        events: Vec<String>,
        chunk_size: usize,
    },
    Error {
        status: u16,
        body: String,
    },
    /// Sends one token, then stops sending anything — keeps the connection
    /// open to exercise the mid-stream timeout path.
    Stall,
    /// Usage arrives before any generated content.
    EarlyUsage,
}

async fn spawn_server(script: Script) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        let mut socket = accept_with_timeout(&listener).await;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        loop {
            let n = socket.read(&mut tmp).await.expect("read request");
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(header_end) = find_header_end(&buf) {
                let headers = String::from_utf8_lossy(&buf[..header_end]).to_ascii_lowercase();
                if let Some(cl) = content_length(&headers) {
                    if buf.len() >= header_end + 4 + cl {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        respond(&mut socket, script).await;
        socket.shutdown().await.ok();
    });
    (format!("http://{addr}/v1/chat/completions"), handle)
}

async fn respond(socket: &mut tokio::net::TcpStream, script: Script) {
    match script {
        Script::EarlyUsage => {
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"usage\":{\"completion_tokens\":0}}\n\n").await.unwrap();
            tokio::time::sleep(Duration::from_millis(150)).await;
            socket
                .write_all((openai_events().join("\n\n") + "\n\n").as_bytes())
                .await
                .unwrap();
        }
        Script::Sse { events, chunk_size } => {
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                )
                .await
                .expect("write headers");
            let payload: String = events.join("\n\n") + "\n\n";
            let bytes = payload.as_bytes();
            for chunk in bytes.chunks(chunk_size.max(1)) {
                socket.write_all(chunk).await.expect("write chunk");
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
        Script::Error { status, body } => {
            let head = format!(
                "HTTP/1.1 {status} Err\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket
                .write_all(head.as_bytes())
                .await
                .expect("write error head");
            socket
                .write_all(body.as_bytes())
                .await
                .expect("write error body");
        }
        Script::Stall => {
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                )
                .await
                .expect("write headers");
            socket
                .write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"one\"}}]}\n\n")
                .await
                .expect("write first token");
            std::future::pending::<()>().await;
        }
    }
}

/// Serves `steps` in order, one HTTP request each. Connection: close forces
/// the client to open a new connection for the next round.
async fn spawn_sequence(steps: Vec<Script>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        for script in steps {
            let mut socket = accept_with_timeout(&listener).await;
            let mut buf = Vec::new();
            let mut tmp = [0u8; 2048];
            loop {
                let n = socket.read(&mut tmp).await.expect("read request");
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if let Some(header_end) = find_header_end(&buf) {
                    let headers = String::from_utf8_lossy(&buf[..header_end]).to_ascii_lowercase();
                    if let Some(cl) = content_length(&headers) {
                        if buf.len() >= header_end + 4 + cl {
                            break;
                        }
                    } else {
                        break;
                    }
                }
            }
            respond(&mut socket, script).await;
            socket.shutdown().await.ok();
        }
    });
    (format!("http://{addr}/v1/chat/completions"), handle)
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn content_length(headers: &str) -> Option<usize> {
    headers
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse().ok())
}

fn openai_events() -> Vec<String> {
    vec![
        r#"data: {"choices":[{"delta":{"content":"Hel"}}]}"#.into(),
        r#"data: {"choices":[{"delta":{"content":"lo "}}]}"#.into(),
        r#"data: {"choices":[{"delta":{"content":"world"}}]}"#.into(),
        r#"data: {"choices":[{"delta":{"content":"!"}}]}"#.into(),
        r#"data: {"choices":[{"delta":{}}],"usage":{"completion_tokens":4}}"#.into(),
        "data: [DONE]".into(),
    ]
}

/// Serves one SSE response per request and records every request body.
async fn spawn_recorder(steps: usize) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let bodies = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = Arc::clone(&bodies);
    tokio::spawn(async move {
        for _ in 0..steps {
            let mut socket = accept_with_timeout(&listener).await;
            let mut buf = Vec::new();
            let mut tmp = [0u8; 2048];
            let body_start = loop {
                let n = socket.read(&mut tmp).await.expect("read request");
                if n == 0 {
                    break buf.len();
                }
                buf.extend_from_slice(&tmp[..n]);
                if let Some(header_end) = find_header_end(&buf) {
                    let headers = String::from_utf8_lossy(&buf[..header_end]).to_ascii_lowercase();
                    if let Some(cl) = content_length(&headers) {
                        if buf.len() >= header_end + 4 + cl {
                            break header_end + 4;
                        }
                    } else {
                        break header_end + 4;
                    }
                }
            };
            recorded
                .lock()
                .expect("record lock")
                .push(String::from_utf8_lossy(&buf[body_start..]).to_string());
            respond(
                &mut socket,
                Script::Sse {
                    events: openai_events(),
                    chunk_size: 1024,
                },
            )
            .await;
            socket.shutdown().await.ok();
        }
    });
    (format!("http://{addr}/v1/chat/completions"), bodies)
}

#[tokio::test]
async fn warmup_probe_sends_ping_without_priming_the_workload() {
    let (endpoint, bodies) = spawn_recorder(3).await;
    let spec = ProviderSpec::custom("probeup", &endpoint, None, "test-model");
    let config = BenchConfig {
        prompt: "unused".into(),
        runs: 2,
        warmup: 1,
        warmup_mode: llmrace::bench::WarmupMode::ConnectionProbe,
        tools: true,
        tool_task: "weather".into(),
        sampling: llmrace::provider::Sampling {
            system: Some("Be brief.".into()),
            json_output: Some(llmrace::provider::JsonOutput::Object),
            ..llmrace::provider::Sampling::default()
        },
        workload: vec![llmrace::workload::WorkloadPrompt::text("a", "one")],
        ..BenchConfig::default()
    };
    let (handle, progress) = spawn_lane(test_client(), spec, "test-model".into(), config);
    drop(progress);
    let summary = handle.await.expect("lane task");
    assert!(summary.successful(), "error: {:?}", summary.error);
    assert_eq!(summary.runs.len(), 2);
    let bodies = bodies.lock().expect("record lock");
    assert_eq!(bodies.len(), 3);
    let warmup: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(warmup["messages"][0]["content"], "ping");
    assert_eq!(warmup["max_tokens"], 16);
    assert!(
        warmup.get("tools").is_none(),
        "the probe omits tool schemas: {}",
        bodies[0]
    );
    assert!(
        warmup.get("response_format").is_none(),
        "the probe omits response_format: {}",
        bodies[0]
    );
    assert!(
        !bodies[0].contains("Be brief"),
        "the probe carries no system prompt: {}",
        bodies[0]
    );
    let measured: serde_json::Value = serde_json::from_str(&bodies[1]).unwrap();
    assert_eq!(measured["messages"][0]["content"], "Be brief.");
    assert_eq!(measured["messages"][1]["content"], "one");
    assert!(
        measured.get("tools").is_some(),
        "measured rounds carry configured tools: {}",
        bodies[1]
    );
    assert_eq!(measured["response_format"]["type"], "json_object");
}

#[tokio::test]
async fn warmup_same_prompt_primes_the_first_workload_item() {
    let (endpoint, bodies) = spawn_recorder(2).await;
    let spec = ProviderSpec::custom("warmup", &endpoint, None, "test-model");
    let config = BenchConfig {
        prompt: "unused".into(),
        runs: 1,
        warmup: 1,
        workload: vec![llmrace::workload::WorkloadPrompt::text("a", "one")],
        ..BenchConfig::default()
    };
    let (handle, progress) = spawn_lane(test_client(), spec, "test-model".into(), config);
    drop(progress);
    let summary = handle.await.expect("lane task");
    assert!(summary.successful(), "error: {:?}", summary.error);
    let bodies = bodies.lock().expect("record lock");
    let warmup: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(
        warmup["messages"][0]["content"], "one",
        "the default warmup sends the first workload item"
    );
}

#[tokio::test]
async fn json_output_reaches_the_wire_and_the_hash_changes() {
    let (endpoint, bodies) = spawn_recorder(1).await;
    let spec = ProviderSpec::custom("jsonup", &endpoint, None, "test-model");
    let config = BenchConfig {
        prompt: "hi".into(),
        runs: 1,
        warmup: 0,
        sampling: llmrace::provider::Sampling {
            json_output: Some(llmrace::provider::JsonOutput::Object),
            ..llmrace::provider::Sampling::default()
        },
        ..BenchConfig::default()
    };
    let (handle, progress) = spawn_lane(test_client(), spec, "test-model".into(), config.clone());
    drop(progress);
    let summary = handle.await.expect("lane task");
    assert!(summary.successful(), "error: {:?}", summary.error);
    let bodies = bodies.lock().expect("record lock");
    let body: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(body["response_format"]["type"], "json_object");

    let plain = llmrace::report::request_sha256(
        "hi",
        &[],
        &llmrace::provider::Sampling::default(),
        32,
        None,
    );
    let forced = llmrace::report::request_sha256("hi", &[], &config.sampling, 32, None);
    assert_ne!(plain, forced, "forcing JSON output is a different request");
}

#[tokio::test]
async fn full_http_path_streams_and_counts_tokens() {
    let events = openai_events();
    let (endpoint, server) = spawn_server(Script::Sse {
        events,
        chunk_size: 1024,
    })
    .await;
    let spec = ProviderSpec::custom("testup", &endpoint, None, "test-model");

    let (handle, _progress) = spawn_lane(
        test_client(),
        spec,
        "test-model".into(),
        BenchConfig {
            prompt: "hi".into(),
            runs: 1,
            warmup: 0,
            ..BenchConfig::default()
        },
    );
    let summary = handle.await.expect("lane task");
    server.await.expect("server task");
    assert!(summary.successful(), "error: {:?}", summary.error);
    assert_eq!(summary.runs.len(), 1);
    assert_eq!(summary.runs[0].tokens, 4);
    assert!(summary.runs[0].ttfb_ms > 0.0);
    assert!(summary.runs[0].total_ms >= summary.runs[0].ttfb_ms);
}

#[tokio::test]
async fn irregular_chunk_boundaries_survive_the_full_stack() {
    let events = openai_events();
    let (endpoint, server) = spawn_server(Script::Sse {
        events,
        chunk_size: 3,
    })
    .await;
    let spec = ProviderSpec::custom("testup", &endpoint, None, "test-model");

    let mut stream = stream_completion(
        &test_client(),
        &spec,
        &CompletionRequest {
            model: "test-model",
            prompt: "hi",
            max_tokens: 16,
            tools: false,
            tool_task: None,
            sampling: llmrace::provider::Sampling::default(),
            messages: &[],
            images: &[],
            tool: None,
            tool_definitions: &[],
        },
    )
    .await
    .expect("stream start");
    let mut tokens = 0u64;
    let mut usage = None;
    while let Some(ev) = stream.next().await {
        let ev = ev.expect("event");
        if ev.token.is_some() {
            tokens += 1;
        }
        if let Some(n) = ev.completion_tokens {
            usage = Some(n);
        }
    }
    server.await.expect("server task");
    assert_eq!(tokens, 4);
    assert_eq!(usage, Some(4));
}

#[tokio::test]
async fn http_error_surfaces_as_lane_error() {
    let body = r#"{"error":{"message":"rate limited","type":"rate_limit"}}"#.to_string();
    let (endpoint, server) = spawn_server(Script::Error { status: 429, body }).await;
    let spec = ProviderSpec::custom("testup", &endpoint, None, "test-model");

    let (handle, _progress) = spawn_lane(
        test_client(),
        spec,
        "test-model".into(),
        BenchConfig {
            prompt: "hi".into(),
            runs: 1,
            warmup: 0,
            ..BenchConfig::default()
        },
    );
    let summary = handle.await.expect("lane task");
    server.await.expect("server task");
    assert!(!summary.successful());
    assert_eq!(summary.failures.len(), 1);
    assert_eq!(
        summary.failures[0].class,
        llmrace::bench::FailureClass::RateLimit
    );
    assert_eq!(summary.runs.len(), 0);
    assert_eq!(summary.retry_attempts, 0);
    let err = summary.error.expect("lane error");
    assert!(err.contains("HTTP 429"), "unexpected error: {err}");
    assert!(
        err.contains("rate limited"),
        "error should include body: {err}"
    );
}

fn rate_limited() -> Script {
    Script::Error {
        status: 429,
        body: r#"{"error":{"message":"rate limited"}}"#.into(),
    }
}

fn one_success() -> Script {
    Script::Sse {
        events: openai_events(),
        chunk_size: 1024,
    }
}

#[tokio::test]
async fn concurrent_failure_is_retained_and_only_failed_requests_retry() {
    for retries in [0, 1] {
        let mut steps = vec![one_success(), rate_limited()];
        if retries > 0 {
            steps.push(one_success());
        }
        let (endpoint, server) = spawn_sequence(steps).await;
        let (handle, _) = spawn_lane(
            test_client(),
            ProviderSpec::custom("partial", &endpoint, None, "m"),
            "m".into(),
            BenchConfig {
                runs: 1,
                warmup: 0,
                concurrency: 2,
                retries,
                ..Default::default()
            },
        );
        let lane = tokio::time::timeout(TEST_TIMEOUT, handle)
            .await
            .unwrap()
            .unwrap();
        server.await.unwrap();
        assert!(lane.successful());
        assert_eq!(lane.measured_rounds(), 1);
        assert_eq!(lane.measured_requests(), 2);
        assert_eq!(lane.retry_attempts, retries as u64);
        assert_eq!(lane.runs[0].requests.len(), 2);
        assert_eq!(
            lane.runs[0]
                .requests
                .iter()
                .map(|r| r.attempts.len())
                .sum::<usize>(),
            2 + retries
        );
        if retries == 0 {
            assert_eq!(lane.failed_rounds(), 1);
            assert_eq!(lane.failure_rate(), Some(1.0));
            assert_eq!(lane.request_failure_rate(), Some(0.5));
            assert_eq!(lane.runs[0].tokens, 4, "successful sibling is retained");
        } else {
            assert_eq!(lane.failed_rounds(), 0);
            assert_eq!(lane.request_failure_rate(), Some(0.0));
            assert_eq!(lane.runs[0].tokens, 8);
        }
    }
}

#[tokio::test]
async fn usage_only_event_does_not_start_ttft() {
    let (endpoint, server) = spawn_server(Script::EarlyUsage).await;
    let (handle, _) = spawn_lane(
        test_client(),
        ProviderSpec::custom("usage", &endpoint, None, "m"),
        "m".into(),
        BenchConfig {
            runs: 1,
            warmup: 0,
            ..Default::default()
        },
    );
    let lane = handle.await.unwrap();
    server.await.unwrap();
    assert!(lane.successful(), "{:?}", lane.error);
    assert!(lane.mean_ttfb_ms() >= 140.0, "{}", lane.mean_ttfb_ms());
}

#[tokio::test]
async fn truncated_malformed_and_error_streams_are_failures() {
    for suffix in [
        None,
        Some("data: {\"error\":{\"message\":\"overloaded\"}}"),
        Some("data: {broken"),
    ] {
        let mut events =
            vec!["data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}".to_string()];
        events.extend(suffix.map(str::to_string));
        let (endpoint, server) = spawn_server(Script::Sse {
            events,
            chunk_size: 1024,
        })
        .await;
        let (handle, _) = spawn_lane(
            test_client(),
            ProviderSpec::custom("broken", &endpoint, None, "m"),
            "m".into(),
            BenchConfig {
                runs: 1,
                warmup: 0,
                ..Default::default()
            },
        );
        let lane = handle.await.unwrap();
        server.await.unwrap();
        assert!(!lane.successful(), "{suffix:?}");
        assert_eq!(lane.failed_requests(), 1);
        assert_eq!(lane.failures[0].requests[0].attempts.len(), 1);
    }
}

#[tokio::test]
async fn a_fully_failed_prompt_remains_in_json_junit_and_the_prompt_gate() {
    let (endpoint, server) = spawn_sequence(vec![one_success(), rate_limited()]).await;
    let workload = llmrace::workload::parse("{\"id\":\"a\",\"prompt\":\"one\",\"expect\":\"Hello world!\"}\n{\"id\":\"b\",\"prompt\":\"two\",\"expect\":\"Hello world!\"}").unwrap();
    let (handle, _) = spawn_lane(
        test_client(),
        ProviderSpec::custom("partial", &endpoint, None, "m"),
        "m".into(),
        BenchConfig {
            runs: 2,
            warmup: 0,
            workload,
            ..Default::default()
        },
    );
    let lane = handle.await.unwrap();
    server.await.unwrap();
    let rows = lane.prompt_rows();
    let failed = rows.iter().find(|row| row.id == "b").unwrap();
    assert_eq!(failed.rounds, 0);
    assert_eq!(failed.failed_rounds, 1);
    assert_eq!(failed.task_pass, Some((0, 1)));
    let xml = llmrace::report::junit_xml(std::slice::from_ref(&lane));
    assert!(xml.contains("tests=\"2\" failures=\"1\""), "{xml}");
    let json: serde_json::Value = serde_json::from_str(&llmrace::report::json_report(
        std::slice::from_ref(&lane),
        "p",
        2,
        256,
    ))
    .unwrap();
    assert_eq!(json["providers"][0]["failures"][0]["prompt_id"], "b");
    let baseline = llmrace::regression::BaselineReport::from_json_str(r#"{"providers":[{"provider":"partial","model":"m","prompts":[{"id":"b","task_pass_rate":1.0}]}]}"#).unwrap();
    let verdict = llmrace::regression::evaluate(&[lane], &baseline, 15.0).verdict_json(15.0, true);
    assert_eq!(verdict["failures"][0]["prompt_id"], "b");
}

#[tokio::test]
async fn a_failed_measured_round_stays_on_the_lane() {
    let (endpoint, server) =
        spawn_sequence(vec![rate_limited(), rate_limited(), one_success()]).await;
    let spec = ProviderSpec::custom("testup", &endpoint, None, "test-model");
    let (handle, _progress) = spawn_lane(
        test_client(),
        spec,
        "test-model".into(),
        BenchConfig {
            prompt: "hi".into(),
            runs: 2,
            warmup: 1,
            retries: 0,
            ..BenchConfig::default()
        },
    );
    let summary = handle.await.expect("lane task");
    server.await.expect("server task");
    assert!(summary.successful(), "{:?}", summary.error);
    assert!(summary.error.is_none());
    assert_eq!(summary.runs.len(), 1);
    assert_eq!(summary.failures.len(), 1);
    assert_eq!(
        summary.failures[0].class,
        llmrace::bench::FailureClass::RateLimit
    );
    assert_eq!(summary.retry_attempts, 0);
    let rate = summary.failure_rate().expect("measured");
    assert!((rate - 0.5).abs() < 1e-12, "{rate}");
}

#[tokio::test]
async fn a_retry_that_then_succeeds_is_not_a_failed_round() {
    let (endpoint, server) = spawn_sequence(vec![rate_limited(), one_success()]).await;
    let spec = ProviderSpec::custom("testup", &endpoint, None, "test-model");
    let (handle, _progress) = spawn_lane(
        test_client(),
        spec,
        "test-model".into(),
        BenchConfig {
            prompt: "hi".into(),
            runs: 1,
            warmup: 0,
            retries: 1,
            ..BenchConfig::default()
        },
    );
    let summary = handle.await.expect("lane task");
    server.await.expect("server task");
    assert!(summary.successful(), "{:?}", summary.error);
    assert!(summary.failures.is_empty());
    assert_eq!(summary.runs.len(), 1);
    assert_eq!(summary.retry_attempts, 1);
    assert_eq!(summary.failure_rate(), Some(0.0));
}

#[test]
fn wire_of_custom_provider_is_openai_compat() {
    let spec = ProviderSpec::custom("x", "http://localhost:9/v1/chat/completions", None, "m");
    assert_eq!(spec.wire, Wire::OpenAiCompat);
}

#[tokio::test]
async fn azure_style_auth_sends_api_key_header_not_bearer() {
    let spec_arc = Arc::new(std::sync::atomic::AtomicI64::new(0));
    let captured = Arc::new(std::sync::Mutex::new(String::new()));

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let cap_clone = Arc::clone(&captured);
    let server = tokio::spawn(async move {
        let mut socket = accept_with_timeout(&listener).await;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 2048];
        let head_end = loop {
            let n = socket.read(&mut tmp).await.expect("read");
            if n == 0 {
                break buf.len();
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
        };
        *cap_clone.lock().unwrap() = String::from_utf8_lossy(&buf[..head_end]).to_string();
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                  data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
            )
            .await
            .unwrap();
        socket.shutdown().await.ok();
    });
    let _ = spec_arc;

    std::env::set_var("LLMRACE_TEST_AZURE_KEY", "super-secret");
    let mut spec = llmrace::provider::ProviderSpec::custom(
        "azure-test",
        &format!("http://{addr}/openai/deployments/d/chat/completions"),
        Some("LLMRACE_TEST_AZURE_KEY"),
        "d",
    );
    spec.auth = llmrace::provider::AuthKind::ApiKeyHeader;

    let mut stream = stream_completion(
        &test_client(),
        &spec,
        &CompletionRequest {
            model: "d",
            prompt: "hi",
            max_tokens: 8,
            tools: false,
            tool_task: None,
            sampling: llmrace::provider::Sampling::default(),
            messages: &[],
            images: &[],
            tool: None,
            tool_definitions: &[],
        },
    )
    .await
    .expect("stream");
    use futures_util::StreamExt;
    while stream.next().await.is_some() {}
    server.await.unwrap();
    std::env::remove_var("LLMRACE_TEST_AZURE_KEY");

    let headers = captured.lock().unwrap().clone();
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("api-key: super-secret"),
        "api-key header missing: {headers}"
    );
    assert!(
        !headers
            .to_ascii_lowercase()
            .contains("authorization: bearer"),
        "bearer header should not be sent: {headers}"
    );
}

#[tokio::test]
async fn ollama_model_not_found_gets_actionable_hint() {
    let body =
        r#"{"error":{"message":"model 'llama3.2' not found, try pulling it first"}}"#.to_string();
    let (endpoint, server) = spawn_server(Script::Error { status: 404, body }).await;
    let spec = llmrace::provider::ProviderSpec::custom("ollama", &endpoint, None, "llama3.2");

    let (handle, _progress) = spawn_lane(
        test_client(),
        spec,
        "llama3.2".into(),
        BenchConfig {
            prompt: "hi".into(),
            runs: 1,
            warmup: 0,
            ..BenchConfig::default()
        },
    );
    let summary = handle.await.expect("lane task");
    server.await.expect("server task");
    let err = summary.error.expect("expected lane error");
    assert!(err.contains("HTTP 404"), "{err}");
    assert!(err.contains("ollama pull"), "hint missing: {err}");
    assert!(err.contains("-m <model>"), "{err}");
}

#[tokio::test]
async fn gpt5_models_send_max_completion_tokens() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = Arc::new(std::sync::Mutex::new(String::new()));
    let cap = Arc::clone(&captured);
    let server = tokio::spawn(async move {
        for _ in 0..3 {
            let mut socket = accept_with_timeout(&listener).await;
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
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
                  data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
            )
            .await
            .unwrap();
            socket.shutdown().await.ok();
        }
    });

    for (model, expect_key, reject_key) in [
        ("gpt-5-nano", "max_completion_tokens", "max_tokens"),
        ("openai/gpt-5", "max_completion_tokens", "max_tokens"),
        ("gpt-4o-mini", "max_tokens", "max_completion_tokens"),
    ] {
        let spec = ProviderSpec::custom(
            "t",
            &format!("http://{addr}/v1/chat/completions"),
            None,
            model,
        );
        let mut stream = stream_completion(
            &test_client(),
            &spec,
            &CompletionRequest {
                model,
                prompt: "hi",
                max_tokens: 8,
                tools: false,
                tool_task: None,
                sampling: llmrace::provider::Sampling::default(),
                messages: &[],
                images: &[],
                tool: None,
                tool_definitions: &[],
            },
        )
        .await
        .unwrap();
        use futures_util::StreamExt;
        while stream.next().await.is_some() {}
        let body = captured.lock().unwrap().clone();
        assert!(
            body.contains(&format!("\"{expect_key}\"")),
            "{model}: {body}"
        );
        assert!(
            !body.contains(&format!("\"{reject_key}\"")),
            "{model}: {body}"
        );
        *captured.lock().unwrap() = String::new();
        let _ = tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    server.abort();
}

#[tokio::test]
async fn mid_stream_timeout_names_model_and_window() {
    let (endpoint, _server) = spawn_server(Script::Stall).await;
    let spec = ProviderSpec::custom("stalled", &endpoint, None, "stall-model");
    let config = BenchConfig {
        prompt: "demo".into(),
        runs: 1,
        warmup: 0,
        timeout_secs: 1,
        ..BenchConfig::default()
    };
    let (handle, _progress) = spawn_lane(test_client(), spec, "stall-model".into(), config);
    let summary = handle.await.unwrap();
    let err = summary.error.expect("run must time out");
    assert!(err.contains("timed out after"), "{err}");
    assert!(err.contains("stall-model"), "{err}");
    assert!(err.contains("1 tokens received"), "{err}");
}

#[tokio::test]
async fn list_models_decodes_openai_shape() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut socket = accept_with_timeout(&listener).await;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        loop {
            let n = socket.read(&mut tmp).await.unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
                assert!(
                    head.starts_with("get /v1/models"),
                    "must call /v1/models: {head}"
                );
                break;
            }
        }
        let body = r#"{"data":[{"id":"b-model"},{"id":"a-model"}]}"#;
        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .as_bytes(),
            )
            .await
            .unwrap();
    });
    let spec = ProviderSpec::custom(
        "testy",
        &format!("http://{addr}/v1/chat/completions"),
        None,
        "m",
    );
    let models = llmrace::provider::list_models(&test_client(), &spec)
        .await
        .unwrap();
    server.abort();
    assert_eq!(models, vec!["a-model", "b-model"], "sorted and deduped");
}

#[tokio::test]
async fn list_models_gemini_shape_and_mock_error() {
    // mock wire: clean error, no HTTP
    let err = llmrace::provider::list_models(&test_client(), &ProviderSpec::mock())
        .await
        .expect_err("mock has no models");
    assert!(err.to_string().contains("no model listing"), "{err}");
}

#[tokio::test]
async fn model_not_found_errors_point_at_discovery() {
    // OpenAI-style 404 model error gets the --models hint
    let body = r#"{"error":{"message":"The model 'gpt-nope' does not exist or you do not have access to it.","type":"invalid_request_error","param":null,"code":"model_not_found"}}"#.to_string();
    let (endpoint, _server) = spawn_server(Script::Error { status: 404, body }).await;
    let spec = ProviderSpec::custom("openai-ish", &endpoint, None, "gpt-nope");
    let config = BenchConfig {
        prompt: "demo".into(),
        runs: 1,
        warmup: 0,
        ..BenchConfig::default()
    };
    let (handle, _p) = spawn_lane(test_client(), spec, "gpt-nope".into(), config);
    let summary = handle.await.unwrap();
    let err = summary.error.expect("must fail");
    assert!(
        err.to_string().contains("llmrace --models openai-ish"),
        "hint missing: {err}"
    );
}

#[tokio::test]
async fn permanent_client_errors_are_not_retried() {
    let (endpoint, server) = spawn_server(Script::Error {
        status: 400,
        body: r#"{"error":"bad request"}"#.into(),
    })
    .await;
    let spec = ProviderSpec::custom("bad", &endpoint, None, "nope");
    let started = std::time::Instant::now();
    let (handle, _progress) = spawn_lane(
        test_client(),
        spec,
        "nope".into(),
        BenchConfig {
            prompt: "hi".into(),
            runs: 1,
            warmup: 0,
            retries: 5,
            timeout_secs: 5,
            ..BenchConfig::default()
        },
    );
    let summary = handle.await.expect("lane task");
    let elapsed = started.elapsed();
    server.abort();
    assert!(!summary.successful(), "{summary:?}");
    assert!(
        elapsed < Duration::from_millis(1500),
        "a 400 was retried; elapsed {elapsed:?}"
    );
}

#[tokio::test]
async fn reasoning_starvation_reports_clear_non_retryable_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let requests = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = Arc::clone(&requests);
    let server = tokio::spawn(async move {
        let events = vec![
            r#"data: {"choices":[{"delta":{"reasoning_content":"thinking..."}}]}"#.to_string(),
            r#"data: {"choices":[{"delta":{}}],"usage":{"prompt_tokens":10,"completion_tokens":16,"completion_tokens_details":{"reasoning_tokens":16}}}"#.to_string(),
            "data: [DONE]".to_string(),
        ];
        loop {
            let mut socket = match tokio::time::timeout(TEST_TIMEOUT, listener.accept()).await {
                Ok(res) => res.expect("accept").0,
                Err(_) if seen.load(std::sync::atomic::Ordering::SeqCst) > 0 => break,
                Err(_) => panic!("timed out waiting for test client connection"),
            };
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut buf = Vec::new();
            let mut tmp = [0u8; 2048];
            loop {
                let n = socket.read(&mut tmp).await.expect("read request");
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if let Some(header_end) = find_header_end(&buf) {
                    let headers = String::from_utf8_lossy(&buf[..header_end]).to_ascii_lowercase();
                    if let Some(cl) = content_length(&headers) {
                        if buf.len() >= header_end + 4 + cl {
                            break;
                        }
                    } else {
                        break;
                    }
                }
            }
            respond(
                &mut socket,
                Script::Sse {
                    events: events.clone(),
                    chunk_size: 1024,
                },
            )
            .await;
            socket.shutdown().await.ok();
        }
    });

    let endpoint = format!("http://{addr}/v1/chat/completions");
    let spec = ProviderSpec::custom("reasoning-starved", &endpoint, None, "test-model");
    let (handle, _progress) = spawn_lane(
        test_client(),
        spec,
        "test-model".into(),
        BenchConfig {
            prompt: "hi".into(),
            runs: 1,
            warmup: 0,
            retries: 2,
            ..BenchConfig::default()
        },
    );
    let summary = tokio::time::timeout(TEST_TIMEOUT, handle)
        .await
        .expect("lane should finish promptly")
        .expect("lane task");
    server.abort();

    assert!(!summary.successful(), "expected failure: {summary:?}");
    let err = summary.error.expect("lane error");
    assert!(
        err.contains("reasoning budget exhausted before first visible token"),
        "unexpected error: {err}"
    );
    assert_eq!(
        requests.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "reasoning starvation must not be retried"
    );
    assert_eq!(summary.retry_attempts, 0);
}

async fn read_http_request(socket: &mut tokio::net::TcpStream) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    loop {
        let n = socket.read(&mut tmp).await.expect("read request");
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(header_end) = find_header_end(&buf) {
            let headers = String::from_utf8_lossy(&buf[..header_end]).to_ascii_lowercase();
            if let Some(cl) = content_length(&headers) {
                if buf.len() >= header_end + 4 + cl {
                    break;
                }
            } else {
                break;
            }
        }
    }
    buf
}

fn ollama_native_spec(endpoint: &str, model: &str) -> ProviderSpec {
    let mut spec = ProviderSpec::custom("ollama-native", endpoint, None, model);
    spec.wire = Wire::Ollama;
    spec
}

#[tokio::test]
async fn ollama_native_ndjson_streams_thinking_tokens_usage_and_server_total_ms() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        // Request 1: stream_completion event-level assertions across arbitrary byte splits.
        let mut socket = accept_with_timeout(&listener).await;
        let _ = read_http_request(&mut socket).await;
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n",
            )
            .await
            .expect("write headers");
        socket
            .write_all(
                br#"{"model":"qwen3:8b","message":{"role":"assistant","thinking":"plan step 1"},"done":false}"#,
            )
            .await
            .expect("write thinking 1");
        socket.write_all(b"\n").await.expect("write nl");
        socket
            .write_all(
                br#"{"model":"qwen3:8b","message":{"role":"assistant","thinking":"plan step 2"},"done":false}"#,
            )
            .await
            .expect("write thinking 2");
        socket.write_all(b"\n").await.expect("write nl");
        tokio::time::sleep(Duration::from_millis(20)).await;

        let tail = concat!(
            r#"{"message":{"role":"assistant","content":"Hel"},"done":false}"#,
            "\n",
            r#"{"message":{"role":"assistant","content":"lo "},"done":false}"#,
            "\n",
            r#"{"message":{"role":"assistant","content":"world!"},"done":false}"#,
            "\n",
            r#"{"message":{"role":"assistant","content":""},"done":true,"prompt_eval_count":18,"eval_count":6,"total_duration":1250000000}"#,
            "\n",
        );
        for chunk in tail.as_bytes().chunks(7) {
            socket.write_all(chunk).await.expect("write ndjson chunk");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        socket.shutdown().await.ok();

        // Request 2: spawn_lane verifies thinking frames do NOT start the TTFT clock.
        let mut socket = accept_with_timeout(&listener).await;
        let _ = read_http_request(&mut socket).await;
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n",
            )
            .await
            .expect("write headers");
        socket
            .write_all(
                br#"{"model":"qwen3:8b","message":{"role":"assistant","thinking":"thinking..."},"done":false}"#,
            )
            .await
            .expect("write thinking");
        socket.write_all(b"\n").await.expect("write nl");
        tokio::time::sleep(Duration::from_millis(150)).await;
        socket
            .write_all(
                concat!(
                    r#"{"message":{"role":"assistant","content":"answer"},"done":false}"#,
                    "\n",
                    r#"{"message":{"role":"assistant","content":""},"done":true,"prompt_eval_count":10,"eval_count":60,"total_duration":1250000000}"#,
                    "\n",
                )
                .as_bytes(),
            )
            .await
            .expect("write answer");
        socket.shutdown().await.ok();
    });

    let endpoint = format!("http://{addr}/api/chat");
    let spec = ollama_native_spec(&endpoint, "qwen3:8b");

    // 1. Direct stream_completion assertions.
    let mut stream = stream_completion(
        &test_client(),
        &spec,
        &CompletionRequest {
            model: "qwen3:8b",
            prompt: "hi",
            max_tokens: 32,
            tools: false,
            tool_task: None,
            sampling: llmrace::provider::Sampling::default(),
            messages: &[],
            images: &[],
            tool: None,
            tool_definitions: &[],
        },
    )
    .await
    .expect("ollama stream start");

    let mut events = Vec::new();
    while let Some(ev) = stream.next().await {
        events.push(ev.expect("ndjson event"));
    }
    assert!(!events.is_empty());
    assert!(
        events[0].reasoning_seen && events[0].token.is_none(),
        "first event must be thinking-only: {:?}",
        events[0]
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| e.reasoning_seen && e.token.is_none())
            .count(),
        1,
        "consecutive thinking frames should coalesce"
    );

    let text: String = events.iter().filter_map(|e| e.token.as_deref()).collect();
    assert_eq!(text, "Hello world!");
    assert_eq!(
        events.iter().find_map(|e| e.prompt_tokens),
        Some(18),
        "prompt_eval_count should map to prompt_tokens"
    );
    assert_eq!(
        events.iter().find_map(|e| e.completion_tokens),
        Some(6),
        "eval_count should map to completion_tokens"
    );
    assert_eq!(
        events.iter().find_map(|e| e.server_total_ms),
        Some(1250.0),
        "total_duration ns should convert to 1250.0 ms"
    );

    // 2. End-to-end lane timing: thinking frame does not start TTFT.
    let (handle, _progress) = spawn_lane(
        test_client(),
        spec,
        "qwen3:8b".into(),
        BenchConfig {
            prompt: "hi".into(),
            runs: 1,
            warmup: 0,
            ..BenchConfig::default()
        },
    );
    let lane = handle.await.expect("lane task");
    server.await.expect("server task");
    assert!(lane.successful(), "lane error: {:?}", lane.error);
    assert!(
        lane.mean_ttfb_ms() >= 140.0,
        "thinking frame must not start TTFT: {}",
        lane.mean_ttfb_ms()
    );
    assert_eq!(lane.runs[0].prompt_tokens, 10);
    assert_eq!(lane.runs[0].tokens, 60);
    // Ollama counts thinking in eval_count without saying how much of it was
    // thinking, so tokens/s uses the visible text only.
    assert!(lane.runs[0].reasoning_uncounted);
    assert_eq!(
        lane.runs[0].window_tokens(),
        lane.runs[0].visible_tokens,
        "hidden thinking must not count toward tokens/s"
    );
    assert!(lane.runs[0].visible_tokens < 10);
    assert_eq!(lane.runs[0].server_total_ms, Some(1250.0));
}

#[tokio::test]
async fn ollama_native_ndjson_truncation_and_error_frames_fail() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        // (a) Truncated NDJSON without `done: true`.
        let mut socket = accept_with_timeout(&listener).await;
        let _ = read_http_request(&mut socket).await;
        socket
            .write_all(
                concat!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n",
                    r#"{"message":{"role":"assistant","content":"partial"},"done":false}"#,
                    "\n",
                )
                .as_bytes(),
            )
            .await
            .expect("write truncated");
        socket.shutdown().await.ok();

        // (b) Mid-stream error frame.
        let mut socket = accept_with_timeout(&listener).await;
        let _ = read_http_request(&mut socket).await;
        socket
            .write_all(
                concat!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n",
                    r#"{"error":"model load failed"}"#,
                    "\n",
                )
                .as_bytes(),
            )
            .await
            .expect("write error frame");
        socket.shutdown().await.ok();

        // (c) HTTP 404 model not found.
        let mut socket = accept_with_timeout(&listener).await;
        let _ = read_http_request(&mut socket).await;
        let body = r#"{"error":"model 'llama3.2' not found"}"#;
        socket
            .write_all(
                format!(
                    "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .as_bytes(),
            )
            .await
            .expect("write 404");
        socket.shutdown().await.ok();
    });

    let endpoint = format!("http://{addr}/api/chat");
    let spec = ollama_native_spec(&endpoint, "llama3.2");
    let req = CompletionRequest {
        model: "llama3.2",
        prompt: "hi",
        max_tokens: 16,
        tools: false,
        tool_task: None,
        sampling: llmrace::provider::Sampling::default(),
        messages: &[],
        images: &[],
        tool: None,
        tool_definitions: &[],
    };

    // (a) Truncated stream -> Error::Protocol.
    let mut truncated = stream_completion(&test_client(), &spec, &req)
        .await
        .expect("http 200");
    let first = truncated
        .next()
        .await
        .expect("partial frame")
        .expect("partial ok");
    assert_eq!(first.token.as_deref(), Some("partial"));
    let trunc_err = truncated
        .next()
        .await
        .expect("eof error")
        .expect_err("truncated stream must fail");
    assert!(
        matches!(trunc_err, llmrace::error::Error::Protocol(_)),
        "expected Error::Protocol, got {trunc_err:?}"
    );

    // (b) Mid-stream {"error":"model load failed"} -> Error::Stream.
    let mut errored = stream_completion(&test_client(), &spec, &req)
        .await
        .expect("http 200");
    let stream_err = errored
        .next()
        .await
        .expect("error frame")
        .expect_err("error frame must fail");
    assert!(
        matches!(stream_err, llmrace::error::Error::Stream(_)),
        "expected Error::Stream, got {stream_err:?}"
    );
    assert!(
        stream_err.to_string().contains("model load failed"),
        "{stream_err}"
    );

    // (c) HTTP 404 with "not found" -> Error::Http containing "ollama pull".
    let http_err = match stream_completion(&test_client(), &spec, &req).await {
        Ok(_) => panic!("404 must fail"),
        Err(e) => e,
    };
    match &http_err {
        llmrace::error::Error::Http { status, body, .. } => {
            assert_eq!(*status, 404);
            assert!(
                body.contains("ollama pull"),
                "expected ollama pull hint in body: {body}"
            );
        }
        other => panic!("expected Error::Http, got {other:?}"),
    }

    server.await.expect("server task");
}

#[tokio::test]
async fn ollama_native_list_models_preserves_namespaced_tags() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        let mut socket = accept_with_timeout(&listener).await;
        let raw = read_http_request(&mut socket).await;
        let head = String::from_utf8_lossy(&raw).to_ascii_lowercase();
        assert!(
            head.starts_with("get /api/tags"),
            "Wire::Ollama list_models must GET /api/tags: {head}"
        );
        let body = r#"{"models":[{"name":"llama3.2:latest"},{"name":"hf.co/bartowski/Llama-3.2-1B-Instruct-GGUF:Q4_K_M"}]}"#;
        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .as_bytes(),
            )
            .await
            .expect("write tags response");
        socket.shutdown().await.ok();
    });

    let spec = ollama_native_spec(&format!("http://{addr}/api/chat"), "llama3.2");
    let models = llmrace::provider::list_models(&test_client(), &spec)
        .await
        .expect("list_models");
    server.await.expect("server task");

    assert_eq!(
        models,
        vec![
            "hf.co/bartowski/Llama-3.2-1B-Instruct-GGUF:Q4_K_M",
            "llama3.2:latest",
        ]
    );
}

#[tokio::test]
async fn custom_headers_and_api_key_auth_reach_completion_and_list_models() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let captured = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
    let cap_clone = Arc::clone(&captured);

    let server = tokio::spawn(async move {
        for _ in 0..3 {
            let mut socket = accept_with_timeout(&listener).await;
            let raw = read_http_request(&mut socket).await;
            let head_end = find_header_end(&raw).unwrap_or(raw.len());
            let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
            let request_line = head.lines().next().unwrap_or_default().to_string();
            let head_lower = head.to_ascii_lowercase();
            cap_clone
                .lock()
                .expect("capture lock")
                .push((request_line.clone(), head_lower));

            if request_line.starts_with("GET /v1/models ") {
                let body = r#"{"data":[{"id":"gw-model"}]}"#;
                socket
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                        .as_bytes(),
                    )
                    .await
                    .expect("write models response");
            } else {
                respond(
                    &mut socket,
                    Script::Sse {
                        events: openai_events(),
                        chunk_size: 1024,
                    },
                )
                .await;
            }
            socket.shutdown().await.ok();
        }
    });

    let cfg = llmrace::config::Config::from_toml_str(&format!(
        r#"
        [providers.gw]
        endpoint = "http://{addr}/v1/chat/completions"
        model = "gw-model"
        auth = "api-key"

        [providers.gw.headers]
        X-Gateway-Route = "canary"
        "#
    ))
    .expect("parse custom gateway config");
    let spec = cfg
        .provider_spec("gw")
        .expect("resolve spec")
        .expect("gw exists");
    assert_eq!(spec.auth, llmrace::provider::AuthKind::ApiKeyHeader);
    assert!(spec.api_key_env.is_none());

    // 1. Direct stream_completion sends custom header.
    let mut stream = stream_completion(
        &test_client(),
        &spec,
        &CompletionRequest {
            model: "gw-model",
            prompt: "hi",
            max_tokens: 16,
            tools: false,
            tool_task: None,
            sampling: llmrace::provider::Sampling::default(),
            messages: &[],
            images: &[],
            tool: None,
            tool_definitions: &[],
        },
    )
    .await
    .expect("stream start");
    let mut text = String::new();
    while let Some(ev) = stream.next().await {
        if let Some(tok) = ev.expect("stream event").token {
            text.push_str(&tok);
        }
    }
    assert_eq!(text, "Hello world!");

    // 2. list_models also sends custom header.
    let models = llmrace::provider::list_models(&test_client(), &spec)
        .await
        .expect("list_models");
    assert_eq!(models, vec!["gw-model"]);

    // 3. High-level Race::new([spec]).client(test_client()) succeeds end-to-end.
    let outcome = llmrace::race::Race::new([spec])
        .client(test_client())
        .runs(1)
        .warmup(0)
        .run()
        .await
        .expect("race succeeds");
    assert_eq!(outcome.summaries.len(), 1);
    assert!(
        outcome.summaries[0].successful(),
        "race lane failed: {:?}",
        outcome.summaries[0].error
    );

    server.await.expect("server task");
    let requests = captured.lock().expect("capture lock");
    assert_eq!(requests.len(), 3);
    assert!(
        requests[0].0.starts_with("POST /v1/chat/completions "),
        "{:?}",
        requests[0].0
    );
    assert!(
        requests[1].0.starts_with("GET /v1/models "),
        "{:?}",
        requests[1].0
    );
    assert!(
        requests[2].0.starts_with("POST /v1/chat/completions "),
        "{:?}",
        requests[2].0
    );
    for (line, headers) in requests.iter() {
        assert!(
            headers.contains("x-gateway-route: canary"),
            "missing custom header on {line}: {headers}"
        );
        assert!(
            !headers.contains("authorization:"),
            "unexpected bearer auth on {line}: {headers}"
        );
    }
}

#[tokio::test]
async fn multi_endpoint_toml_providers_race_head_to_head() {
    async fn spawn_header_capturing_sse() -> (
        String,
        Arc<std::sync::Mutex<String>>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let captured = Arc::new(std::sync::Mutex::new(String::new()));
        let cap_clone = Arc::clone(&captured);
        let handle = tokio::spawn(async move {
            let mut socket = accept_with_timeout(&listener).await;
            let raw = read_http_request(&mut socket).await;
            let head_end = find_header_end(&raw).unwrap_or(raw.len());
            *cap_clone.lock().expect("capture lock") =
                String::from_utf8_lossy(&raw[..head_end]).to_ascii_lowercase();
            respond(
                &mut socket,
                Script::Sse {
                    events: openai_events(),
                    chunk_size: 1024,
                },
            )
            .await;
            socket.shutdown().await.ok();
        });
        (
            format!("http://{addr}/v1/chat/completions"),
            captured,
            handle,
        )
    }

    let (endpoint_a, headers_a, server_a) = spawn_header_capturing_sse().await;
    let (endpoint_b, headers_b, server_b) = spawn_header_capturing_sse().await;

    let cfg = llmrace::config::Config::from_toml_str(&format!(
        r#"
        [providers.gw-a]
        endpoint = "{endpoint_a}"
        model = "model-a"

        [providers.gw-a.headers]
        X-Lane = "alpha"

        [providers.gw-b]
        endpoint = "{endpoint_b}"
        model = "model-b"

        [providers.gw-b.headers]
        X-Lane = "beta"
        "#
    ))
    .expect("parse multi-endpoint config");

    let spec_a = cfg
        .provider_spec("gw-a")
        .expect("resolve gw-a")
        .expect("gw-a exists");
    let spec_b = cfg
        .provider_spec("gw-b")
        .expect("resolve gw-b")
        .expect("gw-b exists");

    let outcome = llmrace::race::Race::new([spec_a, spec_b])
        .client(test_client())
        .runs(1)
        .warmup(0)
        .run()
        .await
        .expect("multi-endpoint race succeeds");

    server_a.await.expect("server_a");
    server_b.await.expect("server_b");

    assert_eq!(outcome.summaries.len(), 2);
    for lane in &outcome.summaries {
        assert!(
            lane.successful(),
            "lane {} failed: {:?}",
            lane.name,
            lane.error
        );
    }

    let seen_a = headers_a.lock().expect("lock a").clone();
    let seen_b = headers_b.lock().expect("lock b").clone();
    assert!(
        seen_a.contains("x-lane: alpha"),
        "gw-a must receive its own header: {seen_a}"
    );
    assert!(
        !seen_a.contains("beta"),
        "gw-a must never receive gw-b's header: {seen_a}"
    );
    assert!(
        seen_b.contains("x-lane: beta"),
        "gw-b must receive its own header: {seen_b}"
    );
    assert!(
        !seen_b.contains("alpha"),
        "gw-b must never receive gw-a's header: {seen_b}"
    );
}

#[tokio::test]
async fn reasoning_controls_omit_warmup_probe_reach_measured_wires_and_change_hash() {
    let config = BenchConfig {
        prompt: "hi".into(),
        runs: 1,
        warmup: 1,
        warmup_mode: llmrace::bench::WarmupMode::ConnectionProbe,
        sampling: llmrace::provider::Sampling {
            reasoning_effort: Some(llmrace::provider::ReasoningEffort::High),
            thinking_budget: Some(2048),
            ..llmrace::provider::Sampling::default()
        },
        ..BenchConfig::default()
    };

    // 1. OpenAI-compatible wire: warmup probe omits reasoning fields; measured round sends reasoning_effort="high".
    let (openai_endpoint, openai_bodies) = spawn_recorder(2).await;
    let openai_spec = ProviderSpec::custom("reason-openai", &openai_endpoint, None, "test-model");
    let (handle, progress) = spawn_lane(
        test_client(),
        openai_spec,
        "test-model".into(),
        config.clone(),
    );
    drop(progress);
    let summary = handle.await.expect("openai lane task");
    assert!(summary.successful(), "error: {:?}", summary.error);
    let openai_bodies = openai_bodies.lock().expect("openai record lock").clone();
    assert_eq!(openai_bodies.len(), 2);
    let openai_warmup: serde_json::Value = serde_json::from_str(&openai_bodies[0]).unwrap();
    assert_eq!(openai_warmup["messages"][0]["content"], "ping");
    assert!(
        openai_warmup.get("reasoning_effort").is_none()
            && openai_warmup.get("thinking").is_none()
            && openai_warmup.get("think").is_none(),
        "warmup probe must omit reasoning controls: {}",
        openai_bodies[0]
    );
    let openai_measured: serde_json::Value = serde_json::from_str(&openai_bodies[1]).unwrap();
    assert_eq!(openai_measured["reasoning_effort"], "high");

    // 2. Native Ollama wire: warmup probe omits think/thinking/reasoning_effort; measured round sends think="high".
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let ollama_bodies = Arc::new(std::sync::Mutex::new(Vec::new()));
    let ollama_recorded = Arc::clone(&ollama_bodies);
    let ollama_server = tokio::spawn(async move {
        for _ in 0..2 {
            let mut socket = accept_with_timeout(&listener).await;
            let raw = read_http_request(&mut socket).await;
            let body_start = find_header_end(&raw)
                .map(|pos| pos + 4)
                .unwrap_or(raw.len());
            ollama_recorded
                .lock()
                .expect("ollama record lock")
                .push(String::from_utf8_lossy(&raw[body_start..]).to_string());
            let ndjson = concat!(
                r#"{"message":{"role":"assistant","content":"ok"},"done":false}"#,
                "\n",
                r#"{"message":{"role":"assistant","content":""},"done":true,"prompt_eval_count":4,"eval_count":1}"#,
                "\n",
            );
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n",
                )
                .await
                .expect("write ollama headers");
            socket
                .write_all(ndjson.as_bytes())
                .await
                .expect("write ollama body");
            socket.shutdown().await.ok();
        }
    });
    let ollama_endpoint = format!("http://{addr}/api/chat");
    let ollama_spec = ollama_native_spec(&ollama_endpoint, "qwen3:8b");
    let (handle, progress) = spawn_lane(
        test_client(),
        ollama_spec,
        "qwen3:8b".into(),
        config.clone(),
    );
    drop(progress);
    let ollama_summary = handle.await.expect("ollama lane task");
    ollama_server.await.expect("ollama server task");
    assert!(
        ollama_summary.successful(),
        "ollama error: {:?}",
        ollama_summary.error
    );
    let ollama_bodies = ollama_bodies.lock().expect("ollama record lock");
    assert_eq!(ollama_bodies.len(), 2);
    let ollama_warmup: serde_json::Value = serde_json::from_str(&ollama_bodies[0]).unwrap();
    assert_eq!(ollama_warmup["messages"][0]["content"], "ping");
    assert!(
        ollama_warmup.get("think").is_none()
            && ollama_warmup.get("thinking").is_none()
            && ollama_warmup.get("reasoning_effort").is_none(),
        "ollama warmup probe must omit reasoning controls: {}",
        ollama_bodies[0]
    );
    let ollama_measured: serde_json::Value = serde_json::from_str(&ollama_bodies[1]).unwrap();
    assert_eq!(ollama_measured["think"], "high");

    // 3. Request identity changes compared to default unset sampling.
    let plain = llmrace::report::request_sha256(
        "hi",
        &[],
        &llmrace::provider::Sampling::default(),
        32,
        None,
    );
    let reasoned = llmrace::report::request_sha256("hi", &[], &config.sampling, 32, None);
    assert_ne!(
        plain, reasoned,
        "reasoning controls must change request_sha256"
    );
}

#[tokio::test]
async fn prompt_cache_strips_warmup_probe_emits_breakpoints_and_measures_cold_vs_warm() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let captured = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
    let cap_clone = Arc::clone(&captured);

    let server = tokio::spawn(async move {
        for step in 0..3 {
            let mut socket = accept_with_timeout(&listener).await;
            let raw = read_http_request(&mut socket).await;
            let head_end = find_header_end(&raw).unwrap_or(raw.len());
            let headers = String::from_utf8_lossy(&raw[..head_end]).to_ascii_lowercase();
            let body_start = (head_end + 4).min(raw.len());
            let body = String::from_utf8_lossy(&raw[body_start..]).to_string();
            cap_clone
                .lock()
                .expect("capture lock")
                .push((headers, body));

            let (message_start, text, delay_ms) = match step {
                0 => (
                    r#"data: {"type":"message_start","message":{"usage":{"input_tokens":8}}}"#,
                    "pong",
                    0u64,
                ),
                1 => (
                    r#"data: {"type":"message_start","message":{"usage":{"input_tokens":1000,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#,
                    "Hello",
                    50u64,
                ),
                _ => (
                    r#"data: {"type":"message_start","message":{"usage":{"input_tokens":200,"cache_read_input_tokens":800}}}"#,
                    "Hello",
                    0u64,
                ),
            };

            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                )
                .await
                .expect("write headers");
            socket
                .write_all(format!("{message_start}\n\n").as_bytes())
                .await
                .expect("write message_start");
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            let tail = format!(
                "data: {{\"type\":\"content_block_delta\",\"delta\":{{\"type\":\"text_delta\",\"text\":\"{text}\"}}}}\n\n\
                 data: {{\"type\":\"message_delta\",\"usage\":{{\"output_tokens\":4}}}}\n\n\
                 data: {{\"type\":\"message_stop\"}}\n\n"
            );
            socket
                .write_all(tail.as_bytes())
                .await
                .expect("write sse tail");
            socket.shutdown().await.ok();
        }
    });

    let mut spec = ProviderSpec::anthropic();
    spec.endpoint = format!("http://{addr}/v1/messages").into();
    spec.api_key_env = None;
    spec.default_model = "claude-sonnet-4".into();
    assert_eq!(spec.wire, Wire::Anthropic);

    let config = BenchConfig {
        prompt: "Summarize this document.".into(),
        runs: 2,
        warmup: 1,
        warmup_mode: llmrace::bench::WarmupMode::ConnectionProbe,
        sampling: llmrace::provider::Sampling {
            system: Some("You are a concise assistant.".into()),
            prompt_cache: Some(llmrace::provider::PromptCache::Ephemeral1h),
            ..llmrace::provider::Sampling::default()
        },
        ..BenchConfig::default()
    };

    let (handle, progress) = spawn_lane(test_client(), spec, "claude-sonnet-4".into(), config);
    drop(progress);
    let summary = handle.await.expect("anthropic lane task");
    assert!(summary.successful(), "error: {:?}", summary.error);
    server.await.expect("anthropic server task");
    assert_eq!(summary.runs.len(), 2);

    let requests = captured.lock().expect("capture lock");
    assert_eq!(requests.len(), 3);

    // Request 0 (warmup probe) must strip anthropic-beta and cache_control.
    assert!(
        !requests[0].0.contains("anthropic-beta"),
        "warmup probe must omit anthropic-beta header: {}",
        requests[0].0
    );
    assert!(
        !requests[0].1.contains("cache_control"),
        "warmup probe must omit cache_control: {}",
        requests[0].1
    );

    // Requests 1 & 2 (measured rounds) must emit extended-cache-ttl beta header
    // and structured system block with ephemeral 1h cache_control.
    let expected_system = serde_json::json!([{
        "type": "text",
        "text": "You are a concise assistant.",
        "cache_control": {"type": "ephemeral", "ttl": "1h"}
    }]);
    for (idx, (headers, body_raw)) in requests.iter().enumerate().skip(1) {
        assert!(
            headers.contains("anthropic-beta: extended-cache-ttl-2025-04-11"),
            "measured round {idx} must send extended-cache-ttl beta header: {headers}"
        );
        let body: serde_json::Value = serde_json::from_str(body_raw).expect("parse measured body");
        assert_eq!(
            body["system"], expected_system,
            "measured round {idx} system block mismatch: {body_raw}"
        );
    }

    let hit_rate = summary.cache_hit_rate().expect("cache_hit_rate");
    assert!(
        (hit_rate - 0.4).abs() < 1e-12,
        "expected cache_hit_rate 0.4 (800/2000), got {hit_rate}"
    );
    let (cold, warm) = summary
        .cold_vs_warm_ttfb_ms()
        .expect("cold_vs_warm_ttfb_ms");
    assert!(
        cold > warm,
        "expected cold TTFB ({cold}ms) > warm TTFB ({warm}ms)"
    );
    let savings = summary.cache_savings_usd().expect("cache_savings_usd");
    assert!(
        savings > 0.0,
        "expected positive cache_savings_usd, got {savings}"
    );
}

#[tokio::test]
async fn open_loop_constant_rps_respects_max_in_flight_and_reports_tail_metrics() {
    use llmrace::bench::ArrivalMode;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let in_flight = Arc::new(AtomicUsize::new(0));
    let peak_in_flight = Arc::new(AtomicUsize::new(0));
    let total_served = Arc::new(AtomicUsize::new(0));

    let in_flight_srv = Arc::clone(&in_flight);
    let peak_srv = Arc::clone(&peak_in_flight);
    let served_srv = Arc::clone(&total_served);

    let server = tokio::spawn(async move {
        let mut handlers = tokio::task::JoinSet::new();
        for _ in 0..6 {
            let mut socket = accept_with_timeout(&listener).await;
            let in_flight_c = Arc::clone(&in_flight_srv);
            let peak_c = Arc::clone(&peak_srv);
            let served_c = Arc::clone(&served_srv);
            handlers.spawn(async move {
                let _ = read_http_request(&mut socket).await;
                let active = in_flight_c.fetch_add(1, Ordering::SeqCst) + 1;
                peak_c.fetch_max(active, Ordering::SeqCst);

                let _ = socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                let events = openai_events();
                for (i, event) in events.iter().enumerate() {
                    tokio::time::sleep(Duration::from_millis(if i == 0 { 25 } else { 12 })).await;
                    if i + 1 == events.len() {
                        // Release server-side active count right before flushing [DONE] so
                        // a client finishing on [DONE] cannot race with post-write teardown.
                        in_flight_c.fetch_sub(1, Ordering::SeqCst);
                    }
                    let frame = format!("{event}\n\n");
                    let _ = socket.write_all(frame.as_bytes()).await;
                }
                let _ = socket.shutdown().await;
                served_c.fetch_add(1, Ordering::SeqCst);
            });
        }
        while handlers.join_next().await.is_some() {}
    });

    let spec = ProviderSpec::custom(
        "openloop",
        &format!("http://{addr}/v1/chat/completions"),
        None,
        "test-model",
    );
    let config = BenchConfig {
        prompt: "hello".into(),
        runs: 6,
        warmup: 0,
        arrival_mode: ArrivalMode::ConstantRps(50.0),
        max_in_flight: Some(2),
        ..BenchConfig::default()
    };

    let (handle, progress) = spawn_lane(test_client(), spec, "test-model".into(), config);
    drop(progress);
    let summary = handle.await.expect("open-loop lane task");
    server.await.expect("open-loop server task");

    assert!(summary.successful(), "error: {:?}", summary.error);
    assert_eq!(summary.runs.len(), 6);
    assert_eq!(total_served.load(Ordering::SeqCst), 6);
    let peak = peak_in_flight.load(Ordering::SeqCst);
    assert!(
        (1..=2).contains(&peak),
        "expected peak simultaneous requests <= 2 (max_in_flight), observed {peak}"
    );
    assert!(summary.measured_wall_ms.is_some());
    assert!(
        summary.achieved_rps().is_some_and(|r| r > 0.0),
        "achieved_rps: {:?}",
        summary.achieved_rps()
    );
    assert!(summary.request_total_p50_ms().is_some());
    assert!(summary.request_total_p95_ms().is_some());
    assert!(summary.request_total_p99_ms().is_some());
    assert!(summary.request_ttfb_p99_ms().is_some());
    assert!(summary.wall_tokens_per_sec().is_some_and(|t| t > 0.0));
}

#[tokio::test]
async fn open_loop_poisson_timed_race_finishes_cleanly() {
    use llmrace::bench::ArrivalMode;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let _ = read_http_request(&mut socket).await;
                let _ = socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                let payload = openai_events().join("\n\n") + "\n\n";
                let _ = socket.write_all(payload.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });

    let spec = ProviderSpec::custom(
        "poisson",
        &format!("http://{addr}/v1/chat/completions"),
        None,
        "test-model",
    );
    let config = BenchConfig {
        prompt: "hello".into(),
        runs: 10_000,
        warmup: 0,
        duration_secs: Some(1),
        arrival_mode: ArrivalMode::PoissonRps(10.0),
        max_in_flight: Some(4),
        ..BenchConfig::default()
    };

    let started = std::time::Instant::now();
    let (handle, progress) = spawn_lane(test_client(), spec, "test-model".into(), config);
    drop(progress);
    let summary = handle.await.expect("poisson lane task");
    server.abort();

    assert!(summary.successful(), "error: {:?}", summary.error);
    assert!(
        !summary.runs.is_empty(),
        "expected at least one completed request during 1s Poisson run"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "timed Poisson race should finish promptly, took {:?}",
        started.elapsed()
    );
    assert!(
        summary.measured_wall_ms.is_some_and(|w| w > 0.0),
        "measured_wall_ms: {:?}",
        summary.measured_wall_ms
    );
    assert!(summary.achieved_rps().is_some_and(|r| r > 0.0));
    assert!(summary.request_total_p95_ms().is_some());
}
