use criterion::{criterion_group, criterion_main, Criterion};
use llmrace::bench::{LaneSummary, RunMetrics};
use llmrace::cost::{PriceBook, TokenRates};
use llmrace::judge::parse_judge_verdict;
use llmrace::prom::render_metrics;
use llmrace::provider::{decode_payload, NdjsonParser, Wire};
use llmrace::stats::bootstrap_percentile_p;
use llmrace::tools::value_matches_schema;
use serde_json::json;
use std::hint::black_box;

fn realistic_ollama_ndjson(n_lines: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(n_lines * 128);
    for i in 0..n_lines {
        let line = if i % 5 == 0 {
            format!(
                "{{\"model\":\"llama3.2\",\"message\":{{\"role\":\"assistant\",\"content\":\"\",\"thinking\":\"step {i}\"}},\"done\":false}}\n"
            )
        } else {
            format!(
                "{{\"model\":\"llama3.2\",\"message\":{{\"role\":\"assistant\",\"content\":\"token {i} \"}},\"done\":false}}\n"
            )
        };
        bytes.extend_from_slice(line.as_bytes());
    }
    bytes.extend_from_slice(
        br#"{"model":"llama3.2","message":{"role":"assistant","content":""},"done":true,"prompt_eval_count":64,"eval_count":200,"total_duration":420000000}"#,
    );
    bytes.push(b'\n');
    bytes
}

fn bench_ndjson_feed_7byte_chunks(c: &mut Criterion) {
    let stream = realistic_ollama_ndjson(200);
    c.bench_function("ndjson_feed_200_lines_7b_chunks", |b| {
        b.iter(|| {
            let mut parser = NdjsonParser::new();
            let mut lines = 0usize;
            for chunk in stream.chunks(7) {
                if let Ok(batch) = parser.feed(black_box(chunk)) {
                    lines += black_box(batch).len();
                }
            }
            if let Ok(tail) = parser.finish() {
                lines += tail.len();
            }
            black_box(lines)
        })
    });
}

fn bench_decode_payload(c: &mut Criterion) {
    let samples: [(&str, Wire); 8] = [
        (
            r#"{"id":"c1","choices":[{"delta":{"reasoning_content":"checking city"}}]}"#,
            Wire::OpenAiCompat,
        ),
        (
            r#"{"id":"c2","choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"get_weather","arguments":"{\"city\":\"Paris\"}"}}]}}]}"#,
            Wire::OpenAiCompat,
        ),
        (
            r#"{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"planning"}}"#,
            Wire::Anthropic,
        ),
        (
            r#"{"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"{\"city\":\"Paris\"}"}}"#,
            Wire::Anthropic,
        ),
        (
            r#"{"candidates":[{"content":{"parts":[{"thought":true,"text":"considering options"}]}}]}"#,
            Wire::Gemini,
        ),
        (
            r#"{"candidates":[{"content":{"parts":[{"functionCall":{"name":"get_weather","args":{"city":"Paris","units":"celsius"}}}]}}]}"#,
            Wire::Gemini,
        ),
        (
            r#"{"model":"llama3.2","message":{"role":"assistant","content":"","thinking":"step 1"},"done":false}"#,
            Wire::Ollama,
        ),
        (
            r#"{"model":"llama3.2","message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"get_weather","arguments":{"city":"Paris"}}}]},"done":false}"#,
            Wire::Ollama,
        ),
    ];

    c.bench_function("decode_payload_4wires_tool_and_reasoning", |b| {
        b.iter(|| {
            let mut decoded = 0usize;
            for &(payload, wire) in &samples {
                if black_box(decode_payload(black_box(payload), black_box(wire))).is_some() {
                    decoded += 1;
                }
            }
            black_box(decoded)
        })
    });
}

fn bench_parse_judge_verdict(c: &mut Criterion) {
    let raw = "Here is the evaluation:\n```json\n{\"pass\": true, \"score\": 0.92, \"reason\": \"Accurate definition\x07\x1b[31m with clear retry semantics\t and bounded length.\"}\n```\n";
    c.bench_function("judge_parse_verdict_fenced_sanitized", |b| {
        b.iter(|| black_box(parse_judge_verdict(black_box(raw))))
    });
}

