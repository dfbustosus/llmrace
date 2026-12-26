//! A shared prompt workload: one JSON object per line.
//!
//! A race, a suite entry and a ramp all draw from the same file, so the
//! winner is not an artifact of one sentence. `expect` is scored after the
//! round. `match` chooses how: exact (the default), a substring, or a regex.

use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Maximum UTF-8 byte length of a grading rubric (8 KiB).
pub const MAX_RUBRIC_BYTES: usize = 8_192;

/// How `expect` is compared to the trimmed answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExpectMatch {
    /// Trimmed text, or a JSON object or number. The default when `match` is absent.
    #[default]
    Exact,
    /// Case-sensitive substring of the trimmed answer.
    Contains,
    /// Regex against the trimmed answer. Compiled when the file is read.
    Regex,
    /// `expect` is a JSON Schema. The trimmed answer must be JSON that matches it.
    #[serde(rename = "json_schema")]
    JsonSchema,
}

impl ExpectMatch {
    /// The wire name recorded in the request hash.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Contains => "contains",
            Self::Regex => "regex",
            Self::JsonSchema => "json_schema",
        }
    }

    fn is_exact(&self) -> bool {
        *self == Self::Exact
    }
}

/// One turn in a workload conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadMessage {
    /// `user` or `assistant`.
    pub role: MessageRole,
    /// Turn text.
    pub content: String,
}

/// A role in a workload conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    /// A user turn.
    User,
    /// An assistant turn.
    Assistant,
}

impl MessageRole {
    /// The role name written into an OpenAI-compatible message.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

/// One prompt in a workload file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkloadPrompt {
    /// Stable id. Per-prompt rows in the report use this, not the text.
    pub id: String,
    /// The user prompt sent on this round. Empty when [`messages`](Self::messages)
    /// carries the conversation; parse fills it with the last user turn.
    #[serde(default)]
    pub prompt: String,
    /// System prompt for this round only. Wins over the race-level system prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// Prior and current turns. When non-empty, this is the conversation sent
    /// on the wire, and it must end with a user turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<WorkloadMessage>,
    /// Optional multimodal image attachments sent alongside the user prompt
    /// (or on the final user turn when [`Self::messages`] is non-empty).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<crate::image::ImageAttachment>,
    /// Optional expected answer. Absent means this prompt has no text check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<String>,
    /// How [`expect`](Self::expect) is compared. Absent means exact.
    #[serde(
        default,
        rename = "match",
        skip_serializing_if = "ExpectMatch::is_exact"
    )]
    pub expect_match: ExpectMatch,
    /// A tool this prompt must call. The streamed arguments are checked
    /// against `parameters`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<crate::tools::ToolDefinition>,
    /// Multiple tools offered to the model for tool-selection evaluation.
    /// Mutually exclusive with [`Self::tool`]. When more than one tool is
    /// declared, [`Self::expect_tool`] is required.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<crate::tools::ToolDefinition>,
    /// Expected tool function name that must be selected from [`Self::tool`]
    /// or [`Self::tools`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_tool: Option<String>,
    /// Optional LLM-as-judge grading rubric for this prompt (overrides any
    /// race-level rubric).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rubric: Option<String>,
}

impl WorkloadPrompt {
    /// A single user turn with no expected answer.
    #[must_use]
    pub fn text(id: impl Into<String>, prompt: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            prompt: prompt.into(),
            system: None,
            messages: Vec::new(),
            images: Vec::new(),
            expect: None,
            expect_match: ExpectMatch::Exact,
            tool: None,
            tools: Vec::new(),
            expect_tool: None,
            rubric: None,
        }
    }

    /// Appends one multimodal image attachment to this prompt.
    #[must_use]
    pub fn with_image(mut self, image: crate::image::ImageAttachment) -> Self {
        self.images.push(image);
        self
    }

    /// Appends multiple multimodal image attachments to this prompt.
    #[must_use]
    pub fn with_images(
        mut self,
        images: impl IntoIterator<Item = crate::image::ImageAttachment>,
    ) -> Self {
        self.images.extend(images);
        self
    }
}

