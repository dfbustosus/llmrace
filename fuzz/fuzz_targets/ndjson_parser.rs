#![no_main]

use libfuzzer_sys::fuzz_target;
use llmrace::provider::{decode_payload, NdjsonParser, Wire};

fn run_chunks<'a>(chunks: impl Iterator<Item = &'a [u8]>) -> Result<Vec<String>, ()> {
    let mut parser = NdjsonParser::new();
    let mut lines = Vec::new();
    for chunk in chunks {
        match parser.feed(chunk) {
            Ok(mut out) => lines.append(&mut out),
            Err(_) => return Err(()),
        }
    }
    match parser.finish() {
        Ok(mut out) => lines.append(&mut out),
        Err(_) => return Err(()),
    }
    Ok(lines)
}

fuzz_target!(|data: &[u8]| {
    // Cap oversized inputs cleanly: single-write feeding enforces the 1 MiB cap
    // up front, while inputs without a newline must fail every chunking strategy.
    if data.len() > NdjsonParser::MAX_BUFFER_BYTES {
        assert!(run_chunks([data].into_iter()).is_err());
        if !data.contains(&b'\n') {
            let (first, second) = data.split_at(data.len() / 2);
            assert!(run_chunks([first, second].into_iter()).is_err());
        }
        return;
    }

    // 1. Single chunk.
    let one_chunk = run_chunks([data].into_iter());

    // 2. 2-way split at midpoint.
    let (first, second) = data.split_at(data.len() / 2);
    let two_way = run_chunks([first, second].into_iter());
    assert_eq!(two_way, one_chunk);

    // 3. 1-byte chunks (exercises split-CRLF, split multi-byte UTF-8, and incremental scans).
    let one_byte = run_chunks(data.chunks(1));
    assert_eq!(one_byte, one_chunk);

    // 4. Small variable chunks (1..=16 bytes) derived from input bytes.
    let mut cursor = 0usize;
    let mut step = data.first().copied().unwrap_or(0) as usize;
    let mut var_chunks = Vec::new();
    while cursor < data.len() {
        let len = (step & 0x0f) + 1;
        let end = (cursor + len).min(data.len());
        var_chunks.push(&data[cursor..end]);
        step = step.wrapping_mul(31).wrapping_add(data[cursor] as usize);
        cursor = end;
    }
    let variable = run_chunks(var_chunks.into_iter());
    assert_eq!(variable, one_chunk);

    if let Ok(lines) = one_chunk {
        assert!(lines.len() <= data.len() + 1);
        for line in &lines {
            if let Some(ev) = decode_payload(line, Wire::Ollama) {
                assert_ne!(ev.token.as_deref(), Some(""));
                assert_ne!(ev.tool_args.as_deref(), Some(""));
                if let Some(ms) = ev.server_total_ms {
                    assert!(ms.is_finite() && (0.0..=86_400_000.0).contains(&ms));
                }
            }
        }
    }
});
