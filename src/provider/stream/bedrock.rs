//! Amazon Bedrock `converse-stream` binary event-stream decoder.

use super::decode::{bedrock_metadata_event, bounded_tool_name, InputUsage};
use super::{extract_server_timing, ServerTiming, StreamEvent};
use crate::error::{Error, Result};
use std::pin::Pin;
use std::task::Poll;

/// A live Bedrock `converse-stream` body decoded into
/// [`StreamEvent`]s via the binary event-stream frame parser.
pub struct BedrockStream {
    stream: Pin<Box<dyn futures_util::Stream<Item = reqwest::Result<bytes::Bytes>> + Send>>,
    buf: Vec<u8>,
    start: usize,
    prelude_checked: bool,
    pending: std::collections::VecDeque<Result<StreamEvent>>,
    upstream_done: bool,
    completed: bool,
    reasoning_emitted: bool,
    primary_tool_index: Option<u64>,
    timing: ServerTiming,
}

impl BedrockStream {
    /// Maximum unconsumed bytes buffered while assembling a single Bedrock
    /// event-stream frame. Prevents a hostile stream from exhausting memory.
    const MAX_BUFFER_BYTES: usize = 4 * 1024 * 1024;

    pub(in crate::provider) fn new(resp: reqwest::Response) -> Self {
        let timing = extract_server_timing(&resp);
        BedrockStream {
            stream: Box::pin(resp.bytes_stream()),
            buf: Vec::new(),
            start: 0,
            prelude_checked: false,
            pending: std::collections::VecDeque::new(),
            upstream_done: false,
            completed: false,
            reasoning_emitted: false,
            primary_tool_index: None,
            timing,
        }
    }

    /// Returns captured response-header timing metadata.
    pub fn server_timing(&self) -> ServerTiming {
        self.timing.clone()
    }

    fn compact(&mut self) {
        if self.start == self.buf.len() {
            self.buf.clear();
            self.start = 0;
        } else if self.start > 64 * 1024 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
    }