#[derive(Deserialize)]
struct RawLine {
    id: String,
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    system: Option<String>,
    #[serde(default)]
    messages: Vec<WorkloadMessage>,
    #[serde(default)]
    images: Vec<String>,
    #[serde(default)]
    expect: Option<String>,
    #[serde(default, rename = "match")]
    expect_match: ExpectMatch,
    #[serde(default)]
    tool: Option<crate::tools::ToolDefinition>,
    #[serde(default)]
    tools: Vec<crate::tools::ToolDefinition>,
    #[serde(default)]
    expect_tool: Option<String>,
    #[serde(default)]
    rubric: Option<String>,
}

fn validate_tool_name(name: &str, line_no: usize, label: &str) -> Result<()> {
    if name.trim().is_empty() {
        return Err(Error::Config(format!(
            "workload line {line_no}: {label} is empty"
        )));
    }
    if name.len() > crate::tools::MAX_TOOL_NAME_BYTES {
        return Err(Error::Config(format!(
            "workload line {line_no}: {label} exceeds {} bytes",
            crate::tools::MAX_TOOL_NAME_BYTES
        )));
    }
    if name.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(Error::Config(format!(
            "workload line {line_no}: {label} must not contain whitespace or control characters"
        )));
    }
    Ok(())
}

fn validate_tool_description(description: &str, line_no: usize) -> Result<()> {
    if description.len() > crate::tools::MAX_TOOL_DESCRIPTION_BYTES {
        return Err(Error::Config(format!(
            "workload line {line_no}: tool description exceeds {} bytes",
            crate::tools::MAX_TOOL_DESCRIPTION_BYTES
        )));
    }
    Ok(())
}

/// Parses a JSONL workload purely in memory (zero filesystem I/O).
///
/// Blank lines are skipped. Ids must be unique and both `id` and `prompt`
/// (or `messages`) must be non-empty. Inline `data:image/...;base64,...`
/// entries in `"images"` are accepted; relative file paths require
/// [`load`] from disk.
pub fn parse(text: &str) -> Result<Vec<WorkloadPrompt>> {
    parse_with_base_dir(text, None)
}

