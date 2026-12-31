# Architecture

llmrace is a lib + bin crate: everything except CLI argument parsing and
terminal presentation lives in the library so the benchmark engine can be
embedded.

## Module map

```
main.rs            CLI (clap), profile/provider resolution, exit codes
├── mcp            stdio tools (`format: "json"` + `structuredContent`, cancel-safe stdin reader for `notifications/cancelled`)
├── modes          standalone CLI modes (--init, --doctor, --compare [--gate], --merge, --suite)
├── run/           multi-lane race, --ramp / --ramp-rps saturation curves, --watch loop, report I/O
└── lib.rs
    ├── config     llmrace.toml profiles and [providers.<name>] custom gateways (defaults < profile < CLI)
    ├── variants   built-in and custom prompt shapes for --sweep
    ├── workload   shared JSONL prompt workloads (exact / contains / regex / json_schema / multi-tool / per-prompt rubric)
    ├── tools/     tool-call tasks, schemas, tool-name selection, and answer validation (`mod`, `schema`, `match_eval`)
    ├── judge      post-measurement LLM-as-judge rubric grading (nonce-delimited prompts, fail-closed JSON verdicts)
    ├── provider/  registry (`spec`), `request/{mod,body,models}`, `stream/{mod,decode,sse,bedrock,mock}`, `ndjson`, SigV4, OAuth, binary event-stream
    ├── sse        incremental SSE byte-stream parser (bounded 1 MiB buffer)
    ├── util       HTML/XML/Markdown escaping, URL redaction, bounded readers (`read_regular_file_bounded`, `read_utf8_bounded`)
    ├── bench      per-request attempts, closed/open-loop scheduler (`ArrivalMode`), retries, `RunMetrics` / `LaneSummary`
    ├── stats      Sample: percentiles (linear interp), t-CI, Welch t-test, 3σ outliers
    ├── cost       per-model pricing, cache discounts, and rate overrides
    ├── score      weighted composite podium scoring (TTFB, tok/s, p95, task, cost, cost_per_pass)
    ├── gates      all-lanes-failed, --max-ttfb, and declarative multi-metric SLO gates (`SloPolicy` / `SloBreach`)
    ├── regression --baseline comparison, request_sha256 guard, per-prompt gate
    ├── report     markdown / JSON / CSV / HTML renderers and request hashing
    ├── race       high-level Race builder + RaceOutcome for library callers
    ├── schema     JSON Schema generator for race.json (--schema)
    ├── suite      multi-race benchmark suite definitions and combined report
    ├── merge      cross-region distributed probe report merging
    ├── history    JSONL persistence + --trend drift analysis
    ├── sqlite     optional SQLite history backend (feature `sqlite`)
    ├── recommend  historical provider recommendation
    ├── dashboard  self-contained static HTML trend dashboard
    ├── prom       family-grouped Prometheus / OpenMetrics textfile & Pushgateway exporter
    ├── notify     Slack/Discord alert webhooks and desktop notifications
    ├── doctor     environment, endpoint egress, and local daemon diagnostics
    └── tui        live race view (ratatui)
```

## Data flow

```
CLI → resolve providers (+ profile, workload, sweep, custom endpoints)
    → spawn_lane_stoppable(spec) per (provider × variant)   [tokio tasks]
        round: JoinSet of `concurrency` single_request()
            → stream_completion() → wire codec → StreamEvent
            → progress via mpsc (TUI) + RunMetrics
    → LaneSummary (aggregates via Sample, goodput, per-prompt PromptRow)
    → optional post-measurement LLM-as-judge pass (`judge::grade_summaries`)
    → composite scoring (--winner, including cost_per_pass) → reports (md/json/csv/html)
    → history (--record) → gates (all_lanes_failed, --max-ttfb, --slo, --baseline; or offline --compare --gate)
```

## Concurrency model

- **Lanes run concurrently** across providers so they experience the same
  network conditions; in closed-loop mode **rounds are sequential within a lane**
  so a provider never throttles itself mid-measurement (`provider=model` lanes
  of the same provider race concurrently to measure shared rate-limit behavior).
