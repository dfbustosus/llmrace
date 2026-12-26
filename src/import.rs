//! External evaluation workload importers (`--import-workload`).
//!
//! Converts common evaluation formats — **Promptfoo** (JSON or YAML),
//! **OpenAI Evals** (JSONL), **HuggingFace Datasets** (JSONL), and
//! **RFC-4180 CSV** spreadsheets — into validated `llmrace`
//! [`WorkloadPrompt`] lists and JSONL strings with zero extra crate
//! dependencies.

use crate::error::{Error, Result};
use crate::workload::{self, ExpectMatch, MessageRole, WorkloadMessage, WorkloadPrompt};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Maximum input file size accepted by [`import_file`] (8 MiB).
pub const MAX_IMPORT_BYTES: usize = 8 * 1024 * 1024;

/// Maximum number of prompts produced by a single import.
pub const MAX_IMPORT_PROMPTS: usize = 4_096;

/// Maximum number of columns accepted in a single CSV row.
pub const MAX_CSV_COLUMNS: usize = 256;

/// Supported external evaluation dataset formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportFormat {
    /// Detect format automatically from content structure.
    #[default]
    Auto,
    /// OpenAI Evals JSONL (`input` + `ideal`).
    OpenAiEvals,
    /// HuggingFace datasets JSONL (`question`/`instruction`/`prompt` + `answer`/`output`/`target`).
    HuggingFace,
    /// Promptfoo configuration (JSON or YAML with `prompts` + `tests`).
    Promptfoo,
    /// RFC-4180 CSV spreadsheet with header row (`prompt`/`question`/`input`/`instruction`, optional `expect`, `match`, `id`, `system`, `rubric`).
    Csv,
}

impl ImportFormat {
    /// Parses a CLI format flag value (case-insensitive).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "openai-evals" | "openai" => Some(Self::OpenAiEvals),
            "huggingface" | "hf" => Some(Self::HuggingFace),
            "promptfoo" => Some(Self::Promptfoo),
            "csv" => Some(Self::Csv),
            _ => None,
        }
    }

    /// Canonical lowercase format name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::OpenAiEvals => "openai-evals",
            Self::HuggingFace => "huggingface",
            Self::Promptfoo => "promptfoo",
            Self::Csv => "csv",
        }
    }
}

impl std::fmt::Display for ImportFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Reads and imports an external evaluation file into validated [`WorkloadPrompt`]s.
pub fn import_file(path: &Path, format: ImportFormat) -> Result<Vec<WorkloadPrompt>> {
    let raw = crate::util::read_regular_file_bounded(path, MAX_IMPORT_BYTES, "import workload")?;
    import_str(&raw, format)
}

/// Imports an external evaluation document from a string into validated [`WorkloadPrompt`]s.
pub fn import_str(raw: &str, format: ImportFormat) -> Result<Vec<WorkloadPrompt>> {
    if raw.len() > MAX_IMPORT_BYTES {
        return Err(Error::Config(format!(
            "import input exceeds {} byte limit",
            MAX_IMPORT_BYTES
        )));
    }
    let resolved = match format {
        ImportFormat::Auto => detect_format(raw)?,
        other => other,
    };
    let prompts = match resolved {
        ImportFormat::OpenAiEvals => import_openai_evals(raw)?,
        ImportFormat::HuggingFace => import_huggingface(raw)?,
        ImportFormat::Promptfoo => import_promptfoo(raw)?,
        ImportFormat::Csv => import_csv(raw)?,
        ImportFormat::Auto => unreachable!("resolved format is never Auto"),
    };
    if prompts.is_empty() {
        return Err(Error::Config(format!(
            "imported 0 prompts using format '{resolved}'"
        )));
    }
    if prompts.len() > MAX_IMPORT_PROMPTS {
        return Err(Error::Config(format!(
            "import produced {} prompts (maximum {MAX_IMPORT_PROMPTS})",
            prompts.len()
        )));
    }
    // Validate through the canonical workload parser so regex DFA caps,
    // JSON Schema support, rubric caps, and unique IDs match `--workload`.
    let jsonl = serialize_jsonl(&prompts)?;
    workload::parse(&jsonl)
}

/// Serializes imported prompts into canonical `llmrace` JSONL, validating the
/// serialized output through [`workload::parse`].
pub fn to_jsonl(prompts: &[WorkloadPrompt]) -> Result<String> {
    let jsonl = serialize_jsonl(prompts)?;
    let _ = workload::parse(&jsonl)?;
    Ok(jsonl)
}

fn serialize_jsonl(prompts: &[WorkloadPrompt]) -> Result<String> {
    let mut out = String::new();
    for p in prompts {
        let line = serde_json::to_string(p)
            .map_err(|e| Error::Config(format!("serializing imported prompt '{}': {e}", p.id)))?;
        out.push_str(&line);
        out.push('\n');
    }
    Ok(out)
}

