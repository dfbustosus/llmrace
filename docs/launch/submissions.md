# External Distribution & Directory Submissions Kit

Ready-to-paste submissions for newsletters, curated awesome-lists, MCP registries, GitHub Marketplace, and model-launch-day benchmarks. Every claim below is verified against `llmrace` `v1.52.0+`.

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
> Try offline with zero keys: `cargo binstall llmrace && llmrace mock mock --preset coding --winner --card`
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
  3. Zero runtime dependencies (`brew`, `uvx llmrace`, `pip install llmrace`, `npx @dfbustosus/llmrace`, `cargo binstall`, Docker, Nix), works offline (`mock`) or with local engines (`ollama`, `mlx`, `vllm`, `sglang`), and exports history straight into a LiteLLM router config (`--recommend --export litellm`).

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
2. Include the exact 3-line reproducible `llmrace` command + link to `https://github.com/dfbustosus/llmrace` and `https://dfbustosus.github.io/llmrace/benchmarks.html`.
3. Every viral model-launch post drives sustained organic GitHub stars and `brew`/`uvx`/`cargo` installs.
