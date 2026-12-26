//! End-to-end integration tests for native multimodal vision benchmarking (#156).

#![allow(clippy::unwrap_used)]

use llmrace::bench::{BenchConfig, WarmupMode};
use llmrace::image::{ImageAttachment, ImageMediaType, MAX_IMAGES_PER_PROMPT};
use llmrace::provider::{AuthKind, ProviderSpec, Sampling};
use llmrace::race::Race;
use llmrace::workload::{self, WorkloadPrompt};
use serde_json::{json, Value};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const RED_4X4_PNG_URI: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAEElEQVR42mO4o6YGRwzEcQDsoxKBp+t4CQAAAABJRU5ErkJggg==";
const BLUE_4X4_PNG_URI: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAEElEQVR42mNQTX4NRwzEcQBO0hcxu+7i8gAAAABJRU5ErkJggg==";

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_llmrace")
}

fn temp_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "llmrace-vision-{tag}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn decode_png_fixture_bytes(uri: &str) -> Vec<u8> {
    // Reconstruct raw PNG bytes via known 4x4 fixture header/body by round-tripping
    // a tiny valid PNG or reading our fixture; here we build a distinct 2x2 PNG with
    // unique sentinel bytes in an ancillary tEXt chunk so its base64 contains a
    // distinctive substring we can scan all reports for!
    let _ = ImageAttachment::from_data_uri(uri).unwrap();
    let mut bytes = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, // PNG signature
        0x00, 0x00, 0x00, 0x0D, // IHDR len = 13
        b'I', b'H', b'D', b'R', // IHDR
        0x00, 0x00, 0x00, 0x02, // width = 2
        0x00, 0x00, 0x00, 0x02, // height = 2
        0x08, 0x02, 0x00, 0x00, 0x00, // 8-bit RGB
        0xFD, 0xD4, 0x9A, 0x73, // CRC
    ];
    bytes.extend_from_slice(b"VISION_B64_SENTINEL_PAYLOAD_774411");
    bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D']);
    bytes
}

fn sample_jpeg_bytes() -> Vec<u8> {
    vec![
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0xFF, 0xD9,
    ]
}

async fn read_full_http_body(socket: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::with_capacity(8192);
    let mut chunk = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut content_len: usize = 0;

    loop {
        let n = socket.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if header_end.is_none() {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let end = pos + 4;
                header_end = Some(end);
                let headers = String::from_utf8_lossy(&buf[..pos]);
                for line in headers.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse::<usize>().unwrap_or(0);
                        }
                    }
                }
            }
        }
        if let Some(end) = header_end {
            if buf.len() >= end + content_len {
                return String::from_utf8_lossy(&buf[end..end + content_len]).into_owned();
            }
        }
    }
    String::new()
}

