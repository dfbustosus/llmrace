//! Pure JSON request-body builders for every wire protocol.
//!
//! No credentials, no headers, and no network I/O happen here.

use super::{CompletionRequest, JsonOutput, PromptCache, ReasoningEffort, Sampling};
use crate::image::ImageAttachment;
use crate::provider::spec::{ProviderSpec, Wire};
use serde_json::{json, Value};

/// Encodes a single user turn across all 9 [`Wire`] protocols.
///
/// When `images` is empty, preserves the historical text-only wire shape
/// byte-for-byte. When `images` is non-empty, emits each wire's native
/// multimodal content array (or Ollama's top-level `"images"` base64 list).
fn encode_user_turn(wire: Wire, text: &str, images: &[ImageAttachment]) -> Value {
    match wire {
        Wire::Mock => json!(null),
        Wire::OpenAiCompat | Wire::Cohere => {
            if images.is_empty() {
                json!({"role": "user", "content": text})
            } else {
                let mut parts = Vec::with_capacity(images.len() + 1);
                for img in images {
                    parts.push(json!({
                        "type": "image_url",
                        "image_url": {"url": img.to_data_uri()},
                    }));
                }
                parts.push(json!({"type": "text", "text": text}));
                json!({"role": "user", "content": parts})
            }
        }
        Wire::OpenAiResponses => {
            if images.is_empty() {
                json!({
                    "role": "user",
                    "content": [{"type": "input_text", "text": text}],
                })
            } else {
                let mut parts = Vec::with_capacity(images.len() + 1);
                for img in images {
                    parts.push(json!({
                        "type": "input_image",
                        "image_url": img.to_data_uri(),
                    }));
                }
                parts.push(json!({"type": "input_text", "text": text}));
                json!({"role": "user", "content": parts})
            }
        }
        Wire::Anthropic => {
            if images.is_empty() {
                json!({"role": "user", "content": text})
            } else {
                let mut parts = Vec::with_capacity(images.len() + 1);
                for img in images {
                    parts.push(json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": img.media_type().as_mime(),
                            "data": img.base64(),
                        },
                    }));
                }
                parts.push(json!({"type": "text", "text": text}));
                json!({"role": "user", "content": parts})
            }
        }
        Wire::Gemini | Wire::Vertex => {
            if images.is_empty() {
                json!({"role": "user", "parts": [{"text": text}]})
            } else {
                let mut parts = Vec::with_capacity(images.len() + 1);
                for img in images {
                    parts.push(json!({
                        "inlineData": {
                            "mimeType": img.media_type().as_mime(),
                            "data": img.base64(),
                        },
                    }));
                }
                parts.push(json!({"text": text}));
                json!({"role": "user", "parts": parts})
            }
        }
        Wire::Bedrock => {
            if images.is_empty() {
                json!({"role": "user", "content": [{"text": text}]})
            } else {
                let mut parts = Vec::with_capacity(images.len() + 1);
                for img in images {
                    parts.push(json!({
                        "image": {
                            "format": img.media_type().bedrock_format(),
                            "source": {"bytes": img.base64()},
                        },
                    }));
                }
                parts.push(json!({"text": text}));
                json!({"role": "user", "content": parts})
            }
        }
        Wire::Ollama => {
            if images.is_empty() {
                json!({"role": "user", "content": text})
            } else {
                let imgs: Vec<&str> = images.iter().map(ImageAttachment::base64).collect();
                json!({"role": "user", "content": text, "images": imgs})
            }
        }
    }
}

/// JSON body for one completion. Pure: no credentials, no I/O.
pub(super) fn build_body(spec: &ProviderSpec, req: &CompletionRequest<'_>) -> serde_json::Value {
    let mut body = match spec.wire {
        Wire::Mock => json!(null),
        Wire::OpenAiCompat => {
            // gpt-5+ / o-series reject `max_tokens` (HTTP 400) and require
            // `max_completion_tokens` instead.
            let cap_key = if requires_completion_tokens(req.model) {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            let mut body = json!({
                "model": req.model,
                "messages": [encode_user_turn(spec.wire, req.prompt, req.images)],
                "stream": true,
            });
            body[cap_key] = json!(req.max_tokens);
            if *spec.id != *"ollama" {
                body["stream_options"] = json!({"include_usage": true});
            }
            body
        }
        Wire::OpenAiResponses => json!({
            "model": req.model,
            "input": [encode_user_turn(spec.wire, req.prompt, req.images)],
            "stream": true,
            "max_output_tokens": req.max_tokens,
        }),
        Wire::Anthropic | Wire::Cohere => json!({
            "model": req.model,
            "max_tokens": req.max_tokens,
            "messages": [encode_user_turn(spec.wire, req.prompt, req.images)],
            "stream": true,
        }),
        // Vertex speaks the Gemini streaming wire; the OAuth token is
        // attached at send time, not in the body.
        Wire::Gemini | Wire::Vertex => json!({
            "contents": [encode_user_turn(spec.wire, req.prompt, req.images)],
            "generationConfig": {"maxOutputTokens": req.max_tokens},
        }),
        // Converse is model-agnostic: one document works for Anthropic,
        // Amazon, Meta and Mistral on Bedrock. The decoder already reads
        // `contentBlockDelta` / `metadata` from this operation.
        Wire::Bedrock => json!({
            "messages": [encode_user_turn(spec.wire, req.prompt, req.images)],
            "inferenceConfig": {"maxTokens": req.max_tokens},
        }),
        Wire::Ollama => json!({
            "model": req.model,
            "messages": [encode_user_turn(spec.wire, req.prompt, req.images)],
            "stream": true,
            "options": {"num_predict": req.max_tokens},
        }),
    };
    apply_messages(&mut body, spec.wire, req);
    apply_sampling(&mut body, spec.wire, req.model, &req.sampling);
    if let Some(json_output) = &req.sampling.json_output {
        apply_json_output(&mut body, spec.wire, json_output);
    }
    if !req.tool_definitions.is_empty() {
        attach_tools(&mut body, spec.wire, req.tool_definitions);
    } else if let Some(tool) = req.tool {
        attach_tools(&mut body, spec.wire, std::slice::from_ref(tool));
    } else if req.tools {
        let task = req
            .tool_task
            .and_then(crate::tools::find)
            .unwrap_or_else(default_tool_task);
        let def = crate::tools::ToolDefinition {
            name: task.function.to_string(),
            description: task.description.to_string(),
            parameters: (task.parameters)(),
        };
        attach_tools(&mut body, spec.wire, std::slice::from_ref(&def));
    }
    apply_prompt_cache(&mut body, spec, req);
    body
}

fn apply_messages(body: &mut serde_json::Value, wire: Wire, req: &CompletionRequest<'_>) {
    if req.messages.is_empty() {
        return;
    }
    let last_user_idx = req
        .messages
        .iter()
        .rposition(|m| m.role == crate::workload::MessageRole::User);
    let turns = req.messages.iter().enumerate().map(|(idx, message)| {
        if message.role == crate::workload::MessageRole::User {
            let turn_images = if Some(idx) == last_user_idx {
                req.images
            } else {
                &[]
            };
            return encode_user_turn(wire, &message.content, turn_images);
        }
        let role = message.role.as_str();
        match wire {
            Wire::Gemini | Wire::Vertex => {
                let role = if role == "assistant" { "model" } else { role };
                json!({"role": role, "parts": [{"text": message.content}]})
            }
            Wire::Bedrock => {
                json!({"role": role, "content": [{"text": message.content}]})
            }
            Wire::OpenAiResponses => {
                json!({"role": role, "content": [{"type": "output_text", "text": message.content}]})
            }
            Wire::OpenAiCompat | Wire::Anthropic | Wire::Cohere | Wire::Ollama | Wire::Mock => {
                json!({"role": role, "content": message.content})
            }
        }
    });
    match wire {
        Wire::Mock => {}
        Wire::Gemini | Wire::Vertex => body["contents"] = serde_json::Value::Array(turns.collect()),
        Wire::OpenAiResponses => body["input"] = serde_json::Value::Array(turns.collect()),
        Wire::OpenAiCompat | Wire::Anthropic | Wire::Cohere | Wire::Bedrock | Wire::Ollama => {
            body["messages"] = serde_json::Value::Array(turns.collect())
        }
    }
}

/// Writes response-format enforcement in each wire's native shape.
///
/// OpenAI Chat uses `response_format`, OpenAI Responses uses `text.format`,
/// Cohere uses `response_format` (`json_object`, with a top-level `schema`
/// when one is provided), Gemini/Vertex use `generationConfig.responseMimeType`
/// (and `responseSchema`), native Ollama uses `format` (`"json"` or a schema
/// object), and Anthropic uses `output_config.format` for schemas (Anthropic
/// has no schema-less `json_object` mode). Bedrock and the mock wire ignore
/// the control; the request hash still records that it was requested.
fn apply_json_output(body: &mut serde_json::Value, wire: Wire, json_output: &JsonOutput) {
    match (wire, json_output) {
        (Wire::OpenAiCompat | Wire::Cohere, JsonOutput::Object) => {
            body["response_format"] = json!({"type": "json_object"});
        }
        (Wire::OpenAiCompat, JsonOutput::Schema(schema)) => {
            body["response_format"] = json!({
                "type": "json_schema",
                "json_schema": {
                    "name": "llmrace_output",
                    "schema": schema,
                    "strict": true,
                },
            });
        }
        (Wire::Cohere, JsonOutput::Schema(schema)) => {
            body["response_format"] = json!({
                "type": "json_object",
                "schema": schema,
            });
        }
        (Wire::OpenAiResponses, JsonOutput::Object) => {
            body["text"]["format"] = json!({"type": "json_object"});
        }
        (Wire::OpenAiResponses, JsonOutput::Schema(schema)) => {
            body["text"]["format"] = json!({
                "type": "json_schema",
                "name": "llmrace_output",
                "schema": schema,
                "strict": true,
            });
        }
        (Wire::Anthropic, JsonOutput::Schema(schema)) => {
            body["output_config"]["format"] = json!({
                "type": "json_schema",
                "schema": schema,
            });
        }
        (Wire::Gemini | Wire::Vertex, JsonOutput::Object) => {
            body["generationConfig"]["responseMimeType"] = json!("application/json");
        }
        (Wire::Gemini | Wire::Vertex, JsonOutput::Schema(schema)) => {
            body["generationConfig"]["responseMimeType"] = json!("application/json");
            body["generationConfig"]["responseSchema"] = schema.clone();
        }
        (Wire::Ollama, JsonOutput::Object) => {
            body["format"] = json!("json");
        }
        (Wire::Ollama, JsonOutput::Schema(schema)) => {
            body["format"] = schema.clone();
        }
        (Wire::Anthropic, JsonOutput::Object) | (Wire::Bedrock | Wire::Mock, _) => {}
    }
}

fn attach_tools(body: &mut serde_json::Value, wire: Wire, tools: &[crate::tools::ToolDefinition]) {
    if tools.is_empty() {
        return;
    }
    match wire {
        Wire::Mock => {}
        Wire::Bedrock => body["toolConfig"] = crate::tools::tools_body(wire, tools),
        Wire::OpenAiCompat
        | Wire::OpenAiResponses
        | Wire::Anthropic
        | Wire::Gemini
        | Wire::Vertex
        | Wire::Cohere
        | Wire::Ollama => body["tools"] = crate::tools::tools_body(wire, tools),
    }
}

fn is_claude_model(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    lower.contains("claude") || lower.contains("anthropic")
}

fn reasoning_disabled(sampling: &Sampling) -> bool {
    sampling.reasoning_effort == Some(ReasoningEffort::Off) || sampling.thinking_budget == Some(0)
}

fn three_tier_effort(effort: ReasoningEffort) -> &'static str {
    match effort {
        ReasoningEffort::Off | ReasoningEffort::Minimal | ReasoningEffort::Low => "low",
        ReasoningEffort::Medium => "medium",
        ReasoningEffort::High => "high",
    }
}

