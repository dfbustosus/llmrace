//! Answer matching (`exact`, `contains`, `regex`, `json_schema`), bounded
//! regex caching, and combined tool + answer task evaluation.

use super::{find, validate_args, value_matches_schema, ToolDefinition};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, OnceLock, RwLock};

pub(super) const MAX_REGEX_PATTERN_BYTES: usize = 4096;
const MAX_CACHED_REGEXES: usize = 64;

#[derive(Default)]
struct RegexCache {
    map: HashMap<String, Arc<regex::Regex>>,
    order: VecDeque<String>,
}

fn regex_cache() -> &'static RwLock<RegexCache> {
    static CACHE: OnceLock<RwLock<RegexCache>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(RegexCache::default()))
}

pub(super) fn cached_answer_regex(pattern: &str) -> Result<Arc<regex::Regex>, regex::Error> {
    if pattern.len() > MAX_REGEX_PATTERN_BYTES {
        return compile_answer_regex(pattern).map(Arc::new);
    }
    let cache = regex_cache();
    {
        let guard = cache.read().unwrap_or_else(|e| e.into_inner());
        if let Some(re) = guard.map.get(pattern) {
            return Ok(Arc::clone(re));
        }
    }
    let compiled = Arc::new(compile_answer_regex(pattern)?);
    let mut guard = cache.write().unwrap_or_else(|e| e.into_inner());
    if let Some(re) = guard.map.get(pattern) {
        return Ok(Arc::clone(re));
    }
    while guard.map.len() >= MAX_CACHED_REGEXES {
        if let Some(oldest) = guard.order.pop_front() {
            guard.map.remove(&oldest);
        } else {
            break;
        }
    }
    guard.map.insert(pattern.to_string(), Arc::clone(&compiled));
    guard.order.push_back(pattern.to_string());
    Ok(compiled)
}

/// Exact match for a short answer: the trimmed text, a JSON object
/// (key order does not matter), or a JSON number.
#[must_use]
pub fn answer_matches(answer: &str, expect: &str) -> bool {
    let answer = answer.trim();
    let expect = expect.trim();
    if answer == expect {
        return true;
    }
    let Ok(got) = serde_json::from_str::<Value>(answer) else {
        return false;
    };
    let Ok(want) = serde_json::from_str::<Value>(expect) else {
        return false;
    };
    (got.is_object() && want.is_object() || got.is_number() && want.is_number()) && got == want
}

/// Compiles an answer regex with a 1 MiB size limit.
///
/// Called when the workload is read, so an invalid or oversized pattern
/// fails before any request is sent.
pub fn compile_answer_regex(pattern: &str) -> Result<regex::Regex, regex::Error> {
    regex::RegexBuilder::new(pattern)
        .size_limit(1 << 20)
        .dfa_size_limit(1 << 20)
        .build()
}

/// Replaces typographic Unicode spaces (no-break, narrow no-break, thin…) with
/// a plain space. Returns `None` when there are none.
fn plain_spaces(text: &str) -> Option<String> {
    let is_typographic = |c: char| {
        matches!(
            c,
            '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
        )
    };
    text.contains(is_typographic)
        .then(|| text.replace(is_typographic, " "))
}

/// Compares a trimmed answer using the workload's `match` mode.
///
/// [`crate::workload::ExpectMatch::Exact`] is [`answer_matches`]. `contains`
/// is a case-sensitive substring. `regex` uses the pattern as written.
///
/// Some models write `O(log\u{202f}n)` with a typographic space. An answer that
/// does not match as sent is compared again with those spaces made plain.
#[must_use]
pub fn answer_matches_mode(answer: &str, expect: &str, mode: crate::workload::ExpectMatch) -> bool {
    matches_as_sent(answer, expect, mode)
        || (mode != crate::workload::ExpectMatch::JsonSchema
            && plain_spaces(answer).is_some_and(|plain| matches_as_sent(&plain, expect, mode)))
}

