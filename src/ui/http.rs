//! Strictly-bounded HTTP/1.1 + Server-Sent Events transport for `llmrace --ui`.
//!
//! Pure transport layer with zero `llmrace` domain dependencies:
//! - Enforces `Connection: close` on every response (no keep-alive smuggling or
//!   idle connection-slot exhaustion).
//! - Applies one total read deadline across headers + body (`READ_TIMEOUT`),
//!   bounded header block (`MAX_HEADER_BYTES`), bounded header count
//!   (`MAX_HEADERS`), and bounded request body (`MAX_BODY_BYTES`).
//! - Validates `Host`, `Origin`, `Sec-Fetch-Site`, `Content-Type`, and
//!   constant-time `X-Llmrace-Token` authentication before dispatching API calls.

use std::borrow::Cow;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Maximum HTTP request line length in bytes.
pub(crate) const MAX_REQUEST_LINE_BYTES: usize = 2048;
/// Maximum HTTP header block size (including request line and `\r\n\r\n`).
pub(crate) const MAX_HEADER_BYTES: usize = 16 * 1024;
/// Maximum HTTP header count per request.
pub(crate) const MAX_HEADERS: usize = 64;
/// Maximum HTTP request body size in bytes (64 KiB).
pub(crate) const MAX_BODY_BYTES: usize = 64 * 1024;
/// Single end-to-end deadline for reading request headers and body.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Write timeout for standard HTTP responses.
pub(crate) const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Write timeout for a single SSE event or heartbeat frame.
pub(crate) const SSE_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Keep-alive heartbeat interval for SSE streams.
pub(crate) const SSE_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);

/// Parsed HTTP/1.1 request validated against framing and size bounds.
#[derive(Debug, Clone)]
pub(crate) struct HttpRequest {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl HttpRequest {
    /// Looks up the first header matching ASCII case-insensitively.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Outgoing HTTP/1.1 response.
#[derive(Debug, Clone)]
pub(crate) struct HttpResponse {
    pub(crate) status: u16,
    pub(crate) reason: &'static str,
    pub(crate) content_type: &'static str,
    pub(crate) extra_headers: Vec<(String, String)>,
    pub(crate) body: Cow<'static, [u8]>,
}

impl HttpResponse {
    pub(crate) fn json(status: u16, body: &serde_json::Value) -> Self {
        let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
        Self {
            status,
            reason: status_reason(status),
            content_type: "application/json; charset=utf-8",
            extra_headers: Vec::new(),
            body: Cow::Owned(bytes),
        }
    }

    pub(crate) fn json_raw(status: u16, body: String) -> Self {
        Self {
            status,
            reason: status_reason(status),
            content_type: "application/json; charset=utf-8",
            extra_headers: Vec::new(),
            body: Cow::Owned(body.into_bytes()),
        }
    }

    pub(crate) fn error(status: u16, message: impl Into<String>) -> Self {
        Self::json(status, &serde_json::json!({ "error": message.into() }))
    }

    pub(crate) fn html(body: String) -> Self {
        Self {
            status: 200,
            reason: "OK",
            content_type: "text/html; charset=utf-8",
            extra_headers: vec![(
                "Content-Security-Policy".into(),
                "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; connect-src 'self'; font-src 'none'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'".into(),
            )],
            body: Cow::Owned(body.into_bytes()),
        }
    }

    pub(crate) fn static_asset(content_type: &'static str, body: &'static str) -> Self {
        Self {
            status: 200,
            reason: "OK",
            content_type,
            extra_headers: Vec::new(),
            body: Cow::Borrowed(body.as_bytes()),
        }
    }

    pub(crate) fn static_svg_icon(body: &'static str) -> Self {
        Self {
            status: 200,
            reason: "OK",
            content_type: "image/svg+xml; charset=utf-8",
            extra_headers: vec![(
                "Content-Security-Policy".into(),
                "default-src 'none'; sandbox".into(),
            )],
            body: Cow::Borrowed(body.as_bytes()),
        }
    }