async fn spawn_capture_server(
    expected_requests: usize,
    content_type: &'static str,
    response_body: &'static str,
) -> (
    std::net::SocketAddr,
    Arc<Mutex<Vec<Value>>>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let captured: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let captured_clone = Arc::clone(&captured);

    let handle = tokio::spawn(async move {
        for req_idx in 0..expected_requests {
            let (mut socket, _) =
                tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .unwrap_or_else(|_| panic!("timed out accepting request {req_idx}"))
                    .unwrap();
            let raw_body = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                read_full_http_body(&mut socket),
            )
            .await
            .unwrap_or_else(|_| panic!("timed out reading request {req_idx} body"));
            if let Ok(parsed) = serde_json::from_str::<Value>(&raw_body) {
                captured_clone.lock().unwrap().push(parsed);
            }
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                response_body.len()
            );
            let _ = socket.write_all(resp.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (addr, captured, handle)
}

#[tokio::test]
async fn vision_example_workload_parses_and_runs_offline_via_race_and_cli() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/workloads/vision-ui-qa.jsonl");
    let raw = std::fs::read_to_string(&path).unwrap();

    let from_mem = workload::parse(&raw).unwrap();
    let from_disk = workload::load(&path).unwrap();
    assert_eq!(from_mem, from_disk);
    assert_eq!(from_disk.len(), 2);
    assert_eq!(from_disk[0].images.len(), 1);
    assert_eq!(from_disk[1].images.len(), 2);
    assert_eq!(from_disk[0].images[0].media_type(), ImageMediaType::Png);

    let outcome = Race::new([ProviderSpec::mock(), ProviderSpec::mock()])
        .workload(from_disk)
        .runs(2)
        .warmup(0)
        .run()
        .await
        .unwrap();
    assert_eq!(outcome.summaries.len(), 2);
    assert!(outcome.summaries.iter().all(|s| s.successful()));

    let dir = temp_dir("example-cli");
    let out_md = dir.join("race.md");
    let out_json = dir.join("race.json");
    let status = Command::new(bin())
        .args([
            "mock",
            "--workload",
            path.to_str().unwrap(),
            "--no-tui",
            "--warmup",
            "0",
            "-n",
            "2",
            "--json",
            "--out",
            out_md.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&out_json).unwrap()).unwrap();
    assert_eq!(
        doc["request_sha256"].as_str(),
        Some(outcome.request_sha256.as_str())
    );
    assert_eq!(
        doc["workload"],
        json!(["ui-alert-swatch", "ui-cta-comparison"])
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn loopback_servers_receive_exact_multimodal_payloads_and_probe_warmup_strips_images() {
    let png = ImageAttachment::from_data_uri(RED_4X4_PNG_URI).unwrap();
    let jpeg = ImageAttachment::from_bytes(&sample_jpeg_bytes()).unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .unwrap();

    // 1. OpenAiCompat with WarmupMode::ConnectionProbe (1 warmup + 1 measured = 2 requests)
    let (oa_addr, oa_bodies, oa_srv) = spawn_capture_server(
        2,
        "text/event-stream",
        "data: {\"choices\":[{\"delta\":{\"content\":\"red\"}}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":90,\"completion_tokens\":1}}\n\ndata: [DONE]\n\n",
    )
    .await;
    let oa_spec = ProviderSpec::custom(
        "local-oa",
        &format!("http://{oa_addr}/v1/chat/completions"),
        None,
        "vision-m",
    );
    let oa_out = Race::new([oa_spec])
        .client(client.clone())
        .prompt("What color?")
        .images([png.clone(), jpeg.clone()])
        .warmup(1)
        .warmup_mode(WarmupMode::ConnectionProbe)
        .runs(1)
        .run()
        .await
        .unwrap();
    oa_srv.await.unwrap();
    assert!(oa_out.summaries[0].successful());
    let oa_reqs = oa_bodies.lock().unwrap().clone();
    assert_eq!(oa_reqs.len(), 2);
    // Warmup probe MUST NOT upload images!
    assert_eq!(
        oa_reqs[0]["messages"][0]["content"],
        json!("ping"),
        "ConnectionProbe warmup must strip images: {}",
        oa_reqs[0]
    );
    // Measured round uploads [image_url, image_url, text]
    assert_eq!(
        oa_reqs[1]["messages"][0]["content"],
        json!([
            {"type": "image_url", "image_url": {"url": png.to_data_uri()}},
            {"type": "image_url", "image_url": {"url": jpeg.to_data_uri()}},
            {"type": "text", "text": "What color?"},
        ])
    );

    // 2. OpenAiResponses (plain-string image_url on input_image)
    let (resp_addr, resp_bodies, resp_srv) = spawn_capture_server(
        1,
        "text/event-stream",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"red\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":85,\"output_tokens\":1}}}\n\n",
    )
    .await;
    let mut resp_spec = ProviderSpec::openai_responses();
    resp_spec.endpoint = Arc::from(format!("http://{resp_addr}/v1/responses"));
    resp_spec.api_key_env = None;
    let resp_out = Race::new([resp_spec])
        .client(client.clone())
        .prompt("Inspect")
        .image(png.clone())
        .warmup(0)
        .runs(1)
        .run()
        .await
        .unwrap();
    resp_srv.await.unwrap();
    assert!(resp_out.summaries[0].successful());
    let resp_reqs = resp_bodies.lock().unwrap().clone();
    assert_eq!(
        resp_reqs[0]["input"][0]["content"],
        json!([
            {"type": "input_image", "image_url": png.to_data_uri()},
            {"type": "input_text", "text": "Inspect"},
        ])
    );

    // 3. Anthropic (source.type = "base64")
    let (anth_addr, anth_bodies, anth_srv) = spawn_capture_server(
        1,
        "text/event-stream",
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":120}}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"red\"}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":1}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    )
    .await;
    let mut anth_spec = ProviderSpec::anthropic();
    anth_spec.endpoint = Arc::from(format!("http://{anth_addr}/v1/messages"));
    anth_spec.api_key_env = None;
    let anth_out = Race::new([anth_spec])
        .client(client.clone())
        .prompt("Inspect")
        .image(png.clone())
        .warmup(0)
        .runs(1)
        .run()
        .await
        .unwrap();
    anth_srv.await.unwrap();
    assert!(anth_out.summaries[0].successful());
    let anth_reqs = anth_bodies.lock().unwrap().clone();
    assert_eq!(
        anth_reqs[0]["messages"][0]["content"],
        json!([
            {
                "type": "image",
                "source": {"type": "base64", "media_type": "image/png", "data": png.base64()}
            },
            {"type": "text", "text": "Inspect"},
        ])
    );

    // 4. Gemini (inlineData)
    let (gem_addr, gem_bodies, gem_srv) = spawn_capture_server(
        1,
        "text/event-stream",
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"red\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":258,\"candidatesTokenCount\":1}}\n\n",
    )
    .await;
    let mut gem_spec = ProviderSpec::gemini();
    gem_spec.endpoint = Arc::from(format!(
        "http://{gem_addr}/v1beta/models/{{model}}:streamGenerateContent?alt=sse"
    ));
    gem_spec.api_key_env = None;
    let gem_out = Race::new([gem_spec])
        .client(client.clone())
        .prompt("Inspect")
        .image(png.clone())
        .warmup(0)
        .runs(1)
        .run()
        .await
        .unwrap();
    gem_srv.await.unwrap();
    assert!(gem_out.summaries[0].successful());
    let gem_reqs = gem_bodies.lock().unwrap().clone();
    assert_eq!(
        gem_reqs[0]["contents"][0]["parts"],
        json!([
            {"inlineData": {"mimeType": "image/png", "data": png.base64()}},
            {"text": "Inspect"},
        ])
    );

    // 5. Cohere (image_url)
    let (coh_addr, coh_bodies, coh_srv) = spawn_capture_server(
        1,
        "text/event-stream",
        "data: {\"type\":\"content-delta\",\"delta\":{\"message\":{\"content\":{\"text\":\"red\"}}}}\n\ndata: {\"type\":\"message-end\",\"delta\":{\"usage\":{\"tokens\":{\"input_tokens\":70,\"output_tokens\":1}}}}\n\n",
    )
    .await;
    let mut coh_spec = ProviderSpec::cohere();
    coh_spec.endpoint = Arc::from(format!("http://{coh_addr}/v2/chat"));
    coh_spec.api_key_env = None;
    let coh_out = Race::new([coh_spec])
        .client(client.clone())
        .prompt("Inspect")
        .image(png.clone())
        .warmup(0)
        .runs(1)
        .run()
        .await
        .unwrap();
    coh_srv.await.unwrap();
    assert!(coh_out.summaries[0].successful());
    let coh_reqs = coh_bodies.lock().unwrap().clone();
    assert_eq!(
        coh_reqs[0]["messages"][0]["content"],
        json!([
            {"type": "image_url", "image_url": {"url": png.to_data_uri()}},
            {"type": "text", "text": "Inspect"},
        ])
    );

    // 6. Ollama native NDJSON (raw base64 strings in messages[0].images)
    let (ol_addr, ol_bodies, ol_srv) = spawn_capture_server(
        1,
        "application/x-ndjson",
        "{\"message\":{\"role\":\"assistant\",\"content\":\"red\"},\"done\":false}\n{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"prompt_eval_count\":64,\"eval_count\":1}\n",
    )
    .await;
    let mut ol_spec = ProviderSpec::ollama_native();
    ol_spec.endpoint = Arc::from(format!("http://{ol_addr}/api/chat"));
    ol_spec.auth = AuthKind::Bearer;
    let ol_out = Race::new([ol_spec])
        .client(client)
        .prompt("Inspect")
        .image(png.clone())
        .warmup(0)
        .runs(1)
        .run()
        .await
        .unwrap();
    ol_srv.await.unwrap();
    assert!(ol_out.summaries[0].successful());
    let ol_reqs = ol_bodies.lock().unwrap().clone();
    assert_eq!(ol_reqs[0]["messages"][0]["content"], json!("Inspect"));
    assert_eq!(ol_reqs[0]["messages"][0]["images"], json!([png.base64()]));
}

#[test]
fn workload_file_paths_deduplicate_match_data_uri_hash_and_block_escapes() {
    let base = temp_dir("workload-security");
    let wl_dir = base.join("suite");
    let sub_dir = wl_dir.join("assets");
    let outside_dir = base.join("outside");
    std::fs::create_dir_all(&sub_dir).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();

    let png_bytes = decode_png_fixture_bytes(RED_4X4_PNG_URI);
    let png_att = ImageAttachment::from_bytes(&png_bytes).unwrap();
    let asset_path = sub_dir.join("ui.png");
    std::fs::write(&asset_path, &png_bytes).unwrap();
    let outside_path = outside_dir.join("outside.png");
    std::fs::write(&outside_path, &png_bytes).unwrap();

    // JSONL using relative file paths (repeated across two prompts)
    let file_jsonl = [
        r#"{"id":"p1","prompt":"First check","images":["assets/ui.png"]}"#,
        r#"{"id":"p2","prompt":"Second check","images":["./assets/ui.png"]}"#,
    ]
    .join("\n");
    let wl_path = wl_dir.join("vision.jsonl");
    std::fs::write(&wl_path, &file_jsonl).unwrap();

    // Pure workload::parse MUST reject relative file paths without touching disk
    let pure_err = workload::parse(&file_jsonl).unwrap_err().to_string();
    assert!(
        pure_err.contains("relative image file paths require loading a workload file from disk"),
        "{pure_err}"
    );

    // workload::load resolves relative paths and deduplicates canonical PathBufs
    let loaded_file_wl = workload::load(&wl_path).unwrap();
    assert_eq!(loaded_file_wl.len(), 2);
    assert_eq!(
        loaded_file_wl[0].images[0].base64().as_ptr(),
        loaded_file_wl[1].images[0].base64().as_ptr(),
        "repeated canonical image paths must share deduplicated Arc<str> allocation"
    );

    // Equivalent inline data: URI workload MUST produce byte-for-byte identical request_sha256!
    let uri = png_att.to_data_uri();
    let uri_jsonl = format!(
        "{{\"id\":\"p1\",\"prompt\":\"First check\",\"images\":[\"{uri}\"]}}\n{{\"id\":\"p2\",\"prompt\":\"Second check\",\"images\":[\"{uri}\"]}}"
    );
    let loaded_uri_wl = workload::parse(&uri_jsonl).unwrap();
    let sha_file =
        llmrace::report::request_sha256("", &loaded_file_wl, &Sampling::default(), 128, None);
    let sha_uri =
        llmrace::report::request_sha256("", &loaded_uri_wl, &Sampling::default(), 128, None);
    assert_eq!(
        sha_file, sha_uri,
        "file-backed and data-URI vision workloads must share identical request_sha256"
    );

    // Traversal, absolute path, scheme, UNC, and symlink escapes must all fail!
    #[cfg(unix)]
    let extra_cases: Vec<String> = {
        let escape_link = wl_dir.join("escape-link.png");
        std::os::unix::fs::symlink(&outside_path, &escape_link).unwrap();
        vec!["escape-link.png".into()]
    };
    #[cfg(not(unix))]
    let extra_cases: Vec<String> = Vec::new();

    let bad_cases: Vec<String> = vec![
        "../outside/outside.png".into(),
        "assets/../../outside/outside.png".into(),
        "..\\outside\\outside.png".into(),
        outside_path.to_string_lossy().into_owned(),
        "https://example.com/ui.png".into(),
        "file:///etc/passwd".into(),
        "\\\\smb-host\\share\\ui.png".into(),
        "//smb-host/share/ui.png".into(),
    ];

    for bad in bad_cases.into_iter().chain(extra_cases) {
        let bad_wl_path = wl_dir.join("bad.jsonl");
        let line = json!({"id": "bad", "prompt": "check", "images": [bad]}).to_string();
        std::fs::write(&bad_wl_path, line).unwrap();
        assert!(
            workload::load(&bad_wl_path).is_err(),
            "workload::load must reject '{bad}'"
        );
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn cli_image_gates_baselines_rejects_conflicts_and_leaks_zero_base64_across_all_artifacts() {
    let dir = temp_dir("cli-no-leak");
    let png_bytes = decode_png_fixture_bytes(RED_4X4_PNG_URI);
    let png_att = ImageAttachment::from_bytes(&png_bytes).unwrap();
    // Distinctive substring inside the canonical base64 of `png_bytes`
    let b64_full = png_att.base64().to_string();
    let b64_probe = &b64_full[16..44];
    assert!(b64_probe.len() >= 20);

    // 1. Debug formatting of domain structs MUST NOT contain raw base64
    let wl_prompt = WorkloadPrompt::text("v1", "Inspect").with_image(png_att.clone());
    let bench_cfg = BenchConfig {
        prompt: "Inspect".into(),
        images: vec![png_att.clone()],
        ..BenchConfig::default()
    };
    let race_builder = Race::new([ProviderSpec::mock()]).image(png_att.clone());
    for dbg_str in [
        format!("{png_att:?}"),
        format!("{wl_prompt:?}"),
        format!("{bench_cfg:?}"),
        format!("{race_builder:?}"),
    ] {
        assert!(
            !dbg_str.contains(b64_probe),
            "Debug leaked base64: {dbg_str}"
        );
    }

    // 2. Write image to disk and run CLI generating ALL report formats + recorded history
    let img_path = dir.join("screen.png");
    std::fs::write(&img_path, &png_bytes).unwrap();
    let jpg_path = dir.join("other.jpg");
    std::fs::write(&jpg_path, sample_jpeg_bytes()).unwrap();

    let out_md = dir.join("race.md");
    let pr_md = dir.join("pr-comment.md");
    let xdg_data = dir.join("xdg");

    let run = Command::new(bin())
        .env("HOME", &dir)
        .env("USERPROFILE", &dir)
        .env("XDG_DATA_HOME", &xdg_data)
        .args([
            "mock",
            "mock",
            "--image",
            img_path.to_str().unwrap(),
            "-p",
            "Describe UI alignment",
            "--no-tui",
            "--warmup",
            "0",
            "-n",
            "2",
            "--winner",
            "--json",
            "--csv",
            "--html",
            "--card",
            "--junit",
            "--sarif",
            "--pr-comment",
            pr_md.to_str().unwrap(),
            "--record",
            "--out",
            out_md.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    assert!(!String::from_utf8_lossy(&run.stdout).contains(b64_probe));
    assert!(!String::from_utf8_lossy(&run.stderr).contains(b64_probe));

    let artifacts = [
        dir.join("race.md"),
        dir.join("race.json"),
        dir.join("race.csv"),
        dir.join("race.html"),
        dir.join("race.svg"),
        dir.join("race.xml"),
        dir.join("race.sarif"),
        pr_md,
        xdg_data.join("llmrace").join("history.jsonl"),
    ];
    for artifact in &artifacts {
        assert!(
            artifact.is_file(),
            "expected artifact {}",
            artifact.display()
        );
        let content = std::fs::read_to_string(artifact).unwrap();
        assert!(
            !content.contains(b64_probe),
            "artifact {} leaked base64 image payload!",
            artifact.display()
        );
    }

    // 3. Baseline CI gate: passing the SAME image via inline `data:` URI matches `race.json`
    //    request_sha256 and passes `--baseline`; passing a DIFFERENT image fails with mismatch!
    let baseline_json = dir.join("race.json");
    let gate_same = Command::new(bin())
        .args([
            "mock",
            "mock",
            "--image",
            &png_att.to_data_uri(),
            "-p",
            "Describe UI alignment",
            "--no-tui",
            "--warmup",
            "0",
            "-n",
            "2",
            "--baseline",
            baseline_json.to_str().unwrap(),
            "--max-regression",
            "5000",
            "--json",
            "--out",
            dir.join("gate-same.md").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        gate_same.status.success(),
        "data URI must match file-based baseline request_sha256: {}",
        String::from_utf8_lossy(&gate_same.stderr)
    );

    let gate_diff = Command::new(bin())
        .args([
            "mock",
            "mock",
            "--image",
            jpg_path.to_str().unwrap(),
            "-p",
            "Describe UI alignment",
            "--no-tui",
            "--warmup",
            "0",
            "-n",
            "2",
            "--baseline",
            baseline_json.to_str().unwrap(),
            "--json",
            "--out",
            dir.join("gate-diff.md").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(gate_diff.status.code(), Some(1));
    let diff_doc: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("gate-diff.json")).unwrap())
            .unwrap();
    assert_eq!(diff_doc["regression"]["request_mismatch"], json!(true));

    // 4. Reject incompatible CLI combinations and > MAX_IMAGES_PER_PROMPT
    for conflict_args in [
        vec![
            "mock",
            "--image",
            img_path.to_str().unwrap(),
            "--preset",
            "coding",
        ],
        vec![
            "mock",
            "--image",
            img_path.to_str().unwrap(),
            "--workload",
            "examples/workloads/short-answer.jsonl",
        ],
        vec![
            "mock",
            "--image",
            img_path.to_str().unwrap(),
            "--context-tokens",
            "1k",
        ],
        vec!["--image", img_path.to_str().unwrap(), "--doctor"],
        vec!["--image", img_path.to_str().unwrap(), "--mcp"],
    ] {
        let out = Command::new(bin()).args(&conflict_args).output().unwrap();
        assert!(
            !out.status.success(),
            "CLI must reject conflicting args: {conflict_args:?}"
        );
    }

    let mut nine_args = vec!["mock", "--no-tui", "-n", "1", "--warmup", "0"];
    for _ in 0..=MAX_IMAGES_PER_PROMPT {
        nine_args.push("--image");
        nine_args.push(img_path.to_str().unwrap());
    }
    assert!(!Command::new(bin())
        .args(&nine_args)
        .status()
        .unwrap()
        .success());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_stdio_accepts_data_uri_images_matches_cli_hash_and_blocks_host_paths() {
    let dir = temp_dir("mcp-stdio");
    let png_bytes = decode_png_fixture_bytes(BLUE_4X4_PNG_URI);
    let png_att = ImageAttachment::from_bytes(&png_bytes).unwrap();
    let b64_probe = &png_att.base64()[16..44];
    let data_uri = png_att.to_data_uri();
    let other_uri = ImageAttachment::from_bytes(&sample_jpeg_bytes())
        .unwrap()
        .to_data_uri();

    // Save a CLI baseline with this image
    let baseline_md = dir.join("base.md");
    let baseline_json = dir.join("base.json");
    let status = Command::new(bin())
        .args([
            "mock",
            "--image",
            &data_uri,
            "-p",
            "Check button color",
            "--no-tui",
            "--warmup",
            "0",
            "-n",
            "2",
            "--json",
            "--out",
            baseline_md.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    let base_doc: Value =
        serde_json::from_str(&std::fs::read_to_string(&baseline_json).unwrap()).unwrap();
    let expected_sha = base_doc["request_sha256"].as_str().unwrap();

    let host_file_sentinel = "/etc/llmrace-mcp-host-secret-file.png";
    let frames = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "llmrace_race",
                "arguments": {
                    "providers": ["mock"],
                    "prompt": "Check button color",
                    "images": [data_uri],
                    "runs": 2,
                    "warmup": 0,
                    "format": "json"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "llmrace_gate",
                "arguments": {
                    "providers": ["mock"],
                    "baseline": baseline_json.to_str().unwrap(),
                    "prompt": "Check button color",
                    "images": [png_att.to_data_uri()],
                    "runs": 2,
                    "warmup": 0,
                    "max_regression": 5000,
                    "format": "json"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "llmrace_gate",
                "arguments": {
                    "providers": ["mock"],
                    "baseline": baseline_json.to_str().unwrap(),
                    "prompt": "Check button color",
                    "images": [other_uri],
                    "runs": 2,
                    "warmup": 0,
                    "format": "json"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "llmrace_race",
                "arguments": {
                    "providers": ["mock"],
                    "images": [host_file_sentinel]
                }
            }
        }),
    ];

    let mut child = Command::new(bin())
        .arg("--mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        for f in &frames {
            writeln!(stdin, "{f}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(!stdout.contains(b64_probe), "MCP response leaked base64!");
    assert!(
        !stdout.contains(host_file_sentinel),
        "MCP error echoed rejected host path!"
    );

    let resps: Vec<Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(resps.len(), 6);

    // id=2: tools/list includes images schema with maxItems = 8 on race & gate
    for tool_name in ["llmrace_race", "llmrace_gate"] {
        let tool = resps[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == tool_name)
            .unwrap();
        assert_eq!(
            tool["inputSchema"]["properties"]["images"]["maxItems"],
            json!(8)
        );
    }

    // id=3: llmrace_race matches CLI request_sha256
    assert_eq!(resps[2]["result"]["isError"], json!(false));
    assert_eq!(
        resps[2]["result"]["structuredContent"]["request_sha256"].as_str(),
        Some(expected_sha)
    );

    // id=4: llmrace_gate with matching image passes
    assert_eq!(resps[3]["result"]["isError"], json!(false));
    assert_eq!(
        resps[3]["result"]["structuredContent"]["gate"]["ok"],
        json!(true)
    );

    // id=5: llmrace_gate with different image fails with request_mismatch
    assert_eq!(resps[4]["result"]["isError"], json!(true));
    assert_eq!(
        resps[4]["result"]["structuredContent"]["gate"]["verdict"]["request_mismatch"],
        json!(true)
    );

    // id=6: host file path rejected with isError: true
    assert_eq!(resps[5]["result"]["isError"], json!(true));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn python_sdk_validates_images_sequence_type_and_executes_vision_race() {
    // Locate a working Python 3 interpreter (avoiding Windows Store exit-9009 stub).
    let Some(python_cmd) = ["python3", "python"].into_iter().find(|cmd| {
        Command::new(cmd)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }) else {
        return;
    };
    let dir = temp_dir("python-sdk");
    let png_bytes = decode_png_fixture_bytes(RED_4X4_PNG_URI);
    let png_att = ImageAttachment::from_bytes(&png_bytes).unwrap();
    let img_path = dir.join("ui.png");
    std::fs::write(&img_path, &png_bytes).unwrap();
    let py_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("python");

    let script = r#"
import os, pathlib, sys
sys.path.insert(0, os.environ["LLMRACE_PY_ROOT"])
import llmrace

img_path = pathlib.Path(os.environ["LLMRACE_TEST_IMG"])
data_uri = os.environ["LLMRACE_TEST_URI"]

for bad in ("single.png", b"bytes", img_path):
    try:
        llmrace.race(["mock"], images=bad, runs=1, warmup=0)
        raise SystemExit(f"expected TypeError for {bad!r}")
    except TypeError:
        pass

r1 = llmrace.race(["mock"], prompt="Check UI", images=[img_path], runs=1, warmup=0)
r2 = llmrace.race(["mock"], prompt="Check UI", images=[data_uri], runs=1, warmup=0)
g1 = llmrace.gate(["mock"], prompt="Check UI", images=[data_uri], runs=1, warmup=0, reproducible=False, slo={"max_error_rate": 0.05})
assert r1.ok and r2.ok and g1.ok
assert r1.request_sha256 == r2.request_sha256 == g1.request_sha256
"#;

    let out = Command::new(python_cmd)
        .arg("-c")
        .arg(script)
        .env("LLMRACE_BIN", bin())
        .env("LLMRACE_PY_ROOT", &py_root)
        .env("LLMRACE_TEST_IMG", &img_path)
        .env("LLMRACE_TEST_URI", png_att.to_data_uri())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "python SDK vision test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    let _ = std::fs::remove_dir_all(&dir);
}