fn detect_format(raw: &str) -> Result<ImportFormat> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Error::Config("import input is empty".into()));
    }
    if trimmed.starts_with('{') {
        if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(trimmed) {
            if obj.get("tests").is_some_and(Value::is_array) {
                return Ok(ImportFormat::Promptfoo);
            }
        }
    }
    let first_nonempty = trimmed
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'));
    if let Some(first) = first_nonempty {
        if first.starts_with('{') {
            let val: Value = serde_json::from_str(first).map_err(|e| {
                Error::Config(format!("auto-detect failed parsing JSONL line 1: {e}"))
            })?;
            if let Some(obj) = val.as_object() {
                if obj.contains_key("ideal")
                    || (obj.contains_key("input") && obj["input"].is_array())
                {
                    return Ok(ImportFormat::OpenAiEvals);
                }
            }
            return Ok(ImportFormat::HuggingFace);
        }
    }
    if let Some(first) = first_nonempty {
        if first.starts_with("prompts:") || first.starts_with("tests:") {
            return Ok(ImportFormat::Promptfoo);
        }
    }
    if looks_like_csv(trimmed) {
        return Ok(ImportFormat::Csv);
    }
    if trimmed.lines().any(|line| {
        let t = line.trim_start();
        t.starts_with("tests:") || t.starts_with("prompts:")
    }) {
        return Ok(ImportFormat::Promptfoo);
    }
    Err(Error::Config(
        "could not auto-detect import format; pass --import-format (promptfoo|openai-evals|huggingface|csv)"
            .into(),
    ))
}