    pub(crate) fn no_content() -> Self {
        Self {
            status: 204,
            reason: "No Content",
            content_type: "",
            extra_headers: Vec::new(),
            body: Cow::Borrowed(&[]),
        }
    }

    pub(crate) fn svg_attachment(svg: String, filename: &str) -> Self {
        let safe_name: String = filename
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .collect();
        let name = if safe_name.is_empty() {
            "llmrace-card.svg"
        } else {
            &safe_name
        };
        Self {
            status: 200,
            reason: "OK",
            content_type: "image/svg+xml; charset=utf-8",
            extra_headers: vec![
                (
                    "Content-Disposition".into(),
                    format!("attachment; filename=\"{name}\""),
                ),
                (
                    "Content-Security-Policy".into(),
                    "default-src 'none'; style-src 'unsafe-inline'; sandbox".into(),
                ),
            ],
            body: Cow::Owned(svg.into_bytes()),
        }
    }
}

pub(crate) fn status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        417 => "Expectation Failed",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

/// Failure category returned while reading or validating an HTTP request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParseError {
    pub(crate) status: u16,
    pub(crate) message: String,
}

impl ParseError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

/// Reads and strictly validates one HTTP/1.1 request under a single deadline.
pub(crate) async fn read_request<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<Option<HttpRequest>, ParseError> {
    tokio::time::timeout(READ_TIMEOUT, read_request_inner(reader))
        .await
        .map_err(|_| ParseError::new(408, "request read timed out"))?
}

async fn read_request_inner<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<Option<HttpRequest>, ParseError> {
    let mut buf: Vec<u8> = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];

    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err(ParseError::new(431, "request headers exceed 16 KiB limit"));
        }
        let n = reader
            .read(&mut chunk)
            .await
            .map_err(|_| ParseError::new(400, "failed reading request"))?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            return Err(ParseError::new(400, "incomplete HTTP request"));
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_HEADER_BYTES + MAX_BODY_BYTES {
            return Err(ParseError::new(413, "request exceeds maximum size"));
        }
    };

    if header_end + 4 > MAX_HEADER_BYTES {
        return Err(ParseError::new(431, "request headers exceed 16 KiB limit"));
    }

    let head_bytes = &buf[..header_end];
    let leftover = &buf[header_end + 4..];

    let parsed = parse_header_block(head_bytes)?;

    if leftover.len() > MAX_BODY_BYTES {
        return Err(ParseError::new(413, "request body exceeds 64 KiB limit"));
    }
    if leftover.len() > parsed.content_length {
        return Err(ParseError::new(
            400,
            "extra bytes beyond Content-Length (pipelining is not supported)",
        ));
    }

    let mut body = Vec::with_capacity(parsed.content_length);
    body.extend_from_slice(leftover);
    while body.len() < parsed.content_length {
        let remaining = parsed.content_length - body.len();
        let to_read = remaining.min(chunk.len());
        let n = reader
            .read(&mut chunk[..to_read])
            .await
            .map_err(|_| ParseError::new(400, "failed reading request body"))?;
        if n == 0 {
            return Err(ParseError::new(400, "unexpected EOF in request body"));
        }
        body.extend_from_slice(&chunk[..n]);
    }

    Ok(Some(HttpRequest {
        method: parsed.method,
        path: parsed.path,
        headers: parsed.headers,
        body,
    }))
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// Validated HTTP/1.1 request line and header block.
#[derive(Debug, Clone)]
pub(crate) struct ParsedHead {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) content_length: usize,
}