fn openai_reasoning_effort(sampling: &Sampling) -> Option<&'static str> {
    if reasoning_disabled(sampling) {
        Some("none")
    } else {
        sampling.reasoning_effort.map(ReasoningEffort::as_str)
    }
}

/// Encodes Anthropic/Bedrock-Claude thinking controls into `target`.
///
/// Returns `true` when thinking is active (manual budget or adaptive), so the
/// caller omits `temperature` and `top_p`. Writes `output_config.effort` via
/// nested indexing so it composes with `output_config.format` from
/// [`apply_json_output`].
fn apply_anthropic_reasoning(target: &mut serde_json::Value, sampling: &Sampling) -> bool {
    if reasoning_disabled(sampling) {
        target["thinking"] = json!({"type": "disabled"});
        return false;
    }
    if let Some(budget) = sampling.thinking_budget {
        target["thinking"] = json!({"type": "enabled", "budget_tokens": budget});
        if let Some(effort) = sampling.reasoning_effort {
            target["output_config"]["effort"] = json!(three_tier_effort(effort));
        }
        return true;
    }
    if let Some(effort) = sampling.reasoning_effort {
        target["thinking"] = json!({"type": "adaptive"});
        target["output_config"]["effort"] = json!(three_tier_effort(effort));
        return true;
    }
    false
}

/// Writes sampling and reasoning controls in each wire's native shape.
///
/// OpenAI reasoning models (gpt-5+, o-series) reject `temperature`,
/// `top_p` and `seed`; those fields are omitted so a mixed race can still
/// pin sampling for the classic models beside them. The system prompt is
/// still sent — those models accept it. Anthropic (and Claude on Bedrock)
/// reject sending both `temperature` and `top_p` together, so `top_p` is
/// omitted when `temperature` is set; both are omitted when thinking is
/// enabled and on Claude models that no longer take them.
fn apply_sampling(body: &mut serde_json::Value, wire: Wire, model: &str, sampling: &Sampling) {
    if sampling.is_unset() {
        return;
    }
    let reasoning = matches!(wire, Wire::OpenAiCompat | Wire::OpenAiResponses)
        && requires_completion_tokens(model);
    match wire {
        Wire::Mock => {}
        Wire::OpenAiResponses => {
            if !reasoning {
                if let Some(t) = sampling.temperature {
                    body["temperature"] = json!(t);
                }
                if let Some(p) = sampling.top_p {
                    body["top_p"] = json!(p);
                }
            }
            if let Some(effort) = openai_reasoning_effort(sampling) {
                body["reasoning"]["effort"] = json!(effort);
            }
            // The Responses API has no seed field; a pinned seed lives in
            // the request hash but is not sent on this wire.
            if let Some(sys) = sampling.system.as_deref() {
                body["instructions"] = json!(sys);
            }
        }
        Wire::OpenAiCompat => {
            if !reasoning {
                if let Some(t) = sampling.temperature {
                    body["temperature"] = json!(t);
                }
                if let Some(p) = sampling.top_p {
                    body["top_p"] = json!(p);
                }
                if let Some(seed) = sampling.seed {
                    body["seed"] = json!(seed);
                }
            }
            if let Some(effort) = openai_reasoning_effort(sampling) {
                body["reasoning_effort"] = json!(effort);
            }
            prepend_system_message(body, sampling.system.as_deref());
        }
        Wire::Anthropic => {
            let thinking_enabled = apply_anthropic_reasoning(body, sampling);
            if !thinking_enabled && !claude_omits_sampling(model) {
                if let Some(t) = sampling.temperature {
                    body["temperature"] = json!(t);
                }
                if sampling.temperature.is_none() {
                    if let Some(p) = sampling.top_p {
                        body["top_p"] = json!(p);
                    }
                }
            }
            if let Some(sys) = sampling.system.as_deref() {
                body["system"] = json!(sys);
            }
        }
        Wire::Cohere => {
            if let Some(t) = sampling.temperature {
                body["temperature"] = json!(t);
            }
            if let Some(p) = sampling.top_p {
                body["p"] = json!(p);
            }
            prepend_system_message(body, sampling.system.as_deref());
        }
        Wire::Gemini | Wire::Vertex => {
            if let Some(t) = sampling.temperature {
                body["generationConfig"]["temperature"] = json!(t);
            }
            if let Some(p) = sampling.top_p {
                body["generationConfig"]["topP"] = json!(p);
            }
            if let Some(seed) = sampling.seed {
                body["generationConfig"]["seed"] = json!(seed);
            }
            if reasoning_disabled(sampling) {
                body["generationConfig"]["thinkingConfig"]["thinkingBudget"] = json!(0);
            } else if let Some(budget) = sampling.thinking_budget {
                body["generationConfig"]["thinkingConfig"]["thinkingBudget"] = json!(budget);
            } else if let Some(effort) = sampling.reasoning_effort {
                body["generationConfig"]["thinkingConfig"]["thinkingLevel"] =
                    json!(effort.as_str());
            }
            if let Some(sys) = sampling.system.as_deref() {
                body["systemInstruction"] = json!({"parts": [{"text": sys}]});
            }
        }
        Wire::Bedrock => {
            let claude_thinking = if is_claude_model(model)
                && (sampling.reasoning_effort.is_some() || sampling.thinking_budget.is_some())
            {
                apply_anthropic_reasoning(&mut body["additionalModelRequestFields"], sampling)
            } else {
                false
            };
            if !claude_thinking && !claude_omits_sampling(model) {
                if let Some(t) = sampling.temperature {
                    body["inferenceConfig"]["temperature"] = json!(t);
                }
                if !(sampling.temperature.is_some() && is_claude_model(model)) {
                    if let Some(p) = sampling.top_p {
                        body["inferenceConfig"]["topP"] = json!(p);
                    }
                }
            }
            if let Some(sys) = sampling.system.as_deref() {
                body["system"] = json!([{"text": sys}]);
            }
        }
        Wire::Ollama => {
            if let Some(t) = sampling.temperature {
                body["options"]["temperature"] = json!(t);
            }
            if let Some(p) = sampling.top_p {
                body["options"]["top_p"] = json!(p);
            }
            if let Some(seed) = sampling.seed {
                body["options"]["seed"] = json!(seed);
            }
            if reasoning_disabled(sampling) {
                body["think"] = json!(false);
            } else if let Some(effort) = sampling.reasoning_effort {
                body["think"] = json!(three_tier_effort(effort));
            } else if sampling.thinking_budget.is_some() {
                body["think"] = json!(true);
            }
            prepend_system_message(body, sampling.system.as_deref());
        }
    }
}

fn prepend_system_message(body: &mut serde_json::Value, system: Option<&str>) {
    let Some(sys) = system.filter(|s| !s.is_empty()) else {
        return;
    };
    if let Some(messages) = body.get_mut("messages").and_then(|m| m.as_array_mut()) {
        messages.insert(0, json!({"role": "system", "content": sys}));
    }
}

/// Attaches native prompt-caching breakpoints or routing keys after messages,
/// sampling, JSON output, and tool definitions are already encoded.
fn apply_prompt_cache(body: &mut Value, spec: &ProviderSpec, req: &CompletionRequest<'_>) {
    let Some(cache) = req.sampling.prompt_cache else {
        return;
    };
    match spec.wire {
        Wire::Anthropic => apply_anthropic_prompt_cache(body, cache),
        Wire::Bedrock => apply_bedrock_prompt_cache(body, req.model, cache),
        Wire::OpenAiCompat if *spec.id == *"openai" => {
            body["prompt_cache_key"] = json!(openai_prompt_cache_key(body, req));
        }
        Wire::OpenAiResponses => {
            body["prompt_cache_key"] = json!(openai_prompt_cache_key(body, req));
        }
        Wire::OpenAiCompat
        | Wire::Gemini
        | Wire::Vertex
        | Wire::Cohere
        | Wire::Ollama
        | Wire::Mock => {}
    }
}

