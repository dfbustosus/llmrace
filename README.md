<div align="center">

# 🏁 llmrace

**The same request, every provider, one verdict.**

*`hyperfine` + a statistical CI quality gate + an interactive local Web Studio (`--ui`) for LLMs — live F1 race track, TTFT, tokens/s, p95, reasoning split, prompt-cache savings, `$/pass`, and Welch's t-test.*

[![CI](https://img.shields.io/github/actions/workflow/status/dfbustosus/llmrace/ci.yml?style=flat-square&logo=githubactions&label=CI)](https://github.com/dfbustosus/llmrace/actions)
[![Crates.io](https://img.shields.io/crates/v/llmrace?style=flat-square&logo=rust&color=3390FF)](https://crates.io/crates/llmrace)
[![Crates.io Downloads](https://img.shields.io/crates/d/llmrace?style=flat-square&logo=rust&color=3390FF&label=crates)](https://crates.io/crates/llmrace)
[![PyPI](https://img.shields.io/pypi/v/llmrace?style=flat-square&logo=pypi&color=3390FF)](https://pypi.org/project/llmrace/)
[![Codecov](https://img.shields.io/codecov/c/github/dfbustosus/llmrace?style=flat-square&logo=codecov&color=3390FF)](https://codecov.io/gh/dfbustosus/llmrace)
[![License](https://img.shields.io/crates/l/llmrace?style=flat-square&color=8B949E)](#license)
[![MSRV](https://img.shields.io/badge/MSRV-1.88-DEA584?style=flat-square&logo=rust)](Cargo.toml)

*Single static binary · 100% safe Rust · Zero telemetry · 26+ cloud & local providers · Built-in MCP server*

**[🌐 Live Interactive Playground (No Install)](https://dfbustosus.github.io/llmrace/studio/)** · **[Documentation](https://dfbustosus.github.io/llmrace/)** · **[Quick Start](#quick-start)** · **[CI Gate](#ci-quality-gate)** · **[Live Benchmarks](docs/guide/benchmarks.md)** · **[MCP Server](#mcp-server-python-api--rust-library)** · **[Roadmap](ROADMAP.md)**

</div>

---

![llmrace Studio live demo](docs/studio-demo.gif)

*`llmrace --ui` — live SSE streaming race, Welch's t-test verdict, interactive `$/pass` decision sliders & Pareto frontier, monthly ROI simulator, 2× Retina share card designer, and offline CI regression diff workbench (zero API keys needed for the 4-model showcase). Works offline with `mock` or locally with `ollama`, `vllm`, `sglang`, `mlx`, `lmstudio`, and `llamacpp`.*

## Install

```bash
# Homebrew (macOS & Linux)
brew install dfbustosus/tap/llmrace

# Python (zero-install with uv, or pip — ships compiled binary + typed Python API)
uvx llmrace mock mock --no-tui -n 3 --warmup 0 --winner
pip install llmrace

# Node.js (zero-install wrapper for prebuilt platform binaries)
npx @dfbustosus/llmrace mock mock --no-tui -n 3 --warmup 0 --winner

# Shell / PowerShell (SHA-256 verified) or Nix
curl -fsSL https://raw.githubusercontent.com/dfbustosus/llmrace/main/install.sh | sh
nix run github:dfbustosus/llmrace -- mock mock --no-tui -n 3 --warmup 0 --winner

# Prebuilt binary via cargo-binstall (or GitHub Releases)
cargo binstall llmrace

# Docker (3 MB FROM-scratch static musl image also available)
docker run --rm -e OPENAI_API_KEY ghcr.io/dfbustosus/llmrace openai -n 5
```

Also available via `cargo install llmrace`, [GitHub Releases](https://github.com/dfbustosus/llmrace/releases) (Linux/macOS/Windows with SHA-256 checksums), and as a one-line GitHub Action (`dfbustosus/llmrace-action@v1`). See [Getting Started & Installation](docs/guide/getting-started.md).

## Interactive local Web Studio (`llmrace --ui`) & Live Playground

Try the **[Interactive Browser Playground (zero install)](https://dfbustosus.github.io/llmrace/studio/)** right now (Cloud Coding, Reasoning Thinking Split, and Local Apple Silicon MLX vs Ollama vs llama.cpp shootouts, plus client-side `race.json` drop-in inspection) — or run `llmrace --ui` to launch the full local Studio on `127.0.0.1` against your own providers with zero accounts, zero external CDNs, and zero telemetry:

![llmrace Studio interactive telemetry workbench](docs/studio-preview.png)

*Live SSE telemetry track with dual-phase TTFT/decode bars & sparklines, Welch's t-test verdict, real-time decision weight sliders, interactive Pareto frontier (`TTFT vs Goodput` & `$/pass vs Accuracy`), 95% CI latency decomposition, monthly migration ROI simulator, side-by-side output & judge diff inspector, offline `baseline.json` vs `candidate.json` Regression Diff workbench, and 1-click **2× Retina PNG** / SVG race card designer.*

## Quick start

```bash
# 1. Launch the interactive local Web Studio (no API keys needed — 1-click demo, live F1 track, sliders, Pareto chart & 2x PNG cards)
llmrace --ui

# 2. Or try the CLI right now with zero API keys — podium + Welch significance verdict
llmrace mock mock --no-tui -n 3 --warmup 0 --winner

# 3. Race cloud and local providers head-to-head (or `--local` to auto-discover running Ollama/MLX/llama.cpp/vLLM servers + stamp host hardware)
llmrace --local --winner --card
llmrace openai anthropic groq gemini ollama=llama3.2:1b --winner

# 4. Run a curated benchmark pack with zero setup, rank by $/pass, stamp hardware/ROI, and export a shareable SVG card + HTML diff explorer
llmrace openai anthropic gemini \
  --preset coding --winner --card --html \
  --tag "us-east-1" --monthly-requests 1m \
  --weights ttfb=20,tps=20,task=30,cost_per_pass=30

# 5. Turn recorded race history directly into a production LiteLLM router config
llmrace --recommend --export litellm --out litellm_config.yaml
```

![llmrace CLI live terminal race](docs/demo.gif)

## Why llmrace

Every provider claims to be the fastest. `llmrace` sends the same streaming request to all of them simultaneously, refuses to let noise or broken rounds cheat, and stays in CI to catch silent regressions:

- **Interactive local Web Studio (`llmrace --ui`):** Embedded React 19 + TypeScript + Tailwind CSS telemetry workbench served straight from the single safe-Rust binary (strictly `127.0.0.1`, strict `'self'` CSP, zero external CDNs, zero telemetry) — live SSE race track with sparklines, real-time decision weight sliders + interactive Pareto frontier + 95% CI latency decomposition, monthly migration ROI simulator, side-by-side output/tool/judge diff inspector, offline `baseline.json` vs `candidate.json` Regression Diff workbench, customizable **2× Retina PNG** & SVG card designer, History & LiteLLM Router export, and drag-and-drop `race.json` analysis.
- **Honest speed & reliability:** Measures TTFT, TPOT, ITL p50/p95/p99, stutters (>250 ms), and **goodput** (`tokens/s × success_rate`) — a lane dropping half its rounds never wins on survivors.
- **Statistical rigor, not vibes:** Student-t 95% CIs, 3σ outlier flags, and **Welch's t-test** between the top two lanes (`p < 0.05`) so you know whether a gap is real or noise.
- **Reasoning & cache honesty:** Separates hidden reasoning tokens (`🧠`) from visible output, prevents post-thinking burst inflation, and benchmarks native prefix caching (`--prompt-cache 5m|1h --warmup-mode probe`) with cold-vs-warm TTFT and net `cache_savings_usd`.
- **Quality + cost in one pass:** Checks `exact`, `contains`, `regex`, `json_schema`, multi-tool selection across all 7 streaming wires, and post-measurement `--judge` grading — surfacing exact **`$/pass`** and an interactive side-by-side **Outputs & Judge Diff** inspector in `race.html` without contaminating latency.
- **CI gates that name the prompt:** `--baseline` and declarative `--slo` fail builds with JUnit (`<testcase>` per prompt), SARIF 2.1.0 (GitHub Code Scanning), and split-job offline `--compare --gate`.
- **Real load testing:** Closed-loop `--ramp 1,2,4,8` and open-loop Poisson `--rps` / `--ramp-rps` arrival scheduling (avoiding coordinated omission) with per-request p99 tails and `achieved_rps`.

## How it compares

| Capability | **llmrace** | Promptfoo / DeepEval | vLLM bench / infermark | Artificial Analysis |
| :--- | :---: | :---: | :---: | :---: |
| Single static binary, zero runtime deps | ✅ | ❌ (Node / Python) | ❌ (Python) | ❌ (hosted web) |
| Live side-by-side TUI race + 26+ built-in providers | ✅ | ❌ | ❌ (1 endpoint) | ❌ (passive) |
| Welch t-test significance & `--require-significance` | ✅ | ❌ | ❌ | ❌ |
| Reasoning token split & prefix-cache cold/warm TTFT | ✅ | ❌ | partial | partial |
| Open-loop Poisson load curves (`--rps`, `--ramp-rps`) | ✅ | ❌ | ✅ | ❌ |
| Prompt pass/fail, multi-tool & LLM-as-judge (`$/pass`) | ✅ | ✅ | ❌ | ❌ |
| Per-prompt CI regression gate + declarative `--slo` + JUnit/SARIF | ✅ | partial | ❌ | ❌ |
| Built-in MCP server (`llmrace --mcp`) & Rust library API | ✅ | ❌ | ❌ | ❌ |

## CI quality gate

Record a baseline once, then gate every PR on per-prompt accuracy, latency, and cost — or enforce declarative thresholds with `--slo`:

```bash
# Gate against a committed baseline (exits 1 on regression, dead lane, or request hash change)
llmrace openai groq -n 10 --warmup 2 \
  --preset coding \
  --baseline baseline/llmrace-report.json \
  --max-regression 15 --require-significance \
  --json --junit --sarif --pr-comment pr-comment.md --out llmrace-report.md

# Or enforce declarative multi-metric SLOs without a baseline file
llmrace openai groq -n 5 \
  --slo max_ttfb_p95_ms=1500,max_error_rate=0.01,min_goodput_tps=40,max_cost_per_pass_usd=0.02 \
  --json --junit --sarif
```

Use as a one-line GitHub Action (`dfbustosus/llmrace-action@v1`) with sticky PR comments, copy [`docs/example-latency-gate.yml`](docs/example-latency-gate.yml), or run as a `pre-commit` hook (`rev: v1.53.0`). See [CI Quality Gates, SLOs & Distributed Probes](docs/guide/ci-gates.md).

```yaml
- uses: dfbustosus/llmrace-action@v1
  with:
    providers: "openai groq"
    args: "--preset coding --baseline baseline/llmrace-report.json --max-regression 15 --require-significance"
    post-comment: "true"
```

<details>
<summary>Preview: sticky PR comment posted automatically on every pull request</summary>

> ### ✅ llmrace CI Gate — Passed
>
> | Rank | Lane | Goodput | TTFT | p95 | Pass | $/pass |
> |---:|---|---:|---:|---:|---:|---:|
> | 🥇 | `groq` (`llama-3.3-70b-versatile`) | **284.2 tok/s** | 142 ms | 318 ms | 5/5 | $0.00004 |
> | 🥈 | `openai` (`gpt-4o-mini`) | 94.8 tok/s | 310 ms | 612 ms | 5/5 | $0.00002 |
>
> ⚖ **Welch t-test:** `groq` vs `openai` — Δ −294 ms, statistically significant (`p = 0.002`)

</details>

## Real-world results

Measured 2026-11-24 — OpenAI direct plus three frontier models through OpenRouter on [`demo-local.jsonl`](examples/workloads/demo-local.jsonl) (3 rounds, warmup excluded). Exported directly via `llmrace --card`:

![llmrace shareable SVG race card](docs/sample-card.svg)

| Provider | Model | TTFT | p95 | Tokens/s | Pass | Cost/run | Podium |
|---|---|---:|---:|---:|---|---:|---|
| openrouter | `anthropic/claude-haiku-4.5` | 719 ms | 784 ms | **1103.0** | 3/3 | $0.000067 | 🥇 72.9 |
| openrouter | `meta-llama/llama-3.3-70b-instruct` | **351 ms** | **465 ms** | 85.4 | 3/3 | $0.000021 | 🥈 22.7 |
| openrouter | `deepseek/deepseek-chat-v3.1` | 443 ms | 628 ms | 82.6 | 3/3 | $0.000010 | 🥉 21.4 |
| openai | `gpt-4o-mini` | 577 ms | 796 ms | 19.7 | 3/3 | $0.000006 | 5.9 |

Verdict: **`⚖ Δ +302 ms, statistically significant (p = 0.003)`** — cost spans 11× while every lane passes 3/3. Reproduce:

```bash
llmrace openai=gpt-4o-mini \
  openrouter=anthropic/claude-haiku-4.5 \
  openrouter=deepseek/deepseek-chat-v3.1 \
  openrouter=meta-llama/llama-3.3-70b-instruct \
  --workload examples/workloads/demo-local.jsonl -n 3 --warmup 1 --winner
```

## MCP server, Python API & Rust library

Wire `llmrace` into **Claude Code**, **Cursor**, **Windsurf**, or **VS Code** (`server.json` MCP Registry manifest included; 4 cancel-safe tools with `format: "json"` + `structuredContent`):

```bash
# Claude Code one-liner
claude mcp add llmrace -- llmrace --mcp
```

```json
{
  "mcpServers": {
    "llmrace": { "command": "llmrace", "args": ["--mcp"] }
  }
}
```

Or run gates natively from **Python / pytest** (`pip install llmrace`) or **Rust** (`cargo test`, [`examples/cargo_test_gate.rs`](examples/cargo_test_gate.rs)):

```python
import llmrace
res = llmrace.gate(["openai", "groq"], preset="coding", slo={"max_ttfb_p95_ms": 1500})
llmrace.assert_gate_passes(res)
```

```rust
use llmrace::provider::ProviderSpec;
use llmrace::race::{GatePolicy, Race};

let outcome = Race::new([ProviderSpec::mock(), ProviderSpec::mock()])
    .runs(4).warmup(0).reproducible().run().await?;
let baseline = llmrace::regression::BaselineReport::from_json_str(&outcome.json())?;
assert!(!outcome.gate(&baseline, GatePolicy::ci_default()).gate_failed(true));
```

## Documentation

| Guide | What's inside |
|---|---|
| [Getting Started & Installation](docs/guide/getting-started.md) | All install channels, profiles (`llmrace.toml`), saturation & `--rps` load curves, `--doctor` |
| [Providers, Gateways & Pricing](docs/guide/providers.md) | All 26+ built-in providers (incl. `sglang`, `mlx`, `vllm`), Azure/custom gateways, pricing overrides |
| [Workloads, Evals, Judge & Caching](docs/guide/workloads-and-evals.md) | JSONL workloads, JSON Schema, multi-tool selection, `--judge`, `$/pass`, `--reasoning-effort`, `--prompt-cache` |
| [CI Gates, SLOs & Distributed Probes](docs/guide/ci-gates.md) | `--baseline`, `--slo`, `--compare --gate`, JUnit/SARIF, pre-commit, cross-region `--merge` |
| [Monitoring, Trends & Prometheus](docs/guide/monitoring.md) | `--record`, `--trend`, `--recommend --export litellm`, `--dashboard`, `--watch` webhooks, OpenMetrics export |
| [Open LLM Benchmark Index](docs/guide/benchmarks.md) | Reproducible frontier & local model latency, goodput, `$/pass`, and Welch p-value reference runs |
| [Methodology, Statistics & Reports](docs/guide/methodology.md) | Exact formulas, Welch t-test, open-loop scheduling, `request_sha256`, `docs/schema.json` |
| [MCP Server & Rust Library API](docs/guide/mcp-and-rust-api.md) | MCP stdio tools, cancel-safety, `Race` builder, live progress handles, `PriceBook` |

## Engineering & Stability

- **100% safe Rust:** `#![forbid(unsafe_code)]`, `#![deny(clippy::unwrap_used)]`, `#![deny(missing_docs)]`, 9 fuzz targets (`fuzz/`), Criterion hot-path benchmarks (`benches/`), and bounded untrusted-input parsers (1 MiB SSE/NDJSON/regex caps).
- **Stability (frozen since 1.0.0):**
  - **CLI:** flags are a contract — deprecations receive at least one minor release of dual support before removal.
  - **Library:** strict Semver enforced by `cargo-semver-checks` — breaking API changes require a major version; new struct fields and enum variants arrive additively in minors.
  - **MSRV:** Rust **1.88** for default features; optional `--features sqlite` requires Rust **1.89** (`rusqlite`). Both are verified in CI.
  - **Reports:** `race.json` / `race.csv` changes are additive-only; `--baseline` and `--compare` remain backward-compatible with older reports.

## Roadmap & Contributing

See [ROADMAP.md](ROADMAP.md) for the active milestones (docs site, interactive Web Studio & live browser playground, shareable SVG/PNG race cards & Pareto charts, scoped npm wrapper, typed Python API, sticky PR comments, built-in `--preset` benchmark packs, long-context prefill sweeps, and daily live benchmark index).

PRs are welcome — adding an OpenAI-compatible provider takes ~40 lines in [`src/provider/spec.rs`](src/provider/spec.rs). Check [`good first issue`](https://github.com/dfbustosus/llmrace/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22) and [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.