fn looks_like_csv(trimmed: &str) -> bool {
    let stripped = trimmed.strip_prefix('\u{feff}').unwrap_or(trimmed);
    let first_non_ws = stripped.trim_start();
    if first_non_ws.is_empty() || first_non_ws.starts_with('#') {
        return false;
    }
    let Ok(rows) = parse_csv_records_prefix(stripped, 2) else {
        return false;
    };
    if rows.len() < 2 {
        return false;
    }
    let Some(header) = rows.first() else {
        return false;
    };
    if header.len() < 2 || header.iter().any(|col| col.contains(": ")) {
        return false;
    }
    header.iter().any(|col| {
        matches!(
            col.trim().to_ascii_lowercase().as_str(),
            "prompt" | "question" | "input" | "instruction"
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CsvState {
    Field,
    Quoted,
    AfterQuote,
}

fn push_csv_field(row: &mut Vec<String>, field: &mut String, row_no: usize) -> Result<()> {
    if row.len() >= MAX_CSV_COLUMNS {
        return Err(Error::Config(format!(
            "csv row {row_no}: exceeds maximum {MAX_CSV_COLUMNS} columns"
        )));
    }
    row.push(std::mem::take(field));
    Ok(())
}

fn flush_csv_row(
    rows: &mut Vec<Vec<String>>,
    row: &mut Vec<String>,
    max_rows: usize,
    stop_at_limit: bool,
) -> Result<bool> {
    if row.iter().any(|c| !c.trim().is_empty()) {
        rows.push(std::mem::take(row));
        if rows.len() >= max_rows && stop_at_limit {
            return Ok(true);
        }
        if rows.len() > max_rows {
            return Err(Error::Config(format!(
                "csv input exceeds maximum {max_rows} rows"
            )));
        }
    } else {
        row.clear();
    }
    Ok(false)
}

fn parse_csv_records_prefix(raw: &str, stop_after_rows: usize) -> Result<Vec<Vec<String>>> {
    parse_csv_records_inner(raw, stop_after_rows, true)
}

fn parse_csv_records(raw: &str, max_rows: usize) -> Result<Vec<Vec<String>>> {
    parse_csv_records_inner(raw, max_rows, false)
}

fn parse_csv_records_inner(
    raw: &str,
    max_rows: usize,
    stop_at_limit: bool,
) -> Result<Vec<Vec<String>>> {
    let input = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut chars = input.chars().peekable();
    let mut state = CsvState::Field;

    while let Some(ch) = chars.next() {
        let row_no = rows.len() + 1;
        match state {
            CsvState::Quoted => {
                if ch == '"' {
                    if chars.peek() == Some(&'"') {
                        let _ = chars.next();
                        field.push('"');
                    } else {
                        state = CsvState::AfterQuote;
                    }
                } else {
                    field.push(ch);
                }
            }
            CsvState::AfterQuote => match ch {
                ',' => {
                    push_csv_field(&mut row, &mut field, row_no)?;
                    state = CsvState::Field;
                }
                '\r' | '\n' => {
                    if ch == '\r' && chars.peek() == Some(&'\n') {
                        let _ = chars.next();
                    }
                    push_csv_field(&mut row, &mut field, row_no)?;
                    if flush_csv_row(&mut rows, &mut row, max_rows, stop_at_limit)? {
                        return Ok(rows);
                    }
                    state = CsvState::Field;
                }
                ' ' | '\t' => {}
                other => {
                    return Err(Error::Config(format!(
                        "csv row {row_no}: unexpected character '{other}' after closing quote"
                    )));
                }
            },
            CsvState::Field => match ch {
                '"' if field.chars().all(|c| c == ' ' || c == '\t') => {
                    field.clear();
                    state = CsvState::Quoted;
                }
                '"' => {
                    return Err(Error::Config(format!(
                        "csv row {row_no}: unescaped quote inside unquoted field"
                    )));
                }
                ',' => {
                    push_csv_field(&mut row, &mut field, row_no)?;
                }
                '\r' | '\n' => {
                    if ch == '\r' && chars.peek() == Some(&'\n') {
                        let _ = chars.next();
                    }
                    push_csv_field(&mut row, &mut field, row_no)?;
                    if flush_csv_row(&mut rows, &mut row, max_rows, stop_at_limit)? {
                        return Ok(rows);
                    }
                }
                other => field.push(other),
            },
        }
    }

    if state == CsvState::Quoted {
        return Err(Error::Config(format!(
            "csv row {}: unclosed quoted field",
            rows.len() + 1
        )));
    }

    if !field.is_empty() || !row.is_empty() || state == CsvState::AfterQuote {
        push_csv_field(&mut row, &mut field, rows.len() + 1)?;
        let _ = flush_csv_row(&mut rows, &mut row, max_rows, stop_at_limit)?;
    }

    Ok(rows)
}

fn import_csv(raw: &str) -> Result<Vec<WorkloadPrompt>> {
    let rows = parse_csv_records(raw, MAX_IMPORT_PROMPTS + 1)?;
    let Some((header_row, data_rows)) = rows.split_first() else {
        return Err(Error::Config("csv input is empty".into()));
    };

    let headers: Vec<String> = header_row
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();

    let col = |names: &[&str]| -> Option<usize> {
        names
            .iter()
            .find_map(|name| headers.iter().position(|h| h == name))
    };

    let prompt_col = col(&["prompt", "question"]);
    let instruction_col = col(&["instruction"]);
    let input_col = col(&["input"]);
    if prompt_col.is_none() && instruction_col.is_none() && input_col.is_none() {
        return Err(Error::Config(
            "csv header must contain a 'prompt', 'question', 'instruction', or 'input' column"
                .into(),
        ));
    }

    let id_col = col(&["id", "name", "task_id", "question_id"]);
    let expect_col = col(&["expect", "expected", "answer", "ideal", "output", "target"]);
    let match_col = col(&["match", "match_mode"]);
    let system_col = col(&["system", "system_prompt"]);
    let rubric_col = col(&["rubric"]);

    let cell = |record: &[String], idx: Option<usize>| -> Option<String> {
        idx.and_then(|i| record.get(i))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    let mut prompts = Vec::with_capacity(data_rows.len());
    let mut seen_ids = BTreeSet::new();

    for (idx, record) in data_rows.iter().enumerate() {
        let row_no = idx + 2;
        let prompt_text = if let Some(p) = cell(record, prompt_col) {
            p
        } else {
            match (cell(record, instruction_col), cell(record, input_col)) {
                (Some(instr), Some(inp)) => format!("{instr}\n\n{inp}"),
                (Some(instr), None) => instr,
                (None, Some(inp)) => inp,
                (None, None) => {
                    return Err(Error::Config(format!(
                        "csv row {row_no}: prompt cell is empty"
                    )));
                }
            }
        };

        let base_id = cell(record, id_col)
            .map(|raw_id| slugify(&raw_id))
            .unwrap_or_else(|| format!("csv-{}", idx + 1));
        let id = unique_id(&base_id, &mut seen_ids);

        let mut expect = cell(record, expect_col);
        let expect_match = match cell(record, match_col)
            .map(|m| m.to_ascii_lowercase())
            .as_deref()
        {
            None | Some("exact") => ExpectMatch::Exact,
            Some("contains") => ExpectMatch::Contains,
            Some("icontains") => {
                if let Some(val) = expect.take() {
                    expect = Some(format!("(?i){}", regex::escape(&val)));
                }
                ExpectMatch::Regex
            }
            Some("regex") => ExpectMatch::Regex,
            Some("json_schema") => ExpectMatch::JsonSchema,
            Some(other) => {
                return Err(Error::Config(format!(
                    "csv row {row_no}: unsupported match mode '{other}' (expected exact, contains, icontains, regex, or json_schema)"
                )));
            }
        };

        prompts.push(WorkloadPrompt {
            id,
            prompt: prompt_text,
            system: cell(record, system_col),
            messages: Vec::new(),
            images: Vec::new(),
            expect,
            expect_match,
            tool: None,
            tools: Vec::new(),
            expect_tool: None,
            rubric: cell(record, rubric_col),
        });
    }

    Ok(prompts)
}

fn import_openai_evals(raw: &str) -> Result<Vec<WorkloadPrompt>> {
    let mut prompts = Vec::new();
    let mut seen_ids = BTreeSet::new();

    for (line_idx, raw_line) in raw.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let val: Value = serde_json::from_str(line).map_err(|e| {
            Error::Config(format!(
                "openai-evals line {}: invalid JSON: {e}",
                line_idx + 1
            ))
        })?;
        let obj = val.as_object().ok_or_else(|| {
            Error::Config(format!(
                "openai-evals line {}: expected JSON object",
                line_idx + 1
            ))
        })?;
        let base_id = extract_id(obj).unwrap_or_else(|| format!("eval-{}", line_idx + 1));
        let id = unique_id(&base_id, &mut seen_ids);

        let input = obj.get("input").ok_or_else(|| {
            Error::Config(format!(
                "openai-evals line {}: missing 'input' field",
                line_idx + 1
            ))
        })?;

        let mut system: Option<String> = None;
        let mut messages: Vec<WorkloadMessage> = Vec::new();
        let prompt_text: String;

        match input {
            Value::String(s) => {
                prompt_text = s.clone();
            }
            Value::Array(items) => {
                for item in items {
                    let role = item.get("role").and_then(Value::as_str).unwrap_or("user");
                    let content = item
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if content.trim().is_empty() {
                        continue;
                    }
                    match role {
                        "system" | "developer" => match &mut system {
                            Some(existing) => {
                                existing.push('\n');
                                existing.push_str(&content);
                            }
                            None => system = Some(content),
                        },
                        "assistant" => messages.push(WorkloadMessage {
                            role: MessageRole::Assistant,
                            content,
                        }),
                        _ => messages.push(WorkloadMessage {
                            role: MessageRole::User,
                            content,
                        }),
                    }
                }
                if messages.is_empty() {
                    return Err(Error::Config(format!(
                        "openai-evals line {}: 'input' has no user message",
                        line_idx + 1
                    )));
                }
                if messages.len() == 1 && messages[0].role == MessageRole::User {
                    prompt_text = messages.remove(0).content;
                } else {
                    prompt_text = messages
                        .iter()
                        .rev()
                        .find(|m| m.role == MessageRole::User)
                        .map(|m| m.content.clone())
                        .unwrap_or_default();
                }
            }
            _ => {
                return Err(Error::Config(format!(
                    "openai-evals line {}: 'input' must be a string or message array",
                    line_idx + 1
                )));
            }
        }

        let (expect, expect_match) = match obj.get("ideal") {
            None | Some(Value::Null) => (None, ExpectMatch::Exact),
            Some(Value::Array(arr)) => {
                let choices: Vec<String> = arr
                    .iter()
                    .filter_map(scalar_to_string)
                    .filter(|s| !s.trim().is_empty())
                    .collect();
                if choices.is_empty() {
                    (None, ExpectMatch::Exact)
                } else if choices.len() == 1 {
                    (Some(choices[0].clone()), ExpectMatch::Exact)
                } else {
                    let pattern = choices
                        .iter()
                        .map(|c| regex::escape(c.trim()))
                        .collect::<Vec<_>>()
                        .join("|");
                    (Some(format!("(?s)^(?:{pattern})$")), ExpectMatch::Regex)
                }
            }
            Some(other) => (scalar_to_string(other), ExpectMatch::Exact),
        };

        prompts.push(WorkloadPrompt {
            id,
            prompt: prompt_text,
            system,
            messages,
            images: Vec::new(),
            expect,
            expect_match,
            tool: None,
            tools: Vec::new(),
            expect_tool: None,
            rubric: None,
        });
        if prompts.len() > MAX_IMPORT_PROMPTS {
            return Err(Error::Config(format!(
                "import exceeds {MAX_IMPORT_PROMPTS} prompt cap"
            )));
        }
    }

    Ok(prompts)
}

fn import_huggingface(raw: &str) -> Result<Vec<WorkloadPrompt>> {
    let mut prompts = Vec::new();
    let mut seen_ids = BTreeSet::new();

    for (line_idx, raw_line) in raw.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let val: Value = serde_json::from_str(line).map_err(|e| {
            Error::Config(format!(
                "huggingface line {}: invalid JSON: {e}",
                line_idx + 1
            ))
        })?;
        let obj = val.as_object().ok_or_else(|| {
            Error::Config(format!(
                "huggingface line {}: expected JSON object",
                line_idx + 1
            ))
        })?;

        let base_id = extract_id(obj).unwrap_or_else(|| format!("hf-{}", line_idx + 1));
        let id = unique_id(&base_id, &mut seen_ids);

        let system = first_string(obj, &["system", "system_prompt"]);
        let prompt_text = if let Some(instruction) = first_string(obj, &["instruction"]) {
            match first_string(obj, &["input"]) {
                Some(inp) if !inp.trim().is_empty() => format!("{instruction}\n\n{inp}"),
                _ => instruction,
            }
        } else {
            first_string(obj, &["prompt", "question", "input", "text"]).ok_or_else(|| {
                Error::Config(format!(
                    "huggingface line {}: missing prompt/question/instruction/input/text field",
                    line_idx + 1
                ))
            })?
        };

        let expect = ["expect", "answer", "expected", "output", "target", "label"]
            .iter()
            .find_map(|key| obj.get(*key).and_then(scalar_to_string));

        let expect_match = match obj.get("match").and_then(Value::as_str) {
            None | Some("exact") => ExpectMatch::Exact,
            Some("contains") => ExpectMatch::Contains,
            Some("regex") => ExpectMatch::Regex,
            Some("json_schema") => ExpectMatch::JsonSchema,
            Some(other) => {
                return Err(Error::Config(format!(
                    "huggingface line {}: unsupported match mode '{other}'",
                    line_idx + 1
                )));
            }
        };

        let rubric = first_string(obj, &["rubric"]);

        prompts.push(WorkloadPrompt {
            id,
            prompt: prompt_text,
            system,
            messages: Vec::new(),
            images: Vec::new(),
            expect,
            expect_match,
            tool: None,
            tools: Vec::new(),
            expect_tool: None,
            rubric,
        });
        if prompts.len() > MAX_IMPORT_PROMPTS {
            return Err(Error::Config(format!(
                "import exceeds {MAX_IMPORT_PROMPTS} prompt cap"
            )));
        }
    }

    Ok(prompts)
}

#[derive(Debug, Default)]
struct PromptfooDoc {
    prompts: Vec<String>,
    tests: Vec<PromptfooTest>,
}

#[derive(Debug, Default)]
struct PromptfooTest {
    description: Option<String>,
    vars: BTreeMap<String, String>,
    asserts: Vec<PromptfooAssert>,
}

#[derive(Debug, Default)]
struct PromptfooAssert {
    kind: String,
    value: Option<String>,
}

fn import_promptfoo(raw: &str) -> Result<Vec<WorkloadPrompt>> {
    let trimmed = raw.trim();
    let doc = if trimmed.starts_with('{') {
        parse_promptfoo_json(trimmed)?
    } else {
        parse_promptfoo_yaml(trimmed)?
    };
    if doc.prompts.is_empty() {
        return Err(Error::Config(
            "promptfoo config has no 'prompts' entries".into(),
        ));
    }
    if doc.tests.is_empty() {
        return Err(Error::Config(
            "promptfoo config has no 'tests' entries".into(),
        ));
    }

    let mut out = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let multi_prompt = doc.prompts.len() > 1;

    for (p_idx, template) in doc.prompts.iter().enumerate() {
        for (t_idx, test) in doc.tests.iter().enumerate() {
            let mut rendered = template.clone();
            for (k, v) in &test.vars {
                rendered = rendered.replace(&format!("{{{{{k}}}}}"), v);
                rendered = rendered.replace(&format!("{{{{ {k} }}}}"), v);
            }
            if rendered.trim().is_empty() {
                continue;
            }

            let base = match &test.description {
                Some(desc) if !desc.trim().is_empty() => slugify(desc),
                _ => format!("pf-{}", t_idx + 1),
            };
            let tagged = if multi_prompt {
                format!("{base}-p{}", p_idx + 1)
            } else {
                base
            };
            let id = unique_id(&tagged, &mut seen_ids);

            let mut expect: Option<String> = None;
            let mut expect_match = ExpectMatch::Exact;
            let mut rubric: Option<String> = None;

            for a in &test.asserts {
                let kind = a.kind.trim().to_ascii_lowercase();
                match kind.as_str() {
                    "equals" | "exact" if expect.is_none() => {
                        expect = a.value.clone();
                        expect_match = ExpectMatch::Exact;
                    }
                    "contains" if expect.is_none() => {
                        expect = a.value.clone();
                        expect_match = ExpectMatch::Contains;
                    }
                    "icontains" if expect.is_none() => {
                        if let Some(v) = &a.value {
                            expect = Some(format!("(?i){}", regex::escape(v)));
                            expect_match = ExpectMatch::Regex;
                        }
                    }
                    "regex" if expect.is_none() => {
                        expect = a.value.clone();
                        expect_match = ExpectMatch::Regex;
                    }
                    "is-json" if expect.is_none() => {
                        expect = Some("{}".to_string());
                        expect_match = ExpectMatch::JsonSchema;
                    }
                    "llm-rubric" if rubric.is_none() => {
                        rubric = a.value.clone();
                    }
                    _ => {}
                }
            }

            out.push(WorkloadPrompt {
                id,
                prompt: rendered,
                system: None,
                messages: Vec::new(),
                images: Vec::new(),
                expect,
                expect_match,
                tool: None,
                tools: Vec::new(),
                expect_tool: None,
                rubric,
            });
            if out.len() > MAX_IMPORT_PROMPTS {
                return Err(Error::Config(format!(
                    "import exceeds {MAX_IMPORT_PROMPTS} prompt cap"
                )));
            }
        }
    }

    Ok(out)
}

fn parse_promptfoo_json(raw: &str) -> Result<PromptfooDoc> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|e| Error::Config(format!("parsing promptfoo JSON: {e}")))?;
    let obj = val
        .as_object()
        .ok_or_else(|| Error::Config("promptfoo JSON root must be an object".into()))?;
    let mut doc = PromptfooDoc::default();
    match obj.get("prompts") {
        Some(Value::String(s)) => doc.prompts.push(s.clone()),
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    doc.prompts.push(s.to_string());
                } else if let Some(raw_prompt) = item.get("raw").and_then(Value::as_str) {
                    doc.prompts.push(raw_prompt.to_string());
                }
            }
        }
        _ => {}
    }
    if let Some(Value::Array(tests)) = obj.get("tests") {
        for item in tests {
            let Some(t_obj) = item.as_object() else {
                continue;
            };
            let mut t = PromptfooTest {
                description: t_obj
                    .get("description")
                    .and_then(Value::as_str)
                    .map(String::from),
                ..PromptfooTest::default()
            };
            if let Some(Value::Object(vars)) = t_obj.get("vars") {
                for (k, v) in vars {
                    if let Some(s) = scalar_to_string(v) {
                        t.vars.insert(k.clone(), s);
                    }
                }
            }
            if let Some(Value::Array(asserts)) = t_obj.get("assert") {
                for a in asserts {
                    if let Some(a_obj) = a.as_object() {
                        if let Some(kind) = a_obj.get("type").and_then(Value::as_str) {
                            t.asserts.push(PromptfooAssert {
                                kind: kind.to_string(),
                                value: a_obj.get("value").and_then(scalar_to_string),
                            });
                        }
                    }
                }
            }
            doc.tests.push(t);
        }
    }
    Ok(doc)
}