fn parse_with_base_dir(text: &str, base_dir: Option<&Path>) -> Result<Vec<WorkloadPrompt>> {
    let mut prompts = Vec::new();
    let mut seen = BTreeSet::new();
    let mut workload_patterns: usize = 0;
    let mut canonical_root: Option<PathBuf> = None;
    let mut file_cache: HashMap<PathBuf, crate::image::ImageAttachment> = HashMap::new();
    let mut sha_cache: HashMap<String, crate::image::ImageAttachment> = HashMap::new();
    let mut unique_image_bytes: usize = 0;

    for (line_no, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let ln = line_no + 1;
        let raw: RawLine = serde_json::from_str(line)
            .map_err(|e| Error::Config(format!("workload line {ln}: {e}")))?;
        if raw.images.len() > crate::image::MAX_IMAGES_PER_PROMPT {
            return Err(Error::Config(format!(
                "workload line {ln}: prompt attaches {} images (maximum {})",
                raw.images.len(),
                crate::image::MAX_IMAGES_PER_PROMPT
            )));
        }
        let mut resolved_images = Vec::with_capacity(raw.images.len());
        for raw_img in &raw.images {
            if crate::image::starts_with_data_scheme(raw_img) {
                let parsed = crate::image::ImageAttachment::from_data_uri(raw_img)
                    .map_err(|e| Error::Config(format!("workload line {ln}: {e}")))?;
                let img = if let Some(existing) = sha_cache.get(parsed.sha256()) {
                    existing.clone()
                } else {
                    unique_image_bytes = unique_image_bytes.saturating_add(parsed.byte_len());
                    if unique_image_bytes > crate::image::MAX_WORKLOAD_IMAGE_BYTES {
                        return Err(Error::Config(format!(
                            "workload line {ln}: workload exceeds {} cumulative unique image bytes",
                            crate::util::format_byte_limit(
                                crate::image::MAX_WORKLOAD_IMAGE_BYTES as u64
                            )
                        )));
                    }
                    sha_cache.insert(parsed.sha256().to_string(), parsed.clone());
                    parsed
                };
                resolved_images.push(img);
            } else {
                let Some(dir) = base_dir else {
                    return Err(Error::Config(format!(
                        "workload line {ln}: relative image file paths require loading a workload file from disk; use a 'data:image/<png|jpeg|webp|gif>;base64,...' URI for in-memory or MCP workloads"
                    )));
                };
                if canonical_root.is_none() {
                    let root = std::fs::canonicalize(dir).map_err(|e| {
                        Error::Config(format!(
                            "workload line {ln}: resolving workload directory: {e}"
                        ))
                    })?;
                    canonical_root = Some(root);
                }
                let Some(root) = canonical_root.as_deref() else {
                    return Err(Error::Config(format!(
                        "workload line {ln}: missing canonical workload directory"
                    )));
                };
                let target = crate::image::resolve_workload_image_path(raw_img, root)
                    .map_err(|e| Error::Config(format!("workload line {ln}: {e}")))?;
                let img = if let Some(cached) = file_cache.get(&target) {
                    cached.clone()
                } else {
                    let loaded = crate::image::load_canonical_workload_image(&target, raw_img)
                        .map_err(|e| Error::Config(format!("workload line {ln}: {e}")))?;
                    let deduped = if let Some(existing) = sha_cache.get(loaded.sha256()) {
                        existing.clone()
                    } else {
                        unique_image_bytes = unique_image_bytes.saturating_add(loaded.byte_len());
                        if unique_image_bytes > crate::image::MAX_WORKLOAD_IMAGE_BYTES {
                            return Err(Error::Config(format!(
                                "workload line {ln}: workload exceeds {} cumulative unique image bytes",
                                crate::util::format_byte_limit(
                                    crate::image::MAX_WORKLOAD_IMAGE_BYTES as u64
                                )
                            )));
                        }
                        sha_cache.insert(loaded.sha256().to_string(), loaded.clone());
                        loaded
                    };
                    file_cache.insert(target, deduped.clone());
                    deduped
                };
                resolved_images.push(img);
            }
        }
        crate::image::validate_prompt_images(&resolved_images)
            .map_err(|e| Error::Config(format!("workload line {ln}: {e}")))?;

        let item = WorkloadPrompt {
            id: raw.id,
            prompt: raw.prompt,
            system: raw.system,
            messages: raw.messages,
            images: resolved_images,
            expect: raw.expect,
            expect_match: raw.expect_match,
            tool: raw.tool,
            tools: raw.tools,
            expect_tool: raw.expect_tool,
            rubric: raw.rubric,
        };
        if item.id.trim().is_empty() {
            return Err(Error::Config(format!("workload line {ln}: id is empty")));
        }
        if item.prompt.trim().is_empty() && item.messages.is_empty() {
            return Err(Error::Config(format!(
                "workload line {ln}: prompt is empty"
            )));
        }
        if !item.messages.is_empty() {
            let last = item.messages.last();
            if last.is_none_or(|message| message.role != MessageRole::User) {
                return Err(Error::Config(format!(
                    "workload line {ln}: messages must end with a user turn"
                )));
            }
            for message in &item.messages {
                if message.content.trim().is_empty() {
                    return Err(Error::Config(format!(
                        "workload line {ln}: a message is empty"
                    )));
                }
            }
        }
        if let Some(system) = &item.system {
            if system.trim().is_empty() {
                return Err(Error::Config(format!(
                    "workload line {ln}: system prompt is empty"
                )));
            }
        }
        if item.expect_match != ExpectMatch::Exact && item.expect.is_none() {
            return Err(Error::Config(format!(
                "workload line {ln}: {} match needs expect",
                item.expect_match.as_str()
            )));
        }
        if item.expect_match == ExpectMatch::Regex {
            if let Some(pattern) = &item.expect {
                crate::tools::compile_answer_regex(pattern).map_err(|e| {
                    Error::Config(format!("workload line {ln}: invalid regex: {e}"))
                })?;
            }
        }
        if item.expect_match == ExpectMatch::JsonSchema {
            if let Some(schema) = &item.expect {
                let value: serde_json::Value = serde_json::from_str(schema).map_err(|e| {
                    Error::Config(format!("workload line {ln}: invalid json schema: {e}"))
                })?;
                let mut nodes = 0;
                let mut patterns = 0;
                crate::tools::check_schema_with_budget(&value, &mut nodes, 1024, &mut patterns, 32)
                    .map_err(|e| {
                        Error::Config(format!("workload line {ln}: invalid json schema: {e}"))
                    })?;
                workload_patterns = workload_patterns.saturating_add(patterns);
                if workload_patterns > crate::tools::MAX_WORKLOAD_SCHEMA_PATTERNS {
                    return Err(Error::Config(format!(
                        "workload line {ln}: workload exceeds {} schema patterns",
                        crate::tools::MAX_WORKLOAD_SCHEMA_PATTERNS
                    )));
                }
            }
        }
        if item.tool.is_some() && !item.tools.is_empty() {
            return Err(Error::Config(format!(
                "workload line {ln}: cannot specify both 'tool' and 'tools'"
            )));
        }
        if let Some(tool) = &item.tool {
            validate_tool_name(&tool.name, ln, "tool name")?;
            validate_tool_description(&tool.description, ln)?;
            let mut nodes = 0;
            let mut patterns = 0;
            crate::tools::check_schema_with_budget(
                &tool.parameters,
                &mut nodes,
                1024,
                &mut patterns,
                32,
            )
            .map_err(|e| Error::Config(format!("workload line {ln}: invalid tool schema: {e}")))?;
            workload_patterns = workload_patterns.saturating_add(patterns);
            if workload_patterns > crate::tools::MAX_WORKLOAD_SCHEMA_PATTERNS {
                return Err(Error::Config(format!(
                    "workload line {ln}: workload exceeds {} schema patterns",
                    crate::tools::MAX_WORKLOAD_SCHEMA_PATTERNS
                )));
            }
        }
        if !item.tools.is_empty() {
            if item.tools.len() > crate::tools::MAX_TOOLS_PER_PROMPT {
                return Err(Error::Config(format!(
                    "workload line {ln}: prompt declares {} tools (max {})",
                    item.tools.len(),
                    crate::tools::MAX_TOOLS_PER_PROMPT
                )));
            }
            let mut tool_names = BTreeSet::new();
            let mut prompt_nodes = 0;
            let mut prompt_patterns = 0;
            for tool in &item.tools {
                validate_tool_name(&tool.name, ln, "tool name")?;
                validate_tool_description(&tool.description, ln)?;
                if !tool_names.insert(tool.name.as_str()) {
                    return Err(Error::Config(format!(
                        "workload line {ln}: duplicate tool name '{}'",
                        tool.name
                    )));
                }
                crate::tools::check_schema_with_budget(
                    &tool.parameters,
                    &mut prompt_nodes,
                    crate::tools::MAX_PROMPT_SCHEMA_NODES,
                    &mut prompt_patterns,
                    crate::tools::MAX_PROMPT_SCHEMA_PATTERNS,
                )
                .map_err(|e| {
                    Error::Config(format!(
                        "workload line {ln}: invalid schema for tool '{}': {e}",
                        tool.name
                    ))
                })?;
            }
            workload_patterns = workload_patterns.saturating_add(prompt_patterns);
            if workload_patterns > crate::tools::MAX_WORKLOAD_SCHEMA_PATTERNS {
                return Err(Error::Config(format!(
                    "workload line {ln}: workload exceeds {} schema patterns",
                    crate::tools::MAX_WORKLOAD_SCHEMA_PATTERNS
                )));
            }
            if item.tools.len() > 1 && item.expect_tool.is_none() {
                return Err(Error::Config(format!(
                    "workload line {ln}: multi-tool prompt requires 'expect_tool'"
                )));
            }
        }
        if let Some(expect_tool) = &item.expect_tool {
            validate_tool_name(expect_tool, ln, "expect_tool")?;
            let matches_declared = if let Some(tool) = &item.tool {
                tool.name == *expect_tool
            } else if !item.tools.is_empty() {
                item.tools.iter().any(|t| t.name == *expect_tool)
            } else {
                return Err(Error::Config(format!(
                    "workload line {ln}: 'expect_tool' requires 'tool' or non-empty 'tools'"
                )));
            };
            if !matches_declared {
                return Err(Error::Config(format!(
                    "workload line {ln}: expect_tool '{expect_tool}' does not match any declared tool"
                )));
            }
        }
        if let Some(rubric) = &item.rubric {
            crate::judge::validate_rubric(rubric)
                .map_err(|e| Error::Config(format!("workload line {ln}: invalid rubric: {e}")))?;
        }
        let mut item = item;
        if item.prompt.trim().is_empty() {
            if let Some(last) = item.messages.last() {
                item.prompt.clone_from(&last.content);
            }
        }
        if !seen.insert(item.id.clone()) {
            return Err(Error::Config(format!(
                "workload id '{}' is repeated",
                item.id
            )));
        }
        prompts.push(item);
    }
    if prompts.is_empty() {
        return Err(Error::Config("workload file has no prompts".into()));
    }
    Ok(prompts)
}