fn matches_as_sent(answer: &str, expect: &str, mode: crate::workload::ExpectMatch) -> bool {
    use crate::workload::ExpectMatch;
    match mode {
        ExpectMatch::Exact => answer_matches(answer, expect),
        ExpectMatch::Contains => answer.trim().contains(expect),
        ExpectMatch::Regex => {
            cached_answer_regex(expect).is_ok_and(|re| re.is_match(answer.trim()))
        }
        ExpectMatch::JsonSchema => serde_json::from_str::<Value>(answer.trim())
            .ok()
            .zip(serde_json::from_str::<Value>(expect).ok())
            .is_some_and(|(value, schema)| value_matches_schema(&value, &schema)),
    }
}

/// Inputs for evaluating one response's tool selection, tool arguments, and
/// optional expected answer.
#[derive(Debug, Clone, Copy)]
pub struct ToolEval<'a> {
    /// Whether built-in or workload tool calling was active on the round.
    pub tools: bool,
    /// Built-in tool task registry name (fallback when no workload schema is present).
    pub tool_task: &'a str,
    /// Function/tool name streamed by the model, when present.
    pub tool_name: Option<&'a str>,
    /// Accumulated streamed tool-call argument JSON.
    pub tool_args: &'a str,
    /// Workload-declared tool definitions sent on this request (empty for built-in or text-only).
    pub tool_definitions: &'a [ToolDefinition],
    /// Expected tool function name that must be selected.
    pub expect_tool: Option<&'a str>,
    /// Legacy single custom tool parameter schema (used when `tool_definitions` is empty).
    pub tool_parameters: Option<&'a Value>,
    /// Optional expected text/JSON answer.
    pub expect: Option<&'a str>,
    /// Matching mode for [`Self::expect`].
    pub mode: crate::workload::ExpectMatch,
    /// Accumulated visible response text.
    pub answer: &'a str,
}

/// Outcome of evaluating one response via [`evaluate_task`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TaskEvalOutcome {
    /// Overall task pass (`None` when neither tool calling nor `expect` applied).
    pub task_ok: Option<bool>,
    /// Whether the expected tool was selected (`None` when not checked or not
    /// reported by a legacy single-tool stream).
    pub tool_selected_ok: Option<bool>,
}

/// Evaluates tool selection, tool argument schema/validator compliance, and
/// optional `expect` answer matching for a single response.
#[must_use]
pub fn evaluate_task(eval: ToolEval<'_>) -> TaskEvalOutcome {
    let tool_checked =
        eval.tools || !eval.tool_definitions.is_empty() || eval.tool_parameters.is_some();
    let mut tool_selected_ok = None;
    let mut checks = Vec::new();

    if tool_checked {
        tool_selected_ok = if let Some(expected) = eval.expect_tool {
            Some(eval.tool_name == Some(expected))
        } else if eval.tool_definitions.len() == 1 {
            let expected = eval.tool_definitions[0].name.as_str();
            eval.tool_name.map(|got| got == expected)
        } else if eval.tool_definitions.is_empty() && eval.tool_parameters.is_none() {
            eval.tool_name
                .and_then(|got| find(eval.tool_task).map(|task| got == task.function))
        } else {
            None
        };

        let effective_args = if eval.tool_args.trim().is_empty() && eval.tool_name.is_some() {
            "{}"
        } else {
            eval.tool_args
        };

        let args_valid = if !eval.tool_definitions.is_empty() {
            let target_schema = if let Some(expected) = eval.expect_tool {
                eval.tool_definitions
                    .iter()
                    .find(|t| t.name == expected)
                    .map(|t| &t.parameters)
            } else if eval.tool_definitions.len() == 1 {
                Some(&eval.tool_definitions[0].parameters)
            } else {
                eval.tool_name.and_then(|got| {
                    eval.tool_definitions
                        .iter()
                        .find(|t| t.name == got)
                        .map(|t| &t.parameters)
                })
            };
            target_schema.is_some_and(|schema| {
                serde_json::from_str::<Value>(effective_args)
                    .ok()
                    .is_some_and(|value| value_matches_schema(&value, schema))
            })
        } else if let Some(schema) = eval.tool_parameters {
            serde_json::from_str::<Value>(effective_args)
                .ok()
                .is_some_and(|value| value_matches_schema(&value, schema))
        } else {
            let validate = find(eval.tool_task)
                .map(|task| task.validate)
                .unwrap_or(validate_args);
            !effective_args.is_empty() && validate(effective_args)
        };

        let tool_valid = tool_selected_ok != Some(false) && args_valid;
        checks.push(tool_valid);
    }

    if let Some(expect) = eval.expect {
        checks.push(answer_matches_mode(eval.answer, expect, eval.mode));
    }

    let task_ok = if checks.is_empty() {
        None
    } else {
        Some(checks.into_iter().all(|ok| ok))
    };

    TaskEvalOutcome {
        task_ok,
        tool_selected_ok,
    }
}

