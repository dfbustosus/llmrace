# Workloads, Tool Evals, Judge & Caching

## Built-in Benchmark Presets (`--preset`)

Start benchmarking accuracy, tool selection, JSON Schema compliance, or prefix caching immediately without authoring a JSONL file:

```bash
# List all curated presets (or --json for automation)
llmrace --list-presets

# Run a built-in pack head-to-head and save a shareable SVG card
llmrace openai anthropic gemini --preset coding --winner --card

# Measure cold-vs-warm prefix caching on the built-in operations manual
llmrace openai anthropic --preset rag-cache --prompt-cache 5m --warmup-mode probe -n 4
```

| Preset | Prompts | Focus |
|--------|--------:|-------|
| `coding` | 4 | SQL CTE, HTTP status codes, Big-O, Rust syntax (`exact`/`contains`/`regex`) |
| `reasoning` | 4 | Multi-step math & logic puzzles exposing thinking-time vs visible speed |
| `tool-use` | 4 | Multi-tool selection (`tools` + `expect_tool`) & argument schema validation |
| `json-strict` | 4 | Strict structured JSON extraction graded against JSON Schemas |
| `rag-cache` | 4 | Shared reference manual system prefix for `--prompt-cache` cold/warm TTFT |

Every preset embeds its version in prompt IDs (e.g. `coding-v1-sql-cte`), so `request_sha256` and `--baseline` CI gates work identically to custom JSONL workloads. Presets can also be set in `llmrace.toml` (`preset = "coding"`), `--suite` entries, Rust (`Race::preset("coding")?`), and MCP (`"preset": "coding"`).

---

## Importing Existing Eval Suites (`--import-workload`)

Convert existing **Promptfoo** (`promptfooconfig.yaml` / `.json`), **OpenAI Evals** (JSONL), **HuggingFace Datasets** (JSONL), or **CSV** spreadsheets directly into validated `llmrace` workloads:

```bash
# Auto-detect format (Promptfoo, OpenAI Evals, HuggingFace, or CSV) and write workload.jsonl
llmrace --import-workload promptfooconfig.yaml --out workload.jsonl
llmrace --import-workload evals.csv --out workload.jsonl

# Or specify format explicitly (`auto`, `promptfoo`, `openai-evals`, `huggingface`, `csv`)
llmrace --import-workload eval.jsonl --import-format openai-evals --out workload.jsonl

# Race the imported workload immediately
llmrace openai anthropic --workload workload.jsonl --winner --card
```

Recognized CSV header columns (case-insensitive): `prompt` / `question` / `instruction` / `input` (required), plus optional `id` / `name`, `expect` / `expected` / `answer` / `ideal` / `output` / `target`, `match` / `match_mode` (`exact`, `contains`, `icontains`, `regex`, `json_schema`), `system`, and `rubric`.

---

## Long-Context Prefill & Prefix-Cache Scaling (`--context-tokens`)

Measure how TTFT, prefill latency, and prefix-cache savings scale across context lengths using deterministic synthetic prompts:

```bash
# Sweep 1k, 4k, and 16k token prompts with cold-vs-warm prefix caching
llmrace openai anthropic \
  --context-tokens 1k,4k,16k \
  --prompt-cache 5m --warmup-mode probe -n 4 --html --card
```

Each context size runs as a named variant (`ctx-1k`, `ctx-4k`, `ctx-16k`) across every report format (Markdown, JSON, HTML Pareto charts, SVG card, PR comment, Prometheus, and `--baseline` gates).

---

## JSONL Workloads (`--workload`)

A `--workload` JSONL file shares the exact same prompt sequence across every lane, in order (wrapping if `-n` exceeds line count), and adds a per-prompt breakdown table to reports:

```bash
llmrace openai groq --workload examples/workloads/short-answer.jsonl --winner
llmrace openai groq --workload examples/workloads/short-answer.jsonl --ramp 1,2,4
```