    fn enqueue_frame(&mut self, frame: &crate::provider::event_stream::EventFrame) -> Result<()> {
        use crate::provider::event_stream::EventFrame;
        let EventFrame {
            event_type,
            message_type,
            payload,
        } = frame;
        if message_type == "exception" || message_type == "error" {
            let body = String::from_utf8_lossy(payload);
            return Err(Error::Stream(format!(
                "Bedrock {message_type}: {}",
                crate::util::truncate(&body, 300)
            )));
        }
        let v: serde_json::Value = serde_json::from_slice(payload)
            .map_err(|e| Error::Protocol(format!("invalid Bedrock JSON: {e}")))?;
        match event_type.as_str() {
            "contentBlockStart" => {
                if let Some(name) =
                    bounded_tool_name(v.pointer("/start/toolUse/name").and_then(|c| c.as_str()))
                {
                    let allow = match v.get("contentBlockIndex").and_then(|c| c.as_u64()) {
                        Some(idx) => *self.primary_tool_index.get_or_insert(idx) == idx,
                        None => true,
                    };
                    if allow {
                        self.pending.push_back(Ok(StreamEvent {
                            tool_name: Some(name),
                            ..StreamEvent::default()
                        }));
                    }
                }
            }
            // legacy invoke-with-response-stream shapes
            "chunk" | "contentBlockDelta" => {
                let token = v
                    .pointer("/delta/text")
                    .or_else(|| v.pointer("/bytes/text"))
                    .and_then(|c| c.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let mut tool_args = v
                    .pointer("/delta/toolUse/input")
                    .and_then(|c| c.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                if tool_args.is_some() {
                    if let Some(idx) = v.get("contentBlockIndex").and_then(|c| c.as_u64()) {
                        let primary = *self.primary_tool_index.get_or_insert(idx);
                        if idx != primary {
                            tool_args = None;
                        }
                    }
                }
                let reasoning_seen = event_type == "contentBlockDelta"
                    && v.pointer("/delta/reasoningContent")
                        .filter(|rc| !rc.is_null())
                        .is_some_and(|rc| {
                            rc.get("text")
                                .and_then(|t| t.as_str())
                                .is_some_and(|s| !s.is_empty())
                                || rc
                                    .get("redactedContent")
                                    .is_some_and(|r| !r.is_null() && r.as_str() != Some(""))
                        });
                if token.is_some() || tool_args.is_some() || reasoning_seen {
                    let mut event = InputUsage::empty().into_event(token, tool_args, None);
                    event.reasoning_seen = reasoning_seen;
                    if event.is_reasoning_only() {
                        if self.reasoning_emitted {
                            return Ok(());
                        }
                        self.reasoning_emitted = true;
                    }
                    self.pending.push_back(Ok(event));
                }
            }
            "messageStop" => self.completed = true,
            "metadata" => {
                if let Some(event) = bedrock_metadata_event(&v) {
                    self.pending.push_back(Ok(event));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

impl futures_util::Stream for BedrockStream {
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
                Poll::Ready(Some(Ok(chunk))) => {
                    let unconsumed = self.buf.len().saturating_sub(self.start);
                    if unconsumed.saturating_add(chunk.len()) > Self::MAX_BUFFER_BYTES {
                        self.upstream_done = true;
                        return Poll::Ready(Some(Err(Error::Protocol(format!(
                            "Bedrock event-stream buffer exceeded {} bytes",
                            Self::MAX_BUFFER_BYTES
                        )))));
                    }
                    self.buf.extend_from_slice(&chunk);
                    loop {
                        let window = &self.buf[self.start..];
                        if window.len() < 12 {
                            break;
                        }
                        let total = u32::from_be_bytes([window[0], window[1], window[2], window[3]])
                            as usize;
                        if !(16..=Self::MAX_BUFFER_BYTES).contains(&total) {
                            self.pending.push_back(Err(Error::Protocol(format!(
                                "event-stream: impossible total length {total}"
                            ))));
                            self.upstream_done = true;
                            break;
                        }
                        if window.len() < total {
                            if !self.prelude_checked {
                                if let Err(error) =
                                    crate::provider::event_stream::complete_frame_len(window)
                                {
                                    self.pending.push_back(Err(error));
                                    self.upstream_done = true;
                                    break;
                                }
                                self.prelude_checked = true;
                            }
                            break;
                        }
                        match crate::provider::event_stream::decode_frame(window) {
                            Ok((frame, used)) => {
                                self.start += used;
                                self.prelude_checked = false;
                                if let Err(error) = self.enqueue_frame(&frame) {
                                    self.pending.push_back(Err(error));
                                    self.upstream_done = true;
                                    break;
                                }
                            }
                            Err(error) => {
                                self.pending.push_back(Err(error));
                                self.upstream_done = true;
                                break;
                            }
                        }
                    }
                    self.compact();
                }
                Poll::Ready(Some(Err(e))) => {
                    self.upstream_done = true;
                    return Poll::Ready(Some(Err(Error::Stream(
                        crate::provider::request::format_reqwest_error(None, e),
                    ))));
                }
                Poll::Ready(None) => {
                    self.upstream_done = true;
                    if self.start < self.buf.len() || !self.completed {
                        self.pending.push_back(Err(Error::Protocol(
                            "Bedrock stream ended before a complete messageStop".into(),
                        )));
                    }
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::stream::EventStream;

    #[test]
    fn bedrock_stream_detects_reasoning_content_and_coalesces_repeats() {
        use crate::provider::event_stream::EventFrame;
        let mut stream = BedrockStream {
            stream: Box::pin(futures_util::stream::empty()),
            buf: Vec::new(),
            start: 0,
            prelude_checked: false,
            pending: std::collections::VecDeque::new(),
            upstream_done: false,
            completed: false,
            reasoning_emitted: false,
            primary_tool_index: None,
            timing: ServerTiming::default(),
        };
        let text_frame = EventFrame {
            event_type: "contentBlockDelta".into(),
            message_type: "event".into(),
            payload: br#"{"delta":{"reasoningContent":{"text":"thinking"}}}"#.to_vec(),
        };
        let redacted_frame = EventFrame {
            event_type: "contentBlockDelta".into(),
            message_type: "event".into(),
            payload: br#"{"delta":{"reasoningContent":{"redactedContent":"YWJj"}}}"#.to_vec(),
        };
        for _ in 0..10 {
            stream.enqueue_frame(&text_frame).expect("text reasoning");
            stream
                .enqueue_frame(&redacted_frame)
                .expect("redacted reasoning");
        }
        assert_eq!(
            stream.pending.len(),
            1,
            "repeated reasoning-only Bedrock frames must coalesce to one event"
        );
        let first = stream
            .pending
            .pop_front()
            .expect("one event")
            .expect("ok event");
        assert!(first.reasoning_seen);
        assert!(first.token.is_none());

        // Visible text delta still emits normally.
        let visible = EventFrame {
            event_type: "contentBlockDelta".into(),
            message_type: "event".into(),
            payload: br#"{"delta":{"text":"answer"}}"#.to_vec(),
        };
        stream.enqueue_frame(&visible).expect("visible delta");
        let tok = stream
            .pending
            .pop_front()
            .expect("visible event")
            .expect("ok visible");
        assert_eq!(tok.token.as_deref(), Some("answer"));
    }

    #[test]
    fn bedrock_stream_and_event_stream_return_captured_server_timing() {
        let timing = ServerTiming {
            processing_ms: Some(15.0),
            request_id: Some("amzn-bedrock-req-789".into()),
            ratelimit_remaining: Some("99".into()),
        };
        let bedrock = BedrockStream {
            stream: Box::pin(futures_util::stream::empty()),
            buf: Vec::new(),
            start: 0,
            prelude_checked: false,
            pending: std::collections::VecDeque::new(),
            upstream_done: false,
            completed: false,
            reasoning_emitted: false,
            primary_tool_index: None,
            timing,
        };
        assert_eq!(
            bedrock.server_timing().request_id.as_deref(),
            Some("amzn-bedrock-req-789")
        );
        let event_stream = EventStream::Bedrock(bedrock);
        let forwarded = event_stream.server_timing();
        assert_eq!(forwarded.processing_ms, Some(15.0));
        assert_eq!(
            forwarded.request_id.as_deref(),
            Some("amzn-bedrock-req-789")
        );
        assert_eq!(forwarded.ratelimit_remaining.as_deref(), Some("99"));
    }

    #[test]
    fn bedrock_content_block_start_emits_tool_name_only_for_tool_use() {
        use crate::provider::event_stream::EventFrame;
        let mut stream = BedrockStream {
            stream: Box::pin(futures_util::stream::empty()),
            buf: Vec::new(),
            start: 0,
            prelude_checked: false,
            pending: std::collections::VecDeque::new(),
            upstream_done: false,
            completed: false,
            reasoning_emitted: false,
            primary_tool_index: None,
            timing: ServerTiming::default(),
        };
        let non_tool = EventFrame {
            event_type: "contentBlockStart".into(),
            message_type: "event".into(),
            payload: br#"{"contentBlockIndex":0,"start":{}}"#.to_vec(),
        };
        stream.enqueue_frame(&non_tool).expect("non-tool start");
        assert!(
            stream.pending.is_empty(),
            "non-tool contentBlockStart must not emit an event"
        );

        let tool_start = EventFrame {
            event_type: "contentBlockStart".into(),
            message_type: "event".into(),
            payload: br#"{"contentBlockIndex":1,"start":{"toolUse":{"toolUseId":"id1","name":"get_weather"}}}"#.to_vec(),
        };
        stream.enqueue_frame(&tool_start).expect("tool start");
        assert_eq!(stream.pending.len(), 1);
        let ev = stream
            .pending
            .pop_front()
            .expect("tool event")
            .expect("ok event");
        assert_eq!(ev.tool_name.as_deref(), Some("get_weather"));
        assert!(ev.token.is_none());
        assert!(ev.tool_args.is_none());

        // Tool args for the primary block (index 1) pass through, while parallel
        // tool block index 2 (both start and input delta) is ignored.
        let args1 = EventFrame {
            event_type: "contentBlockDelta".into(),
            message_type: "event".into(),
            payload:
                br#"{"contentBlockIndex":1,"delta":{"toolUse":{"input":"{\"city\":\"Paris\"}"}}}"#
                    .to_vec(),
        };
        stream.enqueue_frame(&args1).expect("primary args");
        let tool2_start = EventFrame {
            event_type: "contentBlockStart".into(),
            message_type: "event".into(),
            payload: br#"{"contentBlockIndex":2,"start":{"toolUse":{"toolUseId":"id2","name":"get_time"}}}"#.to_vec(),
        };
        let tool2_args = EventFrame {
            event_type: "contentBlockDelta".into(),
            message_type: "event".into(),
            payload: br#"{"contentBlockIndex":2,"delta":{"toolUse":{"input":"{\"tz\":\"UTC\"}"}}}"#
                .to_vec(),
        };
        stream.enqueue_frame(&tool2_start).expect("parallel start");
        stream.enqueue_frame(&tool2_args).expect("parallel args");
        assert_eq!(stream.pending.len(), 1);
        let ev_args = stream
            .pending
            .pop_front()
            .expect("primary args event")
            .expect("ok args");
        assert_eq!(ev_args.tool_args.as_deref(), Some("{\"city\":\"Paris\"}"));
    }
}