/// Parses and validates the HTTP/1.1 request line and headers.
///
/// Exposed `pub(crate)` for direct parser unit tests.
pub(crate) fn parse_header_block(head: &[u8]) -> Result<ParsedHead, ParseError> {
    if head.contains(&0) {
        return Err(ParseError::new(400, "NUL byte in HTTP headers"));
    }
    let text = std::str::from_utf8(head)
        .map_err(|_| ParseError::new(400, "non-UTF-8 bytes in HTTP headers"))?;

    // Reject bare CR or bare LF anywhere in the header block.
    let mut lines = Vec::new();
    for segment in text.split("\r\n") {
        if segment.contains('\r') || segment.contains('\n') {
            return Err(ParseError::new(400, "bare CR/LF in HTTP headers"));
        }
        lines.push(segment);
    }
    let Some((&request_line, header_lines)) = lines.split_first() else {
        return Err(ParseError::new(400, "empty HTTP request"));
    };
    if request_line.len() > MAX_REQUEST_LINE_BYTES {
        return Err(ParseError::new(414, "request line too long"));
    }
    if header_lines.len() > MAX_HEADERS {
        return Err(ParseError::new(431, "too many HTTP headers"));
    }

    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ParseError::new(400, "malformed HTTP request line"));
    };
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(ParseError::new(400, "invalid HTTP method"));
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(ParseError::new(400, "unsupported HTTP version"));
    }
    let path = validate_target(target)?;

    let mut headers = Vec::with_capacity(header_lines.len());
    let mut host_count = 0usize;
    let mut origin_count = 0usize;
    let mut sec_fetch_site_count = 0usize;
    let mut token_count = 0usize;
    let mut content_type_count = 0usize;
    let mut content_length: Option<usize> = None;

    for line in header_lines {
        if line.is_empty() {
            return Err(ParseError::new(400, "empty line in HTTP headers"));
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            return Err(ParseError::new(400, "obs-fold headers are rejected"));
        }
        let Some((raw_name, raw_value)) = line.split_once(':') else {
            return Err(ParseError::new(400, "malformed HTTP header"));
        };
        if raw_name.is_empty() || !raw_name.bytes().all(is_token_byte) {
            return Err(ParseError::new(400, "invalid HTTP header name"));
        }
        let value = raw_value.trim_matches(|c| c == ' ' || c == '\t');
        if value.bytes().any(|b| b < 0x20 && b != b'\t' || b == 0x7f) {
            return Err(ParseError::new(400, "control character in header value"));
        }

        if raw_name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(ParseError::new(
                501,
                "Transfer-Encoding is not supported by llmrace Studio",
            ));
        }
        if raw_name.eq_ignore_ascii_case("expect") {
            return Err(ParseError::new(417, "Expect header is not supported"));
        }
        if raw_name.eq_ignore_ascii_case("host") {
            host_count += 1;
            if host_count > 1 {
                return Err(ParseError::new(400, "duplicate Host header"));
            }
        }
        if raw_name.eq_ignore_ascii_case("origin") {
            origin_count += 1;
            if origin_count > 1 {
                return Err(ParseError::new(400, "duplicate Origin header"));
            }
        }
        if raw_name.eq_ignore_ascii_case("sec-fetch-site") {
            sec_fetch_site_count += 1;
            if sec_fetch_site_count > 1 {
                return Err(ParseError::new(400, "duplicate Sec-Fetch-Site header"));
            }
        }
        if raw_name.eq_ignore_ascii_case("x-llmrace-token") {
            token_count += 1;
            if token_count > 1 {
                return Err(ParseError::new(400, "duplicate X-Llmrace-Token header"));
            }
        }
        if raw_name.eq_ignore_ascii_case("content-type") {
            content_type_count += 1;
            if content_type_count > 1 {
                return Err(ParseError::new(400, "duplicate Content-Type header"));
            }
        }
        if raw_name.eq_ignore_ascii_case("content-length") {
            if content_length.is_some() {
                return Err(ParseError::new(400, "duplicate Content-Length header"));
            }
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(ParseError::new(400, "invalid Content-Length"));
            }
            let parsed = value
                .parse::<usize>()
                .map_err(|_| ParseError::new(413, "Content-Length overflow"))?;
            if parsed > MAX_BODY_BYTES {
                return Err(ParseError::new(413, "request body exceeds 64 KiB limit"));
            }
            content_length = Some(parsed);
        }

        headers.push((raw_name.to_ascii_lowercase(), value.to_string()));
    }

    if host_count == 0 {
        return Err(ParseError::new(400, "missing Host header"));
    }

    let len = content_length.unwrap_or(0);
    if len > 0 && matches!(method, "GET" | "HEAD") {
        return Err(ParseError::new(400, "GET/HEAD must not include a body"));
    }

    Ok(ParsedHead {
        method: method.to_string(),
        path,
        headers,
        content_length: len,
    })
}

