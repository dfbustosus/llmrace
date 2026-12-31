# External Distribution & Directory Submissions Kit

Ready-to-paste launch posts and submissions for Show HN, Reddit (`r/LocalLLaMA`, `r/rust`), X/Bluesky, newsletters, curated awesome-lists, MCP registries, GitHub Marketplace, and model-launch-day benchmarks. Every claim below is verified against `llmrace` `v1.62.0+`.

---

## 0. Launch Posts (Show HN, `r/LocalLLaMA`, `r/rust`, X / Bluesky)

### Show HN
- **Title:** `Show HN: llmrace – Local Web Studio and statistical CI gate to race 26+ LLMs`
- **URL:** `https://github.com/dfbustosus/llmrace`
- **First comment:**
  > I built `llmrace` because most LLM benchmarks either measure one provider at a time, hide partial failures behind survivor-only throughput, or break in CI from latency noise.
  >
  > A real example, 18 rounds each through OpenRouter: MiniMax M3.1 Flash averaged 412 ms, DeepSeek V4.1 Flash 532 ms, Claude Haiku 5.5 748 ms, Grok 4.20 750 ms, gpt-oss-120b 939 ms and GPT-6 Luna 1,689 ms. All six passed 18/18 short coding prompts. The gap between gpt-oss and Haiku looks like 191 ms, but p = 0.34, so I would not pick between them on it.
  >
  > Running that race also found a bug in my own tool: hidden reasoning tokens were divided by only the milliseconds after the first visible word, so one-word answers scored over 200,000 tok/s. v1.62 fixes it.
  >
  > You can browse the Open LLM Leaderboard and zero-install Browser Playground first (no API keys, runs 100% client-side, supports dropping any `race.json` or sharing `#share=v1.` permalinks):
  > - Product & Docs: https://dfbustosus.github.io/llmrace/
  > - Open Leaderboard: https://dfbustosus.github.io/llmrace/leaderboard/
  > - Interactive Playground: https://dfbustosus.github.io/llmrace/studio/
  >
  > Or launch it locally from one static safe-Rust binary (`brew install dfbustosus/tap/llmrace` or `uvx llmrace`):
  >
  > ```bash
  > llmrace --demo      # simulated race in ten seconds, no API key
  > llmrace --ui        # embedded Local Web Studio on 127.0.0.1
  > llmrace --local     # auto-discover Ollama, MLX, llama.cpp, vLLM, SGLang & race them
  > llmrace --init-ci   # generate hardened .github/workflows/llmrace-gate.yml in 1 command
  > ```
  >
  > What makes it different:
  > - **Interactive Local Web Studio (`--ui`):** embedded React 19 + TS frontend served straight from the Rust binary on `127.0.0.1` (zero external CDNs, strict `'self'` CSP, zero telemetry) — live SSE race track, decision weight sliders, interactive Pareto frontier (`TTFT vs Goodput` & `$/pass vs Accuracy`), 95% CI latency decomposition, monthly migration ROI simulator, side-by-side output/judge diff inspector, offline Regression Diff workbench, zero-backend `#share=v1.` permalinks, and 1-click **2× Retina PNG** / SVG race cards.
  > - **Statistical & measurement honesty:** Welch's t-test significance between the top two lanes, goodput (`tok/s × success_rate`), separate reasoning vs visible tokens, native prefix-cache cold/warm TTFT (`--prompt-cache`), open-loop Poisson arrival rates (`--rps`), and `--monthly-requests 1m` quality-honest migration ROI that refuses to recommend a cheaper broken model.
  > - **CI, eval & enterprise pricing ready:** one-command `--init-ci`, built-in importers for Promptfoo YAML/JSON, OpenAI Evals, HuggingFace JSONL, and RFC-4180 CSV spreadsheets (`--import-workload`), custom team/self-hosted pricing via `--price-file <TOML|JSON>` and `[pricing]` in `llmrace.toml`, per-prompt JUnit, SARIF 2.1.0, declarative `--slo`, sticky GitHub PR comments (`--pr-comment`), LiteLLM router YAML export (`--recommend --export litellm`), and a built-in MCP stdio server (`llmrace --mcp`).

