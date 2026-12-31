# Getting Started & Installation

## Install

### Homebrew (macOS & Linux)

```bash
brew install dfbustosus/tap/llmrace
```

### Python (`uvx` / `pip` + Typed Python SDK)

The wheel ships the compiled static binary for your platform plus a typed Python API (`llmrace.race()`, `llmrace.gate()`, `llmrace.assert_gate_passes()`) — no Rust toolchain needed:

```bash
# Zero-install run with uv
uvx llmrace --demo

# Or install globally / into a virtualenv
pip install llmrace
```

### Prebuilt Binary (`curl | sh`, PowerShell, `cargo-binstall`, Nix)

```bash
# macOS & Linux (SHA-256 verified)
curl -fsSL https://raw.githubusercontent.com/dfbustosus/llmrace/main/install.sh | sh

# Windows PowerShell (SHA-256 verified)
irm https://raw.githubusercontent.com/dfbustosus/llmrace/main/install.ps1 | iex

# Windows Scoop
scoop install https://raw.githubusercontent.com/dfbustosus/llmrace/main/packaging/scoop/llmrace.json

# mise (macOS, Linux, Windows via ubi backend)
mise use -g ubi:dfbustosus/llmrace

# Nix
nix run github:dfbustosus/llmrace -- --demo

# cargo-binstall
cargo binstall llmrace
```