fn is_token_byte(b: u8) -> bool {
    matches!(
        b,
        b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.'
            | b'^' | b'_' | b'`' | b'|' | b'~' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z'
    )
}

fn validate_target(target: &str) -> Result<String, ParseError> {
    if !target.starts_with('/') || target.contains('#') || target.contains('\\') {
        return Err(ParseError::new(400, "invalid request target"));
    }
    if target.bytes().any(|b| b <= 0x20 || b >= 0x7f) {
        return Err(ParseError::new(
            400,
            "control or whitespace in request target",
        ));
    }
    // Strip query string if present on static paths; API never accepts query auth.
    let path = target.split('?').next().unwrap_or(target);
    if path.split('/').any(|seg| seg == "..") {
        return Err(ParseError::new(400, "path traversal segment rejected"));
    }
    Ok(path.to_string())
}

/// Validates Host, Origin, Sec-Fetch-Site, Content-Type, and session token.
pub(crate) fn validate_security(
    req: &HttpRequest,
    actual_port: u16,
    expected_token: &str,
) -> Result<(), HttpResponse> {
    // Reject CORS preflights explicitly with zero Access-Control-Allow-* headers.
    if req.method == "OPTIONS" {
        return Err(HttpResponse::error(
            403,
            "cross-origin requests are forbidden",
        ));
    }

    // Strict Host validation (prevents DNS rebinding).
    let host = req.header("host").unwrap_or("");
    if !is_allowed_host(host, actual_port) {
        return Err(HttpResponse::error(403, "invalid Host header"));
    }

    // Strict Origin validation whenever present — must match the exact same
    // loopback origin as the validated `Host` header.
    if let Some(origin) = req.header("origin") {
        let expected_origin = format!("http://{host}");
        if !is_allowed_origin(origin, actual_port) || !origin.eq_ignore_ascii_case(&expected_origin)
        {
            return Err(HttpResponse::error(403, "invalid Origin header"));
        }
    }

    let is_api = req.path.starts_with("/api/");
    if is_api {
        if let Some(site) = req.header("sec-fetch-site") {
            if !site.eq_ignore_ascii_case("same-origin") {
                return Err(HttpResponse::error(
                    403,
                    "cross-site API access is forbidden",
                ));
            }
        }

        let provided = req.header("x-llmrace-token").unwrap_or("");
        if !constant_time_eq(provided.as_bytes(), expected_token.as_bytes()) {
            return Err(HttpResponse::error(401, "missing or invalid session token"));
        }

        if req.method == "POST" {
            let ct = req.header("content-type").unwrap_or("");
            if !is_json_content_type(ct) {
                return Err(HttpResponse::error(
                    415,
                    "POST /api/* requires Content-Type: application/json",
                ));
            }
        }
    }

    Ok(())
}

pub(crate) fn is_allowed_host(host: &str, port: u16) -> bool {
    let expected_ip = format!("127.0.0.1:{port}");
    let expected_name = format!("localhost:{port}");
    if host == expected_ip || host.eq_ignore_ascii_case(&expected_name) {
        return true;
    }
    if port == 80 && (host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost")) {
        return true;
    }
    false
}

pub(crate) fn is_allowed_origin(origin: &str, port: u16) -> bool {
    let expected_ip = format!("http://127.0.0.1:{port}");
    let expected_name = format!("http://localhost:{port}");
    if origin == expected_ip || origin.eq_ignore_ascii_case(&expected_name) {
        return true;
    }
    if port == 80
        && (origin == "http://127.0.0.1" || origin.eq_ignore_ascii_case("http://localhost"))
    {
        return true;
    }
    false
}

