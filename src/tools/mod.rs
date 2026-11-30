//! Tool-call benchmarking: a registry of tool tasks, per-wire tool
//! schemas, and per-task argument validation.
//!
//! Tasks are selected with `--tools [name]` (default `weather`).

mod match_eval;
mod schema;

use crate::provider::Wire;
use serde_json::{json, Value};

pub use match_eval::{
    answer_matches, answer_matches_mode, compile_answer_regex, evaluate_task, task_ok,
    task_ok_match, task_ok_with_tool, TaskEvalOutcome, ToolEval,
};
pub(crate) use schema::check_schema_with_budget;
pub use schema::{
    check_schema, value_matches_schema, MAX_PROMPT_SCHEMA_NODES, MAX_PROMPT_SCHEMA_PATTERNS,
    MAX_WORKLOAD_SCHEMA_PATTERNS,
};

/// Maximum UTF-8 byte length of a declared or streamed tool function name.
pub const MAX_TOOL_NAME_BYTES: usize = 128;
/// Maximum UTF-8 byte length of a declared tool description.
pub const MAX_TOOL_DESCRIPTION_BYTES: usize = 8_192;
/// Maximum number of tool definitions allowed on a single workload prompt.
pub const MAX_TOOLS_PER_PROMPT: usize = 64;

/// One benchmarkable tool-calling task.
#[derive(Debug, Clone, Copy)]
pub struct ToolTask {
    /// Registry name used on the CLI (`--tools <name>`).
    pub name: &'static str,
    /// One-line description for `--help`-style listings.
    pub description: &'static str,
    /// Function name sent in the tool schema.
    pub function: &'static str,
    /// User prompt that should trigger the tool call.
    pub prompt: &'static str,
    /// JSON-schema `parameters` object for the function.
    pub parameters: fn() -> Value,
    /// Validates accumulated tool-call argument JSON for this task.
    pub validate: fn(&str) -> bool,
}

/// The weather task: `get_weather(city)`.
fn weather() -> ToolTask {
    ToolTask {
        name: "weather",
        description: "get_weather(city) — classic single-argument lookup",
        function: "get_weather",
        prompt: "What is the weather in Paris right now? Use the provided tool.",
        parameters: || {
            json!({
                "type": "object",
                "properties": {
                    "city": {"type": "string", "description": "City name"},
                    "units": {"type": "string", "enum": ["celsius", "fahrenheit"]}
                },
                "required": ["city"]
            })
        },
        validate: |args| {
            serde_json::from_str::<Value>(args)
                .ok()
                .and_then(|v| v.get("city").and_then(Value::as_str).map(str::to_string))
                .is_some_and(|c| !c.is_empty())
        },
    }
}

/// The math task: `calculate(expression)`.
fn math() -> ToolTask {
    ToolTask {
        name: "math",
        description: "calculate(expression) — argument must contain a digit",
        function: "calculate",
        prompt: "What is 17 * 23? Use the calculator tool.",
        parameters: || {
            json!({
                "type": "object",
                "properties": {
                    "expression": {"type": "string", "description": "Arithmetic expression"}
                },
                "required": ["expression"]
            })
        },
        validate: |args| {
            serde_json::from_str::<Value>(args)
                .ok()
                .and_then(|v| {
                    v.get("expression")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .is_some_and(|e| e.chars().any(|c| c.is_ascii_digit()))
        },
    }
}

/// The lookup task: `search_docs(query)`.
fn lookup() -> ToolTask {
    ToolTask {
        name: "lookup",
        description: "search_docs(query) — open-ended retrieval query",
        function: "search_docs",
        prompt: "When was Rust 1.0 released? Use the search tool.",
        parameters: || {
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "description": "Search query"}
                },
                "required": ["query"]
            })
        },
        validate: |args| {
            serde_json::from_str::<Value>(args)
                .ok()
                .and_then(|v| v.get("query").and_then(Value::as_str).map(str::to_string))
                .is_some_and(|q| !q.is_empty())
        },
    }
}

/// A tool declared on a workload prompt.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ToolDefinition {
    /// Function name sent in the tool schema.
    pub name: String,
    /// One-line description sent with the schema.
    #[serde(default)]
    pub description: String,
    /// JSON Schema for the arguments object.
    pub parameters: serde_json::Value,
}

/// All built-in tool tasks.
pub fn registry() -> Vec<ToolTask> {
    vec![weather(), math(), lookup()]
}

/// Looks up a task by name; `None` for unknown names.
#[must_use]
pub fn find(name: &str) -> Option<ToolTask> {
    registry().into_iter().find(|t| t.name == name)
}

/// Builds the wire-specific `tools` request field for a task.
#[must_use]
pub fn tool_schema(task: &ToolTask, wire: Wire) -> Value {
    tool_body(
        wire,
        &ToolDefinition {
            name: task.function.to_string(),
            description: task.description.to_string(),
            parameters: (task.parameters)(),
        },
    )
}

