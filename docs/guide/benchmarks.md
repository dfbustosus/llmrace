# Open LLM Benchmark Index

Reproducible, statistically verified head-to-head races across frontier cloud models and local inference engines — every table includes **TTFT**, **p95**, **goodput**, **pass rate**, **`$/pass`**, and **Welch's t-test** significance.

> **Interactive view:** Filter, sort, copy CLI reproduction commands, or open any run directly inside Studio on the **[Live Open LLM Leaderboard](https://dfbustosus.github.io/llmrace/leaderboard/)**.

---

## Frontier Models — Short-Answer & Exact-Match Suite

Measured on [`examples/workloads/demo-local.jsonl`](https://github.com/dfbustosus/llmrace/blob/main/examples/workloads/demo-local.jsonl) (3 measured rounds per lane, 1 warmup excluded, `max_tokens = 128`):

![llmrace shareable SVG benchmark card](sample-card.svg)

| Provider | Model | TTFT | p95 | Goodput (tok/s) | Pass | Cost/run | Podium |
|---|---|---:|---:|---:|---|---:|---:|
| openrouter | `anthropic/claude-haiku-4.5` | 719 ms | 784 ms | **1103.0** | 3/3 | $0.000067 | 🥇 72.9 |
| openrouter | `meta-llama/llama-3.3-70b-instruct` | **351 ms** | **465 ms** | 85.4 | 3/3 | $0.000021 | 🥈 22.7 |
| openrouter | `deepseek/deepseek-chat-v3.1` | 443 ms | 628 ms | 82.6 | 3/3 | $0.000010 | 🥉 21.4 |
| openai | `gpt-4o-mini` | 577 ms | 796 ms | 19.7 | 3/3 | **$0.000006** | 5.9 |

**Verdict:** `⚖ Δ +302 ms, statistically significant (p = 0.003)` — cost spans 11× while every lane passes 3/3.

### Reproduce Locally

```bash
llmrace openai=gpt-4o-mini \
  openrouter=anthropic/claude-haiku-4.5 \
  openrouter=deepseek/deepseek-chat-v3.1 \
  openrouter=meta-llama/llama-3.3-70b-instruct \
  --workload examples/workloads/demo-local.jsonl \
  -n 3 --warmup 1 --winner --card --html
```

---

## Run Standard Built-in Benchmark Packs (`--preset`)

Compare your own providers or local engines (`ollama`, `mlx`, `vllm`, `sglang`, `lmstudio`, `llamacpp`) on deterministic, versioned workloads with identical `request_sha256` hashes:

```bash
# Inspect all 5 built-in packs
llmrace --list-presets

# 1. Coding accuracy + $/pass + shareable SVG card + HTML output diff explorer
llmrace openai anthropic gemini groq \
  --preset coding -n 5 --warmup 1 --winner --card --html \
  --weights ttfb=20,tps=20,task=30,cost_per_pass=30

# 2. Multi-tool selection across all 7 streaming wires
llmrace openai anthropic gemini --preset tool-use -n 5 --winner --html

# 3. Reasoning & strict JSON schema compliance
llmrace openai anthropic deepseek --preset reasoning -n 5 --winner --card
llmrace openai groq gemini --preset json-strict -n 5 --winner --card

# 4. Long-context prefill & KV prefix-cache scaling (1k -> 4k -> 16k tokens)
llmrace anthropic openai gemini \
  --context-tokens 1k,4k,16k --prompt-cache 5m --warmup-mode probe \
  -n 3 --html --card
```

---

## Automated Weekly Benchmark & Pricing Audit Workflows

This repository includes:
- [`.github/workflows/benchmark-index.yml`](https://github.com/dfbustosus/llmrace/blob/main/.github/workflows/benchmark-index.yml), which runs on a weekly schedule (and via `workflow_dispatch`) against whichever provider API keys are configured in GitHub Actions secrets, emitting `benchmark.svg`, `benchmark.html`, `benchmark.json`, and `benchmark.md` directly to downloadable artifacts.
- [`.github/workflows/pricing-audit.yml`](https://github.com/dfbustosus/llmrace/blob/main/.github/workflows/pricing-audit.yml) (`scripts/audit_pricing.py`), which audits built-in rates in `src/cost.rs` against OpenRouter's public catalog every Monday and opens or updates a tracking GitHub Issue whenever rate drift or `PRICING_AS_OF` staleness is detected.

### Custom Team & Self-Hosted Pricing (`--price-file` / `[pricing]`)

For negotiated enterprise tiers, self-hosted GPU clusters (`vllm`, `sglang`, `mlx`), or newly launched models not yet in `src/cost.rs`, override token rates cleanly without mutating global state (`built-in` < `llmrace.toml [pricing]` < `--price-file` < `--price`):

```toml
# prices.toml (or [pricing] inside llmrace.toml; JSON also supported)
[pricing]
"openai/gpt-5" = { input = 1.00, output = 8.00, cache_read = 0.10 }
"vllm/qwen3-32b" = "0.12:0.35"
```

```bash
llmrace openai vllm --price-file prices.toml --preset coding --winner --monthly-requests 1m
```

## Share Your Own Benchmark Card

Ran an interesting comparison — e.g. Apple Silicon MLX vs Ollama, vLLM vs SGLang on H100, or a brand-new frontier model launch? Generate a dark-theme SVG card with `--card` and share it in [GitHub Discussions](https://github.com/dfbustosus/llmrace/discussions)!
