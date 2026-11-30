<div align="center">

# 🏁 llmrace

**The same request, every provider, one verdict.**

Latency · TTFT · tokens/s · p95 · cost · task success — live. Then a CI gate that names the prompt that got worse.

[![CI](https://img.shields.io/github/actions/workflow/status/dfbustosus/llmrace/ci.yml?style=flat-square&logo=githubactions&label=CI)](https://github.com/dfbustosus/llmrace/actions)
[![Crates.io](https://img.shields.io/crates/v/llmrace?style=flat-square&logo=rust&color=3390FF)](https://crates.io/crates/llmrace)
[![Codecov](https://img.shields.io/codecov/c/github/dfbustosus/llmrace?style=flat-square&logo=codecov&color=3390FF)](https://codecov.io/gh/dfbustosus/llmrace)
[![License](https://img.shields.io/crates/l/llmrace?style=flat-square&color=8B949E)](#license)
[![Made with Rust](https://img.shields.io/badge/built%20with-Rust-DEA584?style=flat-square&logo=rust)](https://www.rust-lang.org)
[![MSRV](https://img.shields.io/badge/MSRV-1.88-DEA584?style=flat-square&logo=rust)](./Cargo.toml)

*A single static binary. No telemetry. Works with cloud APIs and local models.*

</div>

---

## Why

Every provider says it is fast. `llmrace` sends one streaming request to all of them at the same time and ranks what came back.

- **The race.** TTFT, tokens/s, p95, inter-token gaps, cost, and goodput. A lane that dropped half its rounds cannot win on the rounds that survived.
- **The answer.** A workload checks each prompt (`exact`, `contains`, or `regex`). The report shows that prompt's pass count. A fast wrong answer is still a miss.
- **The gate.** `--baseline` exits 1 when a prompt's success falls, or when the request itself changed. `race.json` names the provider, the metric, and the prompt id.
- **The noise check.** Welch's t-test on the top two lanes. A gap that could be noise is labeled, and `--require-significance` will not fail the build on it.

## Contents

- [Why](#why) · [Demo](#demo) · [Install](#install) · [Quick start](#quick-start)
- [CI quality gate](#using-llmrace-as-a-ci-quality-gate) · [Distributed probes](#distributed-probes) · [Results](#real-world-results)
- [Tracking over time](#tracking-providers-over-time) · [Diagnosing](#diagnosing-your-setup) · [Pricing](#pricing)
- [What it measures](#what-it-measures) · [Reports](#reports) · [Comparison](#how-it-compares)
- [Engineering](#engineering) · [Contributing](#contributing) · [License](#license)

## Demo

![llmrace demo](docs/demo.gif)

*Four real models stream the same paragraph live — OpenAI direct plus three frontier models through OpenRouter — then the verdict and the podium. Recorded from [`docs/demo.tape`](docs/demo.tape) with [vhs](https://github.com/charmbracelet/vhs). No key? The same race works with `ollama` or `mock`.*

## Install

**Homebrew (macOS & Linux):**

```bash
brew install dfbustosus/tap/llmrace
```

**pip (Python):**

```bash
pip install llmrace
```

The wheel carries the compiled binary for your platform — no Rust toolchain needed.

**Prebuilt binary** (no Rust toolchain needed):

```bash
cargo binstall llmrace
```

Or grab a binary for your platform from the [releases page](https://github.com/dfbustosus/llmrace/releases) — Linux (x86_64), macOS (Apple Silicon & Intel), Windows (x86_64), each with SHA-256 checksums.

**Docker** (no Rust, no Homebrew needed):

```bash
docker run --rm -e OPENAI_API_KEY ghcr.io/dfbustosus/llmrace openai -n 5
# 3 MB FROM-scratch static image (musl):
docker run --rm -e OPENAI_API_KEY ghcr.io/dfbustosus/llmrace-scratch:scratch openai -n 5
# reports land in /report — mount a volume to keep them:
docker run --rm -v "$PWD:/report" -e OPENAI_API_KEY ghcr.io/dfbustosus/llmrace openai --json
```

**GitHub Actions** (one line in any workflow):

```yaml
- uses: dfbustosus/llmrace-action@v1
  with:
    providers: openai groq
    args: "-n 5 --winner --json"
  env:
    OPENAI_API_KEY: ${{ secrets.OPENAI_API_KEY }}
    GROQ_API_KEY: ${{ secrets.GROQ_API_KEY }}
```

**Shell completions:**

```bash
llmrace --completions zsh > ~/.zfunc/_llmrace   # or bash/fish/powershell/elvish
```

**From crates.io:**

```bash
cargo install llmrace
```

**From source:**

```bash
git clone https://github.com/dfbustosus/llmrace
cd llmrace && cargo install --path .
```

## Quick start

```bash
# No API key. Two lanes, a podium, and whether the gap is noise.
llmrace mock mock --no-tui -n 3 --warmup 0 --winner

# The same command on the providers you pay for.
llmrace openai anthropic groq gemini --winner

# One workload, every lane, the same prompt on the same round.
llmrace openai groq --workload examples/workloads/short-answer.jsonl --winner
```

```bash
# Tool-calling: race argument validity (tasks: weather, math, lookup)
llmrace openai groq --tools math

# LLM-as-judge grading: score open-ended answers post-measurement against a rubric
llmrace openai anthropic gemini --judge openai=gpt-4o-mini \
  --rubric "Answer accurately in under 3 sentences with no unsupported claims." --winner

# Cost-per-correct-answer ($/pass) ranking with composite weights
llmrace openai anthropic gemini --judge openai=gpt-4o-mini \
  --rubric "Must return a valid SQL query using a CTE." \
  --winner --weights ttfb=20,tps=20,task=30,cost_per_pass=30

# Starter config with example profiles
llmrace --init

# Race every provider you have configured (auto-detected from env vars)
llmrace

# Race specific providers
llmrace openai anthropic groq

# Include your local Ollama models
llmrace ollama groq -m llama-3.3-70b-versatile

# Mixed race: different models per provider (cloud + local)
llmrace openai ollama -m gpt-4o-mini -m ollama=llama3.2:1b

# Same provider, several models, head-to-head in one race
llmrace openai=gpt-4o-mini openai=gpt-4.1 ollama=llama3.2:1b --winner

# Saturation throughput: 8 parallel requests per provider
llmrace openai groq -c 8 -n 5

# Saturation curve: race at each concurrency level, find the throughput knee
llmrace openai groq --ramp 1,2,4,8 -n 3

# Open-loop arrival-rate load test (avoids coordinated omission; constant or poisson)
llmrace openai groq --rps 5 --arrival poisson --max-in-flight 32 --duration 30

# Open-loop saturation curve across target arrival rates (requests/sec)
llmrace openai groq --ramp-rps 0.5,1,2,5 --arrival poisson --max-in-flight 32 -n 10

# Time-bounded runs keep rounds and request attempts in memory for statistics.
# Memory grows with output length, concurrency and retries. For long-horizon
# monitoring use --watch --record: it persists each round immediately and
# retains only the latest round plus bounded alert/statistic windows.

# CI gate: fail if any provider exceeds 500ms TTFB
llmrace openai groq --max-ttfb 500 --quiet

# Declarative multi-metric SLO gate (or configure [profiles.*.slo] in llmrace.toml; CLI overrides per field)
llmrace openai groq -n 5 --slo max_ttfb_p95_ms=1500,max_error_rate=0.01,min_goodput_tps=40 --json --junit --sarif

# Reproducible race: pin sampling and stamp it into the report.
# Omit the flags to keep each provider's own default.
llmrace openai groq --temperature 0 --top-p 1 --seed 1 --system "Be concise."
# Or fill only the controls still unset (temperature 0, top-p 1, seed 0).
llmrace openai groq --reproducible

# Force JSON mode on every lane and measure the latency cost of it.
# Wires: OpenAI chat + Responses, Cohere, Gemini; others ignore it.
llmrace openai openai-responses gemini --json-output
# …or force a schema, then grade compliance with a json_schema workload:
llmrace openai groq --response-schema answer.schema.json \
  --workload examples/workloads/short-answer.jsonl

# Control reasoning effort / thinking budget across wires (off | minimal | low | medium | high).
# Mapped per wire: OpenAI reasoning_effort / Responses reasoning.effort, Anthropic & Bedrock
# Claude thinking/output_config, Gemini/Vertex thinkingConfig, native Ollama think.
# Anthropic and Bedrock require --max-tokens strictly greater than --thinking-budget.
llmrace openai anthropic gemini ollama-native \
  --reasoning-effort low --thinking-budget 2048 --max-tokens 4096
# Explicitly disable thinking where supported (distinct from leaving it unset):
llmrace openai anthropic gemini --reasoning-effort off

# Benchmark prompt prefix caching across wires (5m | 1h; alias: --cache-prefix).
# Emits Anthropic cache_control (+ extended-cache-ttl beta for 1h), Bedrock cachePoint,
# and OpenAI prompt_cache_key; pair with --warmup-mode probe to measure cold vs warm TTFT.
llmrace openai anthropic --system "You are a concise analyst." \
  --prompt-cache 5m --warmup-mode probe -n 5
llmrace anthropic bedrock --system "You are a concise analyst." \
  --cache-prefix 1h --warmup-mode probe -n 5

# Declare an overall winner (weighted ttfb/tps/p95/cost/task/cost_per_pass composite)
llmrace openai groq --winner
llmrace openai groq --winner --weights ttfb=50,tps=50
llmrace openai groq --winner --weights tps=60,cost=40           # price-aware podium
llmrace openai groq --winner --weights task=50,cost_per_pass=50 # $/pass efficiency podium

# Retry failed rounds up to 3 times (flaky providers, CI runs)
llmrace openai groq --retries 3

# A/B compare two saved reports (no race, prints diff table); add --gate for split-job CI gating
llmrace --compare old.json,new.json
llmrace --compare old.json,new.json --gate --require-significance --json --junit --sarif --out compare.json

# Prompt-variant sweep: same race across prompt shapes
llmrace openai groq --sweep short,long,code,json,reasoning

# Custom variants (define your own prompts in llmrace.toml)
llmrace openai groq --sweep sql, summarizes

# Race ANY OpenAI-compatible endpoint (vLLM, LiteLLM, Together…)
llmrace --endpoint http://localhost:8000/v1/chat/completions \
        --provider-name vllm --api-key-env VLLM_API_KEY \
        openai groq

# …or an endpoint speaking the OpenAI Responses API or native Ollama NDJSON
llmrace --endpoint http://localhost:8000/v1/responses \
        --provider-name vllm --wire responses --api-key-env VLLM_API_KEY
llmrace --endpoint http://localhost:11434/api/chat \
        --provider-name remote-ollama --wire ollama

# Enterprise gateways / Azure OpenAI: api-key auth + repeatable custom headers
llmrace --endpoint "https://YOUR-RESOURCE.openai.azure.com/openai/deployments/gpt-4o-mini/chat/completions?api-version=2024-10-21" \
        --provider-name azure --api-key-env AZURE_OPENAI_API_KEY \
        --auth-header api-key --header "X-Gateway-Route: canary"

# Or declare multiple gateways under [providers.<name>] in llmrace.toml and race them head-to-head
llmrace azure gateway --winner

# Markdown to stdout (pipe into CI step summaries), JSON alongside
llmrace openai groq -n 5 --out - --json > "$GITHUB_STEP_SUMMARY"

# Benchmark suite: multiple races, one combined report
llmrace --suite examples/llmrace.suite.toml

# Custom prompt (inline or from a file), JSON + CSV output for CI
llmrace openai groq -p "Explain transformer attention in 3 sentences." -n 5 --json --csv
llmrace openai groq --prompt-file prompts/attention.txt

# Same workload on every lane: a race, a suite entry, or a ramp
llmrace openai groq --workload examples/workloads/short-answer.jsonl --ramp 1,2,4
```

Every provider with a matching env var races automatically — no config file:

| Provider | Env var | Default model |
|----------|---------|---------------|
| `openai` | `OPENAI_API_KEY` | `gpt-4o-mini` |
| `openai-responses` | `OPENAI_API_KEY` | `gpt-4o-mini` on `/v1/responses` (opt-in) |
| `anthropic` | `ANTHROPIC_API_KEY` | `claude-3-5-haiku-latest` |
| `gemini` | `GEMINI_API_KEY` | `gemini-3.5-flash-lite` |
| `groq` | `GROQ_API_KEY` | `llama-3.3-70b-versatile` |
| `deepseek` | `DEEPSEEK_API_KEY` | `deepseek-chat` |
| `mistral` | `MISTRAL_API_KEY` | `mistral-small-latest` |
| `together` | `TOGETHER_API_KEY` | `Llama-3.3-70B-Instruct-Turbo` |
| `fireworks` | `FIREWORKS_API_KEY` | `llama-v3p3-70b-instruct` |
| `cerebras` | `CEREBRAS_API_KEY` | `llama-3.3-70b` |
| `sambanova` | `SAMBANOVA_API_KEY` | `Meta-Llama-3.3-70B-Instruct` |
| `deepinfra` | `DEEPINFRA_API_KEY` | `meta-llama/Meta-Llama-3.1-8B-Instruct` |
| `hyperbolic` | `HYPERBOLIC_API_KEY` | `meta-llama/Meta-Llama-3.1-70B-Instruct` |
| `xai` | `XAI_API_KEY` | `grok-3-mini` |
| `perplexity` | `PERPLEXITY_API_KEY` | `sonar` |
| `cohere` | `CO_API_KEY` | `command-a-03-2025` |
| `openrouter` | `OPENROUTER_API_KEY` | `openai/gpt-4o-mini` |
| `ollama` | — (local) | `llama3.2` |
| `ollama-native` | — (opt-in local, native `/api/chat` NDJSON) | `llama3.2` |
| `bedrock` | `AWS_ACCESS_KEY_ID` + `AWS_SECRET_ACCESS_KEY` + `AWS_REGION` | `anthropic.claude-3-5-haiku-20241022-v1:0` — **experimental**¹ |
| `vertex` | `GOOGLE_APPLICATION_CREDENTIALS` + `GOOGLE_CLOUD_PROJECT` + `GOOGLE_CLOUD_REGION` | `gemini-3.5-flash-lite` — **experimental**¹ |
| `lmstudio` | — (opt-in local, port 1234) | loaded model |
| `llamacpp` | — (opt-in local, port 8080) | loaded model |
| `vllm` | — (opt-in local, port 8000) | `default` |
| azure | `AZURE_OPENAI_API_KEY` (`[providers.<name>]` with `auth = "api-key"`, `--auth-header api-key`, or `ProviderSpec::azure_openai`) | per deployment |
| custom | `--endpoint` + `--api-key-env` + `--auth-header` + `--header` (`--wire chat\|responses\|ollama`), or `[providers.<name>]` in `llmrace.toml` | any OpenAI-compatible, Responses, Anthropic, Gemini, Cohere, or Ollama server |

Opt-in local daemons (`ollama-native`, `lmstudio`, `llamacpp`, `vllm`) and `[providers.<name>]` gateways declared in `llmrace.toml` only race when named explicitly, so they never pollute auto-detected runs with error lanes. In `llmrace.toml`, use `header_envs` (rather than static `headers`) for secret gateway tokens so credentials stay out of config files and process arguments. Use `ollama-native` (or `--wire ollama` with `--endpoint`) for Ollama's native `/api/chat` NDJSON wire with `message.thinking`, `prompt_eval_count`/`eval_count`, and `total_duration` reporting.

¹ Bedrock speaks the Converse Stream API (one request body for every model family) and Vertex speaks Gemini `streamGenerateContent`. SigV4, the event-stream decoder and the Vertex JWT are verified against published test vectors. The Gemini and Vertex default model id is `gemini-3.5-flash-lite`. On 2026-12-01 Google routes `gemini-2.5-flash` to that id and bills it at the Flash-Lite rate. The live account path has still not been run here — no AWS or Google credentials were available — so both stay experimental ([#126](https://github.com/dfbustosus/llmrace/issues/126), [#127](https://github.com/dfbustosus/llmrace/issues/127)).

## What it measures

| Metric | Definition |
|--------|------------|
| **TTFT** | Time to first token. Same clock as TTFB: from just before the request is sent to the first streamed token (includes connection, TLS and queueing). Reports print TTFT; JSON keeps `mean_ttfb_ms` and adds `ttft_ms` |
| **TPOT** | Time per output token: the effective generation window divided by completion tokens. JSON reports the median (`tpot_p50_ms`) and p95 (`tpot_p95_ms`) across rounds |
| **Saturation peak** | `--ramp` races at each concurrency level and marks where goodput peaks; `--ramp-rps` sweeps open-loop arrival rates (`--arrival constant\|poisson`, `--max-in-flight N`) and marks where aggregate wall throughput peaks (⬇ flags >10% drop). JSON names the first level whose failure rate crosses 5% |
| **Tokens/s** | Completion tokens divided by the *effective generation window* (total − TTFB, widened to the provider-reported server processing time when longer); with `--concurrency N`, total tokens of all N parallel requests over the round window — i.e. saturation throughput |
| **ITL p50 / p95 / p99** | Distribution of inter-token gaps while streaming (`itl_p50_ms`, `itl_p95_ms`, `itl_p99_ms`) — how *smooth* the stream feels, including tool-call argument chunks |
| **Stutters** | Inter-token gaps over 250 ms — visible streaming hiccups, counted per lane |
| **Latency p50 / p95** | Distribution of round time-to-last-token (linear-interpolation percentiles) |
| **Per-request tails & RPS** | Per-request distributions across successful requests (`request_ttfb_p50_ms`, `request_ttfb_p95_ms`, `request_ttfb_p99_ms`, `request_total_p50_ms`, `request_total_p95_ms`, `request_total_p99_ms`) and `achieved_rps` (completed requests over measured wall time) — essential under `--concurrency` and `--rps` open-loop load |
| **Mean ± 95% CI** | Student-t confidence interval on the mean latency |
| **Significance** | Welch's t-test on per-run latencies between the top two lanes — the report states whether the gap is real or could be noise (p < 0.05) |
| **Cost/run** | Public per-model prices × billed input and output tokens. Input tokens come from the provider's usage report (system prompt and tool schemas included). Cache reads and cache writes use the published discount when this crate has one for the model; a model with cache tokens but no cached price is billed at the input rate and the report says so. Hourly cache storage is not in the per-request usage and is not included. When a provider omits usage, the user prompt is estimated and the markdown table marks the figure with `~` |
| **$/pass (`cost_per_pass_usd`)** | Effective cost per passing task (`total_successful_cost / passed_requests`); rendered as a `$/pass` column whenever any priced lane has passing tasks (`null` when 0% pass). Can be weighted directly in `--winner` via `--weights cost_per_pass=...` |
| **Judge / Tool selection** | Post-measurement LLM-as-judge grading (`--judge <provider[=model]> --rubric "..."`, or per-prompt `rubric` in JSONL workloads) reports `judge_score` (`0.0..=1.0`), `judge_pass_rate`, and fail-closed `judge_errors`. Multi-tool JSONL workloads (`tools` + `expect_tool`) report `tool_selection_rate` |

Methodology notes:

- One **warmup round** per provider (excluded from stats) absorbs connection setup and TLS handshakes. `--warmup-mode probe` sends a minimal `ping` instead of the first workload prompt, so warmup does not prime that workload's prefix cache. Measured requests can still populate and reuse the cache. Mixed cache samples are labeled (`Cache mix`) and `race.json` counts `cache_hit_rounds`.
- **Prompt caching** (`--prompt-cache <5m|1h>`, alias `--cache-prefix`): attaches native prefix breakpoints per wire — Anthropic `cache_control` (plus the `extended-cache-ttl-2025-04-11` beta header for `1h`), Bedrock Converse `cachePoint` (`ttl: "1h"` on Claude), and OpenAI deterministic `prompt_cache_key` routing hashes — while stripping breakpoints from `--warmup-mode probe` requests and stamping `prompt_cache` into reports and `request_sha256`. Reports compute token-weighted `cache_hit_rate`, median cold vs warm TTFT (`cold_ttfb_ms` / `warm_ttfb_ms`), and net per-round `cache_savings_usd` (positive for net savings, negative when cache writes outweigh reads).
- **Every request outcome is retained.** A concurrent round with any failed request counts as a failed round, even when siblings succeed. JSON also reports request-level counts and `request_failure_rate`, and preserves each request's attempts. Retries reissue only the failed request; round wall time includes failed attempts and backoff. Latency, decode throughput and cost/run use rounds with at least one successful response. Fully failed rounds remain in `failures`. `end_to_end_tokens_per_sec` includes all measured wall time. Failed attempts without usage remain unpriced. History records fully failed lanes too.
- Rounds are **concurrent across providers** but sequential within a provider, so providers don't throttle each other. Exception: `provider=model` lanes of the *same* provider race concurrently — the provider's rate limits and capacity are then shared between those lanes, which is exactly what a mixed-model race measures in practice
- Rounds with 3σ latency outliers are flagged with `†`
- **ITL caveat**: inter-token gaps are timestamped when the runtime polls the event, so they include local scheduling jitter (sub-millisecond on a quiet machine, more under heavy concurrent load) — compare ITL across providers measured in the *same* race, not across machines
- Token counts prefer **provider-reported usage** (`include_usage` on OpenAI-compatible APIs, `message_delta` on Anthropic) and fall back to stream-event counting
- `--workload` is a JSONL file (`id`, `prompt` or `messages`, optional `system`, `expect`, `match`, `tool` or multi-tool `tools` + `expect_tool`, and `rubric`). `match` is `exact` when omitted, or `contains`, `regex`, or `json_schema`. `contains` is a case-sensitive substring of the trimmed answer. `regex` is compiled when the file is read, with a 1 MiB size limit. `json_schema` checks that the trimmed answer is JSON matching `expect`, and an unsupported keyword is rejected before any request. `messages` is a conversation that ends on a user turn, and `system` overrides the race-level system prompt for that round. `tool` is a single function schema whose streamed arguments are validated; `tools` (up to 64 schemas, mutually exclusive with `tool`) pairs with `expect_tool` to evaluate both tool selection (`tool_selection_rate`) and the chosen tool's argument schema. `rubric` sets a per-prompt grading criterion when `--judge` is configured (overriding `--rubric`). A line that sets none of those keeps the request hash it has today. Every lane draws the same prompt on a given round, in order, and wraps. The report adds a per-prompt table so a slow prompt is visible, with a pass count when that prompt had a task. The gate fails when one prompt's success falls, or when that prompt's latency or time to first token rises, even when the lane average stays inside the threshold. A baseline that omitted those fields skips them. `--suite` entries set `workload` to the same file. `--prompt-file` is still one prompt
- **Pass** is task successes over measured rounds. `--tools` checks that the tool arguments are valid. `expect` checks an exact short answer (the trimmed text, a JSON object, or a number). A wrong answer is still a successful request, and `--winner` can rank it last. A race with no task leaves Pass blank and the podium weights unchanged
- All requests in a run share `max_tokens` and sampling parameters. Omit a workload and they also share one prompt. Omit `--temperature`, `--top-p`, `--seed` and `--system` to keep each provider's own default. `--reproducible` fills whichever of temperature, top-p and seed are still unset, after the profile is applied, with 0, 1 and 0. A flag or a profile value already set wins. When you set them, the values are stamped into the markdown, JSON and HTML reports, and the request hash changes, so the gate will not compare a pinned race with an unpinned one. OpenAI reasoning models (gpt-5, o-series) ignore temperature, top-p and seed, because those APIs reject the fields; the system prompt is still sent
- `--json-output` and `--response-schema FILE` ask every lane for structured output: `response_format` on OpenAI chat and Cohere, `text.format` on the Responses API, `responseMimeType`/`responseSchema` on Gemini and Vertex, `format` on native Ollama (`ollama-native` / `--wire ollama`). Anthropic (for `--json-output`), Bedrock and the mock have no such field and ignore it — compare like with like. The request hash records that enforcement was requested, and a workload with `match: json_schema` grades whether the answer actually complied
- Per-request timeouts (`--timeout`) are enforced mid-stream; panics in a single request never abort the race
- **Reasoning models** (gpt-5, o-series, Claude thinking, Gemini thinking, Ollama thinking): TTFT honestly includes thinking time — the model emits nothing visible while it reasons. `--reasoning-effort <off|minimal|low|medium|high>` and `--thinking-budget <tokens>` translate to each wire's native field (`reasoning_effort` / `reasoning.effort` on OpenAI, `thinking` + `output_config.effort` on Anthropic and Bedrock Claude, `thinkingConfig` on Gemini/Vertex, `think` on native Ollama; Anthropic and Bedrock require `--max-tokens` > `--thinking-budget`), stamp the values into reports, and change `request_sha256` (including `off` vs unset). When the provider reports server processing time, tokens/s uses the wider of the observed streaming window and the server window, so burst delivery after thinking cannot inflate throughput ([#125](https://github.com/dfbustosus/llmrace/issues/125)). Gemini `thoughtsTokenCount` is billed as output on top of `candidatesTokenCount`. OpenAI `completion_tokens` already includes `reasoning_tokens`, so that count is recorded and not added again. When the provider sends no count, the visible-stream estimate remains

## Reports

Reports additionally record execution settings in `experiment`, with an
independently reconstructible `experiment_sha256` and a `measurement_version`.
When both reports carry the experiment hash,
the baseline gate refuses changed concurrency, warmup, retries, timeouts or
resolved sweep prompts. Older baselines without these fields still load.
Models match their own baseline lanes; failed or missing baseline lanes fail
the availability gate in the CLI, Rust API and MCP server. A required baseline
prompt that is missing or has no successful responses also fails availability.
The experiment hash is SHA-256 of the UTF-8 compact JSON representation of
`experiment`, with lexicographically sorted keys and unescaped Unicode.

```bash
llmrace openai groq --out race.md --json --csv --html
```

- `race.md` — ranked table with **mean ± 95% CI**, p50/p95, TTFB, tokens/s and cost, ready to paste into GitHub issues or blog posts
- `race.json` — full per-run data, confidence intervals and outliers for CI pipelines. It names `pricing_as_of`, the workload ids in measured-round order (empty for one prompt), `prompt_sha256` of the prompt texts those rounds sent, and `request_sha256` of the whole request (prompt or workload, `expect`, `max_tokens`, sampling, system prompt, tool task). When `--baseline` is set it also writes `regression`: `ok`, `request_mismatch`, and each failure's provider, metric, and prompt id. A baseline that recorded a different `request_sha256` fails the gate without comparing metrics. A baseline that omitted the field still compares. `--trend` only averages rows that share the latest request
- `race.csv` — per-run rows for spreadsheets and dashboards
- `race.html` — self-contained dark-theme page with podium, ranked table and per-run latency bars (TTFB vs generation split), shareable as a single file
- `race.xml` (`--junit`) — JUnit report: one `<testcase>` per checked prompt, so GitHub, GitLab or Buildkite test reporters show a failing prompt as a failing test
- `race.sarif` (`--sarif`) — SARIF 2.1.0 report: every gate failure (regression, changed request, TTFB breach, dead lane) is a code-scanning alert. Upload with `github/codeql-action/upload-sarif` and the failure lands in the Security tab and on the PR checks pane

### From Rust

The same race the CLI runs, inside your own crate — no binary, no global state:

```rust
use llmrace::provider::ProviderSpec;
use llmrace::race::{GatePolicy, Race};

#[tokio::test]
async fn the_gate_stays_green() {
    let outcome = Race::new([ProviderSpec::mock(), ProviderSpec::mock()])
        .runs(4)
        .warmup(0)
        .reproducible()
        .run()
        .await
        .unwrap();
    let baseline = llmrace::regression::BaselineReport::from_json_str(&outcome.json()).unwrap();
    let gate = outcome.gate(&baseline, GatePolicy::ci_default());
    assert!(!gate.gate_failed(true));
}
```

`RaceOutcome` carries `summaries`, `request_sha256`, `markdown()`, `json()`, `podium()` and `gate()`. Pass `.client(reqwest_client)` on `Race` to supply a custom `reqwest::Client` (shared connection pool, corporate proxies, or custom TLS roots). A `llmrace::cost::PriceBook` scopes price overrides to one race, so parallel tests never share the global override map. A runnable copy lives in [`examples/cargo_test_gate.rs`](examples/cargo_test_gate.rs).

Watch or stop a running race through the public API — progress arrives on a plain channel any thread can read:

```rust
let mut handle = Race::new([ProviderSpec::mock()]).runs(10).spawn()?;
let progress = handle.progress().unwrap();
std::thread::spawn(move || while let Ok(update) = progress.recv() {
    println!("{}: {} tok", update.provider, update.tokens);
});
// handle.stop();           // stop after the in-flight round
let outcome = handle.finish().await?;
```

## Distributed probes

Run region-distributed probes from any workflow with the reusable [probe workflow](.github/workflows/probe.yml):

```yaml
jobs:
  probe:
    uses: dfbustosus/llmrace/.github/workflows/probe.yml@main
    with:
      providers: groq openai
      runs: 5
    secrets: inherit
```

Each run stamps its region into the report (`--region`) and uploads a region-tagged JSON artifact. Download the artifacts and compare regions — the fastest region per model is marked ⚡ (TTFB) and 🚀 (throughput):

```bash
llmrace --merge probe-São\ Paulo.json,probe-Virginia.json,probe-Frankfurt.json
```

Add `--json` to also write a machine-readable merged report.

## Diagnosing your setup

```bash
llmrace --doctor            # keys, endpoint egress, Ollama, config, history
llmrace --doctor --json     # structured output for CI
llmrace --list --json       # full provider registry with availability
llmrace --models groq       # models the provider currently offers
llmrace --models myvllm --endpoint http://localhost:8000/v1/chat/completions --provider-name myvllm
llmrace --schema > schema.json   # JSON Schema for race.json (CI validation)
```

Any HTTP response counts as endpoint reachability — even a 401 proves DNS, TLS and routing work, so `--doctor` distinguishes "missing key" from "network blocked".

## Pricing

Cost columns use a built-in table. OpenAI, Anthropic and Gemini rows were read on 2026-11-20 from [OpenAI pricing](https://developers.openai.com/api/docs/pricing), [Anthropic pricing](https://platform.claude.com/docs/en/about-claude/pricing) and [Gemini pricing](https://ai.google.dev/gemini-api/docs/pricing). Those rows include the models people race now (`gpt-5.4` and its mini and nano, `claude-sonnet-4-6`, `claude-haiku-4-5`, `gemini-2.5-flash`). `gemini-3.5-flash-lite` was read on 2026-11-21 from the same Gemini page ($0.30 / $2.50, cache read $0.03). The table is not a row for every model id. Other providers were not re-read that day. Cache reads and cache writes use the published discount for models whose cached rate is in the table. Override per model (repeatable, USD per million tokens). A two-part override replaces the whole row and does not keep the built-in cache discount; add `:cached`, `:write` and `:write_1h` when you want those rates:

```bash
llmrace openai --price openai/gpt-4o-mini=1.25:5
llmrace openai --price openai/gpt-4o-mini=0.15:0.60:0.075
```

## Tracking providers over time

Record every race to a local history file (JSONL under `~/.local/share/llmrace/`):

```bash
# Prometheus / OpenMetrics textfile (family-grouped # HELP/# TYPE, tail percentiles, RPS, cache savings, judge/tool gauges)
llmrace openai groq --prom-output /path/to/textfile.collector/llmrace.prom

llmrace openai groq --record
```

Then analyze drift — TTFB/throughput changes versus the rolling median, with model-swap annotations:

```bash
llmrace --trend              # last 30 days, all providers
llmrace --trend --days 7 groq
llmrace --recommend           # which provider should I use?
llmrace --recommend --json    # structured output for CI
```

**Continuous monitoring with alerts:**

```bash
# watch every 15 min, alert after 2 consecutive degraded rounds,
# page Slack/Discord when providers degrade
llmrace openai groq --watch --every 900 --alert-rounds 2 \
  --alert-webhook https://hooks.slack.com/services/... --record

# desktop notification when the race completes (macOS/Linux/Windows)
llmrace openai groq --notify-desktop
```

## Agents: MCP server

Any MCP-capable agent (Claude Code, Cursor, your own framework) can race providers and gate baselines as native tool calls:

```json
{
  "mcpServers": {
    "llmrace": { "command": "llmrace", "args": ["--mcp"] }
  }
}
```

Four tools: `llmrace_race` (providers, prompt/workload, runs, winner, optional `slo`, `format: "markdown"|"json"` returning standalone JSON + `structuredContent`), `llmrace_gate` (+ baseline path, optional `slo`, `format: "markdown"|"json"` → verdict JSON and regression section, `isError` when the gate or SLO fails), `llmrace_doctor` (which providers are configured — never key values), and `llmrace_list` (the registry). In-flight races honor JSON-RPC `notifications/cancelled` via a cancel-safe stdin reader. Keys come from the environment; `mock` races offline with none.

![llmrace MCP demo](docs/demo-mcp.gif)

*The server the way an agent sees it: `tools/list`, then a real race — GPT-4o-mini vs DeepSeek, with cost — returned as a tool result. Recorded from [`examples/mcp-demo.sh`](examples/mcp-demo.sh); run it with your providers, or with none — it defaults to two offline mock lanes.*

## Using llmrace as a CI quality gate

`regression.status` is `pass`, `fail`, or `inconclusive`. A breached metric
without a usable significance test (including p95 and too-small samples)
is **inconclusive**, not evidence of equivalence. `regression.ok` remains the
process-gate boolean. Add `--fail-on-inconclusive` with
`--require-significance` to reject missing evidence too; JSON, JUnit and SARIF
then reflect that strict decision. Rust callers use
`gate_failed_with_policy(require_significance, true)`; MCP accepts
`fail_on_inconclusive: true`.

Three rounds are a smoke test, not a reliable estimate of tail latency.
Plan repeated observations per prompt before interpreting significance;
the verdict's statistical statement concerns **mean latency**, while the
table leader is ranked by goodput and the optional podium uses its weights.

Record a baseline of the workload once, then fail the pipeline when a prompt's success falls. A race with no `expect` has no task, so that gate does not move.

```bash
# 1. Record the baseline. --json writes the sibling JSON; commit that file.
llmrace openai groq -n 10 --warmup 2 \
  --workload examples/workloads/short-answer.jsonl \
  --json --out baseline/llmrace-report.md

# 2. In CI: the same workload. Exits 1 when a prompt falls or the request changed.
llmrace openai groq -n 10 --warmup 2 \
  --workload examples/workloads/short-answer.jsonl \
  --baseline baseline/llmrace-report.json \
  --max-regression 15 --require-significance \
  --json --junit --out llmrace-report.md
```

Upload `llmrace-report.xml` with any JUnit test reporter (e.g. `dorny/test-reporter`) and the failing prompt appears as a failing test on the pull request.

`llmrace-report.json` then has `regression.ok`, `regression.request_mismatch`, and `regression.failures[]` with `provider`, `metric`, and `prompt_id`. The markdown report has the same verdict under `## Regression`, including a prompt whose latency or time to first token rose. Read the JSON in a pipeline. The terminal table is for a person.

The check compares mean latency, p95 and TTFT (increases) and tokens/s (decreases) against the threshold. When the baseline recorded them, it also fails if the failure rate rises by more than the threshold in percentage points, if goodput or task success falls by more than the threshold, or if cost/run rises by more than the threshold. A baseline that omits those fields skips them. When both the baseline and this race record `request_sha256` and the hashes differ, the gate fails and does not compare metrics. A baseline that omitted the hash still compares. A race with no task has no task-success metric, so a plain latency gate does not move. The report prints an old → new diff table with per-metric Welch p-values, and flags providers that are new or missing from the baseline. With `--require-significance`, a latency or tokens/s breach fails the gate only when the difference is statistically significant (p < 0.05 on per-run data). Failure rate, goodput, cost and task success are ratios of the whole sample, so a threshold breach on those counts without a t-test:

```bash
llmrace openai groq --baseline llmrace-report.json --max-regression 15 --require-significance
```

A ready-to-copy workflow lives in [`docs/example-latency-gate.yml`](docs/example-latency-gate.yml). For declarative thresholds without a baseline file, pass `--slo <SPEC>` (e.g. `max_ttfb_p95_ms=1500,max_total_p95_ms=5000,max_itl_p95_ms=80,min_goodput_tps=40,max_error_rate=0.01,min_task_pass_rate=0.95,max_cost_per_run_usd=0.01,max_cost_per_pass_usd=0.02`) or declare `[profiles.<name>.slo]` in `llmrace.toml` (CLI `--slo` merges field-by-field; breaches emit `slo_breaches` in JSON, `<testsuite name="slo">` in JUnit, and `llmrace/slo-breach` in SARIF). For split-job CI pipelines that record reports in separate stages, gate offline with `llmrace --compare a.json,b.json --gate [--require-significance] [--fail-on-inconclusive] [--json] [--junit] [--sarif] --out compare.json`. In the interactive TUI, press `s` to toggle lane ordering between registration order and leader-first order (healthy completed lanes and highest live tok/s first). As a pre-commit hook in any repo (runs your installed `llmrace`):

```yaml
- repo: https://github.com/dfbustosus/llmrace
  rev: v1.36.0
  hooks:
    - id: llmrace-gate
      args: [openai, groq, --baseline, baseline/llmrace-report.json,
             --max-regression, "15", --require-significance,
             --workload, prompts/workload.jsonl, -n, "5", --warmup, "1"]
``` With `--sweep`, each variant lane compares against that provider's matching variant baseline entry, falling back to a plain (variant-less) entry. A run where **every** provider failed exits non-zero — a green pipeline over a total outage is never silent.

## Real-world results

Measured 2026-11-24 from South America — OpenAI direct plus three frontier models through OpenRouter, racing the [`demo-local`](examples/workloads/demo-local.jsonl) workload (3 short-answer prompts, `contains`/`exact`/`contains` checks), 3 rounds each, warmup excluded, provider-default sampling:

| Provider | Model | TTFT | p95 | Tokens/s | Pass | Cost/run | Podium |
|---|---|---:|---:|---:|---|---:|---|
| openrouter | `anthropic/claude-haiku-4.5` | 719 ms | 784 ms | **1103.0** | 3/3 | $0.000067 | 🥇 72.9 |
| openrouter | `meta-llama/llama-3.3-70b-instruct` | **351 ms** | **465 ms** | 85.4 | 3/3 | $0.000021 | 🥈 22.7 |
| openrouter | `deepseek/deepseek-chat-v3.1` | 443 ms | 628 ms | 82.6 | 3/3 | $0.000010 | 🥉 21.4 |
| openai | `gpt-4o-mini` | 577 ms | 796 ms | 19.7 | 3/3 | $0.000006 | 5.9 |

The finding: every lane passes every prompt, cost per run spans 11×, and Haiku streams over a thousand tokens per second on short answers — and the verdict is **`⚖ Δ +302 ms, statistically significant (p = 0.003)`**. The same four models measured earlier that morning read `NOT significant (p = 0.68)`: the gap is real *this* time, and the tool says which is which instead of guessing. Reproduce:

```bash
llmrace openai=gpt-4o-mini \
  openrouter=anthropic/claude-haiku-4.5 \
  openrouter=deepseek/deepseek-chat-v3.1 \
  openrouter=meta-llama/llama-3.3-70b-instruct \
  --workload examples/workloads/demo-local.jsonl -n 3 --warmup 1 --winner
```

Measured 2026-11-15 from South America — three OpenAI models head-to-head vs local inference (Ollama on Apple M5 Pro / 48 GB), 5 rounds each, warmup excluded:

| Provider | Model | TTFB | p95 | Tokens/s | ITL p95 | Notes |
|---|---|---:|---:|---:|---:|---|
| openai | `gpt-4o-mini` | 625 ms | 1647 ms | **209.9** | 14 ms | fastest all-round |
| openai | `gpt-5-nano` | 1778 ms | 1870 ms | 163.2 | — | 🧠 1275 hidden reasoning tokens |
| openai | `gpt-4.1` | 548 ms | 2416 ms | 122.4 | 29 ms | long generations, spikier ITL |
| ollama | `llama3.2:1b` | 109 ms | 2697 ms | 75.6 | 18 ms | local, ~0 network |

And the statistic llmrace exists to surface: **`⚖ gpt-4o-mini vs gpt-5-nano: Δ −351 ms, significant (p=0.010)`** — the classic model really is faster end-to-end, while gpt-5-nano spends 1.8 s thinking before its first visible token (🧠 1275 of its token budget). Reproduce:

```bash
llmrace openai=gpt-4o-mini openai=gpt-4.1 openai=gpt-5-nano -n 5 --warmup 1 --winner
```

PRs with results from other regions are welcome — record with `--json` and extend this table.

## How it compares

| | llmrace | provider CLIs | load testers (k6/vegeta) | router dashboards |
|---|---|---|---|---|
| Multi-provider streaming race | ✅ 18 + any OpenAI-compatible | one at a time | ✝ hand-written scripts | ❌ passive |
| Statistical significance (Welch p-values) | ✅ built-in | ❌ | ❌ | ❌ |
| Provider recommendation from history | ✅ `--recommend` | ❌ | ❌ | ❌ |
| Value-for-money (tok/s per $/M) | ✅ built-in | ❌ | ❌ | ❌ |
| Benchmark suites (multi-race batteries) | ✅ `--suite` | ❌ | ✝ heavy scripting | ❌ |
| Alert webhooks (Slack/Discord) | ✅ `--alert-webhook` | ❌ | ✝ custom | ❌ |
| Desktop notifications | ✅ `--notify-desktop` | ❌ | ❌ | ❌ |
| TTFB / tokens/s / p95 / t-CI / ITL | ✅ built-in | varies | ✝ you build it | ✅ but only routed traffic |
| Failed rounds kept; rank is goodput (tokens/s × success rate) | ✅ | ❌ | partial | partial |
| Reasoning-model honesty (🧠 split) | ✅ built-in | ❌ | ❌ | ❌ |
| Live terminal race view | ✅ | ❌ | ❌ | ❌ |
| CI regression gate with significance | ✅ `--require-significance` | ❌ | ✝ heavy scripting | ❌ |
| The gate names the prompt that fell, and refuses a different request | ✅ | ❌ | ❌ | ❌ |
| JUnit / SARIF reports: the failing prompt is a failing test and a code-scanning alert | ✅ `--junit` `--sarif` | ❌ | ❌ | ❌ |
| Embeddable Rust API with scoped pricing (gate LLMs in `cargo test`) | ✅ `llmrace::race` | ❌ | ❌ | ❌ |
| Saturation curves (`--ramp`) | ✅ built-in | ❌ | ✝ complex | ❌ |
| Longitudinal trends + model-swap detection | ✅ | ❌ | ❌ | partial |
| Cost per run from billed input, cached input and output tokens | ✅ | ❌ | ❌ | partial |
| Cross-region probe merging | ✅ `--merge` | ❌ | ❌ | ❌ |
| Reproducible sampling (temperature, top-p, seed, system) stamped on the report | ✅ | ❌ | ✝ | ❌ |
| Retries honor `Retry-After`; permanent 4xx fails fast | ✅ | ❌ | partial | ❌ |
| Single static binary, no config file | ✅ | ❌ | ❌ | ❌ |
| 100% safe Rust, fuzzed parsers | ✅ | — | — | — |
| Docker (2.9 MB scratch) + GitHub Action | ✅ | ❌ | partial | ❌ |

✝ possible with effort — llmrace exists so you don't spend that effort.
Missing a capability you need? [Open an issue](https://github.com/dfbustosus/llmrace/issues/new/choose).

## Engineering

- `#![deny(missing_docs)]`, `#![deny(clippy::unwrap_used)]` and `#![forbid(unsafe_code)]` — **100% safe Rust, enforced at compile time**; the binary's runtime paths contain zero `unwrap`/`expect` calls
- Typed errors via `thiserror`; `anyhow` only at the binary edge
- Zero-alignment-allocation SSE parser that survives arbitrary network chunk boundaries (exhaustively tested at every split point)
- The race HTTP client sizes its idle pool to the concurrency, caps the connect timeout at 10s, and keeps TCP and HTTP/2 connections alive so warmup is the round that pays for the handshake
- Criterion benchmarks for the parsing and statistics hot paths
- Panic containment: a failing request becomes an error row, never a crash
- CI on Linux/macOS/Windows: fmt + clippy `-D warnings` + tests + end-to-end mock race

## Stability

**From 1.0.0 the surface is frozen:**

- **CLI**: flags are a contract — deprecations get one minor release of dual support before removal
- **Library**: semver — breaking API changes only in a new major version; new fields arrive only additively in minors
- **MSRV**: Rust 1.88 for default features; the optional `sqlite` feature requires Rust 1.89 through `rusqlite`. Both configurations are enforced in CI; MSRV bumps are minor-release changes announced in the changelog
- **Reports**: `race.json` / `race.csv` field changes are additive-only; `--baseline` and `--compare` keep parsing older reports (written since 0.3)

## Roadmap

- **v1.x** — more providers, richer reasoning-model metrics (usage vs visible token split, reasoning-time breakdown), community results across regions
- **Stability freeze is in effect** — new features land additively

Most provider additions are tagged [`good first issue`](https://github.com/dfbustosus/llmrace/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22) — grab one.

## Contributing

PRs welcome — adding an OpenAI-compatible provider is ~40 lines (see `src/provider/spec.rs`). See [CONTRIBUTING.md](CONTRIBUTING.md) for protocol fixtures and the verification commands.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.