/// Whether this successful response passed the task.
///
/// `None` when the round had no task. Tool validity and an `expect`
/// check both apply when both are set; either failure fails the task. The
/// HTTP call can still have succeeded. `expect` is an exact check; use
/// [`task_ok_match`] for `contains` and `regex`.
#[must_use]
pub fn task_ok(
    tools: bool,
    tool_task: &str,
    tool_args: &str,
    expect: Option<&str>,
    answer: &str,
) -> Option<bool> {
    task_ok_with_tool(
        tools,
        tool_task,
        tool_args,
        None,
        expect,
        crate::workload::ExpectMatch::Exact,
        answer,
    )
}

/// Like [`task_ok`], with the workload's `match` mode.
#[must_use]
pub fn task_ok_match(
    tools: bool,
    tool_task: &str,
    tool_args: &str,
    expect: Option<&str>,
    mode: crate::workload::ExpectMatch,
    answer: &str,
) -> Option<bool> {
    task_ok_with_tool(tools, tool_task, tool_args, None, expect, mode, answer)
}

/// Like [`task_ok_match`], and checks a workload tool schema when one was sent.
///
/// `tool_parameters` replaces the built-in task validator. `None` keeps the
/// registry task named by `tool_task`.
#[must_use]
pub fn task_ok_with_tool(
    tools: bool,
    tool_task: &str,
    tool_args: &str,
    tool_parameters: Option<&Value>,
    expect: Option<&str>,
    mode: crate::workload::ExpectMatch,
    answer: &str,
) -> Option<bool> {
    evaluate_task(ToolEval {
        tools,
        tool_task,
        tool_name: None,
        tool_args,
        tool_definitions: &[],
        expect_tool: None,
        tool_parameters,
        expect,
        mode,
        answer,
    })
    .task_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typographic_spaces_do_not_fail_a_correct_answer() {
        use crate::workload::ExpectMatch;
        for space in ['\u{a0}', '\u{2009}', '\u{202f}', '\u{3000}'] {
            let answer = format!("O(log{space}n)");
            for (expect, mode) in [
                ("O(log n)", ExpectMatch::Exact),
                ("O(log n)", ExpectMatch::Contains),
                (r"^O\(log n\)$", ExpectMatch::Regex),
            ] {
                assert!(
                    answer_matches_mode(&answer, expect, mode),
                    "{answer:?} {mode:?}"
                );
            }
            // An expectation that asks for the typographic space still matches it.
            assert!(answer_matches_mode(&answer, &answer, ExpectMatch::Exact));
        }
        assert!(!answer_matches_mode(
            "O(logn)",
            "O(log n)",
            ExpectMatch::Contains
        ));
        assert!(!answer_matches_mode(
            "O(log\nn)",
            "O(log n)",
            ExpectMatch::Exact
        ));
    }

    #[test]
    fn regex_cache_evicts_fifo_and_stays_bounded() {
        let total = MAX_CACHED_REGEXES + 16;
        for i in 0..total {
            let pat = format!("^llmrace_fifo_cache_test_{i}$");
            let re = cached_answer_regex(&pat).expect("valid regex");
            assert!(re.is_match(&format!("llmrace_fifo_cache_test_{i}")));
        }

        let oversized = "a".repeat(MAX_REGEX_PATTERN_BYTES + 1);
        let long_re = cached_answer_regex(&oversized).expect("oversized regex compiles");
        assert!(long_re.is_match(&oversized));

        assert!(cached_answer_regex("[invalid").is_err());

        let guard = regex_cache().read().unwrap_or_else(|e| e.into_inner());
        assert!(guard.map.len() <= MAX_CACHED_REGEXES);
        assert_eq!(guard.map.len(), guard.order.len());
        assert!(!guard.map.contains_key("^llmrace_fifo_cache_test_0$"));
        assert!(!guard.map.contains_key(&oversized));
        assert!(!guard.map.contains_key("[invalid"));
    }

    #[test]
    fn evaluate_task_handles_multi_tool_selection_zero_args_and_legacy_streams() {
        use serde_json::json;

        let defs = vec![
            ToolDefinition {
                name: "get_weather".into(),
                description: "weather".into(),
                parameters: json!({
                    "type": "object",
                    "properties": {"city": {"type": "string"}},
                    "required": ["city"]
                }),
            },
            ToolDefinition {
                name: "get_time".into(),
                description: "current UTC time".into(),
                parameters: json!({"type": "object"}),
            },
        ];

        // Correct multi-tool selection + valid args.
        let ok = evaluate_task(ToolEval {
            tools: true,
            tool_task: "weather",
            tool_name: Some("get_weather"),
            tool_args: r#"{"city":"Paris"}"#,
            tool_definitions: &defs,
            expect_tool: Some("get_weather"),
            tool_parameters: None,
            expect: None,
            mode: crate::workload::ExpectMatch::Exact,
            answer: "",
        });
        assert_eq!(ok.tool_selected_ok, Some(true));
        assert_eq!(ok.task_ok, Some(true));

        // Wrong tool selected fails even if args would match another tool.
        let wrong_tool = evaluate_task(ToolEval {
            tools: true,
            tool_task: "weather",
            tool_name: Some("get_time"),
            tool_args: r#"{"city":"Paris"}"#,
            tool_definitions: &defs,
            expect_tool: Some("get_weather"),
            tool_parameters: None,
            expect: None,
            mode: crate::workload::ExpectMatch::Exact,
            answer: "",
        });
        assert_eq!(wrong_tool.tool_selected_ok, Some(false));
        assert_eq!(wrong_tool.task_ok, Some(false));

        // Missing tool_name when expect_tool is set fails closed.
        let missing_name = evaluate_task(ToolEval {
            tools: true,
            tool_task: "weather",
            tool_name: None,
            tool_args: r#"{"city":"Paris"}"#,
            tool_definitions: &defs,
            expect_tool: Some("get_weather"),
            tool_parameters: None,
            expect: None,
            mode: crate::workload::ExpectMatch::Exact,
            answer: "",
        });
        assert_eq!(missing_name.tool_selected_ok, Some(false));
        assert_eq!(missing_name.task_ok, Some(false));

        // Zero-arg tool call with empty tool_args and present tool_name succeeds.
        let zero_arg = evaluate_task(ToolEval {
            tools: true,
            tool_task: "weather",
            tool_name: Some("get_time"),
            tool_args: "",
            tool_definitions: &defs,
            expect_tool: Some("get_time"),
            tool_parameters: None,
            expect: None,
            mode: crate::workload::ExpectMatch::Exact,
            answer: "",
        });
        assert_eq!(zero_arg.tool_selected_ok, Some(true));
        assert_eq!(zero_arg.task_ok, Some(true));

        // Legacy single-tool stream omitting tool_name keeps tool_selected_ok = None
        // while still validating arguments.
        let legacy_single = evaluate_task(ToolEval {
            tools: true,
            tool_task: "weather",
            tool_name: None,
            tool_args: r#"{"city":"Paris"}"#,
            tool_definitions: &defs[..1],
            expect_tool: None,
            tool_parameters: None,
            expect: None,
            mode: crate::workload::ExpectMatch::Exact,
            answer: "",
        });
        assert_eq!(legacy_single.tool_selected_ok, None);
        assert_eq!(legacy_single.task_ok, Some(true));

        // Built-in tool task checks tool_name when reported.
        let builtin_wrong = evaluate_task(ToolEval {
            tools: true,
            tool_task: "weather",
            tool_name: Some("calculate"),
            tool_args: r#"{"city":"Paris"}"#,
            tool_definitions: &[],
            expect_tool: None,
            tool_parameters: None,
            expect: None,
            mode: crate::workload::ExpectMatch::Exact,
            answer: "",
        });
        assert_eq!(builtin_wrong.tool_selected_ok, Some(false));
        assert_eq!(builtin_wrong.task_ok, Some(false));
    }
}