/// Loads a JSONL workload from disk, resolving any relative `"images"` file
/// paths within the workload file's parent directory.
pub fn load(path: &Path) -> Result<Vec<WorkloadPrompt>> {
    let text = crate::util::read_regular_file_bounded(path, 10 * 1024 * 1024, "workload").map_err(
        |e| match e {
            Error::Io(io) => Error::Config(format!("reading workload {}: {io}", path.display())),
            other => other,
        },
    )?;
    let base_dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    parse_with_base_dir(&text, Some(base_dir)).map_err(|e| match e {
        Error::Config(msg) => Error::Config(format!("{} ({})", msg, path.display())),
        other => other,
    })
}

/// The prompt for this round. Warmup uses the first item. Measured rounds
/// walk the file in order and wrap, and every lane uses the same index.
pub fn prompt_for<'a>(
    single: &'a str,
    workload: &'a [WorkloadPrompt],
    warmup: usize,
    round: usize,
) -> (&'a str, &'a str) {
    if workload.is_empty() {
        return ("", single);
    }
    let index = round.saturating_sub(warmup) % workload.len();
    let item = &workload[index];
    (item.id.as_str(), item.prompt.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_validates_multi_tool_expect_tool_rubric_and_budgets() {
        let valid = r#"{"id":"t1","prompt":"Weather in Paris?","tools":[{"name":"get_weather","description":"Lookup","parameters":{"type":"object","properties":{"city":{"type":"string"}},"required":["city"]}},{"name":"get_time","description":"Clock","parameters":{"type":"object"}}],"expect_tool":"get_weather","rubric":"Must accurately call get_weather."}"#;
        let parsed = parse(valid).expect("valid multi-tool workload");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].tools.len(), 2);
        assert_eq!(parsed[0].expect_tool.as_deref(), Some("get_weather"));
        assert!(parsed[0].rubric.is_some());

        // Rejects both tool and tools
        let both = r#"{"id":"t1","prompt":"hi","tool":{"name":"a","parameters":{"type":"object"}},"tools":[{"name":"b","parameters":{"type":"object"}}],"expect_tool":"b"}"#;
        assert!(parse(both).is_err());

        // Rejects multi-tool without expect_tool
        let no_expect = r#"{"id":"t1","prompt":"hi","tools":[{"name":"a","parameters":{"type":"object"}},{"name":"b","parameters":{"type":"object"}}]}"#;
        assert!(parse(no_expect).is_err());

        // Rejects expect_tool not matching declared tools
        let bad_expect = r#"{"id":"t1","prompt":"hi","tools":[{"name":"a","parameters":{"type":"object"}}],"expect_tool":"missing"}"#;
        assert!(parse(bad_expect).is_err());

        // Rejects expect_tool without tool or tools
        let orphan_expect = r#"{"id":"t1","prompt":"hi","expect_tool":"a"}"#;
        assert!(parse(orphan_expect).is_err());

        // Rejects duplicate tool names
        let dup = r#"{"id":"t1","prompt":"hi","tools":[{"name":"a","parameters":{"type":"object"}},{"name":"a","parameters":{"type":"object"}}],"expect_tool":"a"}"#;
        assert!(parse(dup).is_err());

        // Rejects control/whitespace/overlong tool name and overlong description
        let ctrl_name = r#"{"id":"t1","prompt":"hi","tools":[{"name":"bad\tname","parameters":{"type":"object"}}]}"#;
        assert!(parse(ctrl_name).is_err());
        let long_name = format!(
            r#"{{"id":"t1","prompt":"hi","tools":[{{"name":"{}","parameters":{{"type":"object"}}}}]}}"#,
            "x".repeat(crate::tools::MAX_TOOL_NAME_BYTES + 1)
        );
        assert!(parse(&long_name).is_err());
        let long_desc = format!(
            r#"{{"id":"t1","prompt":"hi","tools":[{{"name":"ok","description":"{}","parameters":{{"type":"object"}}}}]}}"#,
            "d".repeat(crate::tools::MAX_TOOL_DESCRIPTION_BYTES + 1)
        );
        assert!(parse(&long_desc).is_err());

        // Rejects blank, NUL-containing, or overlong rubric
        assert!(parse(r#"{"id":"r1","prompt":"hi","rubric":"   "}"#).is_err());
        assert!(parse(r#"{"id":"r1","prompt":"hi","rubric":"ok\u0000bad"}"#).is_err());
        let big_rubric = format!(
            r#"{{"id":"r1","prompt":"hi","rubric":"{}"}}"#,
            "r".repeat(MAX_RUBRIC_BYTES + 1)
        );
        assert!(parse(&big_rubric).is_err());

        // Rejects > MAX_TOOLS_PER_PROMPT
        let too_many: Vec<serde_json::Value> = (0..=crate::tools::MAX_TOOLS_PER_PROMPT)
            .map(|i| serde_json::json!({"name": format!("f{i}"), "parameters": {"type": "object"}}))
            .collect();
        let line = serde_json::json!({
            "id": "many",
            "prompt": "hi",
            "tools": too_many,
            "expect_tool": "f0"
        })
        .to_string();
        assert!(parse(&line).is_err());

        // Cumulative workload schema pattern budget (> MAX_WORKLOAD_SCHEMA_PATTERNS = 256)
        // 9 prompts * 30 patterns each = 270 > 256 (each prompt <= 64 and <= 32 per schema)
        let mut props = serde_json::Map::new();
        for i in 0..30 {
            props.insert(
                format!("p{i}"),
                serde_json::json!({"type": "string", "pattern": format!("^a{i}$")}),
            );
        }
        let mut lines = Vec::new();
        for p in 0..9 {
            lines.push(
                serde_json::json!({
                    "id": format!("w{p}"),
                    "prompt": "hi",
                    "tool": {"name": "fn_a", "parameters": {"type": "object", "properties": props}}
                })
                .to_string(),
            );
        }
        assert!(parse(&lines.join("\n")).is_err());
    }
}