/// Bounded, dependency-free YAML subset parser for standard `promptfooconfig.yaml`
/// files (`prompts`, `tests[].description`, `tests[].vars`, `tests[].assert`).
fn parse_promptfoo_yaml(raw: &str) -> Result<PromptfooDoc> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Root,
        Prompts,
        Tests,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum TestSub {
        None,
        Vars,
        Assert,
    }

    let mut doc = PromptfooDoc::default();
    let mut section = Section::Root;
    let mut test_sub = TestSub::None;
    let mut test_indent: usize = 0;
    let mut sub_indent: usize = 0;

    for raw_line in raw.lines() {
        let stripped = strip_yaml_comment(raw_line);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start_matches(' ').len();

        if indent == 0 {
            test_sub = TestSub::None;
            if let Some(rest) = trimmed.strip_prefix("prompts:") {
                section = Section::Prompts;
                let rest = rest.trim();
                if !rest.is_empty() {
                    doc.prompts.push(unquote_yaml(rest));
                }
            } else if trimmed.starts_with("tests:") {
                section = Section::Tests;
            } else {
                section = Section::Root;
            }
            continue;
        }

        match section {
            Section::Root => {}
            Section::Prompts => {
                if let Some(item) = trimmed.strip_prefix("- ") {
                    doc.prompts.push(unquote_yaml(item.trim()));
                }
            }
            Section::Tests => {
                let starts_test = trimmed.starts_with("- ")
                    && (doc.tests.is_empty()
                        || indent <= test_indent
                        || test_sub != TestSub::Assert);
                if starts_test && (doc.tests.is_empty() || indent <= test_indent) {
                    test_indent = indent;
                    test_sub = TestSub::None;
                    doc.tests.push(PromptfooTest::default());
                    let after_dash = trimmed.trim_start_matches('-').trim();
                    if !after_dash.is_empty() {
                        if let Some((k, v)) = after_dash.split_once(':') {
                            apply_test_kv(
                                doc.tests.last_mut(),
                                k.trim(),
                                v.trim(),
                                indent + 2,
                                &mut test_sub,
                                &mut sub_indent,
                            );
                        }
                    }
                    continue;
                }

                if test_sub != TestSub::None && indent <= sub_indent {
                    test_sub = TestSub::None;
                }

                match test_sub {
                    TestSub::None => {
                        if let Some((k, v)) = trimmed.split_once(':') {
                            apply_test_kv(
                                doc.tests.last_mut(),
                                k.trim(),
                                v.trim(),
                                indent,
                                &mut test_sub,
                                &mut sub_indent,
                            );
                        }
                    }
                    TestSub::Vars => {
                        if let Some((k, v)) = trimmed.split_once(':') {
                            if let Some(test) = doc.tests.last_mut() {
                                test.vars
                                    .insert(k.trim().to_string(), unquote_yaml(v.trim()));
                            }
                        }
                    }
                    TestSub::Assert => {
                        if let Some(rest) = trimmed.strip_prefix("- ") {
                            if let Some(test) = doc.tests.last_mut() {
                                test.asserts.push(PromptfooAssert::default());
                                if let Some((k, v)) = rest.trim().split_once(':') {
                                    apply_assert_kv(test.asserts.last_mut(), k.trim(), v.trim());
                                }
                            }
                        } else if let Some((k, v)) = trimmed.split_once(':') {
                            if let Some(test) = doc.tests.last_mut() {
                                apply_assert_kv(test.asserts.last_mut(), k.trim(), v.trim());
                            }
                        }
                    }
                }
            }
        }
    }

    fn apply_test_kv(
        test: Option<&mut PromptfooTest>,
        key: &str,
        val: &str,
        indent: usize,
        test_sub: &mut TestSub,
        sub_indent: &mut usize,
    ) {
        match key {
            "description" => {
                if let Some(t) = test {
                    t.description = Some(unquote_yaml(val));
                }
            }
            "vars" => {
                *test_sub = TestSub::Vars;
                *sub_indent = indent;
            }
            "assert" => {
                *test_sub = TestSub::Assert;
                *sub_indent = indent;
            }
            _ => {}
        }
    }

    fn apply_assert_kv(assert_item: Option<&mut PromptfooAssert>, key: &str, val: &str) {
        let Some(a) = assert_item else {
            return;
        };
        match key {
            "type" => a.kind = unquote_yaml(val),
            "value" => a.value = Some(unquote_yaml(val)),
            _ => {}
        }
    }

    Ok(doc)
}

