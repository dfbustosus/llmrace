# Launch kit

Everything needed to put `llmrace` in front of developers. Recommended post order:
Show HN (Tuesday–Thursday, ~7–9am PT), followed by tailored Reddit posts the same
day, then recurring model-launch-day benchmarks + GitHub Action / MCP registry
discoverability for compounding long-tail traffic.

The pitch has two halves, and the second is what makes people star and keep it:
(1) **race providers honestly** (Welch significance, reasoning-token split,
cold-vs-warm prefix cache TTFT, open-loop Poisson load), and (2) **keep them
honest in CI** (per-prompt regression gates, declarative `--slo`, `$/pass` with
post-measurement LLM-as-judge, JUnit + SARIF).

## Show HN

**Title:** Show HN: llmrace – hyperfine + a statistical CI quality gate for LLMs (Rust)

**Text:**

I kept seeing teams pick an LLM provider off three requests and a mean latency,
then get blindsided weeks later when a silent provider update doubled TTFT or
broke a prompt. So I built `llmrace` — a single-binary safe-Rust CLI (and
embeddable library + MCP server) that races providers head-to-head and then
stays in CI:

- **Statistical rigor, not vibes.** Welch's t-test between the top two lanes on
  per-run latencies, Student-t 95% CIs, and goodput ranking (`tokens/s × success_rate`)
  so a lane dropping half its rounds never wins on survivors.
- **A CI gate that names the prompt (plus declarative SLOs).** Record a baseline
  once; `--baseline` fails when a prompt's pass rate drops, latency regresses
  (`--require-significance`), or `request_sha256` changes. Need absolute bounds
  without a baseline? `--slo max_ttfb_p95_ms=1500,max_error_rate=0.01,max_cost_per_pass_usd=0.02`.
  Native `--junit` (each prompt is a `<testcase>`), `--sarif` (GitHub Code
  Scanning), and split-job offline `--compare a.json,b.json --gate`.
- **Reasoning & prompt-caching honesty.** Reasoning models think before emitting
  visible tokens, then burst output — naive benchmarks report absurd tok/s.
  `llmrace` splits hidden reasoning tokens (`🧠`), computes throughput over
  `max(total - TTFB, server_ms)`, maps `--reasoning-effort` / `--thinking-budget`
  and `--prompt-cache 5m|1h` across wires, and measures cold-vs-warm TTFT + net
  cache savings without warmup secretly priming your cache (`--warmup-mode probe`).
- **Quality + `$/pass` without contaminating latency.** JSONL workloads support
  `exact`, `contains`, `regex`, `json_schema`, multi-tool selection across all 7
  streaming wires, and post-measurement `--judge` rubric grading — ranking models
  by exact cost per correct answer (`$/pass`).
- **Real load testing & agent integration.** Open-loop Poisson arrival-rate load
  curves (`--rps` / `--ramp-rps`, avoiding coordinated omission), 24+ cloud &
  local providers (Ollama, vLLM, LM Studio, llama.cpp, SGLang, MLX), and a
  cancel-safe MCP server (`llmrace --mcp`) for Claude Code / Cursor.

100% safe Rust (`#![forbid(unsafe_code)]`, `#![deny(clippy::unwrap_used)]`),
9 fuzz targets, zero telemetry, zero config required:

```bash
brew install dfbustosus/tap/llmrace   # or: uvx llmrace / pip install llmrace
llmrace --demo                         # simulated race, no key needed
llmrace openai anthropic groq gemini --winner
```

Happy to dig into measurement methodology — almost every feature came from a
real benchmarking bug (all documented in the changelog).

## r/LocalLLaMA variant

**Title:** I built a zero-dependency Rust CLI to race local models (Ollama/vLLM/SGLang/MLX/llama.cpp) against cloud APIs with error bars and open-loop RPS curves