fn is_json_content_type(ct: &str) -> bool {
    let mut parts = ct.split(';');
    let Some(mime) = parts.next() else {
        return false;
    };
    if !mime.trim().eq_ignore_ascii_case("application/json") {
        return false;
    }
    for param in parts {
        let trimmed = param.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            return false;
        };
        if !k.trim().eq_ignore_ascii_case("charset") {
            return false;
        }
        let val = v.trim().trim_matches('"');
        if !val.eq_ignore_ascii_case("utf-8") && !val.eq_ignore_ascii_case("utf8") {
            return false;
        }
    }
    true
}

/// Constant-time equality over fixed-length secrets with black-box barrier.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

/// Writes a complete HTTP/1.1 response with security headers and `Connection: close`.
pub(crate) async fn write_response<W: AsyncWrite + Unpin>(
    writer: &mut W,
    resp: &HttpResponse,
) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {} {}\r\n", resp.status, resp.reason);
    // RFC 9110 §8.6: MUST NOT emit Content-Length (or representation Content-Type) on 204.
    if resp.status != 204 {
        head.push_str(&format!(
            "Content-Type: {}\r\nContent-Length: {}\r\n",
            resp.content_type,
            resp.body.len(),
        ));
    }
    head.push_str(
        "Connection: close\r\n\
         X-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\n\
         Referrer-Policy: no-referrer\r\n\
         Cross-Origin-Resource-Policy: same-origin\r\n\
         Cross-Origin-Opener-Policy: same-origin\r\n\
         Cache-Control: no-store\r\n\
         Pragma: no-cache\r\n",
    );
    for (k, v) in &resp.extra_headers {
        head.push_str(k);
        head.push_str(": ");
        head.push_str(v);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");

    tokio::time::timeout(WRITE_TIMEOUT, async {
        writer.write_all(head.as_bytes()).await?;
        if !resp.body.is_empty() {
            writer.write_all(&resp.body).await?;
        }
        writer.flush().await
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "HTTP write timed out"))?
}

/// Writes the HTTP/1.1 response header for a Server-Sent Events stream.
pub(crate) async fn write_sse_headers<W: AsyncWrite + Unpin>(
    writer: &mut W,
) -> std::io::Result<()> {
    let head = concat!(
        "HTTP/1.1 200 OK\r\n",
        "Content-Type: text/event-stream; charset=utf-8\r\n",
        "Connection: close\r\n",
        "Cache-Control: no-store, no-cache\r\n",
        "Pragma: no-cache\r\n",
        "X-Accel-Buffering: no\r\n",
        "X-Content-Type-Options: nosniff\r\n",
        "X-Frame-Options: DENY\r\n",
        "Referrer-Policy: no-referrer\r\n",
        "Cross-Origin-Resource-Policy: same-origin\r\n",
        "Cross-Origin-Opener-Policy: same-origin\r\n\r\n",
    );
    tokio::time::timeout(SSE_WRITE_TIMEOUT, async {
        writer.write_all(head.as_bytes()).await?;
        writer.flush().await
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "SSE header write timed out"))?
}

/// Writes one single-line SSE event frame under `SSE_WRITE_TIMEOUT`.
pub(crate) async fn write_sse_event<W: AsyncWrite + Unpin>(
    writer: &mut W,
    event_name: &'static str,
    payload: &serde_json::Value,
) -> std::io::Result<()> {
    let json = serde_json::to_string(payload)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    // `serde_json::to_string` escapes newlines, so `json` is strictly single-line.
    let frame = format!("event: {event_name}\ndata: {json}\n\n");
    tokio::time::timeout(SSE_WRITE_TIMEOUT, async {
        writer.write_all(frame.as_bytes()).await?;
        writer.flush().await
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "SSE frame write timed out"))?
}

/// Writes an SSE keep-alive comment frame under `SSE_WRITE_TIMEOUT`.
pub(crate) async fn write_sse_heartbeat<W: AsyncWrite + Unpin>(
    writer: &mut W,
) -> std::io::Result<()> {
    tokio::time::timeout(SSE_WRITE_TIMEOUT, async {
        writer.write_all(b": keepalive\n\n").await?;
        writer.flush().await
    })
    .await
    .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "SSE heartbeat timed out"))?
}

