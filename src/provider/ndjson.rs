//! Bounded Newline-Delimited JSON (NDJSON) parser and HTTP stream decoder
//! (used by Ollama's native `/api/chat` wire).
//!
//! [`NdjsonParser`] buffers raw response bytes across arbitrary chunk
//! boundaries and yields complete trimmed lines while enforcing a hard
//! 1 MiB unconsumed-line cap. [`NdjsonStream`] pairs the parser with
//! [`super::stream::decode_value`] to produce [`StreamEvent`] items.

use super::spec::Wire;
use super::stream::{extract_server_timing, ServerTiming, StreamEvent};
use crate::error::{Error, Result};
use std::pin::Pin;
use std::task::Poll;

/// An incremental, memory-bounded NDJSON byte-stream parser.
///
/// Feed raw response bytes as they arrive with [`NdjsonParser::feed`]; each
/// call returns all non-empty lines terminated by `\n` (with at most one
/// preceding `\r` stripped). Call [`NdjsonParser::finish`] at EOF to flush
/// any trailing unterminated line.
#[derive(Debug, Default)]
pub struct NdjsonParser {
    buf: Vec<u8>,
    /// Start of the unconsumed region: bytes before it belong to lines
    /// already returned. Avoids an O(n) drain per line.
    start: usize,
    /// Offset up to which `buf` has already been scanned without finding `\n`.
    /// Always satisfies `self.start <= self.scanned <= self.buf.len()`.
    scanned: usize,
}

impl NdjsonParser {
    /// Maximum unconsumed bytes buffered while searching for the next newline.
    pub const MAX_BUFFER_BYTES: usize = 1024 * 1024;

    /// Creates an empty parser.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds raw bytes and returns every non-empty line completed by this write.
    ///
    /// Returns [`Error::Protocol`] when the unconsumed buffer would exceed
    /// [`NdjsonParser::MAX_BUFFER_BYTES`] without a newline, or when a
    /// completed line is not valid UTF-8.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<String>> {
        let unconsumed = self.buf.len().saturating_sub(self.start);
        if unconsumed.saturating_add(bytes.len()) > Self::MAX_BUFFER_BYTES {
            return Err(Error::Protocol(format!(
                "ndjson buffer exceeded {} bytes without a newline",
                Self::MAX_BUFFER_BYTES
            )));
        }
        self.buf.extend_from_slice(bytes);
        let mut lines = Vec::new();
        let mut err = None;
        while let Some(window) = self.buf.get(self.scanned..) {
            let Some(rel) = window.iter().position(|&b| b == b'\n') else {
                self.scanned = self.buf.len();
                break;
            };
            let pos = self.scanned + rel;
            let raw = self.buf.get(self.start..pos).unwrap_or_default();
            let parsed = parse_line(raw);
            self.start = pos + 1;
            self.scanned = self.start;
            match parsed {
                Ok(Some(text)) => lines.push(text),
                Ok(None) => {}
                Err(e) => {
                    err = Some(e);
                    break;
                }
            }
        }
        self.compact();
        if let Some(e) = err {
            return Err(e);
        }
        Ok(lines)
    }

    /// Flushes and returns a trailing unterminated line at EOF, if any.
    ///
    /// Always clears internal buffer state even when the trailing bytes fail
    /// UTF-8 validation.
    pub fn finish(&mut self) -> Result<Vec<String>> {
        let result = match self.buf.get(self.start..) {
            Some(tail) if !tail.is_empty() => parse_line(tail).map(|opt| opt.into_iter().collect()),
            _ => Ok(Vec::new()),
        };
        self.buf.clear();
        self.start = 0;
        self.scanned = 0;
        result
    }

    /// Drops consumed bytes once they dominate the buffer, keeping the
    /// allocation bounded across a long stream.
    fn compact(&mut self) {
        if self.start == self.buf.len() {
            self.buf.clear();
            self.start = 0;
            self.scanned = 0;
        } else if self.start > 64 * 1024 {
            self.buf.drain(..self.start);
            self.scanned = self.scanned.saturating_sub(self.start);
            self.start = 0;
        }
    }
}