### `r/LocalLLaMA` (Attach native 1440×900 demo video)
- **Title:** `I built a single-binary local Web Studio + CLI (`llmrace --local`) to race MLX, Ollama, llama.cpp, vLLM & cloud models side-by-side with Welch t-tests and 2x PNG shootout cards`
- **Body:**
  > Tired of squinting at hand-copied `tok/s` numbers across local engines? `llmrace v1.62.0` auto-detects running local servers (`mlx`, `ollama`, `llamacpp`, `vllm`, `sglang`, `lmstudio`) and races them head-to-head against each other or cloud APIs in a live local browser Studio (`llmrace --ui`) or terminal TUI — and auto-stamps your host hardware (`--tag`) onto a shareable card.
  >
  > - **See real Ollama vs llama.cpp numbers on an M5 Pro:** https://dfbustosus.github.io/llmrace/leaderboard/
  > - **Try the Studio in your browser with simulated data (zero install):** https://dfbustosus.github.io/llmrace/studio/
  > - **Open Hardware Leaderboard (submit your own verified `race.json`):** https://dfbustosus.github.io/llmrace/leaderboard/
  > - **Run locally on your rig:**
  >   ```bash
  >   brew install dfbustosus/tap/llmrace   # or: uvx llmrace
  >   llmrace --ui
  >   # Or one-command hardware shootout straight from CLI:
  >   llmrace --local --preset coding --winner --card
  >   ```
  > - **Repo:** https://github.com/dfbustosus/llmrace (MIT/Apache-2.0, zero telemetry, `#![forbid(unsafe_code)]`)

### X / Twitter & Bluesky (Attach native 1440×900 demo video or 2× PNG card)
> Stop picking LLMs off vibes.
>
> `llmrace v1.62` ships an embedded local Web Studio + statistical CI gate inside a single safe-Rust binary:
> - `llmrace --local` auto-discovers Ollama, MLX, llama.cpp, vLLM & SGLang
> - Welch t-test significance, Pareto frontier & `$/pass`
> - Quality-honest `--monthly-requests 1m` migration ROI + `#share=v1.` permalinks
> - `llmrace --init-ci` + CSV/Promptfoo workload import + 2× Retina PNG cards
>
> Explore the live Leaderboard & zero-install Playground: https://dfbustosus.github.io/llmrace/
> Or locally: `brew install dfbustosus/tap/llmrace && llmrace --ui`
> https://github.com/dfbustosus/llmrace

---

## 1. This Week in Rust — Crate of the Week Nomination

