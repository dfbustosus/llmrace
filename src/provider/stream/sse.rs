//! Live HTTP Server-Sent Events (SSE) response stream decoded into [`StreamEvent`]s.

use super::decode::decode_value;
use super::{extract_server_timing, ServerTiming, StreamEvent};
use crate::error::{Error, Result};
use crate::provider::spec::Wire;
use crate::sse::parse_data_events;
use std::pin::Pin;
use std::task::Poll;

/// A live HTTP SSE body decoded into [`StreamEvent`]s.
pub struct SseStream {
    stream: Pin<Box<dyn futures_util::Stream<Item = reqwest::Result<bytes::Bytes>> + Send>>,
    parser: crate::sse::SseParser,
    wire: Wire,
    pending: std::collections::VecDeque<Result<StreamEvent>>,
    upstream_done: bool,
    completed: bool,
    reasoning_emitted: bool,
    timing: ServerTiming,
}

impl SseStream {
    pub(in crate::provider) fn new(resp: reqwest::Response, wire: Wire) -> Self {
        let timing = extract_server_timing(&resp);
        SseStream {
            stream: Box::pin(resp.bytes_stream()),
            parser: crate::sse::SseParser::new(),
            wire,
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

    fn enqueue_block(&mut self, block: &str) {
        let data_lines = parse_data_events(block);
        let payload: std::borrow::Cow<'_, str> = match data_lines.as_slice() {
            [] => return,
            [one] => std::borrow::Cow::Borrowed(*one),
            many => std::borrow::Cow::Owned(many.join("\n")),
        };
        if payload.is_empty() || self.upstream_done {
            return;
        }
        if payload == "[DONE]" {
            self.completed = true;
            self.upstream_done = true;
            return;
        }
        let value: serde_json::Value = match serde_json::from_str(&payload) {
            Ok(value) => value,
            Err(error) => {
                self.pending.push_back(Err(Error::Protocol(format!(
                    "invalid streaming JSON: {error}"
                ))));
                self.upstream_done = true;
                return;
            }
        };
        let kind = value.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if value.get("error").is_some_and(|e| !e.is_null())
            || matches!(kind, "error" | "response.failed")
        {
            self.pending.push_back(Err(Error::Stream(format!(
                "provider stream error: {}",
                crate::util::truncate(&value.to_string(), 300)
            ))));
            self.upstream_done = true;
            return;
        }
        self.completed |= match self.wire {
            Wire::OpenAiCompat => value
                .pointer("/choices/0/finish_reason")
                .is_some_and(|v| v.is_string()),
            Wire::Anthropic => kind == "message_stop",
            Wire::Gemini | Wire::Vertex => value
                .pointer("/candidates/0/finishReason")
                .is_some_and(|v| v.is_string()),
            Wire::Cohere => {
                kind == "message-end"
                    || value.get("event_type").and_then(|v| v.as_str()) == Some("stream-end")
            }
            Wire::OpenAiResponses => matches!(kind, "response.completed" | "response.incomplete"),
            Wire::Bedrock | Wire::Ollama | Wire::Mock => false,
        };
        if let Some(event) = decode_value(&value, self.wire) {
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

impl futures_util::Stream for SseStream {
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
                    Ok(blocks) => {
                        for block in blocks {
                            self.enqueue_block(&block);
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
                        crate::provider::request::format_reqwest_error(None, e),
                    ))));
                }
                Poll::Ready(None) => {
                    for block in self.parser.finish() {
                        self.enqueue_block(&block);
                    }
                    if !self.completed && !self.upstream_done {
                        self.pending.push_back(Err(Error::Protocol(
                            "response stream ended without a completion marker".into(),
                        )));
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
    use super::*;

    #[test]
    fn sse_stream_coalesces_repeated_reasoning_only_deltas() {
        let mut stream = SseStream {
            stream: Box::pin(futures_util::stream::empty()),
            parser: crate::sse::SseParser::new(),
            wire: Wire::OpenAiCompat,
            pending: std::collections::VecDeque::new(),
            upstream_done: false,
            completed: false,
            reasoning_emitted: false,
            timing: ServerTiming::default(),
        };
        let block = r#"data: {"choices":[{"delta":{"reasoning_content":"step"}}]}"#;
        for _ in 0..50 {
            stream.enqueue_block(block);
        }
        assert_eq!(
            stream.pending.len(),
            1,
            "repeated reasoning-only SSE deltas must coalesce to a single event"
        );
        let first = stream
            .pending
            .pop_front()
            .expect("one event")
            .expect("ok event");
        assert!(first.reasoning_seen);
        assert!(first.token.is_none());

        // Visible token still passes through after reasoning coalescing.
        stream.enqueue_block(r#"data: {"choices":[{"delta":{"content":"hi"}}]}"#);
        let tok = stream
            .pending
            .pop_front()
            .expect("token event")
            .expect("ok token");
        assert_eq!(tok.token.as_deref(), Some("hi"));
    }
}
