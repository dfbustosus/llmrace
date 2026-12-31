<div align="center">

<a href="https://dfbustosus.github.io/llmrace/">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.svg" />
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/banner-light.svg" />
    <img alt="llmrace — The same request. Every provider. One statistical verdict." src="docs/assets/banner-dark.svg" width="100%" />
  </picture>
</a>

<br />

[![CI](https://img.shields.io/github/actions/workflow/status/dfbustosus/llmrace/ci.yml?style=flat-square&logo=githubactions&label=CI)](https://github.com/dfbustosus/llmrace/actions)
[![Crates.io](https://img.shields.io/crates/v/llmrace?style=flat-square&logo=rust&color=0ea5e9)](https://crates.io/crates/llmrace)
[![Crates.io Downloads](https://img.shields.io/crates/d/llmrace?style=flat-square&logo=rust&color=0ea5e9&label=crates)](https://crates.io/crates/llmrace)
[![PyPI](https://img.shields.io/pypi/v/llmrace?style=flat-square&logo=pypi&color=10b981)](https://pypi.org/project/llmrace/)
[![Codecov](https://img.shields.io/codecov/c/github/dfbustosus/llmrace?style=flat-square&logo=codecov&color=10b981)](https://codecov.io/gh/dfbustosus/llmrace)
[![MSRV](https://img.shields.io/badge/MSRV-1.88-f59e0b?style=flat-square&logo=rust)](Cargo.toml)
[![License](https://img.shields.io/crates/l/llmrace?style=flat-square&color=64748b)](#license)

[![Install MCP in Cursor](https://img.shields.io/badge/Cursor-Install_MCP-111827?style=flat-square&logo=cursor&logoColor=white)](https://cursor.com/install-mcp?name=llmrace&config=eyJjb21tYW5kIjoidXZ4IiwiYXJncyI6WyJsbG1yYWNlIiwiLS1tY3AiXX0%3D)
[![Install MCP in VS Code](https://img.shields.io/badge/VS_Code-Install_MCP-0098FF?style=flat-square&logo=visualstudiocode&logoColor=white)](https://vscode.dev/redirect/mcp/install?name=llmrace&config=%7B%22type%22%3A%22stdio%22%2C%22command%22%3A%22uvx%22%2C%22args%22%3A%5B%22llmrace%22%2C%22--mcp%22%5D%7D)
[![Official MCP Registry](https://img.shields.io/badge/MCP_Registry-io.github.dfbustosus%2Fllmrace-0ea5e9?style=flat-square)](https://registry.modelcontextprotocol.io/v0/servers?search=llmrace)
[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-dfbustosus-llmrace-93919a65/badge.svg)](https://www.tensorblock.co/mcp/servers/github-dfbustosus-llmrace-93919a65)

<p>
  <a href="https://dfbustosus.github.io/llmrace/studio/"><strong>Live Playground (No Install)</strong></a> ·
  <a href="https://dfbustosus.github.io/llmrace/leaderboard/"><strong>Open Leaderboard</strong></a> ·
  <a href="https://dfbustosus.github.io/llmrace/docs/"><strong>Documentation</strong></a> ·
  <a href="#quick-start"><strong>Quick Start</strong></a> ·
  <a href="#ci-quality-gate"><strong>CI Gate</strong></a> ·
  <a href="#mcp-python--rust-api"><strong>MCP &amp; APIs</strong></a>
</p>

</div>

**`llmrace`** is `hyperfine` + an interactive local Web Studio (`--ui`) + a statistical CI quality gate for LLMs — built in a single static, 100% safe-Rust binary with zero telemetry.

Send the exact same streaming request to **26+ cloud and local providers** simultaneously. Measure TTFT, p95, goodput, hidden reasoning tokens, KV prefix-cache savings, and `$/pass`, then gate every pull request with **Welch's t-test**.

<p align="center">
  <a href="https://dfbustosus.github.io/llmrace/leaderboard/">
    <img src="docs/demo.gif" alt="llmrace racing Claude Haiku 5.5, Grok 4.20, DeepSeek V4.1 Flash and MiniMax M3.1 Flash live in the terminal, then printing the Welch verdict and podium" width="100%" />
  </a>
</p>

<sub>A real race through OpenRouter, recorded with [`docs/demo.tape`](docs/demo.tape). See the [measured leaderboard](https://dfbustosus.github.io/llmrace/leaderboard/) or try the [browser Studio](https://dfbustosus.github.io/llmrace/studio/).</sub>

### Try it in 10 seconds: no API key, no network

```bash
uvx llmrace --demo
```

```text
#    Model             p95     TTFT    Pass   Tok/s
1    demo-fast       221ms    121ms    6/12   122.9
2    demo-balanced   252ms    141ms   12/12   110.6
3    demo-slow       520ms    322ms   12/12    61.5

  🥇 demo-balanced     score 91.2
  🥈 demo-fast         score 77.8
  🥉 demo-slow         score 51.9
```

The lanes are simulated, but the timing, grading, and scoring code is the same one that races real models. `demo-fast` wins on raw speed and breaks the requested JSON Schema on half the prompts. A speed-only benchmark would have picked it.

### Live Studio terminal race, on real local models

<p align="center">
  <img src="docs/demo-tui.gif" alt="llmrace Studio terminal UI racing llama3.2:3b and qwen2.5:3b on Ollama with Welch verdict, SLO breach badge, interactive Podium weights, Pareto scatter toggle, and repeat spread" width="100%" />
</p>

<sub>A real run on an Apple M5 Pro with Ollama (`llama3.2:3b` vs `qwen2.5:3b`, built-in `coding` preset + `--slo min_task_pass_rate=0.9`). When the race finishes, the Studio TUI renders the Welch t-test verdict, flags `llama3.2:3b`'s SLO breach (`2/6` pass vs `qwen2.5:3b`'s `6/6`), cycles Podium weights (`w`) alongside the `TTFT vs Goodput` Pareto scatter (priced lanes also unlock `p` for `$/pass vs Accuracy`), then runs `--repeat 3` to confirm run-to-run spread. Recorded with [`docs/demo-tui.tape`](docs/demo-tui.tape).</sub>

## Install

```bash
# Homebrew (macOS & Linux)
brew install dfbustosus/tap/llmrace

# Python (zero-install via uvx, or pip for CLI + typed Python SDK)
uvx llmrace --ui
pip install llmrace

# Prebuilt static binary via cargo-binstall, mise, or Windows Scoop
cargo binstall llmrace
mise use -g ubi:dfbustosus/llmrace
scoop install https://raw.githubusercontent.com/dfbustosus/llmrace/main/packaging/scoop/llmrace.json

# Shell / Nix (SHA-256 verified)
curl -fsSL https://raw.githubusercontent.com/dfbustosus/llmrace/main/install.sh | sh
nix run github:dfbustosus/llmrace -- --demo

# Multi-arch Docker (3 MB FROM-scratch image also available)
docker run --rm -e OPENAI_API_KEY ghcr.io/dfbustosus/llmrace openai -n 5 --card
```

Prebuilt Linux, macOS, and Windows archives with SHA-256 checksums are on [GitHub Releases](https://github.com/dfbustosus/llmrace/releases), and CI workflows run via `dfbustosus/llmrace-action@v1`.

## Quick start

```bash
# 1. Launch the embedded Local Web Studio (strictly 127.0.0.1, zero external CDNs)
llmrace --ui

# 2. Auto-discover running local servers (Ollama, MLX, llama.cpp, vLLM, SGLang, LM Studio)
#    and stamp host hardware onto a shareable shootout card
llmrace --local --winner --card

# 3. Race cloud models on a built-in benchmark pack, rank by $/pass, project monthly ROI
llmrace openai anthropic gemini groq \
  --preset coding --max-tokens 1024 --winner --card --html \
  --tag "us-east-1" --monthly-requests 1m \
  --weights ttfb=20,tps=20,task=30,cost_per_pass=30

# 4. Migrate existing eval suites in one command (Promptfoo YAML, OpenAI Evals, HuggingFace, or CSV)
llmrace --import-workload promptfooconfig.yaml --out workload.jsonl

# 5. Export recorded benchmark history straight into a LiteLLM router config
llmrace --recommend --export litellm --out litellm_config.yaml

# 6. Is that speed gap real? Repeat the whole race and see the run-to-run spread
llmrace ollama=llama3.2:3b ollama=qwen2.5:3b --preset coding -n 5 --repeat 5
```

> **Why `--repeat`?** One run can be an outlier. In a real [local benchmark](https://dev.to/dfbustosus/my-5-run-llm-benchmark-picked-the-wrong-model-ollama-on-an-m5-pro-1ha2), a single run showed one model almost 2x faster; twelve repeats showed about 10%, and the real difference was that one model failed half the correctness checks. `--repeat N` (2 to 20) prints each lane's median and min-max range, task pass totals, and how often each lane was fastest. It is descriptive, not a significance test, and it multiplies API spend by N.

## Why llmrace

- **Embedded Web Studio (`--ui`) + Zero-Install Playground:** Live SSE timing tower, real-time weight sliders, Pareto frontier (`TTFT vs Goodput` & `$/pass vs Accuracy`), 95% CI latency decomposition, migration ROI simulator, offline Regression Diff, 2× Retina PNG cards, and zero-backend `#share=v1.` permalinks.
- **Zero survivor bias:** Ranks by **goodput** (`tok/s × success_rate`) — a provider dropping half its rounds never beats a reliable lane.
- **Statistical verdicts, not vibes:** Student-t 95% CIs, 3σ outlier detection, and **Welch's t-test** between the top two lanes (`p < 0.05`).
- **Reasoning & KV-cache honesty:** Splits hidden reasoning tokens from visible decode and measures cold-vs-warm prefix caching (`--prompt-cache 5m|1h --warmup-mode probe`) with net `cache_savings_usd`.
- **Quality, vision + cost in one pass:** Grades `exact`, `contains`, `regex`, `json_schema`, native multimodal vision (`--image` + JSONL `images`), multi-tool selection across all 7 native streaming wires, and post-measurement `--judge` rubrics to compute true **`$/pass`** and quality-honest `--monthly-requests` ROI.
- **Noise-aware (`--repeat N`):** Repeats the full race and reports median and min-max spread per lane, so a lucky first run does not pick your model.
- **Real load curves:** Closed-loop `--ramp 1,2,4,8` and open-loop Poisson `--rps` / `--ramp-rps` scheduling avoiding coordinated omission.

## How it compares

Checked against each project's public docs in December 2026. "Not documented" means we did not find it there. [Open an issue](https://github.com/dfbustosus/llmrace/issues) if a row is wrong or out of date.

| | **llmrace** | Promptfoo | vLLM `bench serve` |
| :--- | :--- | :--- | :--- |
| Main job | Compare speed, cost, and correctness across providers | Evaluate prompts and model outputs | Load-test an inference server |
| Runtime | One static binary | Node.js | Python (vLLM) |
| Finds running local servers | Yes (`--local`) | Not documented | No, you give it a host and port |
| Significance test between lanes | Welch's t-test | Not documented | Not documented |
| Open-loop Poisson load | Yes (`--rps`) | Not documented | Yes |
| Output grading | Yes | Yes, with a wider set of assertions | No |
| Web UI | Yes (`--ui`) | Yes | HTML timeline plot |
| CI | Baselines, SLOs, GitHub Action, JUnit, SARIF | Assertions, GitHub Action, JUnit | Not documented |
| MCP server | Yes | Yes | Not documented |

**When to use something else:** Promptfoo if you mostly care about output quality and red teaming. DeepEval if you want LLM metrics inside pytest. vLLM's own benchmark if you are tuning one vLLM server. [Artificial Analysis](https://artificialanalysis.ai/) if you want published numbers without running anything.

## Shareable benchmark cards (`--card`)

Generated straight from a real measured run (`openai` direct vs `openrouter` on [`demo-local.jsonl`](examples/workloads/demo-local.jsonl)) via `llmrace --card`:

![llmrace shareable SVG race card](docs/sample-card.svg)

See the [Open LLM Benchmark Leaderboard](https://dfbustosus.github.io/llmrace/leaderboard/) to filter, inspect in Studio, or [fork & submit a pull request](CONTRIBUTING.md#submitting-a-hardware-or-cloud-benchmark-fork--pr) with your own local GPU / Apple Silicon shootout for `@handle` attribution.

## CI quality gate

Scaffold a ready-to-commit GitHub Actions workflow in one command (`llmrace --init-ci`), or wire `dfbustosus/llmrace-action@v1` directly to gate every PR on per-prompt accuracy, latency, and cost:

```bash
# Generates .github/workflows/llmrace-gate.yml tailored to detected provider env vars
llmrace --init-ci
```

```yaml
- uses: dfbustosus/llmrace-action@v1
  with:
    providers: "openai groq"
    args: "--preset coding --baseline baseline/llmrace-report.json --max-regression 15 --require-significance"
    post-comment: "true"
```

```bash
# Declarative multi-metric SLO gate (exits non-zero with JUnit + SARIF 2.1.0)
llmrace openai groq -n 5 \
  --slo max_ttfb_p95_ms=1500,max_error_rate=0.01,min_goodput_tps=40,max_cost_per_pass_usd=0.02 \
  --json --junit --sarif
```

<details>
<summary>Preview: sticky PR comment posted automatically on pull requests (illustrative numbers)</summary>

> ### ✅ llmrace CI Gate — Passed
>
> | Rank | Lane | Goodput | TTFT | p95 | Pass | $/pass |
> |---:|---|---:|---:|---:|---:|---:|
> | 🥇 | `groq` (`openai/gpt-oss-120b`) | **284.2 tok/s** | 142 ms | 318 ms | 5/5 | $0.00004 |
> | 🥈 | `openai` (`gpt-6-luna`) | 94.8 tok/s | 310 ms | 612 ms | 5/5 | $0.00002 |
>
> ⚖ **Welch t-test:** `groq` vs `openai` — Δ −294 ms, statistically significant (`p = 0.002`)

</details>

## MCP, Python & Rust API

Wire `llmrace` into **Cursor**, **VS Code**, **Claude Code**, or **Windsurf** in one click (`io.github.dfbustosus/llmrace` on the Official MCP Registry; 4 cancel-safe stdio tools):

[![Install in Cursor](https://img.shields.io/badge/Cursor-Install_MCP-111827?style=flat-square&logo=cursor&logoColor=white)](https://cursor.com/install-mcp?name=llmrace&config=eyJjb21tYW5kIjoidXZ4IiwiYXJncyI6WyJsbG1yYWNlIiwiLS1tY3AiXX0%3D)
[![Install in VS Code](https://img.shields.io/badge/VS_Code-Install_MCP-0098FF?style=flat-square&logo=visualstudiocode&logoColor=white)](https://vscode.dev/redirect/mcp/install?name=llmrace&config=%7B%22type%22%3A%22stdio%22%2C%22command%22%3A%22uvx%22%2C%22args%22%3A%5B%22llmrace%22%2C%22--mcp%22%5D%7D)
[![Install in VS Code Insiders](https://img.shields.io/badge/VS_Code_Insiders-Install_MCP-24bfa5?style=flat-square&logo=visualstudiocode&logoColor=white)](https://insiders.vscode.dev/redirect/mcp/install?name=llmrace&config=%7B%22type%22%3A%22stdio%22%2C%22command%22%3A%22uvx%22%2C%22args%22%3A%5B%22llmrace%22%2C%22--mcp%22%5D%7D)

```bash
claude mcp add llmrace -- uvx llmrace --mcp
```

Or run gates directly in **Python / pytest** (`pip install llmrace`) and **Rust** (`cargo test`, [`examples/cargo_test_gate.rs`](examples/cargo_test_gate.rs)):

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
| :--- | :--- |
| [Getting Started & Installation](docs/guide/getting-started.md) | All install channels, profiles (`llmrace.toml`), `--local`, `--rps` load curves, `--doctor` |
| [Local Apple Silicon Shootouts](docs/guide/local-apple-silicon.md) | MLX vs `llama.cpp` vs Ollama setup, cold-start warmup trap, `--repeat`, Fork-to-Leaderboard PRs |
| [Providers, Gateways & Pricing](docs/guide/providers.md) | 26+ built-in cloud & local providers, Azure/custom gateways, `--price-file` overrides |
| [Workloads, Evals, Judge & Caching](docs/guide/workloads-and-evals.md) | JSONL workloads, multimodal vision (`--image`), JSON Schema, multi-tool evals, `--judge`, `--prompt-cache` |
| [CI Gates, SLOs & Distributed Probes](docs/guide/ci-gates.md) | `--baseline`, `--slo`, `--compare --gate`, JUnit/SARIF, pre-commit, cross-region `--merge` |
| [Monitoring, Trends & Prometheus](docs/guide/monitoring.md) | `--record`, `--trend`, `--recommend --export litellm`, `--watch` webhooks, OpenMetrics |
| [Methodology, Statistics & Reports](docs/guide/methodology.md) | Welch t-test, open-loop scheduling, `request_sha256`, `docs/schema.json` |
| [MCP Server & Rust Library API](docs/guide/mcp-and-rust-api.md) | MCP stdio tools, cancel-safety, `Race` builder, live progress handles, `PriceBook` |

## Engineering & Stability

- **100% safe Rust:** `#![forbid(unsafe_code)]`, `#![deny(clippy::unwrap_used)]`, `#![deny(missing_docs)]`, 9 fuzz targets (`fuzz/`), Criterion benchmarks (`benches/`), and bounded untrusted-input parsers (1 MiB SSE/NDJSON/regex caps).
- **Contract stability (frozen since 1.0.0):** Strict Semver verified by `cargo-semver-checks`, additive-only `race.json` schema, and dual MSRV (**Rust 1.88** default / **Rust 1.89** `--features sqlite`).

See [ROADMAP.md](ROADMAP.md) and [CONTRIBUTING.md](CONTRIBUTING.md) — adding an OpenAI-compatible provider takes ~40 lines in [`src/provider/spec.rs`](src/provider/spec.rs).

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.
