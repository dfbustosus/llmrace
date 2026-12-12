#![cfg(feature = "cli")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn raw_http(port: u16, req: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to llmrace --ui");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("set read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .expect("set write timeout");
    stream.write_all(req.as_bytes()).expect("write request");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).expect("read response");
    String::from_utf8_lossy(&buf).into_owned()
}

fn extract_token(html: &str) -> String {
    let marker = "<meta name=\"llmrace-token\" content=\"";
    let start = html
        .find(marker)
        .expect("studio HTML must include llmrace-token meta")
        + marker.len();
    let rest = &html[start..];
    let end = rest.find('"').expect("closing quote on token meta");
    rest[..end].to_string()
}

#[test]
fn ui_cli_flag_contracts_reject_misuse() {
    // --ui-port without --ui fails clap validation.
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args(["--ui-port", "9000"])
        .output()
        .expect("run llmrace --ui-port");
    assert!(!out.status.success(), "--ui-port must require --ui");

    // --no-open without --ui fails clap validation.
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .arg("--no-open")
        .output()
        .expect("run llmrace --no-open");
    assert!(!out.status.success(), "--no-open must require --ui");

    // --ui conflicts with --mcp.
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args(["--ui", "--mcp", "--no-open"])
        .output()
        .expect("run llmrace --ui --mcp");
    assert!(!out.status.success(), "--ui must conflict with --mcp");

    // --ui fails fast on unknown --storage backend.
    let out = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args(["--ui", "--ui-port", "0", "--no-open", "--storage", "bogus"])
        .output()
        .expect("run llmrace --ui --storage bogus");
    assert!(!out.status.success(), "unknown --storage must fail fast");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unknown storage backend"),
        "expected storage error, got: {stderr}"
    );
}

#[test]
fn ui_binary_boots_on_ephemeral_port_and_runs_mock_preset_race() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_llmrace"))
        .args(["--ui", "--ui-port", "0", "--no-open"])
        .env_remove("OPENAI_API_KEY")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn llmrace --ui");

    let stdout = child.stdout.take().expect("capture stdout");
    let _guard = KillOnDrop(child);

    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("read startup URL line");
    let prefix = "http://127.0.0.1:";
    let pos = line
        .find(prefix)
        .unwrap_or_else(|| panic!("expected listening URL in startup line, got: {line:?}"));
    let port_str: String = line[pos + prefix.len()..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let port: u16 = port_str
        .parse()
        .unwrap_or_else(|e| panic!("invalid port in {line:?}: {e}"));
    assert!(port > 0, "OS-assigned port must be non-zero");

    // 1. Fetch index HTML and extract per-boot session token.
    let index = raw_http(
        port,
        &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
    );
    let (head, body) = index.split_once("\r\n\r\n").expect("HTTP response split");
    assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
    assert!(body.contains("llmrace Studio"), "missing Studio title");
    let token = extract_token(body);
    assert_eq!(token.len(), 64, "session token must be 256-bit hex");

    // 2. Unauthenticated API request fails closed with 401.
    let unauth = raw_http(
        port,
        &format!("GET /api/meta HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
    );
    assert!(unauth.starts_with("HTTP/1.1 401 "), "{unauth}");

    // 3. Start a 2-lane offline mock preset race and stream SSE to completion.
    let payload = r#"{"providers":[{"provider":"mock","model":"mock-a"},{"provider":"mock","model":"mock-b"}],"preset":"coding","runs":2,"warmup":0}"#;
    let start = raw_http(
        port,
        &format!(
            "POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        ),
    );
    let (start_head, start_body) = start.split_once("\r\n\r\n").expect("start split");
    assert!(
        start_head.starts_with("HTTP/1.1 202 "),
        "{start_head}\n{start_body}"
    );
    let start_json: serde_json::Value = serde_json::from_str(start_body).expect("start json");
    let race_id = start_json["id"].as_str().expect("race id");

    let sse = raw_http(
        port,
        &format!(
            "GET /api/races/{race_id}/stream HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\n\r\n"
        ),
    );
    let (sse_head, sse_body) = sse.split_once("\r\n\r\n").expect("sse split");
    assert!(sse_head.starts_with("HTTP/1.1 200 OK"), "{sse_head}");
    assert!(sse_body.contains("event: complete\n"), "{sse_body}");
}

#[test]
fn studio_frontend_enforces_csp_and_injection_hardening_invariants() {
    let index_html = include_str!("../src/ui/assets/index.html");
    let app_js = include_str!("../src/ui/assets/app.js");
    assert!(
        !index_html.contains("style=\""),
        "index.html must not contain inline style= attributes blocked by strict CSP"
    );
    assert!(
        index_html.contains("src=\"/app.js\"")
            && index_html.contains("href=\"/app.css\"")
            && index_html.contains("href=\"/favicon.svg\""),
        "index.html must load bundled static Studio assets from self"
    );
    assert!(
        !app_js.contains("dangerouslySetInnerHTML:") && !app_js.contains("{__html:"),
        "bundled Studio app must never pass dangerouslySetInnerHTML props"
    );
    assert!(
        app_js.contains("llmrace-token") && app_js.contains("X-Llmrace-Token"),
        "bundled Studio app must extract/scrub the meta session token and send X-Llmrace-Token"
    );

    // When running inside a full repo checkout (web/src is excluded from crates.io tarballs),
    // verify our TypeScript/TSX sources never reference unsafe HTML injection sinks.
    let web_src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("web/src");
    if web_src.is_dir() {
        let mut stack = vec![web_src];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("read web/src dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else if matches!(
                    path.extension().and_then(|e| e.to_str()),
                    Some("ts" | "tsx")
                ) {
                    let src = std::fs::read_to_string(&path).expect("read web source");
                    for sink in [
                        "dangerouslySetInnerHTML",
                        ".innerHTML",
                        ".outerHTML",
                        "document.write(",
                        "eval(",
                    ] {
                        assert!(
                            !src.contains(sink),
                            "{} must not contain unsafe sink `{sink}`",
                            path.display()
                        );
                    }
                }
            }
        }
    }
}