Post on the active [This Week in Rust — Crate of the Week thread](https://users.rust-lang.org/t/twir-quote-of-the-week/328) (or submit a PR under `draft/` in `rust-lang/this-week-in-rust`):

> **Crate of the Week nomination: [`llmrace`](https://crates.io/crates/llmrace)**
>
> `llmrace` is a single-binary safe-Rust CLI, embeddable library, and MCP server that benchmarks LLM providers head-to-head (`hyperfine` + a statistical CI quality gate for LLMs).
>
> Highlights for Rustaceans:
> - `#![forbid(unsafe_code)]`, `#![deny(clippy::unwrap_used)]`, `#![deny(missing_docs)]`, dual MSRV (1.88 default / 1.89 `--features sqlite`), Semver-checked public API, and 9 `cargo-fuzz` targets
> - Live `ratatui` TUI with leader-first sort (`s`), plus pure-HTML/CSS `race.html` reports (Pareto frontier SVGs + side-by-side output & judge diff explorer, zero JS) and shareable `--card` SVG cards
> - Zero-dependency Welch's t-test / Student-t 95% CI statistics, deterministic SplitMix64 open-loop Poisson load scheduling (`--rps`), native streaming decoders for 7 wire protocols (OpenAI Chat/Responses, Anthropic, Gemini, Cohere, Bedrock EventStream, Vertex, Ollama), and cancel-safe MCP stdio server (`llmrace --mcp`)
>
> Try offline with zero keys: `cargo binstall llmrace && llmrace --demo`
>
> Repo: https://github.com/dfbustosus/llmrace · Docs: https://dfbustosus.github.io/llmrace/

---

## 2. Console.dev Developer Tools Newsletter

Submit at https://console.dev/submit/:

- **Tool Name:** `llmrace`
- **URL:** `https://github.com/dfbustosus/llmrace`
- **One-liner:** `hyperfine` + a statistical CI quality gate for LLMs — live TUI, Welch's t-test significance, reasoning/cache split, `$/pass`, and sticky GitHub PR comments in a single safe-Rust binary.
- **Why developers care:**
  1. Catches silent LLM provider latency, cost, and accuracy regressions in CI with per-prompt JUnit, SARIF 2.1.0, declarative `--slo`, and a 2-second GitHub Action (`dfbustosus/llmrace-action@v1`) that posts sticky PR comments.
  2. Solves real LLM benchmarking traps: separates hidden reasoning tokens from visible output, prevents KV-cache warmup contamination (`--warmup-mode probe`), avoids coordinated omission via open-loop Poisson `--rps`, and ranks by goodput + `$/pass`.
  3. Zero runtime dependencies (`brew`, `uvx llmrace`, `pip install llmrace`, `cargo binstall`, Docker, Nix), works offline (`mock`) or with local engines (`llmrace --local`), imports Promptfoo/OpenAI Evals/HuggingFace/CSV suites (`--import-workload`), scaffolds CI in one command (`--init-ci`), and exports history straight into a LiteLLM router config (`--recommend --export litellm`).

---

## 3. Curated Awesome Lists (Copy-Paste PR Lines)

### `rust-unofficial/awesome-rust` (Applications → Command-line / AI)
```markdown
* [llmrace](https://github.com/dfbustosus/llmrace) - Benchmark LLM providers head-to-head in a live TUI with Welch's t-test, reasoning/cache splits, $/pass, and statistical CI regression gates (JUnit/SARIF/MCP).
```

### `punkpeye/awesome-mcp-servers` & `modelcontextprotocol/servers` (Developer Tools / Evaluation)
```markdown
- [llmrace](https://github.com/dfbustosus/llmrace) 🦀 - Local MCP stdio server (`llmrace --mcp`) giving coding agents tools to race 26+ cloud & local LLM providers on latency, TTFT, goodput, cost/pass, and CI SLO gates (`server.json` included).
```

### `ratatui/awesome-ratatui` (Apps)
```markdown
- [llmrace](https://github.com/dfbustosus/llmrace) - Live head-to-head LLM provider racing TUI with real-time TTFT, goodput sparklines, leader sorting, and Welch significance verdicts.
```

### `rothgar/awesome-tuis` (AI / Benchmarks)
```markdown
- [llmrace](https://github.com/dfbustosus/llmrace) - Race 26+ cloud and local LLM providers side-by-side in a live terminal UI with TTFT, tokens/s, cost, and statistical CI gates.
```

### `hannob/awesome-llm` / `e2b-dev/awesome-ai-agents` (Evaluation & Benchmarking)
```markdown
- [llmrace](https://github.com/dfbustosus/llmrace) - Single-binary Rust CLI, Python SDK, GitHub Action, and MCP server for statistically rigorous LLM latency, prompt-cache, multi-tool, and $/pass benchmarking + CI regression gates.
```

---

## 4. MCP Directories & Registries

The repository already ships a validated [`server.json`](../../server.json) manifest (`io.github.dfbustosus/llmrace`):

1. **Official MCP Registry (`registry.modelcontextprotocol.io`):**
   ```bash
   mcp-publisher login github
   mcp-publisher publish
   ```
2. **Smithery (`smithery.ai`), Glama (`glama.ai/mcp/servers`), PulseMCP (`pulsemcp.com`):**
   - Repo URL: `https://github.com/dfbustosus/llmrace`
   - Command: `llmrace --mcp` (installable via `uvx llmrace --mcp`, `brew install dfbustosus/tap/llmrace`, or `cargo binstall llmrace`)
   - Tools exposed: `llmrace_race`, `llmrace_gate`, `llmrace_list`, `llmrace_doctor` (all support `format: "json"` + `structuredContent`, cancel-safe stdio loop).

---

## 5. GitHub Marketplace Listing (`dfbustosus/llmrace-action`)

`dfbustosus/llmrace-action` `v1.1.1` already has Marketplace `branding` (`icon: zap`, `color: blue`), `<125`-char descriptions, MIT `LICENSE`, `outputs`, sticky PR comment bot (`post-comment: "true"`), and green self-test CI:
1. Open `https://github.com/dfbustosus/llmrace-action/releases/edit/v1.1.1`
2. Check **"Publish this Action to the GitHub Marketplace"**
3. Select Primary category: **Continuous integration**, Secondary category: **Testing**
4. Save release — live on GitHub Marketplace immediately.

---

## 6. Model Launch-Day Viral Benchmark Playbook (Repeatable Traffic Loop)

Whenever OpenAI, Anthropic, Google, DeepSeek, Groq, or Meta ships a new model, run this single command within 1 hour of release:

```bash
llmrace openai=<new-model> anthropic=<peer> gemini=<peer> groq=<peer> \
  --preset coding -n 10 --warmup 2 --winner --card --html --json \
  --weights ttfb=20,tps=20,task=30,cost_per_pass=30 \
  --out launch-race.md
```

Then publish:
1. Attach `launch-race.svg` (crisp dark-theme SVG card with Welch p-value & `$/pass`) to X/Twitter, Bluesky, `r/LocalLLaMA`, `r/LLMDevs`, and Hacker News.
2. Include the exact 3-line reproducible `llmrace` command + link to `https://github.com/dfbustosus/llmrace` and `https://dfbustosus.github.io/llmrace/leaderboard/` (plus verified `race.json` submission via the Open Leaderboard form).
3. Every viral model-launch post drives sustained organic GitHub stars and `brew`/`uvx`/`cargo` installs.