fn strip_yaml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_space = true;
    for (idx, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double && prev_space => return &line[..idx],
            _ => {}
        }
        prev_space = ch.is_whitespace();
    }
    line
}

fn unquote_yaml(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        if let Ok(decoded) = serde_json::from_str::<String>(trimmed) {
            return decoded;
        }
        return trimmed[1..trimmed.len() - 1].to_string();
    }
    if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
        return trimmed[1..trimmed.len() - 1].replace("''", "'");
    }
    trimmed.to_string()
}

fn extract_id(obj: &serde_json::Map<String, Value>) -> Option<String> {
    ["id", "idx", "task_id", "question_id"]
        .iter()
        .find_map(|key| obj.get(*key).and_then(scalar_to_string))
        .filter(|s| !s.trim().is_empty())
}

fn first_string(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| obj.get(*key).and_then(Value::as_str))
        .map(String::from)
}

fn scalar_to_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "prompt".to_string()
    } else {
        trimmed
    }
}

fn unique_id(base: &str, seen: &mut BTreeSet<String>) -> String {
    if seen.insert(base.to_string()) {
        return base.to_string();
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base}-{n}");
        if seen.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_openai_evals_jsonl_with_chat_messages_and_multi_ideal() {
        let raw = concat!(
            r#"{"input":[{"role":"system","content":"Reply concisely."},{"role":"user","content":"Capital of France?"}],"ideal":"Paris"}"#,
            "\n",
            r#"{"id":"math-1","input":"What is 2+2?","ideal":["4","four"]}"#,
            "\n",
        );
        let prompts = import_str(raw, ImportFormat::Auto).expect("auto openai-evals");
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[0].system.as_deref(), Some("Reply concisely."));
        assert_eq!(prompts[0].prompt, "Capital of France?");
        assert_eq!(prompts[0].expect.as_deref(), Some("Paris"));
        assert_eq!(prompts[0].expect_match, ExpectMatch::Exact);

        assert_eq!(prompts[1].id, "math-1");
        assert_eq!(prompts[1].expect_match, ExpectMatch::Regex);
        assert_eq!(prompts[1].expect.as_deref(), Some("(?s)^(?:4|four)$"));
    }

    #[test]
    fn imports_huggingface_jsonl_instruction_and_question_shapes() {
        let raw = concat!(
            r#"{"id":"q1","question":"2+3?","answer":5}"#,
            "\n",
            r#"{"instruction":"Translate to French.","input":"Hello","output":"Bonjour","match":"contains"}"#,
            "\n",
        );
        let prompts = import_str(raw, ImportFormat::Auto).expect("auto huggingface");
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[0].id, "q1");
        assert_eq!(prompts[0].expect.as_deref(), Some("5"));
        assert_eq!(prompts[1].prompt, "Translate to French.\n\nHello");
        assert_eq!(prompts[1].expect.as_deref(), Some("Bonjour"));
        assert_eq!(prompts[1].expect_match, ExpectMatch::Contains);
    }

    #[test]
    fn imports_promptfoo_yaml_with_vars_and_assertions_and_roundtrips_jsonl() {
        let yaml = r#"
prompts:
  - "Translate '{{text}}' to {{lang}}. Reply with the word only."

tests:
  - description: "Spanish greeting"
    vars:
      text: "hello"
      lang: "Spanish"
    assert:
      - type: icontains
        value: "hola"
  - description: "JSON check"
    vars:
      text: "world"
      lang: "JSON"
    assert:
      - type: is-json
      - type: llm-rubric
        value: "Must be valid JSON"
"#;
        let prompts = import_str(yaml, ImportFormat::Auto).expect("auto promptfoo yaml");
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[0].id, "spanish-greeting");
        assert_eq!(
            prompts[0].prompt,
            "Translate 'hello' to Spanish. Reply with the word only."
        );
        assert_eq!(prompts[0].expect_match, ExpectMatch::Regex);
        assert_eq!(prompts[0].expect.as_deref(), Some("(?i)hola"));

        assert_eq!(prompts[1].id, "json-check");
        assert_eq!(prompts[1].expect_match, ExpectMatch::JsonSchema);
        assert_eq!(prompts[1].rubric.as_deref(), Some("Must be valid JSON"));

        let jsonl = to_jsonl(&prompts).expect("roundtrip jsonl");
        let reparsed = workload::parse(&jsonl).expect("reparse jsonl");
        assert_eq!(reparsed.len(), 2);
    }

    #[test]
    fn imports_promptfoo_json_and_rejects_empty_input() {
        let json_doc = r#"{
          "prompts": ["What is {{topic}}?"],
          "tests": [
            {
              "description": "TCP",
              "vars": {"topic": "TCP"},
              "assert": [{"type": "contains", "value": "Transmission"}]
            }
          ]
        }"#;
        let prompts = import_str(json_doc, ImportFormat::Auto).expect("promptfoo json");
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].prompt, "What is TCP?");
        assert_eq!(prompts[0].expect_match, ExpectMatch::Contains);
        assert!(import_str("   ", ImportFormat::Auto).is_err());
    }

    #[test]
    fn imports_rfc4180_csv_with_quotes_commas_newlines_and_match_modes() {
        let csv = concat!(
            "\u{feff}id,prompt,expect,match,system,rubric\r\n",
            "\"sql-1\",\"Write a CTE, with \"\"quotes\"\" and\nnewline\",\"WITH\",\"icontains\",\"Code only\",\"Valid SQL\"\r\n",
            "http-429,Status code for rate limit?,429,exact,,\r\n",
        );
        let prompts = import_str(csv, ImportFormat::Auto).expect("auto csv");
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[0].id, "sql-1");
        assert_eq!(
            prompts[0].prompt,
            "Write a CTE, with \"quotes\" and\nnewline"
        );
        assert_eq!(prompts[0].expect_match, ExpectMatch::Regex);
        assert_eq!(prompts[0].expect.as_deref(), Some("(?i)WITH"));
        assert_eq!(prompts[0].system.as_deref(), Some("Code only"));
        assert_eq!(prompts[0].rubric.as_deref(), Some("Valid SQL"));

        assert_eq!(prompts[1].id, "http-429");
        assert_eq!(prompts[1].expect.as_deref(), Some("429"));
        assert_eq!(prompts[1].expect_match, ExpectMatch::Exact);

        let jsonl = to_jsonl(&prompts).expect("roundtrip csv jsonl");
        let reparsed = workload::parse(&jsonl).expect("reparse csv jsonl");
        assert_eq!(reparsed.len(), 2);
    }

    #[test]
    fn csv_importer_rejects_malformed_quotes_and_unknown_match_mode() {
        let unclosed = "prompt,expect\n\"unterminated,42\n";
        assert!(import_str(unclosed, ImportFormat::Csv).is_err());

        let bad_match = "prompt,expect,match\nhello,world,fuzzy\n";
        assert!(import_str(bad_match, ImportFormat::Csv).is_err());

        let missing_col = "id,answer\n1,42\n";
        assert!(import_str(missing_col, ImportFormat::Csv).is_err());

        // Column cap prevents memory amplification from pathological comma-filled rows.
        let wide = format!("prompt,{}\nhi,ok\n", ",".repeat(MAX_CSV_COLUMNS + 4));
        let err = import_str(&wide, ImportFormat::Csv)
            .expect_err("excessive columns must fail")
            .to_string();
        assert!(err.contains("columns"), "{err}");
    }

    #[test]
    fn csv_auto_detect_handles_bare_cr_multiline_tests_and_rejects_yaml_prose() {
        // Bare CR line endings and leading spaces before quotes
        let cr_csv = "id, prompt, expect\r1, \"hello, world\", ok\r";
        let prompts = import_str(cr_csv, ImportFormat::Auto).expect("bare CR csv");
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].prompt, "hello, world");

        // Multiline quoted CSV prompt containing a line starting with `tests:` must not trip Promptfoo detection
        let tricky_csv = "id,prompt,expect\nc1,\"Review this YAML:\ntests: [1, 2]\",ok\n";
        let tricky = import_str(tricky_csv, ImportFormat::Auto).expect("csv with tests: line");
        assert_eq!(tricky.len(), 1);
        assert!(tricky[0].prompt.contains("tests: [1, 2]"));

        // Prose / YAML-like lines must not be misclassified as CSV
        assert!(import_str("title: user, input\nsecond: line\n", ImportFormat::Auto).is_err());
        assert!(import_str("# notes, prompt\nbody\n", ImportFormat::Auto).is_err());
    }
}
