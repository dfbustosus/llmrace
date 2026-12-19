//! Embedded zero-dependency Local Web Studio (`llmrace --ui`).
//!
//! Runs a strictly loopback-only (`127.0.0.1`) HTTP/1.1 + SSE server directly
//! over `tokio::net::TcpListener`, with zero extra Cargo crates, zero unsafe
//! code, strict Host/Origin/Sec-Fetch-Site/CSRF-token isolation, and live
//! real-time streaming over `llmrace::race::Race::spawn()`.

mod api;
mod http;
mod runner;

use anyhow::{Context, Result};
use api::StudioContext;
use runner::RaceRunner;
use std::io::Write as _;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Semaphore};

/// Maximum simultaneous HTTP connections accepted by the Studio server.
const MAX_CONCURRENT_CONNECTIONS: usize = 32;
/// Maximum simultaneous open SSE streams.
const MAX_CONCURRENT_SSE: usize = 4;

/// Per-boot session token with redacted `Debug` output.
#[derive(Clone)]
pub(crate) struct SessionToken(String);

impl SessionToken {
    pub(crate) fn generate() -> Result<Self> {
        generate_random_hex::<32>().map(Self)
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionToken([REDACTED])")
    }
}

/// Generates `N` bytes from the OS CSPRNG (`getrandom` via `rsa::Generate`),
/// encoded as lowercase hex without opening file descriptors or spawning threads.
pub(crate) fn generate_random_hex<const N: usize>() -> Result<String> {
    let bytes = <[u8; N] as rsa::Generate>::try_generate()
        .map_err(|e| anyhow::anyhow!("OS CSPRNG failure: {e}"))?;
    let mut hex = String::with_capacity(N * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

/// Bound Studio HTTP/SSE server ready to serve loopback requests.
pub(crate) struct UiServer {
    listener: TcpListener,
    local_addr: SocketAddr,
    ctx: Arc<StudioContext>,
    shutdown_tx: watch::Sender<bool>,
}

impl UiServer {
    /// Binds strictly on `127.0.0.1:<port>` after validating storage and loading config.
    pub(crate) async fn bind(
        port: u16,
        storage: &str,
        cli_price_overrides: llmrace::cost::PriceBook,
    ) -> Result<Self> {
        crate::run::reports::validate_storage_backend(storage)?;
        let token = SessionToken::generate()?;
        let (config, config_warning) = match llmrace::config::Config::discover() {
            Ok(cfg) => (Some(cfg), None),
            Err(e) => {
                // Keep detailed TOML error lines strictly on stderr so malformed
                // config lines near static headers are never echoed over HTTP.
                eprintln!(
                    "  warning: ignoring invalid llmrace.toml ({})",
                    llmrace::util::sanitize_control_chars(&e.to_string())
                );
                (
                    None,
                    Some("failed to parse llmrace.toml (see terminal stderr for details)".into()),
                )
            }
        };
        let mut price_book = config
            .as_ref()
            .and_then(|cfg| cfg.price_book().ok())
            .unwrap_or_default();
        price_book.merge(&cli_price_overrides);

        let listener = TcpListener::bind(("127.0.0.1", port))
            .await
            .with_context(|| format!("binding llmrace Studio on 127.0.0.1:{port}"))?;
        let local_addr = listener
            .local_addr()
            .with_context(|| "reading bound Studio socket address")?;

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let ctx = Arc::new(StudioContext {
            token,
            storage: storage.to_string(),
            config,
            config_warning,
            price_book,
            runner: RaceRunner::new(),
            sse_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_SSE)),
            shutdown_rx,
        });

        Ok(Self {
            listener,
            local_addr,
            ctx,
            shutdown_tx,
        })
    }

    pub(crate) fn port(&self) -> u16 {
        self.local_addr.port()
    }

    pub(crate) fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port())
    }

    #[cfg(test)]
    pub(crate) fn token(&self) -> &str {
        self.ctx.token.as_str()
    }

    #[cfg(test)]
    pub(crate) fn shutdown_handle(&self) -> watch::Sender<bool> {
        self.shutdown_tx.clone()
    }

    /// Runs the accept loop until shutdown is signaled.
    pub(crate) async fn run(self) -> Result<()> {
        let port = self.port();
        let conn_slots = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
        let mut shutdown_rx = self.ctx.shutdown_rx.clone();

        loop {
            let accept_res = tokio::select! {
                biased;
                _ = wait_shutdown(&mut shutdown_rx) => break,
                res = self.listener.accept() => res,
            };

            let (stream, _peer) = match accept_res {
                Ok(pair) => pair,
                Err(err) => {
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::ConnectionAborted
                            | std::io::ErrorKind::BrokenPipe
                    ) {
                        continue;
                    }
                    // Back off briefly on transient OS errors (e.g. EMFILE) to prevent spin.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            };

            let Ok(permit) = Arc::clone(&conn_slots).try_acquire_owned() else {
                // Shed excess connections immediately without spawning tasks.
                drop(stream);
                continue;
            };

            let ctx = Arc::clone(&self.ctx);
            tokio::spawn(async move {
                let _permit = permit;
                handle_connection(stream, port, ctx).await;
            });
        }

        // Ensure all active races and SSE loops see shutdown.
        let _ = self.shutdown_tx.send(true);
        Ok(())
    }
}

