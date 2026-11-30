#![no_main]

use libfuzzer_sys::fuzz_target;
use llmrace::bench::{FailureClass, LaneSummary, RoundFailure, RunMetrics};
use llmrace::cost::{PriceBook, TokenRates};
use std::collections::HashSet;

const MAX_INPUT_BYTES: usize = 16 * 1024;
const MAX_LANES: usize = 6;
const MAX_RUNS: usize = 4;

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn byte(&mut self) -> u8 {
        if self.pos < self.data.len() {
            let b = self.data[self.pos];
            self.pos += 1;
            b
        } else {
            0
        }
    }

    fn string(&mut self, max_len: usize) -> String {
        let len = usize::from(self.byte()) % (max_len + 1);
        let end = self.pos.saturating_add(len).min(self.data.len());
        let slice = &self.data[self.pos..end];
        self.pos = end;
        String::from_utf8_lossy(slice).into_owned()
    }

    fn float(&mut self) -> f64 {
        let mode = self.byte();
        match mode % 8 {
            0 => f64::NAN,
            1 => f64::INFINITY,
            2 => f64::NEG_INFINITY,
            3 => -0.0,
            4 => -(f64::from(self.byte()) + 0.25),
            5 => {
                let mut bytes = [0u8; 8];
                for slot in &mut bytes {
                    *slot = self.byte();
                }
                f64::from_le_bytes(bytes)
            }
            _ => f64::from(self.byte()) * 3.5,
        }
    }
}

fn assert_valid_exposition(rendered: &str) {
    assert!(
        !rendered.as_bytes().contains(&b'\r'),
        "rendered metrics must not contain raw CR"
    );

    let mut seen_help = HashSet::new();
    let mut seen_type = HashSet::new();
    let mut closed_families = HashSet::new();
    let mut current_family: Option<&str> = None;
    let mut expect_type_for: Option<&str> = None;

    for line in rendered.split('\n') {
        assert!(
            !line
                .chars()
                .any(|c| matches!(c, '\x00'..='\x1f' | '\x7f') || c.is_control()),
            "control character in rendered line: {line:?}"
        );

        if line.is_empty() {
            continue;
        }

        if let Some(rest) = line.strip_prefix("# HELP ") {
            assert!(
                expect_type_for.is_none(),
                "# HELP must be immediately followed by # TYPE"
            );
            let name = rest
                .split_whitespace()
                .next()
                .expect("# HELP must contain metric name");
            assert!(seen_help.insert(name), "duplicate # HELP for {name}");
            if let Some(prev) = current_family {
                closed_families.insert(prev);
            }
            current_family = Some(name);
            expect_type_for = Some(name);
        } else if let Some(rest) = line.strip_prefix("# TYPE ") {
            let mut parts = rest.split_whitespace();
            let name = parts.next().expect("# TYPE must contain metric name");
            let kind = parts.next().expect("# TYPE must contain metric kind");
            assert_eq!(kind, "gauge");
            assert!(seen_type.insert(name), "duplicate # TYPE for {name}");
            assert_eq!(
                expect_type_for,
                Some(name),
                "# TYPE must immediately follow matching # HELP"
            );
            expect_type_for = None;
        } else {
            assert!(
                expect_type_for.is_none(),
                "sample emitted before # TYPE header: {line}"
            );
            let name = line
                .split('{')
                .next()
                .expect("sample line must have metric name before '{'");
            assert!(
                !closed_families.contains(name),
                "interleaved sample for closed family {name}"
            );
            assert_eq!(
                current_family,
                Some(name),
                "sample {name} does not match active # TYPE family {current_family:?}"
            );
        }
    }

    assert!(
        expect_type_for.is_none(),
        "dangling # HELP without matching # TYPE"
    );
    assert_eq!(seen_help, seen_type);
}

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_INPUT_BYTES {
        return;
    }

    let mut cur = Cursor::new(data);
    let lane_count = (usize::from(cur.byte()) % MAX_LANES) + 1;
    let mut summaries = Vec::with_capacity(lane_count);

    for lane_idx in 0..lane_count {
        let name = cur.string(48);
        let model = cur.string(48);
        let variant = (cur.byte() & 1 == 1).then(|| cur.string(32));
        let run_count = usize::from(cur.byte()) % (MAX_RUNS + 1);
        let fail_count = usize::from(cur.byte()) % 3;
        let retry_attempts = u64::from(cur.byte());
        let judge_errors = u64::from(cur.byte() % 4);
        let wall_mode = cur.byte() % 4;
        let measured_wall_ms = match wall_mode {
            0 => None,
            1 => Some(cur.float()),
            _ => Some(f64::from(cur.byte()) * 10.0 + 1.0),
        };

        let mut book = PriceBook::new();
        let price_key = format!("{name}/{model}");
        let negative_savings = (cur.byte() & 1 == 1) || lane_idx == 0;
        let rates = if negative_savings {
            TokenRates {
                input: 3.0,
                output: 15.0,
                cache_read: Some(0.3),
                cache_write: Some(3.75),
                cache_write_1h: Some(6.0),
            }
        } else {
            TokenRates {
                input: cur.float().abs().min(100.0),
                output: cur.float().abs().min(100.0),
                cache_read: Some(0.1),
                cache_write: Some(4.0),
                cache_write_1h: None,
            }
        };
        book.insert(price_key, rates);

        let mut runs = Vec::with_capacity(run_count);
        for _ in 0..run_count {
            let flags = cur.byte();
            let cache_write_tokens = if negative_savings {
                8_000
            } else {
                u64::from(cur.byte()) * 50
            };
            let cache_read_tokens = if negative_savings {
                0
            } else {
                u64::from(cur.byte()) * 50
            };
            runs.push(RunMetrics {
                total_ms: cur.float(),
                ttfb_ms: cur.float(),
                tokens: u64::from(cur.byte()) + 1,
                prompt_tokens: 10_000,
                cache_read_tokens,
                cache_write_tokens,
                itl_gaps_ms: vec![cur.float(), cur.float(), f64::from(cur.byte())],
                tool_name: (flags & 1 != 0).then(|| cur.string(24)),
                tool_args: if flags & 2 != 0 {
                    r#"{"city":"Paris"}"#.into()
                } else {
                    cur.string(24)
                },
                tool_selected_ok: (flags & 4 != 0).then_some(flags & 8 != 0),
                task_ok: (flags & 16 != 0).then_some(flags & 32 != 0),
                judge_pass: (flags & 64 != 0).then_some(flags & 128 != 0),
                judge_score: (flags & 64 != 0).then(|| cur.float()),
                ..RunMetrics::default()
            });
        }

        let failures = (0..fail_count)
            .map(|_| RoundFailure {
                task_checked: false,
                requests: Vec::new(),
                elapsed_ms: cur.float(),
                class: FailureClass::Stream,
                attempts: 1,
                message: cur.string(24),
                prompt_id: String::new(),
            })
            .collect();
        summaries.push(LaneSummary {
            name,
            model,
            variant,
            concurrency: 1,
            measured_wall_ms,
            price_book: Some(book),
            retry_attempts,
            judge_errors,
            runs,
            failures,
            ..LaneSummary::default()
        });
    }

    let rendered = llmrace::prom::render_metrics(&summaries);
    assert_valid_exposition(&rendered);
});