Lead with the local-inference angle: compare quantizations and serving engines
side-by-side in a live TUI, see honest TTFT vs thinking-time split, ITL p99
stutter counts, and open-loop Poisson saturation knees (`--ramp-rps`), then
compare `$/pass` against cloud APIs on the exact same JSONL workload.

## r/rust variant

**Title:** llmrace — a live TUI LLM benchmarker & CI gate in 100% safe Rust (`forbid(unsafe)`, zero unwraps, 9 fuzz targets, semver-checked library)

Focus: `ratatui` live view with leader-first sort (`s`), O(n) bounded SSE &
NDJSON parsers fuzzed across split boundaries, dependency-free Welch t-test /
Student-t stats, deterministic SplitMix64 open-loop Poisson scheduler, cancel-safe
MCP stdio server, dual MSRV (1.88 / 1.89), and embeddable `llmrace::race::Race`
library API with scoped `PriceBook` pricing.

## r/MachineLearning / r/LLMDevs variant

**Title:** Stop shipping LLM benchmarks without p-values: open-source CLI for head-to-head latency, prompt-cache savings, multi-tool evals, $/pass, and CI gates

Focus on methodology: coordinated omission (`--rps --arrival poisson`), KV-cache
probe hygiene (`--warmup-mode probe`), post-measurement nonce-isolated LLM-as-judge
(`--judge`), `$/pass` composite ranking, and reproducible `request_sha256` /
`experiment_sha256` CI gates with JUnit + SARIF output.

## Recurring cadence (the flywheel, not one-off launches)

### Monthly themed shootout (first week of each month)

1. Announce a theme in GitHub Discussions (e.g. "3B models on fanless laptops", "llama.cpp vs Ollama on RTX 4070") with the exact one-liner: `CONTRIBUTOR=<handle> HARDWARE="<rig>" scripts/submit.sh`.
2. Maintainer runs the same theme on reference hardware and seeds the thread with a verified entry plus a 2x PNG card.
3. Merge submission PRs within the 48h SLA; each accepted entry is credited on the leaderboard.
4. Close the month with a summary post (fastest per hardware tier, best `$/pass`, biggest surprise failure) linking every contributor.

### Launch-day race (within 24h of a notable model/engine release)

1. Race the new model against the two closest incumbents on the canonical preset (`-n 5 --warmup 1 --winner --card`).
2. Publish only measured numbers from the verified `race.json` — never vendor claims.
3. Post the card plus a one-paragraph finding to X/Bluesky and the relevant subreddit; invite owners of other hardware to reproduce via `scripts/submit.sh`.

### Maintainer-only unblockers

- [ ] `gh auth refresh -h github.com`, then run `scripts/create_good_first_issues.sh` once to open the 10 curated ladder issues.
- [ ] npm: add the 2FA-bypass publish token so `npx @dfbustosus/llmrace` ships per tag (ROADMAP).
- [ ] AWS/GCP credentials ready for Bedrock (#126) and Vertex (#127) GA verification pairing.
- [ ] Post Show HN + `r/LocalLLaMA` + `r/rust` from the maintainer accounts and stay in the comment threads for the first 2 hours.

## Launch checklist

- [ ] Audit live public availability: crates.io, PyPI (`uvx llmrace`), `dfbustosus/homebrew-tap`, GHCR Docker, `dfbustosus/llmrace-action`
- [ ] Re-record `docs/demo.gif` (<15s) showing v1.51+ features (`s` sort, `$/pass`, Welch verdict) and generate a shareable SVG race card (`--card`)
- [ ] Pin a GitHub Discussion for feedback & community benchmark results
- [ ] Verify raw GitHub URLs render cleanly on HN/Reddit (HN strips inline images — link raw `docs/demo.gif` and SVG/HTML report)
- [ ] Post Show HN (Tue–Thu, 7–9am PT); reply to every comment in the first 2 hours
- [ ] Same-day tailored posts to `r/LocalLLaMA`, `r/rust`, and `r/LLMDevs`
- [ ] Follow up on every major frontier model release with a reproducible 4-model `llmrace` race within hours of launch