async fn handle_connection(mut stream: TcpStream, actual_port: u16, ctx: Arc<StudioContext>) {
    let _ = stream.set_nodelay(true);
    let req = match http::read_request(&mut stream).await {
        Ok(Some(req)) => req,
        Ok(None) => return,
        Err(err) => {
            let resp = http::HttpResponse::error(err.status, err.message);
            let _ = http::write_response(&mut stream, &resp).await;
            return;
        }
    };

    if let Err(resp) = http::validate_security(&req, actual_port, ctx.token.as_str()) {
        let _ = http::write_response(&mut stream, &resp).await;
        return;
    }

    let _ = api::dispatch(req, &ctx, &mut stream).await;
}

/// Entry point for `llmrace --ui [--ui-port PORT] [--no-open]`.
pub(crate) async fn serve(
    port: u16,
    open_browser: bool,
    storage: &str,
    cli_price_overrides: llmrace::cost::PriceBook,
) -> Result<()> {
    let server = UiServer::bind(port, storage, cli_price_overrides).await?;
    let url = server.url();
    let bound_port = server.port();

    println!("\u{1f3c1} llmrace Studio listening at {url}");
    let _ = std::io::stdout().flush();
    eprintln!(
        "  Loopback-only (127.0.0.1). Local processes on this host share access to configured API keys."
    );
    eprintln!("  Press Ctrl+C to stop.");

    if open_browser {
        try_open_browser(bound_port);
    }

    let shutdown_tx = server.shutdown_tx.clone();
    tokio::spawn(async move {
        wait_for_os_signal().await;
        let _ = shutdown_tx.send(true);
    });

    server.run().await
}

/// Waits until shutdown becomes `true` or the sender is dropped (never busy-spins).
pub(crate) async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    if *rx.borrow() {
        return;
    }
    while rx.changed().await.is_ok() {
        if *rx.borrow() {
            return;
        }
    }
}

