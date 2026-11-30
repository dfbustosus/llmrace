//! Streaming event types and decoders: [`EventStream`], the HTTP SSE
//! stream, per-wire payload decoding, Amazon Bedrock event-stream decoding,
//! and the deterministic mock stream.

mod bedrock;
mod decode;
mod mock;
mod sse;

use crate::error::Result;
use std::pin::Pin;
use std::task::Poll;

pub use bedrock::BedrockStream;
pub use decode::decode_payload;
pub(in crate::provider) use decode::decode_value;
pub use mock::MockStream;
pub use sse::SseStream;

/// One decoded streaming event.
#[derive(Debug, Clone, Default)]
pub struct StreamEvent {
    /// A generated text fragment, when this event carries one.
    pub token: Option<String>,
    /// A tool-call function name, when this event introduces a tool call.
    pub tool_name: Option<String>,
    /// A tool-call argument JSON fragment, when this event carries one.
    pub tool_args: Option<String>,
    /// Provider-reported completion token count, when available.
    pub completion_tokens: Option<u64>,
    /// Provider-reported prompt token count, when this event carries usage.
    ///
    /// This is the full input count: uncached tokens plus cache reads and
    /// cache writes. It includes a system prompt and tool schemas. Anthropic
    /// and Bedrock report those buckets separately, and the decoder adds
    /// them up so `prompt_tokens` means the same thing on every wire.
    /// `None` on ordinary token deltas.
    pub prompt_tokens: Option<u64>,
    /// Tokens billed at the cache-read rate. A subset of [`Self::prompt_tokens`].
    pub cache_read_tokens: Option<u64>,
    /// Tokens billed at the short cache-write rate (Anthropic's 5-minute
    /// write, or the whole write when the payload does not split TTLs).
    /// A subset of [`Self::prompt_tokens`], disjoint from the read bucket.
    pub cache_write_tokens: Option<u64>,
    /// Tokens billed at the 1-hour cache-write rate, when the payload
    /// distinguishes that TTL. A subset of [`Self::prompt_tokens`].
    pub cache_write_1h_tokens: Option<u64>,
    /// Provider-reported reasoning tokens (`thoughtsTokenCount`, OpenAI
    /// `reasoning_tokens`). `None` when the provider sent no count.
    pub reasoning_tokens: Option<u64>,
    /// `true` when [`Self::reasoning_tokens`] is billed on top of
    /// [`Self::completion_tokens`]. Gemini thoughts are separate.
    /// OpenAI `completion_tokens` already includes reasoning.
    pub reasoning_billed_separately: bool,
    /// `true` when hidden reasoning/thinking activity was present in this frame;
    /// by itself never starts the TTFT clock.
    pub reasoning_seen: bool,
    /// Provider-reported end-to-end server duration (prefill + generation) in
    /// milliseconds when available (e.g., Bedrock `metadata.metrics.latencyMs`),
    /// distinct from pre-stream [`ServerTiming::processing_ms`].
    pub server_total_ms: Option<f64>,
}

impl StreamEvent {
    pub(in crate::provider) fn has_payload(&self) -> bool {
        self.token.is_some()
            || self.tool_name.is_some()
            || self.tool_args.is_some()
            || self.completion_tokens.is_some()
            || self.prompt_tokens.is_some()
            || self.cache_read_tokens.is_some()
            || self.cache_write_tokens.is_some()
            || self.cache_write_1h_tokens.is_some()
            || self.reasoning_tokens.is_some()
            || self.server_total_ms.is_some()
    }

    pub(in crate::provider) fn is_reasoning_only(&self) -> bool {
        self.reasoning_seen && !self.has_payload()
    }
}

/// Provider-reported timing and identity metadata from response headers.
#[derive(Debug, Clone, Default)]
pub struct ServerTiming {
    /// Server-side processing time in ms (OpenAI: `openai-processing-ms`).
    pub processing_ms: Option<f64>,
    /// Provider request ID (`x-request-id`, or AWS `x-amzn-requestid`).
    pub request_id: Option<String>,
    /// Remaining rate-limit requests (`x-ratelimit-remaining-requests`).
    pub ratelimit_remaining: Option<String>,
}

fn extract_server_timing_from_headers(headers: &reqwest::header::HeaderMap) -> ServerTiming {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let processing_ms = header("openai-processing-ms")
        .or_else(|| header("x-processing-time-ms"))
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0);
    ServerTiming {
        processing_ms,
        request_id: header("x-request-id").or_else(|| header("x-amzn-requestid")),
        ratelimit_remaining: header("x-ratelimit-remaining-requests"),
    }
}

pub(in crate::provider) fn extract_server_timing(resp: &reqwest::Response) -> ServerTiming {
    extract_server_timing_from_headers(resp.headers())
}

/// The stream returned by [`super::stream_completion`].
///
/// A named enum instead of a boxed trait object so that common cases avoid
/// virtual dispatch and the type is `Unpin + Send` by construction.
pub enum EventStream {
    /// Deterministic mock provider stream.
    Mock(MockStream),
    /// HTTP SSE stream.
    Http(SseStream),
    /// Amazon Bedrock binary event-stream.
    Bedrock(BedrockStream),
    /// Native Ollama NDJSON stream.
    Ndjson(super::ndjson::NdjsonStream),
}

impl EventStream {
    /// Returns provider-reported timing and identity metadata captured
    /// from the HTTP response headers, when available.
    pub fn server_timing(&self) -> ServerTiming {
        match self {
            EventStream::Http(s) => s.server_timing(),
            EventStream::Bedrock(s) => s.server_timing(),
            EventStream::Ndjson(s) => s.server_timing(),
            EventStream::Mock(_) => ServerTiming::default(),
        }
    }
}

impl futures_util::Stream for EventStream {
    type Item = Result<StreamEvent>;

    fn poll_next(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> Poll<Option<Self::Item>> {
        match &mut *self {
            EventStream::Mock(s) => Pin::new(s).poll_next(cx),
            EventStream::Http(s) => Pin::new(s).poll_next(cx),
            EventStream::Bedrock(s) => Pin::new(s).poll_next(cx),
            EventStream::Ndjson(s) => Pin::new(s).poll_next(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_server_timing_falls_back_to_amzn_request_id() {
        let mut amzn_only = reqwest::header::HeaderMap::new();
        amzn_only.insert(
            reqwest::header::HeaderName::from_static("x-amzn-requestid"),
            reqwest::header::HeaderValue::from_static("amzn-req-123"),
        );
        amzn_only.insert(
            reqwest::header::HeaderName::from_static("x-processing-time-ms"),
            reqwest::header::HeaderValue::from_static("42.5"),
        );
        let timing = extract_server_timing_from_headers(&amzn_only);
        assert_eq!(timing.request_id.as_deref(), Some("amzn-req-123"));
        assert_eq!(timing.processing_ms, Some(42.5));

        // x-request-id takes precedence when both are present.
        let mut both = amzn_only;
        both.insert(
            reqwest::header::HeaderName::from_static("x-request-id"),
            reqwest::header::HeaderValue::from_static("std-req-456"),
        );
        let timing = extract_server_timing_from_headers(&both);
        assert_eq!(timing.request_id.as_deref(), Some("std-req-456"));
    }
}
