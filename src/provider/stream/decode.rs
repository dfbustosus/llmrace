//! Per-wire streaming payload decoders and input-usage normalization.

use super::StreamEvent;
use crate::provider::spec::Wire;

/// Input-side usage, normalized so every cache bucket is a subset of
/// `prompt_tokens`.
pub(super) struct InputUsage {
    prompt_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    cache_write_tokens: Option<u64>,
    cache_write_1h_tokens: Option<u64>,
}

impl InputUsage {
    pub(super) fn empty() -> Self {
        InputUsage {
            prompt_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            cache_write_1h_tokens: None,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.prompt_tokens.is_none()
            && self.cache_read_tokens.is_none()
            && self.cache_write_tokens.is_none()
            && self.cache_write_1h_tokens.is_none()
    }

    pub(super) fn into_event(
        self,
        token: Option<String>,
        tool_args: Option<String>,
        completion_tokens: Option<u64>,
    ) -> StreamEvent {
        StreamEvent {
            token,
            tool_name: None,
            tool_args,
            completion_tokens,
            prompt_tokens: self.prompt_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens,
            cache_write_1h_tokens: self.cache_write_1h_tokens,
            reasoning_tokens: None,
            reasoning_billed_separately: false,
            reasoning_seen: false,
            server_total_ms: None,
        }
    }
}

pub(super) fn bounded_tool_name(raw: Option<&str>) -> Option<String> {
    let s = raw?;
    let slice = crate::util::truncate_utf8_bytes(s, crate::tools::MAX_TOOL_NAME_BYTES);
    (!slice.is_empty()).then(|| slice.to_string())
}

fn json_u64(value: Option<&serde_json::Value>) -> Option<u64> {
    value.and_then(serde_json::Value::as_u64)
}

fn field_u64(obj: &serde_json::Value, names: &[&str]) -> Option<u64> {
    names.iter().find_map(|name| json_u64(obj.get(*name)))
}

/// OpenAI's `prompt_tokens` already includes `cached_tokens`.
/// DeepSeek reports the same cache-hit bucket as `prompt_cache_hit_tokens`.
fn openai_input(v: &serde_json::Value) -> InputUsage {
    InputUsage {
        prompt_tokens: json_u64(v.pointer("/usage/prompt_tokens")),
        cache_read_tokens: json_u64(v.pointer("/usage/prompt_tokens_details/cached_tokens"))
            .or_else(|| json_u64(v.pointer("/usage/prompt_cache_hit_tokens"))),
        cache_write_tokens: None,
        cache_write_1h_tokens: None,
    }
}

/// Anthropic's `input_tokens` excludes cache reads and cache writes.
/// The split ephemeral fields win over the combined creation count so a
/// 1-hour write is not also billed as a 5-minute write.
fn anthropic_usage(usage: &serde_json::Value) -> InputUsage {
    let uncached = field_u64(usage, &["input_tokens"]);
    let cache_read = field_u64(usage, &["cache_read_input_tokens"]);
    let write_5m = json_u64(usage.pointer("/cache_creation/ephemeral_5m_input_tokens"));
    let write_1h = json_u64(usage.pointer("/cache_creation/ephemeral_1h_input_tokens"));
    let write_total = field_u64(usage, &["cache_creation_input_tokens"]);
    let (cache_write, cache_write_1h) = if write_5m.is_some() || write_1h.is_some() {
        (write_5m, write_1h)
    } else {
        (write_total, None)
    };
    summed_input(uncached, cache_read, cache_write, cache_write_1h)
}

fn anthropic_input(v: &serde_json::Value) -> InputUsage {
    let from_message = v.pointer("/message/usage").map(anthropic_usage);
    let from_usage = v.get("usage").map(anthropic_usage);
    match (from_message, from_usage) {
        (Some(message), Some(usage)) => {
            if message.prompt_tokens.is_some() {
                message
            } else {
                usage
            }
        }
        (Some(message), None) => message,
        (None, Some(usage)) => usage,
        (None, None) => InputUsage::empty(),
    }
}

/// Gemini's `promptTokenCount` already includes `cachedContentTokenCount`.
fn gemini_input(v: &serde_json::Value) -> InputUsage {
    InputUsage {
        prompt_tokens: json_u64(v.pointer("/usageMetadata/promptTokenCount")),
        cache_read_tokens: json_u64(v.pointer("/usageMetadata/cachedContentTokenCount")),
        cache_write_tokens: None,
        cache_write_1h_tokens: None,
    }
}

/// Bedrock Converse follows Anthropic: `inputTokens` excludes the cache
/// buckets. Cache fields are added into the prompt total only when present.
fn bedrock_input(usage: &serde_json::Value) -> InputUsage {
    let uncached = field_u64(usage, &["inputTokens", "input_tokens"]);
    let cache_read = field_u64(usage, &["cacheReadInputTokens", "cache_read_input_tokens"]);
    let cache_write = field_u64(
        usage,
        &["cacheWriteInputTokens", "cache_write_input_tokens"],
    );
    summed_input(uncached, cache_read, cache_write, None)
}

fn valid_server_total_ms(ms: f64) -> Option<f64> {
    (ms.is_finite() && (0.0..=86_400_000.0).contains(&ms)).then_some(ms)
}

pub(super) fn bedrock_metadata_event(v: &serde_json::Value) -> Option<StreamEvent> {
    let (input, completion) = match v.get("usage") {
        Some(usage) => (
            bedrock_input(usage),
            field_u64(usage, &["outputTokens", "output_tokens"]),
        ),
        None => (InputUsage::empty(), None),
    };
    let server_total_ms = v
        .pointer("/metrics/latencyMs")
        .and_then(serde_json::Value::as_f64)
        .and_then(valid_server_total_ms);
    if completion.is_none() && input.is_empty() && server_total_ms.is_none() {
        return None;
    }
    let mut event = input.into_event(None, None, completion);
    event.server_total_ms = server_total_ms;
    Some(event)
}

fn summed_input(
    uncached: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    cache_write_1h: Option<u64>,
) -> InputUsage {
    let any = uncached.is_some()
        || cache_read.is_some()
        || cache_write.is_some()
        || cache_write_1h.is_some();
    let prompt_tokens = if any {
        Some(
            uncached
                .unwrap_or(0)
                .saturating_add(cache_read.unwrap_or(0))
                .saturating_add(cache_write.unwrap_or(0))
                .saturating_add(cache_write_1h.unwrap_or(0)),
        )
    } else {
        None
    };
    InputUsage {
        prompt_tokens,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
        cache_write_1h_tokens: cache_write_1h,
    }
}

/// Decodes one SSE `data:` payload or NDJSON line into a [`StreamEvent`] for
/// the given wire.
///
/// Returns `None` for control payloads (`[DONE]`, keepalives) or unrecognized
/// events.
pub fn decode_payload(payload: &str, wire: Wire) -> Option<StreamEvent> {
    if payload == "[DONE]" {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(payload).ok()?;
    decode_value(&v, wire)
}

pub(in crate::provider) fn decode_value(v: &serde_json::Value, wire: Wire) -> Option<StreamEvent> {
    match wire {
        Wire::OpenAiCompat => {
            let token = v
                .pointer("/choices/0/delta/content")
                .and_then(|c| c.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let primary_tc = v.pointer("/choices/0/delta/tool_calls/0").filter(|obj| {
                obj.get("index")
                    .and_then(serde_json::Value::as_u64)
                    .is_none_or(|i| i == 0)
            });
            let tool_name = bounded_tool_name(
                primary_tc
                    .and_then(|o| o.pointer("/function/name"))
                    .and_then(|c| c.as_str()),
            );
            let tool_args = primary_tc
                .and_then(|o| o.pointer("/function/arguments"))
                .and_then(|c| c.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let reasoning_seen = v
                .pointer("/choices/0/delta/reasoning_content")
                .and_then(|c| c.as_str())
                .is_some_and(|s| !s.is_empty())
                || v.pointer("/choices/0/delta/reasoning")
                    .and_then(|c| c.as_str())
                    .is_some_and(|s| !s.is_empty());
            let usage = json_u64(v.pointer("/usage/completion_tokens"));
            let mut event = openai_input(v).into_event(token, tool_args, usage);
            event.tool_name = tool_name;
            // Already inside completion_tokens, so it is recorded and not
            // added to the bill a second time.
            event.reasoning_tokens =
                json_u64(v.pointer("/usage/completion_tokens_details/reasoning_tokens"));
            event.reasoning_seen = reasoning_seen;
            Some(event)
        }
        Wire::Anthropic => {
            let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
            match kind {
                "content_block_start" => {
                    if v.pointer("/content_block/type").and_then(|t| t.as_str()) != Some("tool_use")
                    {
                        return None;
                    }
                    let tool_name = bounded_tool_name(
                        v.pointer("/content_block/name").and_then(|n| n.as_str()),
                    )?;
                    Some(StreamEvent {
                        tool_name: Some(tool_name),
                        ..StreamEvent::default()
                    })
                }
                "content_block_delta" => {
                    let token = v
                        .pointer("/delta/text")
                        .and_then(|c| c.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let tool_args = v
                        .pointer("/delta/partial_json")
                        .and_then(|c| c.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    // A signature closes every thinking block, including ones
                    // whose text the API leaves out.
                    let reasoning_seen = matches!(
                        v.pointer("/delta/type").and_then(|c| c.as_str()),
                        Some("thinking_delta" | "signature_delta")
                    ) || v
                        .pointer("/delta/thinking")
                        .and_then(|c| c.as_str())
                        .is_some_and(|s| !s.is_empty());
                    let mut event = InputUsage::empty().into_event(token, tool_args, None);
                    event.reasoning_seen = reasoning_seen;
                    Some(event)
                }
                "message_start" | "message_delta" => {
                    let input = anthropic_input(v);
                    let completion_tokens = json_u64(v.pointer("/usage/output_tokens"))
                        .or_else(|| json_u64(v.pointer("/message/usage/output_tokens")));
                    if input.prompt_tokens.is_none() && completion_tokens.is_none() {
                        return None;
                    }
                    Some(input.into_event(None, None, completion_tokens))
                }
                _ => None,
            }
        }
        Wire::Gemini | Wire::Vertex => {
            let mut text_out = String::new();
            let mut tool_name: Option<String> = None;
            let mut tool_args: Option<String> = None;
            let mut reasoning_seen = false;
            if let Some(parts) = v
                .pointer("/candidates/0/content/parts")
                .and_then(serde_json::Value::as_array)
            {
                for part in parts {
                    if part.get("thought").and_then(serde_json::Value::as_bool) == Some(true) {
                        reasoning_seen = true;
                        continue;
                    }
                    if let Some(t) = part.get("text").and_then(serde_json::Value::as_str) {
                        text_out.push_str(t);
                    }
                    if tool_name.is_none() && tool_args.is_none() {
                        if let Some(fc) = part.get("functionCall") {
                            tool_name = bounded_tool_name(
                                fc.get("name").and_then(serde_json::Value::as_str),
                            );
                            if let Some(args) = fc.get("args").filter(|a| a.is_object()) {
                                tool_args = Some(args.to_string());
                            }
                        }
                    }
                }
            }
            let token = (!text_out.is_empty()).then_some(text_out);
            let usage = json_u64(v.pointer("/usageMetadata/candidatesTokenCount"));
            let input = gemini_input(v);
            // Thoughts are billed as output and are not inside candidatesTokenCount.
            let thoughts = json_u64(v.pointer("/usageMetadata/thoughtsTokenCount"));
            if token.is_none()
                && usage.is_none()
                && tool_name.is_none()
                && tool_args.is_none()
                && input.is_empty()
                && thoughts.is_none()
                && !reasoning_seen
            {
                return None;
            }
            let mut event = input.into_event(token, tool_args, usage);
            event.tool_name = tool_name;
            event.reasoning_tokens = thoughts;
            event.reasoning_billed_separately = thoughts.is_some();
            event.reasoning_seen = reasoning_seen;
            Some(event)
        }
        Wire::Cohere => {
            let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
            let is_primary_index = v
                .get("index")
                .and_then(serde_json::Value::as_u64)
                .is_none_or(|i| i == 0);
            let token = v
                .pointer("/delta/message/content/text")
                .and_then(|c| c.as_str())
                .or_else(|| {
                    if v.get("event_type").and_then(|e| e.as_str()) == Some("text-generation") {
                        v.get("text").and_then(|c| c.as_str())
                    } else {
                        None
                    }
                })
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let tool_name = if kind == "tool-call-start" && is_primary_index {
                bounded_tool_name(
                    v.pointer("/delta/message/tool_calls/function/name")
                        .or_else(|| v.pointer("/delta/message/tool_calls/0/function/name"))
                        .and_then(|c| c.as_str()),
                )
            } else {
                None
            };
            let tool_args = if kind == "tool-call-delta" && is_primary_index {
                v.pointer("/delta/message/tool_calls/function/arguments")
                    .or_else(|| v.pointer("/delta/message/tool_calls/0/function/arguments"))
                    .and_then(|c| c.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            } else {
                None
            };
            let usage = json_u64(v.pointer("/delta/usage/billed_units/output_tokens"))
                .or_else(|| json_u64(v.pointer("/response/meta/billed_units/output_tokens")))
                .or_else(|| json_u64(v.pointer("/usage/tokens/output_tokens")));
            let prompt_tokens = json_u64(v.pointer("/delta/usage/billed_units/input_tokens"))
                .or_else(|| json_u64(v.pointer("/response/meta/billed_units/input_tokens")))
                .or_else(|| json_u64(v.pointer("/usage/tokens/input_tokens")));
            let input = InputUsage {
                prompt_tokens,
                ..InputUsage::empty()
            };
            if token.is_none()
                && tool_name.is_none()
                && tool_args.is_none()
                && usage.is_none()
                && input.is_empty()
            {
                return None;
            }
            let mut event = input.into_event(token, tool_args, usage);
            event.tool_name = tool_name;
            Some(event)
        }
        Wire::OpenAiResponses => {
            let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
            match kind {
                "response.output_text.delta" => {
                    let token = v
                        .get("delta")
                        .and_then(|c| c.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    token.map(|token| InputUsage::empty().into_event(Some(token), None, None))
                }
                "response.output_item.added" => {
                    if v.pointer("/item/type").and_then(|t| t.as_str()) != Some("function_call") {
                        return None;
                    }
                    let tool_name =
                        bounded_tool_name(v.pointer("/item/name").and_then(|n| n.as_str()))?;
                    Some(StreamEvent {
                        tool_name: Some(tool_name),
                        ..StreamEvent::default()
                    })
                }
                "response.function_call_arguments.delta" => {
                    let args = v
                        .get("delta")
                        .and_then(|c| c.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    args.map(|args| InputUsage::empty().into_event(None, Some(args), None))
                }
                "response.reasoning_summary_text.delta"
                | "response.reasoning_text.delta"
                | "response.reasoning.delta" => Some(StreamEvent {
                    reasoning_seen: true,
                    ..StreamEvent::default()
                }),
                "response.completed" | "response.incomplete" => {
                    let usage = &v["response"]["usage"];
                    let input = InputUsage {
                        prompt_tokens: json_u64(usage.get("input_tokens")),
                        cache_read_tokens: json_u64(
                            usage.pointer("/input_tokens_details/cached_tokens"),
                        ),
                        cache_write_tokens: None,
                        cache_write_1h_tokens: None,
                    };
                    let completion = json_u64(usage.get("output_tokens"));
                    if input.prompt_tokens.is_none() && completion.is_none() {
                        return None;
                    }
                    // Already inside output_tokens, so it is recorded and
                    // not added to the bill a second time.
                    let mut event = input.into_event(None, None, completion);
                    event.reasoning_tokens =
                        json_u64(usage.pointer("/output_tokens_details/reasoning_tokens"));
                    Some(event)
                }
                _ => None,
            }
        }
        Wire::Ollama => {
            let token = v
                .pointer("/message/content")
                .and_then(|c| c.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let reasoning_seen = v
                .pointer("/message/thinking")
                .and_then(|c| c.as_str())
                .is_some_and(|s| !s.is_empty());
            let tool_name = bounded_tool_name(
                v.pointer("/message/tool_calls/0/function/name")
                    .and_then(|c| c.as_str()),
            );
            let tool_args = v
                .pointer("/message/tool_calls/0/function/arguments")
                .and_then(|a| {
                    if a.is_object() {
                        Some(a.to_string())
                    } else {
                        a.as_str().filter(|s| !s.is_empty()).map(str::to_string)
                    }
                });
            let input = InputUsage {
                prompt_tokens: json_u64(v.get("prompt_eval_count")),
                ..InputUsage::empty()
            };
            let completion_tokens = json_u64(v.get("eval_count"));
            let server_total_ms = json_u64(v.get("total_duration"))
                .filter(|&ns| ns <= 86_400_000_000_000)
                .and_then(|ns| valid_server_total_ms(ns as f64 / 1_000_000.0));
            let mut event = input.into_event(token, tool_args, completion_tokens);
            event.tool_name = tool_name;
            event.reasoning_seen = reasoning_seen;
            event.server_total_ms = server_total_ms;
            if !event.has_payload() && !event.reasoning_seen {
                return None;
            }
            Some(event)
        }
        Wire::Bedrock | Wire::Mock => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bedrock_metadata_adds_cache_tokens_onto_uncached_input() {
        let event = bedrock_metadata_event(&serde_json::json!({
            "usage": {
                "inputTokens": 100,
                "outputTokens": 20,
                "cacheReadInputTokens": 400,
                "cacheWriteInputTokens": 25
            }
        }))
        .expect("metadata event");
        assert_eq!(event.prompt_tokens, Some(525));
        assert_eq!(event.cache_read_tokens, Some(400));
        assert_eq!(event.cache_write_tokens, Some(25));
        assert_eq!(event.cache_write_1h_tokens, None);
        assert_eq!(event.completion_tokens, Some(20));
    }

    #[test]
    fn cohere_v2_tool_call_delta_decodes_arguments() {
        let payload = r#"{"type":"tool-call-delta","index":0,"delta":{"message":{"tool_calls":{"function":{"arguments":"{\"city\":\"Paris\"}"}}}}}"#;
        let event = decode_payload(payload, Wire::Cohere).expect("cohere tool delta");
        assert_eq!(event.tool_args.as_deref(), Some(r#"{"city":"Paris"}"#));
        assert!(event.token.is_none());
    }

    #[test]
    fn gemini_and_vertex_skip_thought_parts_and_keep_all_visible_parts() {
        // Pure thought part must not emit visible token text (nor trigger TTFT),
        // while flagging reasoning_seen so budget exhaustion can be diagnosed.
        let thought_only =
            r#"{"candidates":[{"content":{"parts":[{"text":"internal chain","thought":true}]}}]}"#;
        for wire in [Wire::Gemini, Wire::Vertex] {
            let ev = decode_payload(thought_only, wire).expect("thought-only event");
            assert!(ev.token.is_none());
            assert!(ev.tool_args.is_none());
            assert!(ev.reasoning_seen);
        }

        // Thought part followed by multiple visible text parts concatenates visible parts only.
        let mixed = r#"{"candidates":[{"content":{"parts":[{"text":"secret","thought":true},{"text":"Hello"},{"text":", world"}]}}]}"#;
        for wire in [Wire::Gemini, Wire::Vertex] {
            let ev = decode_payload(mixed, wire).expect("mixed parts");
            assert_eq!(ev.token.as_deref(), Some("Hello, world"));
            assert!(ev.reasoning_seen);
        }

        // Thought part followed by functionCall still extracts tool_args.
        let thought_and_tool = r#"{"candidates":[{"content":{"parts":[{"text":"plan","thought":true},{"functionCall":{"name":"get_weather","args":{"city":"Paris"}}}]}}]}"#;
        let ev = decode_payload(thought_and_tool, Wire::Vertex).expect("tool call after thought");
        assert!(ev.token.is_none());
        assert_eq!(ev.tool_args.as_deref(), Some(r#"{"city":"Paris"}"#));
        assert!(ev.reasoning_seen);
    }

    #[test]
    fn deepseek_prompt_cache_hit_tokens_maps_to_cache_read_tokens() {
        let deepseek = r#"{"choices":[],"usage":{"prompt_tokens":1000,"completion_tokens":50,"prompt_cache_hit_tokens":800}}"#;
        let ev = decode_payload(deepseek, Wire::OpenAiCompat).expect("deepseek usage");
        assert_eq!(ev.prompt_tokens, Some(1000));
        assert_eq!(ev.cache_read_tokens, Some(800));
        assert_eq!(ev.completion_tokens, Some(50));

        // OpenAI prompt_tokens_details.cached_tokens takes precedence if both exist.
        let both = r#"{"choices":[],"usage":{"prompt_tokens":1000,"prompt_tokens_details":{"cached_tokens":600},"prompt_cache_hit_tokens":800}}"#;
        let ev = decode_payload(both, Wire::OpenAiCompat).expect("both");
        assert_eq!(ev.cache_read_tokens, Some(600));
    }

    #[test]
    fn reasoning_deltas_flag_reasoning_seen_without_starting_ttft_across_wires() {
        // OpenAI-compatible reasoning_content and reasoning fields
        for payload in [
            r#"{"choices":[{"delta":{"reasoning_content":"step 1"}}]}"#,
            r#"{"choices":[{"delta":{"reasoning":"step 1"}}]}"#,
        ] {
            let ev = decode_payload(payload, Wire::OpenAiCompat).expect("openai reasoning");
            assert!(ev.token.is_none());
            assert!(ev.tool_args.is_none());
            assert!(ev.reasoning_seen);
        }

        // OpenAI Responses reasoning event types
        for kind in [
            "response.reasoning_summary_text.delta",
            "response.reasoning_text.delta",
            "response.reasoning.delta",
        ] {
            let payload = format!(r#"{{"type":"{kind}","delta":"thinking"}}"#);
            let ev = decode_payload(&payload, Wire::OpenAiResponses).expect("responses reasoning");
            assert!(ev.token.is_none());
            assert!(ev.tool_args.is_none());
            assert!(ev.reasoning_seen);
        }

        // Anthropic thinking_delta and delta.thinking
        for payload in [
            r#"{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"hmm"}}"#,
            r#"{"type":"content_block_delta","delta":{"thinking":"hmm"}}"#,
            r#"{"type":"content_block_delta","delta":{"type":"signature_delta","signature":"EqQB"}}"#,
        ] {
            let ev = decode_payload(payload, Wire::Anthropic).expect("anthropic thinking");
            assert!(ev.token.is_none());
            assert!(ev.tool_args.is_none());
            assert!(ev.reasoning_seen);
        }
    }

    #[test]
    fn bedrock_metadata_parses_latency_ms_independently_and_validates_bounds() {
        // Usage + valid latencyMs
        let both = bedrock_metadata_event(&serde_json::json!({
            "usage": {"inputTokens": 50, "outputTokens": 10},
            "metrics": {"latencyMs": 1234.5}
        }))
        .expect("both");
        assert_eq!(both.prompt_tokens, Some(50));
        assert_eq!(both.completion_tokens, Some(10));
        assert_eq!(both.server_total_ms, Some(1234.5));

        // Metrics-only (missing usage)
        let metrics_only = bedrock_metadata_event(&serde_json::json!({
            "metrics": {"latencyMs": 420}
        }))
        .expect("metrics only");
        assert_eq!(metrics_only.prompt_tokens, None);
        assert_eq!(metrics_only.completion_tokens, None);
        assert_eq!(metrics_only.server_total_ms, Some(420.0));

        // Invalid latencyMs values are rejected (and return None when usage is absent)
        for bad in [
            serde_json::json!(-5.0),
            serde_json::json!(1e308),
            serde_json::json!(86_400_001.0),
            serde_json::json!("1234"),
            serde_json::json!(null),
        ] {
            assert!(
                bedrock_metadata_event(&serde_json::json!({"metrics": {"latencyMs": bad}}))
                    .is_none(),
                "expected None for bad latencyMs={bad}"
            );
            // When usage is present, bad latencyMs is ignored while usage is kept.
            let with_usage = bedrock_metadata_event(&serde_json::json!({
                "usage": {"outputTokens": 5},
                "metrics": {"latencyMs": bad}
            }))
            .expect("usage survives bad latencyMs");
            assert_eq!(with_usage.completion_tokens, Some(5));
            assert_eq!(with_usage.server_total_ms, None);
        }
    }

    #[test]
    fn ollama_native_decodes_text_thinking_tools_usage_and_validates_duration() {
        // Text delta
        let delta =
            r#"{"model":"llama3.2","message":{"role":"assistant","content":"Hello"},"done":false}"#;
        let ev = decode_payload(delta, Wire::Ollama).expect("text delta");
        assert_eq!(ev.token.as_deref(), Some("Hello"));
        assert!(ev.tool_args.is_none());
        assert!(!ev.reasoning_seen);
        assert!(ev.server_total_ms.is_none());

        // Thinking-only delta must never populate token/tool_args or start TTFT
        let thinking = r#"{"model":"qwen3","message":{"role":"assistant","content":"","thinking":"step 1"},"done":false}"#;
        let ev = decode_payload(thinking, Wire::Ollama).expect("thinking delta");
        assert!(ev.token.is_none());
        assert!(ev.tool_args.is_none());
        assert!(ev.reasoning_seen);
        assert!(ev.is_reasoning_only());

        // Tool call with JSON object arguments
        let tool_obj = r#"{"model":"llama3.2","message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"get_weather","arguments":{"city":"Paris"}}}]},"done":false}"#;
        let ev = decode_payload(tool_obj, Wire::Ollama).expect("tool object");
        assert!(ev.token.is_none());
        assert_eq!(ev.tool_args.as_deref(), Some(r#"{"city":"Paris"}"#));

        // Tool call with JSON string arguments
        let tool_str = r#"{"model":"llama3.2","message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"get_weather","arguments":"{\"city\":\"Lyon\"}"}}]},"done":false}"#;
        let ev = decode_payload(tool_str, Wire::Ollama).expect("tool string");
        assert_eq!(ev.tool_args.as_deref(), Some(r#"{"city":"Lyon"}"#));

        // Empty tool arguments string still emits tool_name for zero-arg tool calls
        let tool_empty = r#"{"model":"llama3.2","message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"get_weather","arguments":""}}]},"done":false}"#;
        let ev = decode_payload(tool_empty, Wire::Ollama).expect("tool name event");
        assert_eq!(ev.tool_name.as_deref(), Some("get_weather"));
        assert!(ev.tool_args.is_none());

        // Final done frame with usage and nanosecond total_duration
        let done = r#"{"model":"llama3.2","message":{"role":"assistant","content":""},"done":true,"prompt_eval_count":42,"eval_count":17,"total_duration":1250500000}"#;
        let ev = decode_payload(done, Wire::Ollama).expect("done frame");
        assert!(ev.token.is_none());
        assert_eq!(ev.prompt_tokens, Some(42));
        assert_eq!(ev.completion_tokens, Some(17));
        assert_eq!(ev.server_total_ms, Some(1250.5));

        // Negative, float, string, null, or >24h total_duration values are rejected
        for bad in [
            serde_json::json!(-100),
            serde_json::json!(1234.5),
            serde_json::json!("1000000"),
            serde_json::json!(null),
            serde_json::json!(86_400_000_000_001_u64),
            serde_json::json!(u64::MAX),
        ] {
            let only_bad = serde_json::json!({
                "message": {"role": "assistant", "content": ""},
                "done": true,
                "total_duration": bad
            });
            assert!(
                decode_value(&only_bad, Wire::Ollama).is_none(),
                "expected None for bad total_duration={bad}"
            );
            let with_usage = serde_json::json!({
                "message": {"role": "assistant", "content": ""},
                "done": true,
                "eval_count": 9,
                "total_duration": bad
            });
            let ev = decode_value(&with_usage, Wire::Ollama).expect("usage survives bad duration");
            assert_eq!(ev.completion_tokens, Some(9));
            assert!(ev.server_total_ms.is_none());
        }

        // Empty content and empty thinking yields None
        let empty = r#"{"model":"llama3.2","message":{"role":"assistant","content":"","thinking":""},"done":false}"#;
        assert!(decode_payload(empty, Wire::Ollama).is_none());
    }

    #[test]
    fn tool_name_decoding_across_all_sse_and_ndjson_wires_filters_parallel_calls() {
        // OpenAI Compat: index 0 decoded, index 1 ignored, overlong names bounded
        let oa0 = r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"get_weather","arguments":"{\"city\":"}}]}}]}"#;
        let ev = decode_payload(oa0, Wire::OpenAiCompat).expect("oa0");
        assert_eq!(ev.tool_name.as_deref(), Some("get_weather"));
        assert_eq!(ev.tool_args.as_deref(), Some("{\"city\":"));

        let oa1 = r#"{"choices":[{"delta":{"tool_calls":[{"index":1,"function":{"name":"get_time","arguments":"{}"}}]}}]}"#;
        let ev1 = decode_payload(oa1, Wire::OpenAiCompat).expect("oa1");
        assert!(ev1.tool_name.is_none());
        assert!(ev1.tool_args.is_none());

        // OpenAI Responses: function_call added decoded (including output_index: 1 after reasoning);
        // message/reasoning/done ignored. Parallel tool-call filtering happens statefully in SseStream.
        let resp_fc = r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","name":"get_weather"}}"#;
        let ev = decode_payload(resp_fc, Wire::OpenAiResponses).expect("resp fc");
        assert_eq!(ev.tool_name.as_deref(), Some("get_weather"));
        assert!(ev.token.is_none());
        assert!(ev.tool_args.is_none());

        let resp_msg =
            r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"message"}}"#;
        assert!(decode_payload(resp_msg, Wire::OpenAiResponses).is_none());
        let resp_done = r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","name":"get_weather"}}"#;
        assert!(decode_payload(resp_done, Wire::OpenAiResponses).is_none());
        let resp_idx1 = r#"{"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","name":"calculate"}}"#;
        let ev_idx1 = decode_payload(resp_idx1, Wire::OpenAiResponses).expect("resp idx1");
        assert_eq!(ev_idx1.tool_name.as_deref(), Some("calculate"));
        let resp_args_idx1 = r#"{"type":"response.function_call_arguments.delta","output_index":1,"delta":"{\"x\":1}"}"#;
        let ev_args1 =
            decode_payload(resp_args_idx1, Wire::OpenAiResponses).expect("resp args idx1");
        assert_eq!(ev_args1.tool_args.as_deref(), Some("{\"x\":1}"));

        // Anthropic: content_block_start tool_use decoded; text/thinking ignored
        let anth_tool = r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"search_docs"}}"#;
        let ev = decode_payload(anth_tool, Wire::Anthropic).expect("anth tool");
        assert_eq!(ev.tool_name.as_deref(), Some("search_docs"));
        let anth_text =
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#;
        assert!(decode_payload(anth_text, Wire::Anthropic).is_none());

        // Gemini & Vertex: functionCall name extracted alongside args (including zero-arg)
        let gem_zero =
            r#"{"candidates":[{"content":{"parts":[{"functionCall":{"name":"get_time"}}]}}]}"#;
        for wire in [Wire::Gemini, Wire::Vertex] {
            let ev = decode_payload(gem_zero, wire).expect("gemini zero-arg");
            assert_eq!(ev.tool_name.as_deref(), Some("get_time"));
            assert!(ev.tool_args.is_none());
        }

        // Cohere: tool-call-start decoded, index>0 ignored
        let cohere_start = r#"{"type":"tool-call-start","index":0,"delta":{"message":{"tool_calls":{"function":{"name":"calculate"}}}}}"#;
        let ev = decode_payload(cohere_start, Wire::Cohere).expect("cohere start");
        assert_eq!(ev.tool_name.as_deref(), Some("calculate"));
        let cohere_idx1 = r#"{"type":"tool-call-start","index":1,"delta":{"message":{"tool_calls":{"function":{"name":"other"}}}}}"#;
        assert!(decode_payload(cohere_idx1, Wire::Cohere).is_none());

        // Overlong name is truncated safely at MAX_TOOL_NAME_BYTES
        let long_name = "a".repeat(crate::tools::MAX_TOOL_NAME_BYTES + 50);
        let payload = format!(
            r#"{{"type":"content_block_start","index":0,"content_block":{{"type":"tool_use","name":"{long_name}"}}}}"#
        );
        let ev = decode_payload(&payload, Wire::Anthropic).expect("bounded");
        assert_eq!(
            ev.tool_name.as_deref().map(str::len),
            Some(crate::tools::MAX_TOOL_NAME_BYTES)
        );
    }
}
