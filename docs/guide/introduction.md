# llmrace

**The same request, every provider, one verdict.**

`llmrace` is a single static safe-Rust binary and embeddable library that races LLM providers head-to-head on streaming latency, TTFT, throughput, goodput, cost, and task accuracy — then turns the same workload into a statistically sound CI quality gate that names the exact prompt that regressed.

## Why llmrace exists

1. **The race:** TTFT, tokens/s, p95, inter-token latency (ITL), cost, and goodput (`tokens/s × success_rate`). A lane that drops half its rounds cannot win on the rounds that survived.
2. **The answer:** Workloads grade every prompt (`exact`, `contains`, `regex`, `json_schema`, multi-tool selection, or post-measurement LLM-as-judge) and rank efficiency by `$/pass`. A fast wrong answer is still a miss.
3. **The gate:** `--baseline` exits non-zero when a prompt's pass rate drops, its latency rises, or the request hash itself changes. `--slo` enforces declarative multi-metric thresholds without a baseline file. JUnit and SARIF turn failing prompts into PR test failures and code-scanning alerts.
4. **The noise check:** Welch's t-test on the top two lanes labels whether a gap is real (`p < 0.05`) or noise, and `--require-significance` prevents noisy blips from breaking builds.

## Where to go next

- **[Live Interactive Studio Playground (No Install)](https://dfbustosus.github.io/llmrace/studio/)** — explore cloud coding, reasoning split, and local Apple Silicon shootouts, drag decision sliders, export 2× PNG cards, share `#share=v1.` permalinks, or drop in any `race.json` client-side.
- **[Open LLM Benchmark Leaderboard](https://dfbustosus.github.io/llmrace/leaderboard/)** — filterable cloud and local hardware shootouts with Welch `p`-values and 1-click CLI reproduction commands.
- [Getting Started & Installation](getting-started.md) — install via Homebrew, `uvx`/`pip`, Cargo, Docker, or GitHub Actions and run `llmrace --ui` or `llmrace --local` in 30 seconds.
- [Providers, Gateways & Pricing](providers.md) — 26+ built-in cloud and local providers, Azure/custom gateways, and built-in pricing overrides.
- [Workloads, Tool Evals, Judge & Caching](workloads-and-evals.md) — JSONL workloads, tool calling, LLM-as-judge rubrics, reasoning controls, and prompt prefix caching.
- [CI Quality Gates, SLOs & Distributed Probes](ci-gates.md) — baseline regression gates, declarative SLOs, split-job `--compare --gate`, pre-commit hooks, and multi-region probes.
- [Methodology, Statistics & Reports](methodology.md) — exact metric definitions, open-loop arrival-rate load testing, and JSON/HTML/JUnit/SARIF report contracts.
- [MCP Server & Rust Library API](mcp-and-rust-api.md) — wire `llmrace --mcp` into Claude Code or Cursor, or embed `llmrace::race::Race` inside `cargo test`.
