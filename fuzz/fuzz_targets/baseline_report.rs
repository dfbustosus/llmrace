#![no_main]

use libfuzzer_sys::fuzz_target;
use llmrace::regression::BaselineReport;

const MAX_INPUT_BYTES: usize = 16 * 1024;
const MAX_PROVIDERS: usize = 16;
const MAX_RUNS_PER_PROVIDER: usize = 128;
const MAX_PROMPTS_PER_PROVIDER: usize = 32;

fn split_utf8(text: &str) -> (&str, &str) {
    if let Some(pair) = text.split_once('\0') {
        return pair;
    }
    if let Some(pair) = text.split_once('\n') {
        return pair;
    }
    let mid = (0..=text.len() / 2)
        .rev()
        .find(|&i| text.is_char_boundary(i))
        .unwrap_or(0);
    text.split_at(mid)
}

fn is_fuzz_safe(report: &BaselineReport) -> bool {
    report.providers.len() <= MAX_PROVIDERS
        && report.providers.iter().all(|p| {
            p.runs.len() <= MAX_RUNS_PER_PROVIDER && p.prompts.len() <= MAX_PROMPTS_PER_PROVIDER
        })
}

fn has_illegal_xml10_control_char(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c as u32,
            0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F
        )
    })
}

fn has_raw_terminal_control_char(s: &str) -> bool {
    s.chars().any(|c| {
        c == '\x1b' || (c != '\n' && (matches!(c, '\x00'..='\x1f' | '\x7f') || c.is_control()))
    })
}

fn exercise(current: &BaselineReport, baseline: &BaselineReport) {
    let cmp = llmrace::regression::compare_baselines(current, baseline, 15.0);
    let table = cmp.terminal_table(15.0);
    assert!(
        !has_raw_terminal_control_char(&table),
        "terminal_table emitted raw control or ANSI ESC char: {table:?}"
    );
    for (req_sig, fail_inc) in [(false, false), (true, false), (true, true)] {
        let _ = cmp.gate_failed_with_policy(req_sig, fail_inc);
        let _ = cmp.verdict_json_with_policy(15.0, req_sig, fail_inc);
        let _ = cmp.markdown_section(15.0, req_sig);
        let junit = llmrace::report::junit_xml_with_gate(&[], Some(&cmp), req_sig, fail_inc);
        assert!(
            !has_illegal_xml10_control_char(&junit),
            "junit_xml_with_gate emitted illegal XML 1.0 control char"
        );
        let _ = llmrace::sarif::sarif_with_policy(&[], Some((&cmp, 15.0, req_sig)), None, fail_inc);
    }
}

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_INPUT_BYTES {
        return;
    }
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };

    let (a_str, b_str) = split_utf8(text);
    if let (Ok(a), Ok(b)) = (
        BaselineReport::from_json_str(a_str),
        BaselineReport::from_json_str(b_str),
    ) {
        if is_fuzz_safe(&a) && is_fuzz_safe(&b) {
            exercise(&b, &a);
        }
    }

    if let Ok(full) = BaselineReport::from_json_str(text) {
        if is_fuzz_safe(&full) {
            exercise(&full, &full);
        }
    }
});