async fn wait_for_os_signal() {
    #[cfg(unix)]
    {
        let mut sigterm =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    let _ = s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Opens `http://127.0.0.1:<port>` using safe OS-native commands (zero shell parsing).
fn try_open_browser(port: u16) {
    let url = format!("http://127.0.0.1:{port}");
    use std::process::{Command, Stdio};

    #[cfg(target_os = "macos")]
    {
        let res = Command::new("open")
            .arg(&url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(e) = res {
            eprintln!("  note: could not auto-open browser ({e}); open {url} manually");
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let has_gui = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
            || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        if !has_gui {
            return;
        }
        let res = Command::new("xdg-open")
            .arg(&url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(e) = res {
            eprintln!("  note: could not auto-open browser ({e}); open {url} manually");
        }
    }

    #[cfg(windows)]
    {
        let Some(root) = std::env::var_os("SystemRoot").filter(|v| !v.is_empty()) else {
            return;
        };
        let rundll = std::path::PathBuf::from(root)
            .join("System32")
            .join("rundll32.exe");
        if !rundll.is_file() {
            return;
        }
        let res = Command::new(rundll)
            .args(["url.dll,FileProtocolHandler", &url])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Err(e) = res {
            eprintln!("  note: could not auto-open browser ({e}); open {url} manually");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn raw_http(port: u16, raw_req: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect to studio");
        stream
            .write_all(raw_req.as_bytes())
            .await
            .expect("write raw req");
        let mut out = Vec::new();
        stream.read_to_end(&mut out).await.expect("read response");
        String::from_utf8_lossy(&out).into_owned()
    }

    fn split_http(raw: &str) -> (&str, &str) {
        raw.split_once("\r\n\r\n").unwrap_or((raw, ""))
    }

    #[test]
    fn session_token_redacts_debug_and_has_expected_entropy_length() {
        let tok = SessionToken::generate().expect("generate token");
        assert_eq!(tok.as_str().len(), 64);
        assert!(tok.as_str().bytes().all(|b| b.is_ascii_hexdigit()));
        let dbg = format!("{tok:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains(tok.as_str()));
    }

    #[tokio::test]
    async fn bind_fails_fast_on_invalid_storage() {
        let err = UiServer::bind(0, "postgres", llmrace::cost::PriceBook::new())
            .await
            .err()
            .expect("invalid storage must fail");
        assert!(err.to_string().contains("unknown storage backend"), "{err}");
    }

    #[tokio::test]
    async fn studio_security_headers_auth_race_sse_and_svg_export_end_to_end() {
        let server = UiServer::bind(0, "jsonl", llmrace::cost::PriceBook::new())
            .await
            .expect("bind studio");
        let port = server.port();
        let token = server.token().to_string();
        let shutdown = server.shutdown_handle();

        let task = tokio::spawn(async move {
            let _ = server.run().await;
        });

        // 1. GET / returns HTML with strict self-only CSP and session token meta tag,
        // and GET /app.js + /app.css serve the bundled React + Tailwind Studio assets.
        let index_raw = raw_http(
            port,
            &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        )
        .await;
        let (head, body) = split_http(&index_raw);
        assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
        assert!(head.contains("X-Content-Type-Options: nosniff"), "{head}");
        assert!(head.contains("X-Frame-Options: DENY"), "{head}");
        assert!(
            head.contains(
                "Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'"
            ),
            "{head}"
        );
        assert!(head.contains("Connection: close"), "{head}");
        assert!(
            body.contains(&format!("<meta name=\"llmrace-token\" content=\"{token}\"")),
            "index must inject session token meta"
        );
        let js_raw = raw_http(
            port,
            &format!("GET /app.js HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        )
        .await;
        assert!(js_raw.starts_with("HTTP/1.1 200 OK"), "{js_raw}");
        assert!(js_raw.contains("text/javascript"), "{js_raw}");
        let css_raw = raw_http(
            port,
            &format!("GET /app.css HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        )
        .await;
        assert!(css_raw.starts_with("HTTP/1.1 200 OK"), "{css_raw}");
        assert!(css_raw.contains("text/css"), "{css_raw}");
        let fav_svg_raw = raw_http(
            port,
            &format!("GET /favicon.svg HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        )
        .await;
        assert!(fav_svg_raw.starts_with("HTTP/1.1 200 OK"), "{fav_svg_raw}");
        assert!(fav_svg_raw.contains("image/svg+xml"), "{fav_svg_raw}");
        assert!(
            fav_svg_raw.contains("Content-Security-Policy: default-src 'none'; sandbox"),
            "{fav_svg_raw}"
        );
        let fav_ico_raw = raw_http(
            port,
            &format!("GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        )
        .await;
        assert!(
            fav_ico_raw.starts_with("HTTP/1.1 204 No Content"),
            "{fav_ico_raw}"
        );
        assert!(
            !fav_ico_raw.contains("Content-Length:") && !fav_ico_raw.contains("Content-Type:"),
            "204 No Content must omit Content-Length and Content-Type per RFC 9110: {fav_ico_raw}"
        );

        // 2. Security rejections: missing token, wrong Host, wrong Origin, wrong Sec-Fetch-Site, wrong Content-Type.
        let no_tok = raw_http(
            port,
            &format!("GET /api/meta HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"),
        )
        .await;
        assert!(no_tok.starts_with("HTTP/1.1 401 "), "{no_tok}");

        let bad_host = raw_http(
            port,
            &format!(
                "GET /api/meta HTTP/1.1\r\nHost: evil.example:{port}\r\nX-Llmrace-Token: {token}\r\n\r\n"
            ),
        )
        .await;
        assert!(bad_host.starts_with("HTTP/1.1 403 "), "{bad_host}");

        let bad_origin = raw_http(
            port,
            &format!(
                "GET /api/meta HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\nX-Llmrace-Token: {token}\r\n\r\n"
            ),
        )
        .await;
        assert!(bad_origin.starts_with("HTTP/1.1 403 "), "{bad_origin}");

        let bad_site = raw_http(
            port,
            &format!(
                "GET /api/meta HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSec-Fetch-Site: cross-site\r\nX-Llmrace-Token: {token}\r\n\r\n"
            ),
        )
        .await;
        assert!(bad_site.starts_with("HTTP/1.1 403 "), "{bad_site}");

        let bad_ct = raw_http(
            port,
            &format!(
                "POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\n{{}}"
            ),
        )
        .await;
        assert!(bad_ct.starts_with("HTTP/1.1 415 "), "{bad_ct}");

        // 3. Authenticated GET /api/meta lists built-in providers and presets.
        let meta_raw = raw_http(
            port,
            &format!(
                "GET /api/meta HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\n\r\n"
            ),
        )
        .await;
        let (meta_head, meta_body) = split_http(&meta_raw);
        assert!(meta_head.starts_with("HTTP/1.1 200 OK"), "{meta_head}");
        let meta_json: serde_json::Value =
            serde_json::from_str(meta_body).expect("valid meta json");
        assert!(meta_json["presets"]
            .as_array()
            .is_some_and(|a| a.len() >= 5));
        assert!(meta_json["providers"]
            .as_array()
            .is_some_and(|a| !a.is_empty()));

        // 4. Reject duplicate (provider, model) lanes and excessive call budgets.
        let dup_body = r#"{"providers":[{"provider":"mock","model":"a"},{"provider":"mock","model":"a"}],"runs":2,"warmup":0}"#;
        let dup_raw = raw_http(
            port,
            &format!(
                "POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{dup_body}",
                dup_body.len()
            ),
        )
        .await;
        assert!(dup_raw.starts_with("HTTP/1.1 400 "), "{dup_raw}");

        let budget_body = r#"{"providers":[{"provider":"mock","model":"a"}],"runs":50,"warmup":10,"concurrency":16}"#;
        let budget_raw = raw_http(
            port,
            &format!(
                "POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{budget_body}",
                budget_body.len()
            ),
        )
        .await;
        assert!(budget_raw.starts_with("HTTP/1.1 400 "), "{budget_raw}");

        // 5. Launch a real mock preset race, stream SSE to completion, and export SVG card.
        let race_body = r#"{"providers":[{"provider":"mock","model":"mock-fast"},{"provider":"mock","model":"mock-steady"}],"preset":"coding","runs":2,"warmup":0}"#;
        let start_raw = raw_http(
            port,
            &format!(
                "POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{race_body}",
                race_body.len()
            ),
        )
        .await;
        let (start_head, start_body) = split_http(&start_raw);
        assert!(
            start_head.starts_with("HTTP/1.1 202 "),
            "{start_head}\n{start_body}"
        );
        let start_json: serde_json::Value =
            serde_json::from_str(start_body).expect("valid start json");
        let race_id = start_json["id"].as_str().expect("race id").to_string();

        // Stream SSE (works cleanly whether mock already finished or is still running).
        let sse_raw = raw_http(
            port,
            &format!(
                "GET /api/races/{race_id}/stream HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\n\r\n"
            ),
        )
        .await;
        let (sse_head, sse_body) = split_http(&sse_raw);
        assert!(sse_head.starts_with("HTTP/1.1 200 OK"), "{sse_head}");
        assert!(sse_head.contains("text/event-stream"), "{sse_head}");
        assert!(sse_body.contains("event: complete\n"), "{sse_body}");
        assert!(sse_body.contains("\"request_sha256\""), "{sse_body}");
        assert!(sse_body.contains("\"verdict\""), "{sse_body}");

        // Cancel endpoint responds cleanly on already-completed race id.
        let cancel_raw = raw_http(
            port,
            &format!(
                "POST /api/races/{race_id}/cancel HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
            ),
        )
        .await;
        assert!(cancel_raw.starts_with("HTTP/1.1 200 OK"), "{cancel_raw}");

        // GET /api/races/:id fetches completed snapshot.
        let get_raw = raw_http(
            port,
            &format!(
                "GET /api/races/{race_id} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\n\r\n"
            ),
        )
        .await;
        let (get_head, get_body) = split_http(&get_raw);
        assert!(get_head.starts_with("HTTP/1.1 200 OK"), "{get_head}");
        let snap_json: serde_json::Value = serde_json::from_str(get_body).expect("valid snap");
        assert_eq!(
            snap_json["report"]["providers"].as_array().map(Vec::len),
            Some(2)
        );
        assert_eq!(snap_json["previews"].as_array().map(Vec::len), Some(2));

        // POST /api/export/card renders sandboxed SVG attachment with custom weights and tag.
        let card_body = format!(
            r#"{{"race_id":"{race_id}","weights":{{"ttfb":20,"tps":40,"p95":20,"task":20}},"tag":"Apple M4 Max · 64GB","monthly_requests":1000000}}"#
        );
        let card_raw = raw_http(
            port,
            &format!(
                "POST /api/export/card HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{card_body}",
                card_body.len()
            ),
        )
        .await;
        let (card_head, card_svg) = split_http(&card_raw);
        assert!(card_head.starts_with("HTTP/1.1 200 OK"), "{card_head}");
        assert!(card_head.contains("image/svg+xml"), "{card_head}");
        assert!(
            card_head.contains("Content-Disposition: attachment"),
            "{card_head}"
        );
        assert!(card_head.contains("sandbox"), "{card_head}");
        assert!(card_svg.contains("<svg"), "{card_svg}");
        assert!(card_svg.contains("Apple M4 Max"), "{card_svg}");

        // Overlong tag and zero monthly_requests are rejected cleanly with 400.
        let bad_tag = "x".repeat(llmrace::report::MAX_TAG_CHARS + 1);
        let bad_card_body = format!(r#"{{"race_id":"{race_id}","tag":"{bad_tag}"}}"#);
        let bad_card_raw = raw_http(
            port,
            &format!(
                "POST /api/export/card HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{bad_card_body}",
                bad_card_body.len()
            ),
        )
        .await;
        assert!(bad_card_raw.starts_with("HTTP/1.1 400 "), "{bad_card_raw}");

        let zero_vol_body = format!(r#"{{"race_id":"{race_id}","monthly_requests":0}}"#);
        let zero_vol_raw = raw_http(
            port,
            &format!(
                "POST /api/export/card HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{zero_vol_body}",
                zero_vol_body.len()
            ),
        )
        .await;
        assert!(zero_vol_raw.starts_with("HTTP/1.1 400 "), "{zero_vol_raw}");

        // GET /api/history returns 200 JSON.
        let hist_raw = raw_http(
            port,
            &format!(
                "GET /api/history HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\n\r\n"
            ),
        )
        .await;
        let (hist_head, _) = split_http(&hist_raw);
        assert!(hist_head.starts_with("HTTP/1.1 200 OK"), "{hist_head}");

        // 6. Active in-flight race cancellation aborts promptly, emits `event: cancelled`,
        // and immediately frees the single active-race slot.
        let slow_body = r#"{"providers":[{"provider":"mock","model":"slow-a"},{"provider":"mock","model":"slow-b"}],"runs":12,"warmup":0}"#;
        let slow_start = raw_http(
            port,
            &format!(
                "POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{slow_body}",
                slow_body.len()
            ),
        )
        .await;
        let (slow_head, slow_json_raw) = split_http(&slow_start);
        assert!(slow_head.starts_with("HTTP/1.1 202 "), "{slow_head}");
        let slow_id = serde_json::from_str::<serde_json::Value>(slow_json_raw).expect("slow json")
            ["id"]
            .as_str()
            .expect("slow id")
            .to_string();

        let stream_port = port;
        let stream_tok = token.clone();
        let stream_id = slow_id.clone();
        let sse_task = tokio::spawn(async move {
            raw_http(
                stream_port,
                &format!(
                    "GET /api/races/{stream_id}/stream HTTP/1.1\r\nHost: 127.0.0.1:{stream_port}\r\nX-Llmrace-Token: {stream_tok}\r\n\r\n"
                ),
            )
            .await
        });

        // Cancel while the 12-round mock race is actively streaming (~3.5s full runtime).
        tokio::time::sleep(Duration::from_millis(80)).await;
        let active_cancel = raw_http(
            port,
            &format!(
                "POST /api/races/{slow_id}/cancel HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
            ),
        )
        .await;
        let (ac_head, ac_body) = split_http(&active_cancel);
        assert!(ac_head.starts_with("HTTP/1.1 200 OK"), "{ac_head}");
        assert!(ac_body.contains("\"cancelled\":true"), "{ac_body}");

        let cancelled_sse = tokio::time::timeout(Duration::from_secs(2), sse_task)
            .await
            .expect("cancelled SSE must close promptly without waiting full 12 rounds")
            .expect("sse task join");
        assert!(
            cancelled_sse.contains("event: cancelled\n"),
            "{cancelled_sse}"
        );

        // Active slot must be immediately reusable (not wedged at 409).
        let follow_body =
            r#"{"providers":[{"provider":"mock","model":"after-cancel"}],"runs":1,"warmup":0}"#;
        let follow_raw = raw_http(
            port,
            &format!(
                "POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Llmrace-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{follow_body}",
                follow_body.len()
            ),
        )
        .await;
        assert!(follow_raw.starts_with("HTTP/1.1 202 "), "{follow_raw}");

        let _ = shutdown.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(3), task).await;
    }

    #[tokio::test]
    async fn wait_shutdown_exits_cleanly_when_already_true_or_sender_dropped() {
        let (tx1, mut rx1) = watch::channel(true);
        tokio::time::timeout(Duration::from_millis(200), wait_shutdown(&mut rx1))
            .await
            .expect("pre-set true must return immediately");
        drop(tx1);

        let (tx2, mut rx2) = watch::channel(false);
        drop(tx2);
        tokio::time::timeout(Duration::from_millis(200), wait_shutdown(&mut rx2))
            .await
            .expect("dropped sender must return immediately without spinning");
    }
}