fn apply_anthropic_prompt_cache(body: &mut Value, cache: PromptCache) {
    let cc = match cache {
        PromptCache::Ephemeral5m => json!({"type": "ephemeral"}),
        PromptCache::Ephemeral1h => json!({"type": "ephemeral", "ttl": "1h"}),
    };
    let mut placed = false;
    if let Some(sys_val) = body.get_mut("system") {
        if let Some(s) = sys_val
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
        {
            *sys_val = json!([{"type": "text", "text": s, "cache_control": cc}]);
            placed = true;
        }
    }
    if let Some(tools) = body.get_mut("tools").and_then(Value::as_array_mut) {
        if let Some(Value::Object(obj)) = tools.last_mut() {
            obj.insert("cache_control".to_string(), cc.clone());
            placed = true;
        }
    }
    if !placed {
        if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
            for msg in messages.iter_mut().rev() {
                let Some(content) = msg.get_mut("content") else {
                    continue;
                };
                match content {
                    Value::String(s) => {
                        if !s.trim().is_empty() {
                            let text = std::mem::take(s);
                            *content = json!([{"type": "text", "text": text, "cache_control": cc}]);
                            break;
                        }
                    }
                    Value::Array(blocks) => {
                        if let Some(Value::Object(block)) = blocks.iter_mut().rev().find(|b| {
                            let Some(obj) = b.as_object() else {
                                return false;
                            };
                            match obj.get("type").and_then(Value::as_str) {
                                Some("text") => obj
                                    .get("text")
                                    .and_then(Value::as_str)
                                    .is_some_and(|t| !t.trim().is_empty()),
                                _ => true,
                            }
                        }) {
                            block.insert("cache_control".to_string(), cc);
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn apply_bedrock_prompt_cache(body: &mut Value, model: &str, cache: PromptCache) {
    let cp = match cache {
        PromptCache::Ephemeral5m => json!({"cachePoint": {"type": "default"}}),
        PromptCache::Ephemeral1h if is_claude_model(model) => {
            json!({"cachePoint": {"type": "default", "ttl": "1h"}})
        }
        PromptCache::Ephemeral1h => json!({"cachePoint": {"type": "default"}}),
    };
    let mut placed = false;
    if let Some(system) = body.get_mut("system").and_then(Value::as_array_mut) {
        let has_non_blank_text = system.iter().any(|b| {
            b.get("text")
                .and_then(Value::as_str)
                .is_some_and(|t| !t.trim().is_empty())
        });
        if has_non_blank_text {
            system.push(cp.clone());
            placed = true;
        }
    }
    if let Some(tools) = body
        .get_mut("toolConfig")
        .and_then(|tc| tc.get_mut("tools"))
        .and_then(Value::as_array_mut)
    {
        if !tools.is_empty() {
            tools.push(cp.clone());
            placed = true;
        }
    }
    if !placed {
        if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
            for msg in messages.iter_mut().rev() {
                if let Some(content) = msg.get_mut("content").and_then(Value::as_array_mut) {
                    let has_cacheable_block = content.iter().any(|b| {
                        b.get("image").is_some()
                            || b.get("text")
                                .and_then(Value::as_str)
                                .is_some_and(|t| !t.trim().is_empty())
                    });
                    if has_cacheable_block {
                        content.push(cp);
                        break;
                    }
                }
            }
        }
    }
}

fn push_cache_field(out: &mut String, name: &str, value: &str) {
    out.push_str(name);
    out.push(' ');
    out.push_str(&value.len().to_string());
    out.push('\n');
    out.push_str(value);
    out.push('\n');
}

fn openai_prompt_cache_key(body: &Value, req: &CompletionRequest<'_>) -> String {
    let mut preimage = String::new();
    push_cache_field(&mut preimage, "domain", "llmrace-prompt-cache-v1");
    push_cache_field(&mut preimage, "model", req.model);
    let system = req
        .sampling
        .system
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    let tools = body.get("tools");
    if system.is_some() || tools.is_some() {
        push_cache_field(&mut preimage, "system", system.unwrap_or(""));
        let tools_json = tools.map(Value::to_string).unwrap_or_default();
        push_cache_field(&mut preimage, "tools", &tools_json);
    } else if let Some(first) = req.messages.first() {
        push_cache_field(&mut preimage, "prefix_role", first.role.as_str());
        push_cache_field(&mut preimage, "prefix", &first.content);
    } else {
        push_cache_field(&mut preimage, "prefix", req.prompt);
    }
    for img in req.images {
        push_cache_field(&mut preimage, "image_mime", img.media_type().as_mime());
        push_cache_field(&mut preimage, "image_sha256", img.sha256());
    }
    let digest = crate::provider::sha256_hex(preimage.as_bytes());
    let short = digest.get(..32).unwrap_or(&digest);
    format!("llmrace-{short}")
}

/// OpenAI models that reject `max_tokens` and require
/// `max_completion_tokens` (gpt-5 and later, and the o-series).
pub(super) fn requires_completion_tokens(model: &str) -> bool {
    let m = model.rsplit('/').next().unwrap_or(model);
    let gpt_major = m
        .strip_prefix("gpt-")
        .and_then(|rest| rest.split(['.', '-']).next())
        .and_then(|major| major.parse::<u32>().ok());
    gpt_major.is_some_and(|major| major >= 5)
        || m.starts_with("o1")
        || m.starts_with("o3")
        || m.starts_with("o4")
}

/// `(major, minor)` of a Claude model named `claude-<family>-<major>[-<minor>]`,
/// with or without a gateway or Bedrock prefix. `None` for older
/// `claude-3-5-<family>` names and for non-Claude models.
fn claude_generation(model: &str) -> Option<(u32, u32)> {
    let lower = model.to_ascii_lowercase();
    let (_, name) = lower.split_once("claude-")?;
    let mut parts = name.split(['-', '.', ':', '@']);
    let family = parts.next()?;
    if family.is_empty() || !family.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let major = parts.next()?.parse().ok()?;
    // A long number in the minor position is a snapshot date, not a version.
    let minor = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .filter(|minor| *minor < 100)
        .unwrap_or(0);
    Some((major, minor))
}

/// Claude 5 and later think by default.
pub(super) fn is_adaptive_claude(model: &str) -> bool {
    claude_generation(model).is_some_and(|(major, _)| major >= 5)
}

/// Claude models whose documentation says to leave out `temperature` and
/// `top_p`: Claude 5 and later, and Opus from 4.7.
fn claude_omits_sampling(model: &str) -> bool {
    is_adaptive_claude(model)
        || (model.to_ascii_lowercase().contains("claude-opus-")
            && claude_generation(model).is_some_and(|generation| generation >= (4, 7)))
}

fn default_tool_task() -> crate::tools::ToolTask {
    crate::tools::find("weather").unwrap_or_else(|| {
        // unreachable while the registry contains "weather"; avoids
        // panicking in builds where the registry is trimmed
        crate::tools::registry()
            .into_iter()
            .next()
            .unwrap_or(crate::tools::ToolTask {
                name: "weather",
                description: "",
                function: "get_weather",
                prompt: "",
                parameters: || serde_json::json!(null),
                validate: |_| false,
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::request::{build_wire_request, expand_endpoint, openai_auth, RequestAuth};

    fn req<'a>(model: &'a str, sampling: Sampling) -> CompletionRequest<'a> {
        CompletionRequest {
            model,
            prompt: "hi",
            max_tokens: 8,
            tools: false,
            tool_task: None,
            sampling,
            messages: &[],
            images: &[],
            tool: None,
            tool_definitions: &[],
        }
    }

    fn pinned() -> Sampling {
        Sampling {
            temperature: Some(0.0),
            top_p: Some(1.0),
            seed: Some(7),
            system: Some("Be brief.".into()),
            json_output: None,
            reasoning_effort: None,
            thinking_budget: None,
            prompt_cache: None,
        }
    }

    #[test]
    fn unset_sampling_omits_every_control() {
        let spec = ProviderSpec::custom("vllm", "http://localhost/v1/chat/completions", None, "m");
        let body = build_body(&spec, &req("gpt-4o-mini", Sampling::default()));
        assert!(body.get("temperature").is_none(), "{body}");
        assert!(body.get("top_p").is_none(), "{body}");
        assert!(body.get("seed").is_none(), "{body}");
        assert_eq!(body["messages"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn openai_sampling_is_native_and_system_is_prepended() {
        let spec = ProviderSpec::custom("vllm", "http://localhost/v1/chat/completions", None, "m");
        let body = build_body(&spec, &req("gpt-4o-mini", pinned()));
        assert_eq!(body["temperature"].as_f64(), Some(0.0));
        assert_eq!(body["top_p"].as_f64(), Some(1.0));
        assert_eq!(body["seed"].as_u64(), Some(7));
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "Be brief.");
        assert_eq!(body["messages"][1]["role"], "user");
    }

    #[test]
    fn reasoning_models_keep_the_system_prompt_and_drop_sampling() {
        let spec = ProviderSpec::custom("vllm", "http://localhost/v1/chat/completions", None, "m");
        let body = build_body(&spec, &req("gpt-5-nano", pinned()));
        assert!(body.get("temperature").is_none(), "{body}");
        assert!(body.get("top_p").is_none(), "{body}");
        assert!(body.get("seed").is_none(), "{body}");
        assert_eq!(body["max_completion_tokens"], 8);
        assert!(body.get("max_tokens").is_none(), "{body}");
        assert_eq!(body["messages"][0]["content"], "Be brief.");
    }

    #[test]
    fn anthropic_uses_top_level_system_ignores_seed_and_omits_top_p_with_temperature() {
        let spec = ProviderSpec::anthropic();
        let body = build_body(&spec, &req("claude-3-5-haiku-latest", pinned()));
        assert_eq!(body["temperature"].as_f64(), Some(0.0));
        assert!(
            body.get("top_p").is_none(),
            "Anthropic rejects temperature + top_p together: {body}"
        );
        assert!(body.get("seed").is_none(), "{body}");
        assert_eq!(body["system"], "Be brief.");
        assert_eq!(body["messages"].as_array().map(Vec::len), Some(1));

        let top_p_only = Sampling {
            top_p: Some(0.9),
            ..Sampling::default()
        };
        let body = build_body(&spec, &req("claude-3-5-haiku-latest", top_p_only));
        assert!(body.get("temperature").is_none());
        assert_eq!(body["top_p"].as_f64(), Some(0.9));
    }

    #[test]
    fn current_claude_models_drop_sampling_on_anthropic_and_bedrock() {
        let anthropic = ProviderSpec::anthropic();
        for model in ["claude-haiku-5-5", "claude-sonnet-5-6", "claude-opus-4-7"] {
            let body = build_body(&anthropic, &req(model, pinned()));
            assert!(body.get("temperature").is_none(), "{model}: {body}");
            assert!(body.get("top_p").is_none(), "{model}: {body}");
            assert_eq!(body["system"], "Be brief.");
        }
        let kept = build_body(&anthropic, &req("claude-opus-4-20250514", pinned()));
        assert_eq!(kept["temperature"].as_f64(), Some(0.0), "{kept}");

        let bedrock = build_body(
            &ProviderSpec::bedrock(),
            &req("global.anthropic.claude-haiku-5-5", pinned()),
        );
        assert!(
            bedrock["inferenceConfig"].get("temperature").is_none(),
            "{bedrock}"
        );
        assert!(
            bedrock["inferenceConfig"].get("topP").is_none(),
            "{bedrock}"
        );
    }

    #[test]
    fn model_generation_detection_covers_versions_prefixes_and_dates() {
        for model in [
            "gpt-5",
            "gpt-5.4-nano",
            "gpt-6-luna",
            "openai/gpt-6.3-astra",
            "o3-mini",
        ] {
            assert!(requires_completion_tokens(model), "{model}");
        }
        for model in ["gpt-4o-mini", "gpt-4.1", "openai/gpt-oss-120b", "llama3.2"] {
            assert!(!requires_completion_tokens(model), "{model}");
        }
        assert_eq!(claude_generation("claude-haiku-5-5"), Some((5, 5)));
        assert_eq!(
            claude_generation("anthropic/claude-haiku-4.5"),
            Some((4, 5))
        );
        assert_eq!(claude_generation("claude-sonnet-4-20250514"), Some((4, 0)));
        assert_eq!(
            claude_generation("anthropic.claude-sonnet-4-5-20250929-v1:0"),
            Some((4, 5))
        );
        assert_eq!(claude_generation("claude-3-5-haiku-latest"), None);
        assert_eq!(claude_generation("gpt-6-luna"), None);
    }

    #[test]
    fn cohere_calls_nucleus_sampling_p() {
        let spec = ProviderSpec::cohere();
        let body = build_body(&spec, &req("command-a-03-2025", pinned()));
        assert_eq!(body["p"].as_f64(), Some(1.0));
        assert!(body.get("top_p").is_none(), "{body}");
        assert_eq!(body["messages"][0]["role"], "system");
    }

    #[test]
    fn gemini_and_vertex_share_generation_config() {
        let sampling = pinned();
        for spec in [ProviderSpec::gemini(), ProviderSpec::vertex()] {
            let body = build_body(&spec, &req("gemini-2.0-flash", sampling.clone()));
            assert_eq!(body["generationConfig"]["maxOutputTokens"], 8);
            assert_eq!(body["generationConfig"]["temperature"].as_f64(), Some(0.0));
            assert_eq!(body["generationConfig"]["topP"].as_f64(), Some(1.0));
            assert_eq!(body["generationConfig"]["seed"].as_u64(), Some(7));
            assert_eq!(body["systemInstruction"]["parts"][0]["text"], "Be brief.");
            assert!(body.get("contents").is_some(), "{body}");
        }
    }

    #[test]
    fn bedrock_converse_body_encodes_the_model_id() {
        let spec = ProviderSpec::bedrock();
        let body = build_body(
            &spec,
            &req("anthropic.claude-3-5-haiku-20241022-v1:0", pinned()),
        );
        assert_eq!(body["inferenceConfig"]["maxTokens"], 8);
        assert_eq!(body["inferenceConfig"]["temperature"].as_f64(), Some(0.0));
        assert!(
            body["inferenceConfig"].get("topP").is_none(),
            "Bedrock Claude omits topP when temperature is set: {body}"
        );
        assert!(body.get("seed").is_none(), "{body}");
        assert_eq!(body["system"][0]["text"], "Be brief.");
        assert_eq!(body["messages"][0]["content"][0]["text"], "hi");
        let url = expand_endpoint(&spec.endpoint, "anthropic.claude-3-5-haiku-20241022-v1:0");
        assert!(url.contains("/converse-stream"), "{url}");
        assert!(url.contains("%3A"), "{url}");
        assert!(!url.contains("invoke-with-response-stream"), "{url}");

        // Non-Claude Bedrock models still receive both temperature and topP.
        let llama = build_body(&spec, &req("meta.llama3-70b-instruct-v1:0", pinned()));
        assert_eq!(llama["inferenceConfig"]["temperature"].as_f64(), Some(0.0));
        assert_eq!(llama["inferenceConfig"]["topP"].as_f64(), Some(1.0));
    }

    #[test]
    fn messages_and_a_custom_tool_are_encoded_on_each_wire() {
        use crate::tools::ToolDefinition;
        use crate::workload::{MessageRole, WorkloadMessage};
        let messages = [
            WorkloadMessage {
                role: MessageRole::User,
                content: "What is the capital?".into(),
            },
            WorkloadMessage {
                role: MessageRole::Assistant,
                content: "Of which country?".into(),
            },
            WorkloadMessage {
                role: MessageRole::User,
                content: "France.".into(),
            },
        ];
        let tool = ToolDefinition {
            name: "get_weather".into(),
            description: "lookup".into(),
            parameters: json!({"type": "object", "required": ["city"]}),
        };
        let mut request = req("m", Sampling::default());
        request.messages = &messages;
        request.tool = Some(&tool);
        request.tools = true;

        let openai = build_body(&ProviderSpec::openai(), &request);
        assert_eq!(openai["messages"].as_array().map(Vec::len), Some(3));
        assert_eq!(openai["messages"][2]["content"], "France.");
        assert_eq!(openai["tools"][0]["function"]["name"], "get_weather");

        let gemini = build_body(&ProviderSpec::gemini(), &request);
        assert_eq!(gemini["contents"][1]["role"], "model");

        let bedrock = build_body(&ProviderSpec::bedrock(), &request);
        assert_eq!(bedrock["messages"][1]["role"], "assistant");
        assert_eq!(
            bedrock["toolConfig"]["tools"][0]["toolSpec"]["name"],
            "get_weather"
        );
    }

    #[test]
    fn responses_body_uses_input_instructions_and_flat_tools() {
        use crate::workload::{MessageRole, WorkloadMessage};
        let spec = ProviderSpec::openai_responses();
        let mut request = req("gpt-4o-mini", pinned());
        assert!(spec.opt_in, "the responses lane must be opt-in");
        let body = build_body(&spec, &request);
        assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
        assert_eq!(body["input"][0]["content"][0]["text"], "hi");
        assert_eq!(body["max_output_tokens"], 8);
        assert_eq!(body["instructions"], "Be brief.");
        assert_eq!(body["temperature"].as_f64(), Some(0.0));
        assert!(body.get("seed").is_none(), "{body}");
        assert!(body.get("messages").is_none(), "{body}");

        let conversation = [
            WorkloadMessage {
                role: MessageRole::User,
                content: "Capital?".into(),
            },
            WorkloadMessage {
                role: MessageRole::Assistant,
                content: "Of where?".into(),
            },
            WorkloadMessage {
                role: MessageRole::User,
                content: "France.".into(),
            },
        ];
        request.messages = &conversation;
        let body = build_body(&spec, &request);
        assert_eq!(body["input"].as_array().map(Vec::len), Some(3));
        assert_eq!(body["input"][1]["content"][0]["type"], "output_text");

        let tool = crate::tools::ToolDefinition {
            name: "get_weather".into(),
            description: "lookup".into(),
            parameters: json!({"type": "object", "required": ["city"]}),
        };
        request.tool = Some(&tool);
        let body = build_body(&spec, &request);
        assert_eq!(body["tools"][0]["type"], "function");
        assert_eq!(body["tools"][0]["name"], "get_weather");
        assert!(body["tools"][0].get("function").is_none(), "{body}");

        let reasoning = build_body(&spec, &req("gpt-5-nano", pinned()));
        assert!(reasoning.get("temperature").is_none(), "{reasoning}");
        assert_eq!(reasoning["instructions"], "Be brief.");
    }

    #[test]
    fn json_output_is_encoded_on_each_supporting_wire() {
        let schema = json!({"type": "object", "required": ["city"]});
        let mut sampling = Sampling {
            json_output: Some(JsonOutput::Object),
            ..Sampling::default()
        };
        let mut request = req("gpt-4o-mini", sampling.clone());

        let body = build_body(&ProviderSpec::openai(), &request);
        assert_eq!(body["response_format"]["type"], "json_object");
        let body = build_body(&ProviderSpec::openai_responses(), &request);
        assert_eq!(body["text"]["format"]["type"], "json_object");
        let body = build_body(&ProviderSpec::gemini(), &request);
        assert_eq!(
            body["generationConfig"]["responseMimeType"],
            "application/json"
        );
        assert!(body["generationConfig"].get("responseSchema").is_none());
        let body = build_body(&ProviderSpec::anthropic(), &request);
        assert!(body.get("response_format").is_none(), "{body}");
        assert!(body.get("output_config").is_none(), "{body}");

        sampling.json_output = Some(JsonOutput::Schema(schema.clone()));
        request.sampling = sampling;
        let body = build_body(&ProviderSpec::openai(), &request);
        assert_eq!(body["response_format"]["type"], "json_schema");
        assert_eq!(
            body["response_format"]["json_schema"]["schema"]["required"][0],
            "city"
        );
        assert_eq!(body["response_format"]["json_schema"]["strict"], true);
        let body = build_body(&ProviderSpec::openai_responses(), &request);
        assert_eq!(body["text"]["format"]["type"], "json_schema");
        assert_eq!(body["text"]["format"]["schema"]["required"][0], "city");
        let body = build_body(&ProviderSpec::gemini(), &request);
        assert_eq!(
            body["generationConfig"]["responseMimeType"],
            "application/json"
        );
        assert_eq!(
            body["generationConfig"]["responseSchema"]["required"][0],
            "city"
        );
        let body = build_body(&ProviderSpec::anthropic(), &request);
        assert_eq!(
            body["output_config"]["format"],
            json!({
                "type": "json_schema",
                "schema": schema,
            })
        );
        assert!(body.get("response_format").is_none(), "{body}");

        let not_object = Sampling {
            json_output: Some(JsonOutput::Schema(json!("array"))),
            ..Sampling::default()
        };
        assert!(not_object.checked().is_err());
    }

    #[test]
    fn anthropic_json_schema_composes_with_reproducible_sampling_and_tools() {
        let schema = json!({
            "type": "object",
            "properties": {"city": {"type": "string"}},
            "required": ["city"],
            "additionalProperties": false
        });
        let reproducible = Sampling {
            temperature: Some(0.0),
            top_p: Some(1.0),
            seed: Some(0),
            system: Some("Be brief.".into()),
            json_output: Some(JsonOutput::Schema(schema.clone())),
            ..Sampling::default()
        };
        let mut request = req("claude-sonnet-4-5", reproducible);
        request.tools = true;
        let body = build_body(&ProviderSpec::anthropic(), &request);
        assert_eq!(body["temperature"].as_f64(), Some(0.0));
        assert!(
            body.get("top_p").is_none(),
            "Anthropic omits top_p when temperature is set: {body}"
        );
        assert!(body.get("seed").is_none(), "{body}");
        assert_eq!(body["system"], "Be brief.");
        assert_eq!(
            body["output_config"]["format"],
            json!({
                "type": "json_schema",
                "schema": schema,
            })
        );
        assert!(body["tools"].is_array(), "{body}");
        assert_eq!(body["tools"][0]["name"], "get_weather");
    }

    #[test]
    fn cohere_json_schema_uses_json_object_with_top_level_schema() {
        let schema = json!({"type": "object", "required": ["city"]});
        let sampling = Sampling {
            json_output: Some(JsonOutput::Schema(schema)),
            ..Sampling::default()
        };
        let body = build_body(&ProviderSpec::cohere(), &req("command-a-03-2025", sampling));
        assert_eq!(body["response_format"]["type"], "json_object");
        assert_eq!(body["response_format"]["schema"]["required"][0], "city");
        assert!(
            body["response_format"].get("json_schema").is_none(),
            "{body}"
        );
    }

    #[test]
    fn ollama_native_body_encodes_options_messages_json_format_tools_and_auth() {
        use crate::tools::ToolDefinition;
        use crate::workload::{MessageRole, WorkloadMessage};

        let spec = ProviderSpec::ollama_native();

        // Default unset sampling sends stream: true, options.num_predict, and omits temperature/top_p/seed/format
        let base = build_body(&spec, &req("llama3.2", Sampling::default()));
        assert_eq!(base["model"], "llama3.2");
        assert_eq!(base["stream"], true);
        assert_eq!(base["options"]["num_predict"], 8);
        assert!(base["options"].get("temperature").is_none(), "{base}");
        assert!(base["options"].get("top_p").is_none(), "{base}");
        assert!(base["options"].get("seed").is_none(), "{base}");
        assert!(base.get("format").is_none(), "{base}");
        assert!(base.get("stream_options").is_none(), "{base}");
        assert_eq!(base["messages"][0]["role"], "user");
        assert_eq!(base["messages"][0]["content"], "hi");

        // Sampling + seed + system + JsonOutput::Object + multi-turn + custom tool
        let messages = [
            WorkloadMessage {
                role: MessageRole::User,
                content: "Capital?".into(),
            },
            WorkloadMessage {
                role: MessageRole::Assistant,
                content: "Of where?".into(),
            },
            WorkloadMessage {
                role: MessageRole::User,
                content: "France.".into(),
            },
        ];
        let tool = ToolDefinition {
            name: "get_weather".into(),
            description: "lookup".into(),
            parameters: json!({"type": "object", "required": ["city"]}),
        };
        let mut sampling = pinned();
        sampling.json_output = Some(JsonOutput::Object);
        let mut request = req("llama3.2", sampling);
        request.messages = &messages;
        request.tool = Some(&tool);
        let body = build_body(&spec, &request);
        assert_eq!(body["options"]["num_predict"], 8);
        assert_eq!(body["options"]["temperature"].as_f64(), Some(0.0));
        assert_eq!(body["options"]["top_p"].as_f64(), Some(1.0));
        assert_eq!(body["options"]["seed"].as_u64(), Some(7));
        assert_eq!(body["messages"].as_array().map(Vec::len), Some(4));
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "Be brief.");
        assert_eq!(body["messages"][2]["role"], "assistant");
        assert_eq!(body["messages"][3]["content"], "France.");
        assert_eq!(body["format"], "json");
        assert_eq!(body["tools"][0]["type"], "function");
        assert_eq!(body["tools"][0]["function"]["name"], "get_weather");

        // JsonOutput::Schema writes the schema object directly to `format`
        let schema = json!({"type": "object", "required": ["city"]});
        let schema_req = req(
            "llama3.2",
            Sampling {
                json_output: Some(JsonOutput::Schema(schema.clone())),
                ..Sampling::default()
            },
        );
        let schema_body = build_body(&spec, &schema_req);
        assert_eq!(schema_body["format"], schema);

        // Local ollama-native requires no auth; custom proxy with Bearer or ApiKeyHeader works
        let wire_req = build_wire_request(&spec, &req("llama3.2", Sampling::default()))
            .expect("local wire request");
        assert!(matches!(wire_req.auth, RequestAuth::None));
        assert!(matches!(
            openai_auth(&spec, Some("proxy-token".into())),
            RequestAuth::Bearer(ref k) if k == "proxy-token"
        ));
    }

    #[test]
    fn openai_compat_and_responses_encode_reasoning_effort() {
        let chat = ProviderSpec::openai();
        let mut s = pinned();
        s.reasoning_effort = Some(ReasoningEffort::High);

        // OpenAI reasoning family: reasoning_effort present, sampling dropped
        let gpt5 = build_body(&chat, &req("gpt-5-nano", s.clone()));
        assert_eq!(gpt5["reasoning_effort"], "high");
        assert!(gpt5.get("temperature").is_none(), "{gpt5}");
        assert!(gpt5.get("top_p").is_none(), "{gpt5}");
        assert!(gpt5.get("seed").is_none(), "{gpt5}");

        // OpenAI-compat non-o/gpt-5 reasoning model: reasoning_effort AND sampling preserved
        let grok = build_body(&chat, &req("grok-3-mini", s));
        assert_eq!(grok["reasoning_effort"], "high");
        assert_eq!(grok["temperature"].as_f64(), Some(0.0));
        assert_eq!(grok["top_p"].as_f64(), Some(1.0));
        assert_eq!(grok["seed"].as_u64(), Some(7));

        // Disabled via Off or thinking_budget=0 maps to "none"
        let off = build_body(
            &chat,
            &req(
                "gpt-5-nano",
                Sampling {
                    reasoning_effort: Some(ReasoningEffort::Off),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(off["reasoning_effort"], "none");

        let zero_budget = build_body(
            &chat,
            &req(
                "gpt-5-nano",
                Sampling {
                    thinking_budget: Some(0),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(zero_budget["reasoning_effort"], "none");

        // OpenAI Responses API uses reasoning.effort
        let resp = ProviderSpec::openai_responses();
        let resp_off = build_body(
            &resp,
            &req(
                "gpt-5-nano",
                Sampling {
                    reasoning_effort: Some(ReasoningEffort::Off),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(resp_off["reasoning"]["effort"], "none");

        let resp_low = build_body(
            &resp,
            &req(
                "gpt-5-nano",
                Sampling {
                    reasoning_effort: Some(ReasoningEffort::Low),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(resp_low["reasoning"]["effort"], "low");

        let resp_high = build_body(
            &resp,
            &req(
                "gpt-5-nano",
                Sampling {
                    reasoning_effort: Some(ReasoningEffort::High),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(resp_high["reasoning"]["effort"], "high");

        // Default unset sampling omits reasoning_effort / reasoning
        let unset_chat = build_body(&chat, &req("gpt-5-nano", Sampling::default()));
        assert!(unset_chat.get("reasoning_effort").is_none(), "{unset_chat}");
        let unset_resp = build_body(&resp, &req("gpt-5-nano", Sampling::default()));
        assert!(unset_resp.get("reasoning").is_none(), "{unset_resp}");
    }

    #[test]
    fn anthropic_encodes_adaptive_manual_disabled_and_composes_with_schema() {
        let spec = ProviderSpec::anthropic();

        // Adaptive thinking from reasoning_effort alone (reproducible temp/top_p omitted)
        let adaptive = build_body(
            &spec,
            &req(
                "claude-sonnet-4-5",
                Sampling {
                    temperature: Some(0.0),
                    top_p: Some(1.0),
                    system: Some("Be brief.".into()),
                    reasoning_effort: Some(ReasoningEffort::Medium),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(adaptive["thinking"], json!({"type": "adaptive"}));
        assert_eq!(adaptive["output_config"]["effort"], "medium");
        assert!(adaptive.get("temperature").is_none(), "{adaptive}");
        assert!(adaptive.get("top_p").is_none(), "{adaptive}");
        assert_eq!(adaptive["system"], "Be brief.");

        // Manual budget alone
        let manual = build_body(
            &spec,
            &req(
                "claude-sonnet-4-5",
                Sampling {
                    temperature: Some(0.0),
                    top_p: Some(1.0),
                    thinking_budget: Some(2048),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(
            manual["thinking"],
            json!({"type": "enabled", "budget_tokens": 2048})
        );
        assert!(manual.get("output_config").is_none(), "{manual}");
        assert!(manual.get("temperature").is_none(), "{manual}");
        assert!(manual.get("top_p").is_none(), "{manual}");

        // Manual budget + effort + JSON Schema coexist inside output_config
        let schema = json!({"type": "object", "required": ["city"]});
        let combined = build_body(
            &spec,
            &req(
                "claude-sonnet-4-5",
                Sampling {
                    reasoning_effort: Some(ReasoningEffort::Minimal),
                    thinking_budget: Some(4096),
                    json_output: Some(JsonOutput::Schema(schema.clone())),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(
            combined["thinking"],
            json!({"type": "enabled", "budget_tokens": 4096})
        );
        assert_eq!(combined["output_config"]["effort"], "low");
        assert_eq!(
            combined["output_config"]["format"],
            json!({"type": "json_schema", "schema": schema})
        );

        // Disabled via Off or budget=0 keeps temperature (and omits top_p when temp set)
        for disabled_sampling in [
            Sampling {
                temperature: Some(0.2),
                top_p: Some(0.9),
                reasoning_effort: Some(ReasoningEffort::Off),
                ..Sampling::default()
            },
            Sampling {
                temperature: Some(0.2),
                top_p: Some(0.9),
                thinking_budget: Some(0),
                ..Sampling::default()
            },
        ] {
            let disabled = build_body(&spec, &req("claude-sonnet-4-5", disabled_sampling));
            assert_eq!(disabled["thinking"], json!({"type": "disabled"}));
            assert_eq!(disabled["temperature"].as_f64(), Some(0.2));
            assert!(disabled.get("top_p").is_none(), "{disabled}");
            assert!(disabled.get("output_config").is_none(), "{disabled}");
        }
    }

    #[test]
    fn gemini_and_vertex_enforce_mutual_exclusion_in_thinking_config() {
        for spec in [ProviderSpec::gemini(), ProviderSpec::vertex()] {
            // budget = 0
            let zero = build_body(
                &spec,
                &req(
                    "gemini-2.5-flash",
                    Sampling {
                        thinking_budget: Some(0),
                        ..Sampling::default()
                    },
                ),
            );
            assert_eq!(
                zero["generationConfig"]["thinkingConfig"],
                json!({"thinkingBudget": 0})
            );

            // effort = Off maps to thinkingBudget: 0
            let off = build_body(
                &spec,
                &req(
                    "gemini-2.5-flash",
                    Sampling {
                        reasoning_effort: Some(ReasoningEffort::Off),
                        ..Sampling::default()
                    },
                ),
            );
            assert_eq!(
                off["generationConfig"]["thinkingConfig"],
                json!({"thinkingBudget": 0})
            );

            // budget wins over effort (strict mutual exclusion)
            let both = build_body(
                &spec,
                &req(
                    "gemini-2.5-flash",
                    Sampling {
                        reasoning_effort: Some(ReasoningEffort::High),
                        thinking_budget: Some(2048),
                        ..Sampling::default()
                    },
                ),
            );
            assert_eq!(
                both["generationConfig"]["thinkingConfig"],
                json!({"thinkingBudget": 2048})
            );
            assert!(
                both["generationConfig"]["thinkingConfig"]
                    .get("thinkingLevel")
                    .is_none(),
                "{both}"
            );

            // effort alone uses thinkingLevel
            let level = build_body(
                &spec,
                &req(
                    "gemini-2.5-flash",
                    Sampling {
                        reasoning_effort: Some(ReasoningEffort::Minimal),
                        ..Sampling::default()
                    },
                ),
            );
            assert_eq!(
                level["generationConfig"]["thinkingConfig"],
                json!({"thinkingLevel": "minimal"})
            );
            assert!(
                level["generationConfig"]["thinkingConfig"]
                    .get("thinkingBudget")
                    .is_none(),
                "{level}"
            );

            // Unset omits thinkingConfig completely
            let unset = build_body(&spec, &req("gemini-2.5-flash", pinned()));
            assert!(
                unset["generationConfig"].get("thinkingConfig").is_none(),
                "{unset}"
            );
        }
    }

    #[test]
    fn bedrock_encodes_claude_thinking_and_omits_field_when_unused_or_non_claude() {
        let spec = ProviderSpec::bedrock();
        let claude = "anthropic.claude-sonnet-4-5-20250929-v1:0";

        // Claude without reasoning controls MUST NOT emit additionalModelRequestFields
        let no_reason = build_body(&spec, &req(claude, pinned()));
        assert!(
            no_reason.get("additionalModelRequestFields").is_none(),
            "must not emit null additionalModelRequestFields: {no_reason}"
        );
        assert_eq!(
            no_reason["inferenceConfig"]["temperature"].as_f64(),
            Some(0.0)
        );

        // Claude with active thinking omits temperature and topP
        let active = build_body(
            &spec,
            &req(
                claude,
                Sampling {
                    temperature: Some(0.0),
                    top_p: Some(1.0),
                    reasoning_effort: Some(ReasoningEffort::High),
                    thinking_budget: Some(4096),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(
            active["additionalModelRequestFields"]["thinking"],
            json!({"type": "enabled", "budget_tokens": 4096})
        );
        assert_eq!(
            active["additionalModelRequestFields"]["output_config"]["effort"],
            "high"
        );
        assert!(
            active["inferenceConfig"].get("temperature").is_none(),
            "{active}"
        );
        assert!(active["inferenceConfig"].get("topP").is_none(), "{active}");

        // Claude with disabled thinking keeps temperature (omits topP with temp)
        let disabled = build_body(
            &spec,
            &req(
                claude,
                Sampling {
                    temperature: Some(0.3),
                    top_p: Some(0.9),
                    reasoning_effort: Some(ReasoningEffort::Off),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(
            disabled["additionalModelRequestFields"]["thinking"],
            json!({"type": "disabled"})
        );
        assert_eq!(
            disabled["inferenceConfig"]["temperature"].as_f64(),
            Some(0.3)
        );
        assert!(
            disabled["inferenceConfig"].get("topP").is_none(),
            "{disabled}"
        );

        // Non-Claude Bedrock model ignores reasoning controls and preserves temperature + topP
        let llama = build_body(
            &spec,
            &req(
                "meta.llama3-70b-instruct-v1:0",
                Sampling {
                    temperature: Some(0.0),
                    top_p: Some(1.0),
                    reasoning_effort: Some(ReasoningEffort::High),
                    thinking_budget: Some(4096),
                    ..Sampling::default()
                },
            ),
        );
        assert!(
            llama.get("additionalModelRequestFields").is_none(),
            "{llama}"
        );
        assert_eq!(llama["inferenceConfig"]["temperature"].as_f64(), Some(0.0));
        assert_eq!(llama["inferenceConfig"]["topP"].as_f64(), Some(1.0));
    }

    #[test]
    fn ollama_and_cohere_handle_reasoning_controls() {
        let ollama = ProviderSpec::ollama_native();

        let off = build_body(
            &ollama,
            &req(
                "qwen3:8b",
                Sampling {
                    reasoning_effort: Some(ReasoningEffort::Off),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(off["think"], json!(false));

        let zero = build_body(
            &ollama,
            &req(
                "qwen3:8b",
                Sampling {
                    thinking_budget: Some(0),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(zero["think"], json!(false));

        for (effort, expected) in [
            (ReasoningEffort::Minimal, "low"),
            (ReasoningEffort::Low, "low"),
            (ReasoningEffort::Medium, "medium"),
            (ReasoningEffort::High, "high"),
        ] {
            let body = build_body(
                &ollama,
                &req(
                    "qwen3:8b",
                    Sampling {
                        reasoning_effort: Some(effort),
                        ..Sampling::default()
                    },
                ),
            );
            assert_eq!(body["think"], json!(expected), "{effort:?}: {body}");
        }

        let budget_only = build_body(
            &ollama,
            &req(
                "qwen3:8b",
                Sampling {
                    thinking_budget: Some(2048),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(budget_only["think"], json!(true));

        let unset = build_body(&ollama, &req("qwen3:8b", Sampling::default()));
        assert!(unset.get("think").is_none(), "{unset}");

        // Cohere ignores reasoning controls cleanly while keeping sampling
        let cohere = build_body(
            &ProviderSpec::cohere(),
            &req(
                "command-a-03-2025",
                Sampling {
                    temperature: Some(0.1),
                    top_p: Some(0.9),
                    reasoning_effort: Some(ReasoningEffort::High),
                    thinking_budget: Some(2048),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(cohere["temperature"].as_f64(), Some(0.1));
        assert_eq!(cohere["p"].as_f64(), Some(0.9));
        assert!(cohere.get("thinking").is_none(), "{cohere}");
        assert!(cohere.get("reasoning_effort").is_none(), "{cohere}");
        assert!(cohere.get("think").is_none(), "{cohere}");
    }

    #[test]
    fn anthropic_prompt_cache_places_breakpoints_for_5m_and_1h() {
        let spec = ProviderSpec::anthropic();

        // System only -> array block with cache_control; messages stay plain string
        let sys_5m = build_body(
            &spec,
            &req(
                "claude-sonnet-4-5",
                Sampling {
                    system: Some("You are terse.".into()),
                    prompt_cache: Some(PromptCache::Ephemeral5m),
                    ..Sampling::default()
                },
            ),
        );
        assert_eq!(
            sys_5m["system"],
            json!([{"type": "text", "text": "You are terse.", "cache_control": {"type": "ephemeral"}}])
        );
        assert_eq!(sys_5m["messages"][0]["content"], "hi");

        // System + tools with 1h -> both system and last tool carry ttl: "1h", messages untouched
        let mut sys_tools_req = req(
            "claude-sonnet-4-5",
            Sampling {
                system: Some("You are terse.".into()),
                prompt_cache: Some(PromptCache::Ephemeral1h),
                ..Sampling::default()
            },
        );
        sys_tools_req.tools = true;
        let sys_tools_1h = build_body(&spec, &sys_tools_req);
        let cc_1h = json!({"type": "ephemeral", "ttl": "1h"});
        assert_eq!(sys_tools_1h["system"][0]["cache_control"], cc_1h);
        assert_eq!(sys_tools_1h["tools"][0]["cache_control"], cc_1h);
        assert_eq!(sys_tools_1h["messages"][0]["content"], "hi");

        // Tools only -> tool carries cache_control, system absent (never auto-vivified!)
        let mut tools_only = req(
            "claude-sonnet-4-5",
            Sampling {
                prompt_cache: Some(PromptCache::Ephemeral5m),
                ..Sampling::default()
            },
        );
        tools_only.tools = true;
        let tools_body = build_body(&spec, &tools_only);
        assert!(tools_body.get("system").is_none(), "{tools_body}");
        assert_eq!(
            tools_body["tools"][0]["cache_control"],
            json!({"type": "ephemeral"})
        );
        assert_eq!(tools_body["messages"][0]["content"], "hi");

        // Message fallback when neither system nor tools is present
        let msg_fallback = build_body(
            &spec,
            &req(
                "claude-sonnet-4-5",
                Sampling {
                    prompt_cache: Some(PromptCache::Ephemeral5m),
                    ..Sampling::default()
                },
            ),
        );
        assert!(msg_fallback.get("system").is_none(), "{msg_fallback}");
        assert_eq!(
            msg_fallback["messages"][0]["content"],
            json!([{"type": "text", "text": "hi", "cache_control": {"type": "ephemeral"}}])
        );

        // Blank system and blank message guard: no cache_control attached on empty text
        let mut blank_req = req(
            "claude-sonnet-4-5",
            Sampling {
                system: Some("   ".into()),
                prompt_cache: Some(PromptCache::Ephemeral5m),
                ..Sampling::default()
            },
        );
        blank_req.prompt = "   ";
        let blank_body = build_body(&spec, &blank_req);
        assert_eq!(blank_body["system"], "   ");
        assert_eq!(blank_body["messages"][0]["content"], "   ");
    }

    #[test]
    fn bedrock_prompt_cache_handles_claude_vs_nova_ttl_and_fallbacks() {
        let spec = ProviderSpec::bedrock();
        let claude = "anthropic.claude-sonnet-4-5-20250929-v1:0";
        let nova = "amazon.nova-pro-v1:0";

        // Claude 1h with system + tools pushes cachePoint with ttl: "1h" to both; messages untouched
        let mut claude_req = req(
            claude,
            Sampling {
                system: Some("Long shared prefix.".into()),
                prompt_cache: Some(PromptCache::Ephemeral1h),
                ..Sampling::default()
            },
        );
        claude_req.tools = true;
        let claude_body = build_body(&spec, &claude_req);
        let cp_1h = json!({"cachePoint": {"type": "default", "ttl": "1h"}});
        assert_eq!(claude_body["system"][1], cp_1h);
        assert_eq!(claude_body["toolConfig"]["tools"][1], cp_1h);
        assert_eq!(
            claude_body["messages"][0]["content"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );

        // Non-Claude (Nova) with 1h omits ttl and uses {"type": "default"}
        let nova_req = req(
            nova,
            Sampling {
                system: Some("Long shared prefix.".into()),
                prompt_cache: Some(PromptCache::Ephemeral1h),
                ..Sampling::default()
            },
        );
        let nova_body = build_body(&spec, &nova_req);
        assert_eq!(
            nova_body["system"][1],
            json!({"cachePoint": {"type": "default"}})
        );

        // Message fallback when no system/tools present
        let fallback = build_body(
            &spec,
            &req(
                claude,
                Sampling {
                    prompt_cache: Some(PromptCache::Ephemeral5m),
                    ..Sampling::default()
                },
            ),
        );
        assert!(fallback.get("system").is_none(), "{fallback}");
        assert_eq!(
            fallback["messages"][0]["content"][1],
            json!({"cachePoint": {"type": "default"}})
        );

        // Blank system and blank message guard
        let mut blank_req = req(
            claude,
            Sampling {
                system: Some("   ".into()),
                prompt_cache: Some(PromptCache::Ephemeral5m),
                ..Sampling::default()
            },
        );
        blank_req.prompt = "   ";
        let blank_body = build_body(&spec, &blank_req);
        assert_eq!(blank_body["system"].as_array().map(Vec::len), Some(1));
        assert_eq!(
            blank_body["messages"][0]["content"]
                .as_array()
                .map(Vec::len),
            Some(1)
        );
    }

    #[test]
    fn openai_prompt_cache_key_is_scoped_bounded_stable_and_leak_free() {
        let secret_sys = "CONFIDENTIAL_SYSTEM_PROMPT_TEXT_9981";
        let sampling_5m = Sampling {
            system: Some(secret_sys.into()),
            prompt_cache: Some(PromptCache::Ephemeral5m),
            ..Sampling::default()
        };

        for spec in [ProviderSpec::openai(), ProviderSpec::openai_responses()] {
            let mut r1 = req("gpt-4o-mini", sampling_5m.clone());
            r1.prompt = "Question 1 about Rust";
            let mut r2 = req("gpt-4o-mini", sampling_5m.clone());
            r2.prompt = "Question 2 about SQL";

            let b1 = build_body(&spec, &r1);
            let b2 = build_body(&spec, &r2);
            let k1 = b1["prompt_cache_key"].as_str().expect("key present");
            let k2 = b2["prompt_cache_key"].as_str().expect("key present");

            assert_eq!(
                k1, k2,
                "shared system prompt must yield identical routing key across workload prompts"
            );
            assert!(k1.starts_with("llmrace-"), "{k1}");
            assert_eq!(k1.len(), 40);
            assert!(k1.len() <= 64);
            assert!(!k1.contains("CONFIDENTIAL"), "{k1}");
            assert!(!k1.contains("Question"), "{k1}");
            assert!(
                b1.get("prompt_cache_retention").is_none(),
                "must not emit prompt_cache_retention: {b1}"
            );

            // Different model -> different routing key
            let r_other_model = req("gpt-5-nano", sampling_5m.clone());
            let k_other = build_body(&spec, &r_other_model)["prompt_cache_key"]
                .as_str()
                .expect("key")
                .to_string();
            assert_ne!(k1, k_other);
        }

        // Non-OpenAI OpenAI-compatible specs and unsupported wires MUST NOT emit prompt_cache_key
        for spec in [
            ProviderSpec::groq(),
            ProviderSpec::openrouter(),
            ProviderSpec::ollama(),
            ProviderSpec::azure_openai("res", "dep"),
            ProviderSpec::custom("vllm", "http://localhost/v1/chat/completions", None, "m"),
            ProviderSpec::gemini(),
            ProviderSpec::vertex(),
            ProviderSpec::cohere(),
            ProviderSpec::ollama_native(),
        ] {
            let body = build_body(&spec, &req("m", sampling_5m.clone()));
            assert!(
                body.get("prompt_cache_key").is_none(),
                "{} must not emit prompt_cache_key: {body}",
                spec.id
            );
            assert!(
                body.get("prompt_cache_retention").is_none(),
                "{} must not emit prompt_cache_retention: {body}",
                spec.id
            );
        }
    }

    #[test]
    fn multi_tool_definitions_precedence_and_prompt_cache_breakpoints() {
        use crate::tools::ToolDefinition;

        let tools = [
            ToolDefinition {
                name: "get_weather".into(),
                description: "Weather".into(),
                parameters: json!({"type": "object", "required": ["city"]}),
            },
            ToolDefinition {
                name: "get_time".into(),
                description: "UTC clock".into(),
                parameters: json!({"type": "object"}),
            },
        ];
        let single_fallback = ToolDefinition {
            name: "fallback_tool".into(),
            description: "fallback".into(),
            parameters: json!({"type": "object"}),
        };
        let mut r = req(
            "claude-sonnet-4-5",
            Sampling {
                prompt_cache: Some(PromptCache::Ephemeral5m),
                ..Sampling::default()
            },
        );
        r.tool_definitions = &tools;
        r.tool = Some(&single_fallback);
        r.tools = true;

        // Anthropic: tool_definitions wins over tool and tools, cache_control on last tool only.
        let anth = build_body(&ProviderSpec::anthropic(), &r);
        let anth_tools = anth["tools"].as_array().expect("anthropic tools");
        assert_eq!(anth_tools.len(), 2);
        assert_eq!(anth_tools[0]["name"], "get_weather");
        assert!(anth_tools[0].get("cache_control").is_none());
        assert_eq!(anth_tools[1]["name"], "get_time");
        assert_eq!(anth_tools[1]["cache_control"], json!({"type": "ephemeral"}));

        // Bedrock: single trailing cachePoint after all toolSpecs.
        let br = build_body(&ProviderSpec::bedrock(), &r);
        let br_tools = br["toolConfig"]["tools"].as_array().expect("bedrock tools");
        assert_eq!(br_tools.len(), 3);
        assert_eq!(br_tools[0]["toolSpec"]["name"], "get_weather");
        assert_eq!(br_tools[1]["toolSpec"]["name"], "get_time");
        assert_eq!(br_tools[2], json!({"cachePoint": {"type": "default"}}));

        // OpenAI: prompt_cache_key changes when second tool in array changes.
        let mut r_oa1 = req(
            "gpt-4o-mini",
            Sampling {
                prompt_cache: Some(PromptCache::Ephemeral5m),
                ..Sampling::default()
            },
        );
        r_oa1.tool_definitions = &tools;
        let tools_modified = [
            tools[0].clone(),
            ToolDefinition {
                name: "get_time_v2".into(),
                description: "UTC clock".into(),
                parameters: json!({"type": "object"}),
            },
        ];
        let mut r_oa2 = r_oa1.clone();
        r_oa2.tool_definitions = &tools_modified;
        let k1 = build_body(&ProviderSpec::openai(), &r_oa1)["prompt_cache_key"]
            .as_str()
            .expect("k1")
            .to_string();
        let k2 = build_body(&ProviderSpec::openai(), &r_oa2)["prompt_cache_key"]
            .as_str()
            .expect("k2")
            .to_string();
        assert_ne!(
            k1, k2,
            "prompt_cache_key must depend on every tool in array"
        );

        // Gemini: single function_declarations wrapper containing both tools.
        let gem = build_body(&ProviderSpec::gemini(), &r);
        assert_eq!(gem["tools"].as_array().map(Vec::len), Some(1));
        assert_eq!(
            gem["tools"][0]["function_declarations"]
                .as_array()
                .map(Vec::len),
            Some(2)
        );
    }

    fn sample_png_and_jpeg() -> (ImageAttachment, ImageAttachment) {
        let png = ImageAttachment::from_bytes(&[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x02, 0x00, 0x00,
            0x00,
        ])
        .expect("png");
        let jpeg =
            ImageAttachment::from_bytes(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I'])
                .expect("jpeg");
        (png, jpeg)
    }

    #[test]
    fn multimodal_user_turn_encodes_all_nine_wires_single_and_multi_turn() {
        use crate::workload::{MessageRole, WorkloadMessage};

        let (png, jpeg) = sample_png_and_jpeg();
        let imgs = [png.clone(), jpeg.clone()];
        let mut r = req("m", Sampling::default());
        r.prompt = "Compare both charts.";
        r.images = &imgs;

        // 1. OpenAiCompat & Cohere: content array [image_url..., text]
        for spec in [ProviderSpec::openai(), ProviderSpec::cohere()] {
            let b = build_body(&spec, &r);
            let content = b["messages"][0]["content"].as_array().expect("array");
            assert_eq!(content.len(), 3);
            assert_eq!(content[0]["type"], "image_url");
            assert_eq!(content[0]["image_url"]["url"], png.to_data_uri());
            assert_eq!(content[1]["type"], "image_url");
            assert_eq!(content[1]["image_url"]["url"], jpeg.to_data_uri());
            assert_eq!(
                content[2],
                json!({"type": "text", "text": "Compare both charts."})
            );
        }

        // 2. OpenAiResponses: input[0].content [input_image (plain string image_url), input_text]
        let resp = build_body(&ProviderSpec::openai_responses(), &r);
        let rc = resp["input"][0]["content"].as_array().expect("array");
        assert_eq!(rc.len(), 3);
        assert_eq!(
            rc[0],
            json!({"type": "input_image", "image_url": png.to_data_uri()})
        );
        assert!(
            rc[0]["image_url"].is_string(),
            "Responses wire requires plain string image_url"
        );
        assert_eq!(
            rc[1],
            json!({"type": "input_image", "image_url": jpeg.to_data_uri()})
        );
        assert_eq!(
            rc[2],
            json!({"type": "input_text", "text": "Compare both charts."})
        );

        // 3. Anthropic: content [image base64 source..., text]
        let anth = build_body(&ProviderSpec::anthropic(), &r);
        let ac = anth["messages"][0]["content"].as_array().expect("array");
        assert_eq!(ac.len(), 3);
        assert_eq!(
            ac[0],
            json!({
                "type": "image",
                "source": {"type": "base64", "media_type": "image/png", "data": png.base64()},
            })
        );
        assert_eq!(
            ac[1],
            json!({
                "type": "image",
                "source": {"type": "base64", "media_type": "image/jpeg", "data": jpeg.base64()},
            })
        );
        assert_eq!(
            ac[2],
            json!({"type": "text", "text": "Compare both charts."})
        );

        // 4 & 5. Gemini & Vertex: contents[0].parts [inlineData..., text]
        for spec in [ProviderSpec::gemini(), ProviderSpec::vertex()] {
            let gem = build_body(&spec, &r);
            let parts = gem["contents"][0]["parts"].as_array().expect("parts");
            assert_eq!(parts.len(), 3);
            assert_eq!(
                parts[0],
                json!({"inlineData": {"mimeType": "image/png", "data": png.base64()}})
            );
            assert_eq!(
                parts[1],
                json!({"inlineData": {"mimeType": "image/jpeg", "data": jpeg.base64()}})
            );
            assert_eq!(parts[2], json!({"text": "Compare both charts."}));
        }

        // 6. Bedrock Converse: messages[0].content [image format/source.bytes..., text]
        let br = build_body(&ProviderSpec::bedrock(), &r);
        let bc = br["messages"][0]["content"].as_array().expect("content");
        assert_eq!(bc.len(), 3);
        assert_eq!(
            bc[0],
            json!({"image": {"format": "png", "source": {"bytes": png.base64()}}})
        );
        assert_eq!(
            bc[1],
            json!({"image": {"format": "jpeg", "source": {"bytes": jpeg.base64()}}})
        );
        assert_eq!(bc[2], json!({"text": "Compare both charts."}));

        // 7. Ollama native: raw base64 strings (NO data: prefix) in messages[0].images
        let ol = build_body(&ProviderSpec::ollama_native(), &r);
        assert_eq!(ol["messages"][0]["content"], "Compare both charts.");
        assert_eq!(
            ol["messages"][0]["images"],
            json!([png.base64(), jpeg.base64()])
        );
        assert!(!ol["messages"][0]["images"][0]
            .as_str()
            .expect("raw base64 string")
            .starts_with("data:"));

        // 8. Mock: null body
        assert_eq!(build_body(&ProviderSpec::mock(), &r), json!(null));

        // Multi-turn messages: images attach ONLY to the final User turn
        let history = [
            WorkloadMessage {
                role: MessageRole::User,
                content: "First turn".into(),
            },
            WorkloadMessage {
                role: MessageRole::Assistant,
                content: "Send the screenshot.".into(),
            },
            WorkloadMessage {
                role: MessageRole::User,
                content: "Here it is.".into(),
            },
        ];
        r.messages = &history;
        let oa_multi = build_body(&ProviderSpec::openai(), &r);
        assert_eq!(oa_multi["messages"][0]["content"], "First turn");
        assert_eq!(oa_multi["messages"][1]["content"], "Send the screenshot.");
        assert!(oa_multi["messages"][2]["content"].is_array());
        assert_eq!(oa_multi["messages"][2]["content"][0]["type"], "image_url");
        assert_eq!(oa_multi["messages"][2]["content"][2]["text"], "Here it is.");

        let ol_multi = build_body(&ProviderSpec::ollama_native(), &r);
        assert!(ol_multi["messages"][0].get("images").is_none());
        assert!(ol_multi["messages"][1].get("images").is_none());
        assert_eq!(
            ol_multi["messages"][2]["images"].as_array().map(Vec::len),
            Some(2)
        );
    }

    #[test]
    fn multimodal_prompt_caching_handles_images_across_openai_anthropic_and_bedrock() {
        let (png, jpeg) = sample_png_and_jpeg();
        let sampling_5m = Sampling {
            prompt_cache: Some(PromptCache::Ephemeral5m),
            ..Sampling::default()
        };

        let mut r_png = req("gpt-4o-mini", sampling_5m.clone());
        r_png.images = std::slice::from_ref(&png);
        let mut r_jpeg = req("gpt-4o-mini", sampling_5m.clone());
        r_jpeg.images = std::slice::from_ref(&jpeg);

        let k_png = build_body(&ProviderSpec::openai(), &r_png)["prompt_cache_key"]
            .as_str()
            .expect("key")
            .to_string();
        let k_jpeg = build_body(&ProviderSpec::openai(), &r_jpeg)["prompt_cache_key"]
            .as_str()
            .expect("key")
            .to_string();
        assert_ne!(
            k_png, k_jpeg,
            "different attached images must produce distinct OpenAI prompt_cache_keys"
        );

        // Anthropic fallback places cache_control on trailing text block of [image, text]
        let anth = build_body(&ProviderSpec::anthropic(), &r_png);
        assert!(anth["messages"][0]["content"][0]
            .get("cache_control")
            .is_none());
        assert_eq!(
            anth["messages"][0]["content"][1]["cache_control"],
            json!({"type": "ephemeral"})
        );

        // Bedrock fallback appends cachePoint after [image, text]
        let br = build_body(&ProviderSpec::bedrock(), &r_png);
        assert_eq!(
            br["messages"][0]["content"][2],
            json!({"cachePoint": {"type": "default"}})
        );
    }
}