- **Open-loop arrival scheduler** (`ArrivalMode::ConstantRps` / `PoissonRps`):
  dispatches requests on an independent wall-clock schedule (fixed spacing or
  exponentially distributed gaps from a deterministic SplitMix64 PRNG seeded
  per lane) into a `JoinSet` bounded by a `tokio::sync::Semaphore` of size
  `max_in_flight` (default 64, max 1024), avoiding coordinated omission while
  bounding memory and sockets.
- Each request runs in a `JoinSet` task; join errors and panics become lane
  errors — nothing escapes to abort the process.
- Per-request timeouts are enforced mid-stream with `tokio::select!`.
- Progress flows over a plain `std::sync::mpsc` to the TUI thread
  (`spawn_blocking`), decoupled from the async runtime.
- **Cancel-safe MCP server (`src/mcp.rs`)**: a dedicated stdin reader task
  feeds bounded JSON-RPC frames over an `mpsc` channel into the dispatcher,
  which `tokio::select!`s in-flight `RaceHandle::finish()` against incoming
  `notifications/cancelled` frames so active races stop promptly without losing
  queued frames.
- **Gates & offline split-job gating**: `gates::SloPolicy` / `SloBreach`
  evaluate multi-metric SLO thresholds fail-closed across JSON (`slo_breaches`),
  JUnit (`<testsuite name="slo">`), SARIF (`llmrace/slo-breach`), and MCP;
  `modes::compare` supports `--compare a.json,b.json --gate` to emit compare
  JSON, JUnit, and SARIF offline while refusing to overwrite either input.
- **Family-grouped Prometheus export (`src/prom.rs`)**: `render_metrics`
  emits each metric family with a single `# HELP` and `# TYPE` header followed
  contiguously by all lane series (covering percentiles, RPS, cache savings
  including negative write premiums, tool selection/validity, and judge metrics).

## Wire protocols

`Wire` selects the request/response codec:

| Wire | Used by | Streaming shape |
|---|---|---|
| `OpenAiCompat` | OpenAI, Groq, OpenRouter, Ollama, DeepSeek, Mistral, Together, Fireworks, Cerebras, SambaNova, DeepInfra, Hyperbolic, xAI, Perplexity, LM Studio, llama.cpp, vLLM, Azure, custom | `choices[].delta.content` + `usage` |
| `OpenAiResponses` | OpenAI Responses API (`openai-responses`, custom `--wire responses`) | `response.output_text.delta` + `response.completed` usage |
| `Anthropic` | Anthropic | `content_block_delta` + `message_start` / `message_delta` usage |
| `Gemini` | Google Gemini | `candidates[].content.parts[].text` + `usageMetadata` |
| `Cohere` | Cohere v2 | `content-delta` + `message-end` billed units |
| `Bedrock` | Amazon Bedrock Converse Stream (experimental) | SigV4 + binary event-stream (`contentBlockDelta`, `metadata`) |
| `Vertex` | Google Vertex AI (experimental) | Service-account RS256 JWT OAuth2 + Gemini SSE wire |
| `Ollama` | Native Ollama (`ollama-native`, custom `--wire ollama`) | NDJSON `/api/chat`: `message.content`, `message.thinking`, `eval_count` / `prompt_eval_count`, `total_duration` |
| `Mock` | tests and no-key demos | deterministic 24-token stream |

Adding an OpenAI-compatible provider is a constructor + registry entry (~40
lines); adding a new protocol is a `Wire` variant plus request/stream arms.

## Measurement methodology

- **TTFT / TTFB**: from immediately before the request is sent to the first
  streamed output event — includes connect, TLS, upload, queueing, and
  reasoning pre-fill. Usage-only events do not start the TTFT clock.
- **Effective generation window**: `max(total − TTFB, server_ms)` so
  post-thinking token bursts cannot inflate throughput. Without `server_ms`,
  reported reasoning tokens are left out of tokens/s.
- **Goodput ranking**: tables rank lanes by `tokens/s × success_rate` so a
  provider dropping rounds cannot win on survivors alone.
- **Saturation & open-loop load**: under `--concurrency N`, a round retains all
  N request outcomes, retrying only failed requests; wall time includes every
  request and retry delay, and partial failures count in both round and request
  failure rates. Under `--rps` / `--ramp-rps`, `LaneSummary::measured_wall_ms`
  tracks the measured-phase wall clock to derive `achieved_rps` and
  `wall_tokens_per_sec`, alongside per-request tail distributions
  (`request_ttfb_p{50,95,99}_ms`, `request_total_p{50,95,99}_ms`, `itl_p99_ms`)
  across all successful requests.
