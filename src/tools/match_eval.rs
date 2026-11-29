//! Answer matching (`exact`, `contains`, `regex`, `json_schema`), bounded
//! regex caching, and combined tool + answer task evaluation.

use super::{find, validate_args, value_matches_schema};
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

/// Compares a trimmed answer using the workload's `match` mode.
///
/// [`crate::workload::ExpectMatch::Exact`] is [`answer_matches`]. `contains`
/// is a case-sensitive substring. `regex` uses the pattern as written.
#[must_use]
pub fn answer_matches_mode(answer: &str, expect: &str, mode: crate::workload::ExpectMatch) -> bool {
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
    let mut checks = Vec::new();
    if tools {
        let valid = match tool_parameters {
            Some(schema) => serde_json::from_str::<Value>(tool_args)
                .ok()
                .is_some_and(|value| value_matches_schema(&value, schema)),
            None => {
                let validate = find(tool_task)
                    .map(|task| task.validate)
                    .unwrap_or(validate_args);
                !tool_args.is_empty() && validate(tool_args)
            }
        };
        checks.push(valid);
    }
    if let Some(expect) = expect {
        checks.push(answer_matches_mode(answer, expect, mode));
    }
    if checks.is_empty() {
        None
    } else {
        Some(checks.into_iter().all(|ok| ok))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