fn bench_value_matches_schema(c: &mut Criterion) {
    let schema = json!({
        "type": "object",
        "required": ["request_id", "customer", "items"],
        "additionalProperties": false,
        "properties": {
            "request_id": {
                "type": "string",
                "pattern": "^REQ-[0-9]{4}-[A-Z]{2}$"
            },
            "customer": {
                "type": "object",
                "required": ["email", "tier"],
                "properties": {
                    "email": {
                        "type": "string",
                        "pattern": "^[a-z0-9._%+-]+@[a-z0-9.-]+\\.[a-z]{2,}$"
                    },
                    "tier": { "enum": ["free", "pro", "enterprise"] }
                }
            },
            "items": {
                "type": "array",
                "minItems": 1,
                "maxItems": 10,
                "items": {
                    "type": "object",
                    "required": ["sku", "qty", "price_usd"],
                    "properties": {
                        "sku": { "type": "string", "pattern": "^SKU-[0-9]{3}$" },
                        "qty": { "type": "integer", "minimum": 1, "maximum": 100 },
                        "price_usd": { "type": "number", "minimum": 0.0 }
                    }
                }
            }
        }
    });
    let value = json!({
        "request_id": "REQ-2026-US",
        "customer": {
            "email": "ops@example.com",
            "tier": "enterprise"
        },
        "items": [
            { "sku": "SKU-101", "qty": 2, "price_usd": 49.95 },
            { "sku": "SKU-204", "qty": 5, "price_usd": 12.50 }
        ]
    });

    c.bench_function("tools_value_matches_nested_schema_regex", |b| {
        b.iter(|| black_box(value_matches_schema(black_box(&value), black_box(&schema))))
    });
}

fn bench_bootstrap_percentile_p(c: &mut Criterion) {
    let baseline: Vec<f64> = (0..64)
        .map(|i| 180.0 + ((i * 17) % 45) as f64 + if i % 16 == 0 { 60.0 } else { 0.0 })
        .collect();
    let current: Vec<f64> = (0..64)
        .map(|i| 215.0 + ((i * 19) % 55) as f64 + if i % 12 == 0 { 95.0 } else { 0.0 })
        .collect();

    c.bench_function("stats_bootstrap_percentile_p95_64", |b| {
        b.iter(|| {
            black_box(bootstrap_percentile_p(
                black_box(&baseline),
                black_box(&current),
                black_box(95.0),
            ))
        })
    });
}

fn sample_prom_summaries() -> Vec<LaneSummary> {
    let mut book = PriceBook::new();
    book.insert(
        "anthropic/claude-sonnet-4-6",
        TokenRates {
            input: 3.0,
            output: 15.0,
            cache_read: Some(0.3),
            cache_write: Some(3.75),
            cache_write_1h: None,
        },
    );
    book.insert(
        "openai/gpt-4o-mini",
        TokenRates {
            input: 0.15,
            output: 0.60,
            cache_read: Some(0.075),
            cache_write: None,
            cache_write_1h: None,
        },
    );

    let providers = [
        ("anthropic", "claude-sonnet-4-6", Some("short"), 0, 4_000),
        ("openai", "gpt-4o-mini", Some("short"), 3_000, 0),
        ("groq", "llama-3.3-70b-versatile", None, 0, 0),
        ("gemini", "gemini-3.5-flash-lite", Some("code"), 1_500, 0),
    ];

    providers
        .into_iter()
        .enumerate()
        .map(|(idx, (name, model, variant, cache_read, cache_write))| {
            let runs = (0..5)
                .map(|r| RunMetrics {
                    total_ms: 140.0 + (idx as f64 * 35.0) + (r as f64 * 9.5),
                    ttfb_ms: 25.0 + (idx as f64 * 10.0) + (r as f64 * 2.0),
                    tokens: 96 + (r as u64 * 4),
                    prompt_tokens: 6_000,
                    cache_read_tokens: cache_read,
                    cache_write_tokens: cache_write,
                    itl_gaps_ms: vec![4.0, 7.5, 11.0, 14.5, 22.0],
                    tool_name: Some("get_weather".into()),
                    tool_args: r#"{"city":"Paris"}"#.into(),
                    tool_selected_ok: Some(true),
                    task_ok: Some(true),
                    judge_pass: Some(true),
                    judge_score: Some(0.91 - (idx as f64 * 0.05)),
                    ..RunMetrics::default()
                })
                .collect();
            LaneSummary {
                name: name.into(),
                model: model.into(),
                concurrency: 2,
                measured_wall_ms: Some(1500.0),
                price_book: Some(book.clone()),
                variant: variant.map(str::to_string),
                judge_errors: u64::from(idx == 0),
                runs,
                ..LaneSummary::default()
            }
        })
        .collect()
}

fn bench_prom_render_metrics(c: &mut Criterion) {
    let summaries = sample_prom_summaries();
    c.bench_function("prom_render_metrics_4_lanes", |b| {
        b.iter(|| black_box(render_metrics(black_box(&summaries))))
    });
}

criterion_group!(
    benches,
    bench_ndjson_feed_7byte_chunks,
    bench_decode_payload,
    bench_parse_judge_verdict,
    bench_value_matches_schema,
    bench_bootstrap_percentile_p,
    bench_prom_render_metrics
);
criterion_main!(benches);