- **Statistics**: percentiles use linear interpolation between closest ranks;
  95% CI uses Student-t critical values; Welch's t-test checks whether gaps and
  regressions are distinguishable from noise (`p < 0.05`); 3σ rounds are
  flagged (`†`).
- **Request identity**: `request_sha256` hashes prompt/workload, `expect` and
  `match` mode, `max_tokens`, sampling, system prompt, and tool task so
  `--baseline` refuses comparisons when the benchmarked request changed.
- **Experiment identity**: an additional hash records the measurement version,
  concurrency, warmup, retries, deadlines, resolved sweep prompts, and (in
  open-loop mode) `arrival_mode`, `target_rps`, and `max_in_flight`. Legacy
  reports omit it. Baseline lanes match provider + model + variant; unavailable
  lanes fail the shared gate. Missing significance evidence is explicitly
  inconclusive and can fail a strict gate.
- **Multi-tool selection**: wire decoders capture streamed `tool_name` (bounded to `MAX_TOOL_NAME_BYTES` = 128 B) alongside `tool_args` across all streaming protocols, including zero-argument tool calls. `tools::evaluate_task` checks `tool_name == expect_tool` (`tool_selected_ok`) and validates arguments against the selected tool's JSON Schema; `LaneSummary::tool_selection_rate` aggregates selection accuracy across requests.
- **Post-measurement LLM-as-judge (`src/judge.rs`)**: runs only after all candidate lanes finish so grading latency never contaminates candidate TTFT, total latency, or throughput. Each judge call wraps the candidate prompt and answer in unpredictable per-call 16-hex-char `<candidate_prompt_<nonce>>` / `<candidate_answer_<nonce>>` delimiters (neutralizing embedded nonces and control characters), bounds concurrency/timeouts/payload bytes, and parses verdicts strictly fail-closed (`0.0..=1.0` finite score, sanitized reason capped at `MAX_JUDGE_REASON_CHARS`). Any HTTP, timeout, or schema error increments `LaneSummary::judge_errors` and marks `task_ok = Some(false)` so CI gates never turn false-green.
- **Cost per passing answer (`cost_per_pass_usd`)**: derived per-request as total billed cost across successful requests divided by passing requests (`None` when unpriced or 0 passes), rendered as `$/pass` in Markdown and directly weightable in composite podium scoring via `Weights::cost_per_pass` (where 0-pass lanes take the maximum penalty rather than escaping the weight).
- **Monitoring**: finite library watch sessions retain their requested rounds;
  unbounded watch retains the latest round and 128-value/alert windows. The CLI
  persists each round through its selected history backend before sleeping.

## Untrusted-input hardening

- The SSE (`SseParser`) and NDJSON (`NdjsonParser`) parsers buffer at most 1 MiB
  without a separator/newline, then error with `Error::Protocol`; workload answer
  regexes cap compiled DFA size at 1 MiB.
- File reads for configs, prompts, workloads, suites, and response schemas go
  through `util::read_regular_file_bounded`, which opens with `O_NONBLOCK` on
  Unix, verifies `fstat` regular-file status (rejecting FIFOs, devices, sockets,
  and directories without blocking or TOCTOU races), and enforces a hard byte
  cap.
- Parsers are fuzzed (`fuzz/`, scheduled CI bursts) and exhaustively unit
  tested across chunk split boundaries; hot paths (SSE/NDJSON parsing, multi-wire
  payload decoding, judge verdict parsing, JSON Schema validation, bootstrap
  tail percentiles, and Prometheus rendering) are tracked by Criterion suites in
  `benches/sse.rs` and `benches/core.rs`.
- `#![forbid(unsafe_code)]` and `#![deny(clippy::unwrap_used)]` across the
  library: zero unsafe blocks and zero panicking unwraps on runtime paths.

## Release pipeline

Tag `vX.Y.Z` → `.github/workflows/release.yml` builds platform archives with
SHA-256 checksums → creates the GitHub Release → publishes to crates.io (or
skips cleanly when that version was already published). An hourly workflow in
`dfbustosus/homebrew-tap` updates `Formula/llmrace.rb` automatically from the
latest GitHub Release.