fn parse_line(raw: &[u8]) -> Result<Option<String>> {
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    let text = std::str::from_utf8(raw)
        .map_err(|_| Error::Protocol("invalid UTF-8 in NDJSON stream".into()))?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_string()))
    }
}

/// A live HTTP NDJSON body decoded into [`StreamEvent`]s.
pub struct NdjsonStream {
    stream: Pin<Box<dyn futures_util::Stream<Item = reqwest::Result<bytes::Bytes>> + Send>>,
    parser: NdjsonParser,
    pending: std::collections::VecDeque<Result<StreamEvent>>,
    upstream_done: bool,
    completed: bool,
    reasoning_emitted: bool,
    timing: ServerTiming,
}

impl NdjsonStream {
    pub(super) fn new(resp: reqwest::Response) -> Self {
        let timing = extract_server_timing(&resp);
        NdjsonStream {
            stream: Box::pin(resp.bytes_stream()),
            parser: NdjsonParser::new(),
            pending: std::collections::VecDeque::new(),
            upstream_done: false,
            completed: false,
            reasoning_emitted: false,
            timing,
        }
    }

    /// Returns captured response-header timing metadata.
    pub fn server_timing(&self) -> ServerTiming {
        self.timing.clone()
    }

    fn enqueue_line(&mut self, line: &str) {
        if line.is_empty() || self.upstream_done {
            return;
        }
        let value: serde_json::Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => {
                self.pending.push_back(Err(Error::Protocol(format!(
                    "invalid streaming JSON: {error}"
                ))));
                self.upstream_done = true;
                return;
            }
        };
        if !value.is_object() {
            self.pending.push_back(Err(Error::Protocol(
                "invalid streaming JSON: expected object frame".into(),
            )));
            self.upstream_done = true;
            return;
        }
        match value.get("error") {
            None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => {}
            Some(serde_json::Value::String(s)) if s.is_empty() => {}
            Some(serde_json::Value::String(s)) => {
                self.pending.push_back(Err(Error::Stream(format!(
                    "provider stream error: {}",
                    crate::util::truncate(s, 300)
                ))));
                self.upstream_done = true;
                return;
            }
            Some(other) => {
                let detail = other.to_string();
                self.pending.push_back(Err(Error::Stream(format!(
                    "provider stream error: {}",
                    crate::util::truncate(&detail, 300)
                ))));
                self.upstream_done = true;
                return;
            }
        }
        // Record completion without short-circuiting the underlying HTTP body
        // so hyper drains the chunked terminator for connection reuse, and
        // decode this same frame (Ollama carries usage and timing on `done: true`).
        self.completed |= value.get("done").and_then(serde_json::Value::as_bool) == Some(true);
        if let Some(event) = super::stream::decode_value(&value, Wire::Ollama) {
            if event.has_payload() || event.reasoning_seen {
                if event.is_reasoning_only() {
                    if self.reasoning_emitted {
                        return;
                    }
                    self.reasoning_emitted = true;
                }
                self.pending.push_back(Ok(event));
            }
        }
    }
}

impl futures_util::Stream for NdjsonStream {
    type Item = Result<StreamEvent>;

