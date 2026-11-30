#![no_main]

use libfuzzer_sys::fuzz_target;
use llmrace::judge::{parse_judge_verdict, validate_rubric, MAX_JUDGE_REASON_CHARS};

fn check_verdict(input: &str) {
    if let Ok(v) = parse_judge_verdict(input) {
        assert!(
            v.score.is_finite() && (0.0..=1.0).contains(&v.score),
            "parsed judge score must be finite and in 0.0..=1.0, got {}",
            v.score
        );
        if let Some(reason) = &v.reason {
            assert!(
                reason.chars().count() <= MAX_JUDGE_REASON_CHARS,
                "reason exceeded MAX_JUDGE_REASON_CHARS: {} chars",
                reason.chars().count()
            );
            assert!(
                !reason.chars().any(char::is_control),
                "reason must not contain control characters: {reason:?}"
            );
        }
    }
    let _ = validate_rubric(input);
}

fuzz_target!(|data: &[u8]| {
    if let Ok(text) = std::str::from_utf8(data) {
        check_verdict(text);
    } else {
        let lossy = String::from_utf8_lossy(data);
        check_verdict(&lossy);
    }
});