/// Validates a URL path segment id (`[a-zA-Z0-9_-]{1,64}`).
pub(crate) fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::ReadBuf;

    struct OneByteReader {
        data: Vec<u8>,
        pos: usize,
    }

    impl AsyncRead for OneByteReader {
        fn poll_read(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            if self.pos >= self.data.len() {
                return Poll::Ready(Ok(()));
            }
            buf.put_slice(&self.data[self.pos..self.pos + 1]);
            self.pos += 1;
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn parses_request_across_one_byte_boundaries_with_body() {
        let raw = b"POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nContent-Type: application/json\r\nContent-Length: 13\r\n\r\n{\"runs\":3}   ";
        let mut r = OneByteReader {
            data: raw.to_vec(),
            pos: 0,
        };
        let req = read_request(&mut r)
            .await
            .expect("valid request")
            .expect("some request");
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/api/races");
        assert_eq!(req.body, b"{\"runs\":3}   ");
    }

    #[test]
    fn rejects_smuggling_and_malformed_headers() {
        // Signed Content-Length (+10)
        assert_eq!(
            parse_header_block(
                b"POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nContent-Length: +10"
            )
            .expect_err("+10 rejected")
            .status,
            400
        );
        // Duplicate Content-Length
        assert_eq!(
            parse_header_block(
                b"POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nContent-Length: 2\r\nContent-Length: 2"
            )
            .expect_err("dup cl rejected")
            .status,
            400
        );
        // Duplicate Host
        assert_eq!(
            parse_header_block(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nHost: evil.com")
                .expect_err("dup host rejected")
                .status,
            400
        );
        // Transfer-Encoding rejected
        assert_eq!(
            parse_header_block(
                b"POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nTransfer-Encoding: chunked"
            )
            .expect_err("te rejected")
            .status,
            501
        );
        // Whitespace before colon
        assert_eq!(
            parse_header_block(b"GET / HTTP/1.1\r\nHost : 127.0.0.1:7878")
                .expect_err("space before colon rejected")
                .status,
            400
        );
        // Bare LF
        assert_eq!(
            parse_header_block(b"GET / HTTP/1.1\nHost: 127.0.0.1:7878")
                .expect_err("bare lf rejected")
                .status,
            400
        );
        // Path traversal
        assert_eq!(
            parse_header_block(b"GET /api/../secret HTTP/1.1\r\nHost: 127.0.0.1:7878")
                .expect_err("traversal rejected")
                .status,
            400
        );
        // Duplicate security-sensitive headers rejected
        assert_eq!(
            parse_header_block(
                b"GET /api/meta HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nX-Llmrace-Token: a\r\nX-Llmrace-Token: b"
            )
            .expect_err("dup token rejected")
            .status,
            400
        );
        assert_eq!(
            parse_header_block(
                b"GET /api/meta HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nSec-Fetch-Site: same-origin\r\nSec-Fetch-Site: cross-site"
            )
            .expect_err("dup sec-fetch-site rejected")
            .status,
            400
        );
        assert_eq!(
            parse_header_block(
                b"POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nContent-Type: application/json\r\nContent-Type: text/plain"
            )
            .expect_err("dup content-type rejected")
            .status,
            400
        );
        // GET with body
        assert_eq!(
            parse_header_block(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nContent-Length: 5")
                .expect_err("GET body rejected")
                .status,
            400
        );
    }

    #[test]
    fn enforces_host_origin_sec_fetch_token_and_content_type() {
        let token = "deadbeefdeadbeefdeadbeefdeadbeef";
        let base = HttpRequest {
            method: "POST".into(),
            path: "/api/races".into(),
            headers: vec![
                ("host".into(), "127.0.0.1:7878".into()),
                ("origin".into(), "http://127.0.0.1:7878".into()),
                ("sec-fetch-site".into(), "same-origin".into()),
                ("x-llmrace-token".into(), token.into()),
                (
                    "content-type".into(),
                    "application/json; charset=utf-8".into(),
                ),
            ],
            body: Vec::new(),
        };
        assert!(validate_security(&base, 7878, token).is_ok());

        // Wrong port in Host (DNS rebinding / port mismatch)
        let mut bad_host = base.clone();
        bad_host.headers[0].1 = "127.0.0.1:9999".into();
        assert_eq!(
            validate_security(&bad_host, 7878, token)
                .expect_err("wrong host port")
                .status,
            403
        );

        // Evil Origin
        let mut bad_origin = base.clone();
        bad_origin.headers[1].1 = "https://evil.example".into();
        assert_eq!(
            validate_security(&bad_origin, 7878, token)
                .expect_err("evil origin")
                .status,
            403
        );

        // Host/Origin loopback hostname mismatch (127.0.0.1 vs localhost) rejected
        let mut mismatch_origin = base.clone();
        mismatch_origin.headers[1].1 = "http://localhost:7878".into();
        assert_eq!(
            validate_security(&mismatch_origin, 7878, token)
                .expect_err("host/origin mismatch")
                .status,
            403
        );

        // Sibling localhost same-site Sec-Fetch-Site rejected
        let mut bad_site = base.clone();
        bad_site.headers[2].1 = "same-site".into();
        assert_eq!(
            validate_security(&bad_site, 7878, token)
                .expect_err("same-site rejected")
                .status,
            403
        );

        // Missing token on GET /api/meta rejected
        let get_meta = HttpRequest {
            method: "GET".into(),
            path: "/api/meta".into(),
            headers: vec![("host".into(), "localhost:7878".into())],
            body: Vec::new(),
        };
        assert_eq!(
            validate_security(&get_meta, 7878, token)
                .expect_err("missing token")
                .status,
            401
        );

        // text/plain Content-Type on POST rejected
        let mut bad_ct = base.clone();
        bad_ct.headers[4].1 = "text/plain".into();
        assert_eq!(
            validate_security(&bad_ct, 7878, token)
                .expect_err("text/plain rejected")
                .status,
            415
        );

        // OPTIONS rejected
        let mut opt = base;
        opt.method = "OPTIONS".into();
        assert_eq!(
            validate_security(&opt, 7878, token)
                .expect_err("OPTIONS rejected")
                .status,
            403
        );
    }

    #[test]
    fn parser_never_panics_on_hostile_or_fuzz_inputs() {
        let mut seed: u64 = 0x5eed_cafe_1234_5678;
        let next_byte = |s: &mut u64| -> u8 {
            *s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            (*s >> 33) as u8
        };
        let corpus: &[&[u8]] = &[
            b"",
            b"\r\n",
            b"GET / HTTP/1.1\r\nHost: 127.0.0.1:7878",
            b"GET / HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nExpect: 100-continue",
            b"POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nContent-Length: 999999999999999999999999",
            b"POST /api/races HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nContent-Length: 65537",
            b"GET /a#b HTTP/1.1\r\nHost: 127.0.0.1:7878",
            b"GET /a\\b HTTP/1.1\r\nHost: 127.0.0.1:7878",
            b"GET / HTTP/1.1\r\nHost: 127.0.0.1:7878\r\n folded: value",
            b"GET / HTTP/1.1\r\nHost: 127.0.0.1:7878\r\nX-Null: \x00",
        ];
        for sample in corpus {
            let _ = parse_header_block(sample);
        }
        // Too many headers (> 64)
        let mut many = String::from("GET / HTTP/1.1\r\nHost: 127.0.0.1:7878");
        for i in 0..70 {
            many.push_str(&format!("\r\nX-H-{i}: v"));
        }
        assert_eq!(
            parse_header_block(many.as_bytes())
                .expect_err("over header cap")
                .status,
            431
        );
        // 500 deterministic pseudo-random payloads
        for len in 0..500 {
            let n = (len % 256) + 1;
            let mut buf = Vec::with_capacity(n);
            for _ in 0..n {
                buf.push(next_byte(&mut seed));
            }
            let _ = parse_header_block(&buf);
        }
    }
}