Each JSONL line supports:

| Field | Description |
|-------|-------------|
| `id` | Stable prompt identifier reported in per-prompt tables and CI `regression.failures[].prompt_id` |
| `prompt` or `messages` | Single user prompt string, or multi-turn conversation ending on a user turn |
| `system` | Optional per-prompt system prompt override |
| `expect` | Expected answer (trimmed text, JSON object, number, regex pattern, or JSON Schema) |
| `match` | `exact` (default), `contains` (case-sensitive substring), `regex` (1 MiB DFA cap), or `json_schema`. Unicode spaces such as U+202F count as plain spaces, except in `json_schema` |
| `tool` | Single function tool schema whose streamed arguments are validated |
| `tools` + `expect_tool` | Multi-tool array (up to 64 schemas, mutually exclusive with `tool`) grading both tool selection (`tool_selection_rate`) and argument schema compliance |
| `images` | Optional array of up to 8 multimodal images (relative PNG/JPEG/WebP/GIF paths inside the workload directory or inline `data:image/<png\|jpeg\|webp\|gif>;base64,...` URIs; max 5 MiB each, 20 MiB per prompt, 64 MiB unique per workload) |
| `rubric` | Per-prompt grading criterion when `--judge` is configured (overrides CLI `--rubric`) |

---

## Multimodal Vision Benchmarking (`--image` & Vision Workloads)

Benchmark vision prefill TTFT, throughput, cost, and accuracy head-to-head across every multimodal wire using one image format:

```bash
# Single-prompt vision race (repeatable --image: local file path or inline data: URI)
llmrace openai anthropic gemini ollama-native=llava \
  --image ui-screenshot.png \
  -p "List every broken layout alignment in this screenshot." \
  --warmup-mode probe --winner --card

# Multi-image comparison (up to 8 images / 20 MiB per prompt)
llmrace openai anthropic \
  --image before.png --image after.png \
  -p "Summarize the visual diff between image 1 and image 2."

# Multi-prompt vision workload (runs offline on mock or live on vision models)
llmrace mock --workload examples/workloads/vision-ui-qa.jsonl --no-tui
llmrace openai anthropic gemini ollama=llava \
  --workload examples/workloads/vision-ui-qa.jsonl --winner --card
```

- **Cross-wire encoding:** Automatically formats each image natively per wire — OpenAI Chat & Cohere `image_url`, OpenAI Responses `input_image` (string `image_url`), Anthropic `source.type = "base64"`, Gemini & Vertex `inlineData`, Amazon Bedrock Converse `image.source.bytes`, and native Ollama `messages[].images` (raw base64).
- **Strict verification & zero-leakage reports:** Every attachment is magic-byte verified (PNG, JPEG, WebP, GIF with positive pixel dimensions; SVGs, remote URLs, UNC shares, and path escapes outside a workload directory are rejected). `request_sha256` hashes `(media_type, raw_bytes_sha256)` so a local file and its equivalent `data:` URI share the exact same CI baseline identity while zero raw base64 bytes ever appear in Markdown, JSON, HTML, SVG, JUnit, SARIF, or history artifacts.
- **Warmup isolation:** `--warmup-mode probe` strips `images` on warmup rounds so connection probes never upload multi-megabyte images or prime vision KV caches.
- **Rust, Python & MCP:** Available in Rust (`ImageAttachment::from_cli_arg` / `from_data_uri` / `from_bytes`, `Race::image` / `Race::images`, `WorkloadPrompt::with_image`), Python (`llmrace.race(..., images=["chart.png"])`), and MCP (`"images": ["data:image/png;base64,..."]` on `llmrace_race` and `llmrace_gate`; MCP strictly accepts inline `data:` URIs only).

---

## Structured Outputs (`--json-output`, `--response-schema`)

Force structured output across wires and grade compliance with `match: "json_schema"`:

```bash
# Force JSON mode across wires (OpenAI Chat/Responses, Cohere, Gemini, native Ollama)
llmrace openai openai-responses gemini --json-output

# Force an explicit JSON Schema and grade output compliance
llmrace openai groq --response-schema answer.schema.json \
  --workload examples/workloads/short-answer.jsonl
```

---

## Tool Calling (`--tools` & Multi-Tool Selection)

```bash
# Built-in tool-calling tasks (weather, math, lookup)
llmrace openai groq --tools math
```

Streamed tool names and tool-call argument chunks are decoded across all 7 real streaming wires (`OpenAiCompat`, `OpenAiResponses`, `Anthropic`, `Gemini`/`Vertex`, `Cohere`, `Bedrock`, `Ollama`), including zero-argument tool calls (`{}`) and ITL tracking on tool-call-only streams.

---

## Post-Measurement LLM-as-Judge & `$/pass`

Grade open-ended answers strictly **after** all candidate lanes finish, so judge latency never contaminates candidate TTFT, total latency, ITL, `achieved_rps`, or `cost_per_run_usd`:

```bash
# Judge answers against a rubric
llmrace openai anthropic gemini --judge openai=gpt-6-luna \
  --rubric "Answer accurately in under 3 sentences with no unsupported claims." --winner

# Rank by cost-per-correct-answer ($/pass) + quality + speed
llmrace openai anthropic gemini --judge openai=gpt-6-luna \
  --rubric "Must return a valid SQL query using a CTE." \
  --winner --weights ttfb=20,tps=20,task=30,cost_per_pass=30
```

- Judge prompts isolate candidate outputs inside unpredictable per-call nonce delimiters and validate `0.0..=1.0` JSON verdicts fail-closed (`judge_errors` marks `task_ok = false` so CI gates never turn false-green).
- `$/pass` (`cost_per_pass_usd`) computes `total_successful_cost / passed_requests` and can be weighted directly via `--weights cost_per_pass=...`.

---

## Reasoning Effort & Thinking Budgets

Control reasoning depth natively across wires without rewriting requests:

```bash
llmrace openai anthropic gemini ollama-native \
  --reasoning-effort low --thinking-budget 2048 --max-tokens 4096

# Explicitly disable thinking where supported (distinct from leaving unset in request_sha256)
llmrace openai anthropic gemini --reasoning-effort off
```

Wire mapping:
- **OpenAI Chat / Responses:** `reasoning_effort` / `reasoning.effort` (`off` → `"none"`)
- **Anthropic & Bedrock Claude:** `thinking` + `output_config.effort` (requires `--max-tokens` > `--thinking-budget`)
- **Gemini & Vertex:** `generationConfig.thinkingConfig`
- **Native Ollama (`ollama-native`):** `think`

---

## Prompt Prefix Caching (`--prompt-cache`)

Measure real cold-vs-warm TTFT and net per-round cache savings across wires:

```bash
# 5m or 1h prefix cache TTL (alias: --cache-prefix); pair with --warmup-mode probe
llmrace openai anthropic --system "You are a concise analyst." \
  --prompt-cache 5m --warmup-mode probe -n 5

llmrace anthropic bedrock --system "You are a concise analyst." \
  --cache-prefix 1h --warmup-mode probe -n 5
```

- Attaches Anthropic `cache_control` (+ `extended-cache-ttl-2025-04-11` beta header for `1h`), Bedrock Converse `cachePoint`, and OpenAI deterministic `prompt_cache_key` routing hashes.
- `--warmup-mode probe` sends a minimal `ping` without cache breakpoints so warmup establishes TLS without secretly priming your workload's KV cache.
- Reports surface token-weighted `cache_hit_rate`, median `cold_ttfb_ms` vs `warm_ttfb_ms`, and signed `cache_savings_usd`.

---

## Suites (`--suite`)

Run multiple independent races in one combined report:

```bash
llmrace --suite examples/llmrace.suite.toml
```