Or download a checksum-verified archive directly from [GitHub Releases](https://github.com/dfbustosus/llmrace/releases) for Linux (x86_64 / aarch64, GNU & musl), macOS (Apple Silicon & Intel), and Windows (x86_64).

#### Windows winget (from a local manifest)

llmrace is not in the winget community repository yet, and `winget --manifest` only accepts a local path. Until it is listed, enable local manifests once from an **administrator** shell, then install from a clone:

```powershell
winget settings --enable LocalManifestFiles
git clone --depth 1 https://github.com/dfbustosus/llmrace
winget install --manifest llmrace\packaging\winget
```

### Docker

```bash
docker run --rm -e OPENAI_API_KEY ghcr.io/dfbustosus/llmrace openai -n 5

# ~3 MB FROM-scratch static musl image:
docker run --rm -e OPENAI_API_KEY ghcr.io/dfbustosus/llmrace-scratch:scratch openai -n 5

# Mount /report to persist report files:
docker run --rm -v "$PWD:/report" -e OPENAI_API_KEY ghcr.io/dfbustosus/llmrace openai --json
```

### GitHub Actions

```yaml
- uses: dfbustosus/llmrace-action@v1
  with:
    providers: openai groq
    args: "-n 5 --winner --json"
  env:
    OPENAI_API_KEY: ${{ secrets.OPENAI_API_KEY }}
    GROQ_API_KEY: ${{ secrets.GROQ_API_KEY }}
```

### From crates.io or Source

```bash
cargo install llmrace
# Optional SQLite history backend (requires Rust 1.89+):
cargo install llmrace --features sqlite

# From source:
git clone https://github.com/dfbustosus/llmrace
cd llmrace && cargo install --path .
```

### Shell Completions & Man Page

```bash
llmrace --completions zsh > ~/.zfunc/_llmrace   # bash | zsh | fish | powershell | elvish
llmrace --man > llmrace.1
```

---

## Core Workflows

### 0. Interactive Local Web Studio (`--ui`)

Launch the embedded browser Studio directly from the single static binary (strictly bound to `127.0.0.1`, zero telemetry, zero external CDNs):

```bash
# Start Studio on http://127.0.0.1:7878 and open your browser
llmrace --ui

# Custom port or headless mode (prints URL without opening a browser)
llmrace --ui --ui-port 8080 --no-open
```

Inside the Studio you can:
- Click **Run Interactive 4-Model Showcase** (zero API keys) or pick auto-detected cloud providers and running local daemons (`ollama`, `mlx`, `vllm`, `sglang`, `lmstudio`, `llamacpp`) and watch the live SSE telemetry track with dual-phase TTFT/decode bars and sparklines.
- Drag **TTFT / Goodput / p95 / Accuracy / Cost / `$/pass`** decision weight sliders with real-time podium, interactive Pareto frontier (`TTFT vs Goodput` & `$/pass vs Accuracy`), and stacked 95% CI latency decomposition updates.
- Project monthly spend & savings in the **Production Cost & Migration ROI Simulator**, inspect side-by-side outputs / tool calls / judge rationales, compare committed baselines in the offline **Regression Diff** workbench, browse **History & Router** (with LiteLLM YAML export), drop any local `race.json` for client-side inspection, and export **2× Retina PNG** or SVG race cards, CLI commands, and GitHub Action CI gates in one click.

### 1. First Race (No API Key Required)

```bash
# Offline demo: three simulated lanes, where the fastest one fails its checks
llmrace --demo

# Auto-detect every provider configured via environment variables
llmrace

# Race specific providers head-to-head
llmrace openai anthropic groq gemini --max-tokens 1024 --winner
```

In the interactive TUI, press `s` to toggle between registration order and leader-first order (healthy completed lanes and highest live tok/s first), or `q` to quit once complete.

### 2. Mixed Models, Local + Cloud, and Prompt Shapes

```bash
# Same provider, several models head-to-head
llmrace openai=gpt-6-luna openai=gpt-5.4-nano ollama=llama3.2:1b --winner

# Include local Ollama models with per-provider model overrides
llmrace openai ollama -m openai=gpt-5.4-nano -m ollama=llama3.2:1b

# Custom prompt (inline or from file / stdin)
llmrace openai groq -p "Explain transformer attention in 3 sentences." -n 5 --json --csv
llmrace openai groq --prompt-file prompts/attention.txt

# Prompt-variant sweep across built-in or custom shapes
llmrace openai groq --sweep short,long,code,json,reasoning

# Reproducible sampling (fills unset temperature=0, top-p=1, seed=0 and stamps report)
llmrace openai groq --reproducible
llmrace openai groq --temperature 0 --top-p 1 --seed 1 --system "Be concise."
```

### 3. Podium Scoring & Retries

```bash
# Weighted composite winner (ttfb / tps / p95 / cost / task / cost_per_pass)
llmrace openai groq --winner --weights ttfb=50,tps=50
llmrace openai groq --winner --weights tps=60,cost=40
llmrace openai groq --winner --weights task=50,cost_per_pass=50

# Retry transient failures up to 3 times (honors Retry-After, capped at 30s)
llmrace openai groq --retries 3

# Markdown straight to stdout (great for GitHub Step Summaries) + JSON alongside
llmrace openai groq -n 5 --out - --json > "$GITHUB_STEP_SUMMARY"

# Stamp hardware/environment badge + project monthly & annual migration ROI across terminal, card, HTML, Markdown, and PR comments
llmrace --local --winner --card                                      # auto-discover running local engines + stamp host hardware
llmrace --local openai --winner --card --tag "Apple M4 Max · 64GB"   # race local servers vs OpenAI with custom hardware label
llmrace openai anthropic gemini --preset coding --winner --card --html --pr-comment pr.md --monthly-requests 1m
```

### 4. Profiles & Configuration (`llmrace.toml`)

```bash
# Generate starter llmrace.toml with example profiles (fast, overnight, saturation, load, repro, ci, eval)
llmrace --init
llmrace --profile fast
```

Precedence is always **defaults < profile < CLI flags**. See [`examples/llmrace.toml`](https://github.com/dfbustosus/llmrace/blob/main/examples/llmrace.toml) for a full reference.

### 5. Saturation & Open-Loop Load Testing

```bash
# Closed-loop concurrency: 8 parallel requests per provider per round
llmrace openai groq -c 8 -n 5

# Closed-loop saturation curve: find the goodput knee
llmrace openai groq --ramp 1,2,4,8 -n 3

# Open-loop arrival-rate load test (avoids coordinated omission; constant or poisson)
llmrace openai groq --rps 5 --arrival poisson --max-in-flight 32 --duration 30

# Open-loop saturation curve across target arrival rates (requests/sec)
llmrace openai groq --ramp-rps 0.5,1,2,5 --arrival poisson --max-in-flight 32 -n 10
```

> **Memory note:** Time-bounded runs retain per-round and per-request telemetry in memory for statistics. For long-horizon monitoring use `--watch --record`, which persists each round immediately and keeps bounded windows.

#### Is that gap real? Repeat the race

A single run can be an outlier (model cold start, thermal state, a noisy neighbour). `--repeat N` runs the whole race N times (2..=20), one after another, and reports each lane's median and min-max spread across runs, how often each lane was fastest, and task pass totals:

```bash
llmrace ollama=llama3.2:3b ollama=qwen2.5:3b --preset coding -n 5 --repeat 5
```

The summary is written to `--out` (default `llmrace-report.md`, overwritten; a `.json`/`.html`/`.csv` path is redirected to a `.md` sibling). It is descriptive, not a significance test, and it multiplies API spend by N, so llmrace prints the planned request count before it starts. Gates, `--judge`, `--record`, `--duration` and the structured report formats are not supported with `--repeat`; run those on a single race.

### 6. Diagnosing Your Setup

```bash
llmrace --doctor            # keys, endpoint egress, local daemons, config, history
llmrace --doctor --json     # structured output for CI
llmrace --list --json       # full provider registry with availability
llmrace --models groq       # live model list from a provider
llmrace --models myvllm --endpoint http://localhost:8000/v1/chat/completions --provider-name myvllm
llmrace --schema > schema.json   # JSON Schema (Draft 2020-12) for race.json
```

Any HTTP response counts as endpoint reachability — even a `401` proves DNS, TLS, and routing work, separating missing keys from blocked egress.