/// The JSON value assigned to a wire's tools field for one or more definitions.
///
/// An empty slice yields `[]`. Bedrock receives a `toolConfig` document with
/// all `toolSpec` entries under `tools`. Gemini and Vertex wrap all
/// definitions inside a single `[{"function_declarations": [...]}]` element.
/// Mock receives `[]`.
#[must_use]
pub fn tools_body(wire: Wire, tools: &[ToolDefinition]) -> Value {
    if tools.is_empty() {
        return json!([]);
    }
    match wire {
        Wire::OpenAiCompat | Wire::Cohere | Wire::Ollama => Value::Array(
            tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.parameters,
                        }
                    })
                })
                .collect(),
        ),
        Wire::OpenAiResponses => Value::Array(
            tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.parameters,
                    })
                })
                .collect(),
        ),
        Wire::Anthropic => Value::Array(
            tools
                .iter()
                .map(|tool| {
                    json!({
                        "name": tool.name,
                        "description": tool.description,
                        "input_schema": tool.parameters,
                    })
                })
                .collect(),
        ),
        Wire::Gemini | Wire::Vertex => {
            let decls: Vec<Value> = tools
                .iter()
                .map(|tool| {
                    json!({
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.parameters,
                    })
                })
                .collect();
            json!([{ "function_declarations": decls }])
        }
        Wire::Bedrock => {
            let specs: Vec<Value> = tools
                .iter()
                .map(|tool| {
                    json!({
                        "toolSpec": {
                            "name": tool.name,
                            "description": tool.description,
                            "inputSchema": { "json": tool.parameters },
                        }
                    })
                })
                .collect();
            json!({ "tools": specs })
        }
        Wire::Mock => json!([]),
    }
}

/// The JSON value assigned to a wire's tools field for one definition.
///
/// Bedrock receives a `toolConfig` document. Vertex uses the Gemini
/// `function_declarations` shape. Mock receives nothing.
#[must_use]
pub fn tool_body(wire: Wire, tool: &ToolDefinition) -> Value {
    tools_body(wire, std::slice::from_ref(tool))
}

/// Validates accumulated tool-call arguments as JSON containing a `city`.
///
/// Legacy helper for the default weather task; prefer [`ToolTask::validate`]
/// via [`find`] when the task is selectable.
pub fn validate_args(args: &str) -> bool {
    (weather().validate)(args)
}

/// The user prompt for the default (weather) tool-calling task.
pub fn tool_task_prompt() -> &'static str {
    weather().prompt
}

/// Builds the wire-specific `tools` request field for the weather task.
///
/// Legacy helper; prefer [`tool_schema`] with a task from [`find`].
pub fn weather_tool(wire: Wire) -> Value {
    tool_schema(&weather(), wire)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_tool_schemas_and_annotations_pass_check_schema() {
        for task in registry() {
            let params = (task.parameters)();
            assert!(
                check_schema(&params).is_ok(),
                "{} failed check_schema: {:?}",
                task.name,
                check_schema(&params)
            );
        }
        let pydantic_style = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "WeatherQuery",
            "description": "Lookup query",
            "$comment": "generated",
            "type": "object",
            "properties": {
                "city": {
                    "type": "string",
                    "description": "City name",
                    "default": "Paris"
                }
            },
            "required": ["city"]
        });
        assert!(check_schema(&pydantic_style).is_ok());
    }

    #[test]
    fn tools_body_encodes_multi_tool_arrays_for_every_wire() {
        let defs = vec![
            ToolDefinition {
                name: "get_weather".into(),
                description: "Weather lookup".into(),
                parameters: json!({"type": "object", "required": ["city"]}),
            },
            ToolDefinition {
                name: "get_time".into(),
                description: "Current UTC time".into(),
                parameters: json!({"type": "object"}),
            },
        ];
        // Empty slice always yields [].
        for wire in [
            Wire::OpenAiCompat,
            Wire::OpenAiResponses,
            Wire::Anthropic,
            Wire::Gemini,
            Wire::Vertex,
            Wire::Cohere,
            Wire::Bedrock,
            Wire::Ollama,
            Wire::Mock,
        ] {
            assert_eq!(tools_body(wire, &[]), json!([]));
        }

        for wire in [Wire::OpenAiCompat, Wire::Cohere, Wire::Ollama] {
            let v = tools_body(wire, &defs);
            assert_eq!(v.as_array().map(Vec::len), Some(2));
            assert_eq!(v[0]["type"], "function");
            assert_eq!(v[0]["function"]["name"], "get_weather");
            assert_eq!(v[1]["function"]["name"], "get_time");
        }

        let resp = tools_body(Wire::OpenAiResponses, &defs);
        assert_eq!(resp.as_array().map(Vec::len), Some(2));
        assert_eq!(resp[0]["type"], "function");
        assert_eq!(resp[0]["name"], "get_weather");
        assert_eq!(resp[1]["name"], "get_time");

        let anth = tools_body(Wire::Anthropic, &defs);
        assert_eq!(anth.as_array().map(Vec::len), Some(2));
        assert_eq!(anth[0]["name"], "get_weather");
        assert!(anth[0].get("input_schema").is_some());
        assert_eq!(anth[1]["name"], "get_time");

        for wire in [Wire::Gemini, Wire::Vertex] {
            let g = tools_body(wire, &defs);
            // Single outer wrapper with all declarations inside.
            assert_eq!(g.as_array().map(Vec::len), Some(1));
            let decls = g[0]["function_declarations"].as_array().expect("decls");
            assert_eq!(decls.len(), 2);
            assert_eq!(decls[0]["name"], "get_weather");
            assert_eq!(decls[1]["name"], "get_time");
        }

        let br = tools_body(Wire::Bedrock, &defs);
        let br_tools = br["tools"].as_array().expect("bedrock tools");
        assert_eq!(br_tools.len(), 2);
        assert_eq!(br_tools[0]["toolSpec"]["name"], "get_weather");
        assert_eq!(
            br_tools[0]["toolSpec"]["inputSchema"]["json"]["required"][0],
            "city"
        );
        assert_eq!(br_tools[1]["toolSpec"]["name"], "get_time");

        assert_eq!(tools_body(Wire::Mock, &defs), json!([]));
        assert_eq!(
            tool_body(Wire::Anthropic, &defs[0]),
            tools_body(Wire::Anthropic, &defs[..1])
        );
    }
}
