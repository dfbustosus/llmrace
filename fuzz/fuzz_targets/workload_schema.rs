#![no_main]

use libfuzzer_sys::fuzz_target;
use llmrace::workload::ExpectMatch;

const MAX_INPUT_BYTES: usize = 8 * 1024;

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

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_INPUT_BYTES {
        return;
    }
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };

    let _ = llmrace::workload::parse(text);
    let _ = llmrace::image::ImageAttachment::from_data_uri(text);

    let (a, b) = split_utf8(text);
    if let Ok(schema) = serde_json::from_str::<serde_json::Value>(a) {
        let _ = llmrace::tools::check_schema(&schema);
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(b) {
            let _ = llmrace::tools::value_matches_schema(&value, &schema);
        }
    }

    for mode in [
        ExpectMatch::Exact,
        ExpectMatch::Contains,
        ExpectMatch::Regex,
        ExpectMatch::JsonSchema,
    ] {
        let _ = llmrace::tools::answer_matches_mode(b, a, mode);
    }
});
