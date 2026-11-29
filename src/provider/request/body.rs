//! Pure JSON request-body builders for every wire protocol.
//!
//! No credentials, no headers, and no network I/O happen here.

use super::{CompletionRequest, JsonOutput, Sampling};
use crate::provider::spec::{ProviderSpec, Wire};
use serde_json::json;

/// JSON body for one completion. Pure: no credentials, no I/O.
pub(super) fn build_body(spec: &ProviderSpec, req: &CompletionRequest<'_>) -> serde_json::Value {
    let mut body = match spec.wire {
        Wire::Mock => json!(null),
        Wire::OpenAiCompat => {
            // gpt-5 / o-series reject `max_tokens` (HTTP 400) and require
            // `max_completion_tokens` instead.
            let cap_key = if requires_completion_tokens(req.model) {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            let mut body = json!({
                "model": req.model,
                "messages": [{"role": "user", "content": req.prompt}],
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
            "input": [{
                "role": "user",
                "content": [{"type": "input_text", "text": req.prompt}],
            }],
            "stream": true,
            "max_output_tokens": req.max_tokens,
        }),
        Wire::Anthropic | Wire::Cohere => json!({
            "model": req.model,
            "max_tokens": req.max_tokens,
            "messages": [{"role": "user", "content": req.prompt}],
            "stream": true,
        }),
        // Vertex speaks the Gemini streaming wire; the OAuth token is
        // attached at send time, not in the body.
        Wire::Gemini | Wire::Vertex => json!({
            "contents": [{"role": "user", "parts": [{"text": req.prompt}]}],
            "generationConfig": {"maxOutputTokens": req.max_tokens},
        }),
        // Converse is model-agnostic: one document works for Anthropic,
        // Amazon, Meta and Mistral on Bedrock. The decoder already reads
        // `contentBlockDelta` / `metadata` from this operation.
        Wire::Bedrock => json!({
            "messages": [{"role": "user", "content": [{"text": req.prompt}]}],
            "inferenceConfig": {"maxTokens": req.max_tokens},
        }),
        Wire::Ollama => json!({
            "model": req.model,
            "messages": [{"role": "user", "content": req.prompt}],
            "stream": true,
            "options": {"num_predict": req.max_tokens},
        }),
    };
    apply_messages(&mut body, spec.wire, req);
    apply_sampling(&mut body, spec.wire, req.model, &req.sampling);
    if let Some(json_output) = &req.sampling.json_output {
        apply_json_output(&mut body, spec.wire, json_output);
    }
    if let Some(tool) = req.tool {
        attach_tool(&mut body, spec.wire, tool);
    } else if req.tools {
        let task = req
            .tool_task
            .and_then(crate::tools::find)
            .unwrap_or_else(default_tool_task);
        attach_tool(
            &mut body,
            spec.wire,
            &crate::tools::ToolDefinition {
                name: task.function.to_string(),
                description: task.description.to_string(),
                parameters: (task.parameters)(),
            },
        );
    }
    body
}

fn apply_messages(body: &mut serde_json::Value, wire: Wire, req: &CompletionRequest<'_>) {
    if req.messages.is_empty() {
        return;
    }
    let turns = req.messages.iter().map(|message| {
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
                let part = if role == "assistant" {
                    "output_text"
                } else {
                    "input_text"
                };
                json!({"role": role, "content": [{"type": part, "text": message.content}]})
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

fn attach_tool(body: &mut serde_json::Value, wire: Wire, tool: &crate::tools::ToolDefinition) {
    match wire {
        Wire::Mock => {}
        Wire::Bedrock => body["toolConfig"] = crate::tools::tool_body(wire, tool),
        Wire::OpenAiCompat
        | Wire::OpenAiResponses
        | Wire::Anthropic
        | Wire::Gemini
        | Wire::Vertex
        | Wire::Cohere
        | Wire::Ollama => body["tools"] = crate::tools::tool_body(wire, tool),
    }
}

fn is_claude_model(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    lower.contains("claude") || lower.contains("anthropic")
}

/// Writes sampling controls in each wire's native shape.
///
/// OpenAI reasoning models (gpt-5, o-series) reject `temperature`,
/// `top_p` and `seed`; those fields are omitted so a mixed race can still
/// pin sampling for the classic models beside them. The system prompt is
/// still sent — those models accept it. Anthropic (and Claude on Bedrock)
/// reject sending both `temperature` and `top_p` together, so `top_p` is
/// omitted when `temperature` is set.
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
            prepend_system_message(body, sampling.system.as_deref());
        }
        Wire::Anthropic => {
            if let Some(t) = sampling.temperature {
                body["temperature"] = json!(t);
            }
            if sampling.temperature.is_none() {
                if let Some(p) = sampling.top_p {
                    body["top_p"] = json!(p);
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
            if let Some(sys) = sampling.system.as_deref() {
                body["systemInstruction"] = json!({"parts": [{"text": sys}]});
            }
        }
        Wire::Bedrock => {
            if let Some(t) = sampling.temperature {
                body["inferenceConfig"]["temperature"] = json!(t);
            }
            if !(sampling.temperature.is_some() && is_claude_model(model)) {
                if let Some(p) = sampling.top_p {
                    body["inferenceConfig"]["topP"] = json!(p);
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

/// OpenAI models that reject `max_tokens` and require
/// `max_completion_tokens` (gpt-5 family and the o-series reasoning models).
pub(super) fn requires_completion_tokens(model: &str) -> bool {
    let m = model.rsplit('/').next().unwrap_or(model);
    m.starts_with("gpt-5") || m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4")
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
            tool: None,
        }
    }

    fn pinned() -> Sampling {
        Sampling {
            temperature: Some(0.0),
            top_p: Some(1.0),
            seed: Some(7),
            system: Some("Be brief.".into()),
            json_output: None,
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
}