    fn poll_next(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> Poll<Option<Self::Item>> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Poll::Ready(Some(event));
            }
            if self.upstream_done {
                return Poll::Ready(None);
            }
            match futures_util::StreamExt::poll_next_unpin(&mut self.stream, cx) {
                Poll::Ready(Some(Ok(bytes))) => match self.parser.feed(&bytes) {
                    Ok(lines) => {
                        for line in lines {
                            self.enqueue_line(&line);
                        }
                    }
                    Err(e) => {
                        self.upstream_done = true;
                        return Poll::Ready(Some(Err(e)));
                    }
                },
                Poll::Ready(Some(Err(e))) => {
                    self.upstream_done = true;
                    return Poll::Ready(Some(Err(Error::Stream(
                        super::request::format_reqwest_error(None, e),
                    ))));
                }
                Poll::Ready(None) => {
                    match self.parser.finish() {
                        Ok(lines) => {
                            for line in lines {
                                self.enqueue_line(&line);
                            }
                            if !self.completed && !self.upstream_done {
                                self.pending.push_back(Err(Error::Protocol(
                                    "response stream ended without a completion marker".into(),
                                )));
                            }
                        }
                        Err(e) => {
                            self.pending.push_back(Err(e));
                        }
                    }
                    self.upstream_done = true;
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn one_byte_chunking_handles_lf_and_crlf() {
        let stream = b"{\"a\":1}\n{\"b\":2}\r\n{\"c\":3}";
        let mut parser = NdjsonParser::new();
        let mut lines = Vec::new();
        for b in stream {
            lines.extend(parser.feed(&[*b]).unwrap());
        }
        lines.extend(parser.finish().unwrap());
        assert_eq!(lines, vec!["{\"a\":1}", "{\"b\":2}", "{\"c\":3}"]);
    }

    #[test]
    fn multibyte_utf8_split_across_chunks_parses_cleanly() {
        let payload = "{\"text\":\"café 🚀 €\"}\n".as_bytes();
        for split in 0..=payload.len() {
            let mut parser = NdjsonParser::new();
            let mut lines = parser.feed(&payload[..split]).unwrap();
            lines.extend(parser.feed(&payload[split..]).unwrap());
            lines.extend(parser.finish().unwrap());
            assert_eq!(lines, vec!["{\"text\":\"café 🚀 €\"}"], "split={split}");
        }
    }

    #[test]
    fn invalid_utf8_mid_stream_and_trailing_eof_return_protocol_error() {
        let mut parser = NdjsonParser::new();
        let err = parser.feed(&[b'{', 0xff, 0xfe, b'}', b'\n']).unwrap_err();
        assert!(matches!(err, Error::Protocol(_)));
        assert!(err.to_string().contains("invalid UTF-8"), "{err}");

        let mut eof_parser = NdjsonParser::new();
        assert!(eof_parser.feed(&[b'{', 0xff, 0xfe]).unwrap().is_empty());
        let eof_err = eof_parser.finish().unwrap_err();
        assert!(matches!(eof_err, Error::Protocol(_)));
        assert!(eof_err.to_string().contains("invalid UTF-8"), "{eof_err}");
        // Buffer state is cleared even after a finish() error.
        assert!(eof_parser.buf.is_empty());
        assert_eq!(eof_parser.start, 0);
        assert_eq!(eof_parser.scanned, 0);
    }

    #[test]
    fn cap_enforcement_rejects_overflow_before_allocation() {
        let mut parser = NdjsonParser::new();
        let chunk = vec![b'a'; 64 * 1024];
        for _ in 0..(NdjsonParser::MAX_BUFFER_BYTES / chunk.len()) {
            assert!(parser.feed(&chunk).unwrap().is_empty());
        }
        let len_before = parser.buf.len();
        let err = parser.feed(b"x").unwrap_err();
        assert!(matches!(err, Error::Protocol(_)));
        assert_eq!(
            parser.buf.len(),
            len_before,
            "oversized chunk must be rejected before extending buffer"
        );
    }

    #[test]
    fn blank_keepalive_lines_are_ignored() {
        let mut parser = NdjsonParser::new();
        let lines = parser
            .feed(b"\n\r\n   \n\t\r\n{\"ok\":true}\n  \r\n")
            .unwrap();
        assert_eq!(lines, vec!["{\"ok\":true}"]);
        assert!(parser.finish().unwrap().is_empty());
    }

    #[test]
    fn compaction_preserves_partial_line_across_large_stream() {
        let mut parser = NdjsonParser::new();
        let unit = b"{\"msg\":\"0123456789abcdef\"}\n";
        let mut big = Vec::new();
        while big.len() <= 70 * 1024 {
            big.extend_from_slice(unit);
        }
        let expected_count = big.len() / unit.len();
        big.extend_from_slice(b"{\"after\":\"compact\"\r");

        let first = parser.feed(&big).unwrap();
        assert_eq!(first.len(), expected_count);
        assert!(
            parser.buf.len() < 1024,
            "consumed prefix should have been compacted"
        );
        assert_eq!(parser.start, 0);

        let second = parser.feed(b"\n").unwrap();
        assert_eq!(second, vec!["{\"after\":\"compact\""]);
    }

    #[test]
    fn finish_flushes_trailing_unterminated_line() {
        let mut parser = NdjsonParser::new();
        assert!(parser.feed(b"{\"done\":true}\r").unwrap().is_empty());
        let flushed = parser.finish().unwrap();
        assert_eq!(flushed, vec!["{\"done\":true}"]);
        assert!(parser.finish().unwrap().is_empty());
    }

    fn stream_from_chunks(chunks: Vec<&'static [u8]>) -> NdjsonStream {
        let items: Vec<reqwest::Result<bytes::Bytes>> = chunks
            .into_iter()
            .map(|c| Ok(bytes::Bytes::from_static(c)))
            .collect();
        NdjsonStream {
            stream: Box::pin(futures_util::stream::iter(items)),
            parser: NdjsonParser::new(),
            pending: std::collections::VecDeque::new(),
            upstream_done: false,
            completed: false,
            reasoning_emitted: false,
            timing: ServerTiming::default(),
        }
    }

    #[tokio::test]
    async fn ndjson_stream_decodes_done_frame_and_coalesces_reasoning() {
        use futures_util::StreamExt;

        let mut stream = stream_from_chunks(vec![
            br#"{"message":{"thinking":"step 1"},"done":false}"#,
            b"\n",
            br#"{"message":{"thinking":"step 2"},"done":false,"error":null}"#,
            b"\n",
            br#"{"message":{"content":"hello"},"done":false,"error":false}"#,
            b"\n",
            // Unterminated final line at EOF with done: true + usage + empty error string.
            br#"{"message":{"content":"!"},"done":true,"error":"","prompt_eval_count":12,"eval_count":5,"total_duration":25000000}"#,
        ]);

        let mut events = Vec::new();
        while let Some(item) = stream.next().await {
            events.push(item.unwrap());
        }
        assert_eq!(events.len(), 3, "two thinking frames must coalesce to one");
        assert!(events[0].reasoning_seen && events[0].token.is_none());
        assert_eq!(events[1].token.as_deref(), Some("hello"));
        assert_eq!(events[2].token.as_deref(), Some("!"));
        assert_eq!(events[2].prompt_tokens, Some(12));
        assert_eq!(events[2].completion_tokens, Some(5));
        assert_eq!(events[2].server_total_ms, Some(25.0));
    }

    #[tokio::test]
    async fn ndjson_stream_surfaces_provider_error_variants() {
        use futures_util::StreamExt;

        for (frame, needle) in [
            (
                br#"{"error":"model 'x' not found","done":true}"#.as_slice(),
                "model 'x' not found",
            ),
            (br#"{"error":true}"#.as_slice(), "true"),
            (br#"{"error":{"code":500}}"#.as_slice(), "{\"code\":500}"),
        ] {
            let mut stream = stream_from_chunks(vec![frame, b"\n"]);
            let err = stream.next().await.unwrap().unwrap_err();
            assert!(matches!(err, Error::Stream(_)), "frame={frame:?} err={err}");
            assert!(err.to_string().contains(needle), "{err}");
            assert!(stream.next().await.is_none());
        }
    }

    #[tokio::test]
    async fn ndjson_stream_rejects_non_object_invalid_json_and_truncated_eof() {
        use futures_util::StreamExt;

        for bad in [b"[1,2,3]\n".as_slice(), b"42\n", b"\"str\"\n"] {
            let mut stream = stream_from_chunks(vec![bad]);
            let err = stream.next().await.unwrap().unwrap_err();
            assert!(matches!(err, Error::Protocol(_)), "{err}");
            assert!(err.to_string().contains("expected object frame"), "{err}");
        }

        let mut bad_json = stream_from_chunks(vec![b"{not json\n"]);
        let err = bad_json.next().await.unwrap().unwrap_err();
        assert!(matches!(err, Error::Protocol(_)), "{err}");

        let mut truncated =
            stream_from_chunks(vec![br#"{"message":{"content":"hi"},"done":false}"#, b"\n"]);
        assert_eq!(
            truncated.next().await.unwrap().unwrap().token.as_deref(),
            Some("hi")
        );
        let eof_err = truncated.next().await.unwrap().unwrap_err();
        assert!(matches!(eof_err, Error::Protocol(_)), "{eof_err}");
        assert!(
            eof_err
                .to_string()
                .contains("ended without a completion marker"),
            "{eof_err}"
        );
        assert!(truncated.next().await.is_none());
    }
}
