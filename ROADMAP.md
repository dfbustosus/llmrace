# llmrace Roadmap

`llmrace` ships a 100% safe-Rust benchmarking engine, embedded Local Web Studio (`--ui`), live Browser Playground, Open Leaderboard, and statistical CI regression gate. Every change upholds the [Stability Policy](README.md#engineering--stability): additive-only Semver minors, dual MSRV (1.88 default / 1.89 `sqlite`), `#![forbid(unsafe_code)]`, and zero runtime panics.

---

## Shipped Highlights (v1.51 – v1.54)

- [x] **Interactive Local Web Studio (`llmrace --ui`)** — embedded React 19 + TypeScript telemetry workbench on `127.0.0.1`, strict `'self'` CSP, live SSE track, decision sliders, Pareto frontier, 95% CI latency breakdown, migration ROI simulator, offline Regression Diff, and 2× Retina PNG cards.
- [x] **Zero-Install Product Site, Playground & Open Leaderboard** — live at [dfbustosus.github.io/llmrace](https://dfbustosus.github.io/llmrace/), `/studio/`, `/leaderboard/`, and `/docs/` with zero-backend `#share=v1.` permalinks.
- [x] **Zero-Config Local Hardware Shootouts (`llmrace --local`) & Community Leaderboard Verifier** — auto-discovers Ollama, MLX, llama.cpp, vLLM, SGLang, and LM Studio, auto-stamps host hardware badges (`--tag`), and verifies canonical `request_sha256` preset digests and podium math on community leaderboard submissions.
- [x] **One-Command CI & Eval Migration (`--init-ci`, `--import-workload`)** — scaffolds `.github/workflows/llmrace-gate.yml` tailored to detected providers and imports Promptfoo YAML/JSON, OpenAI Evals, HuggingFace JSONL, and RFC-4180 CSV suites.
- [x] **Quality-Honest Migration ROI (`--monthly-requests`)** — projects monthly spend deltas across passing lanes without recommending cheaper broken models.
- [x] **Shareable SVG Cards (`--card`) & Sticky PR Comments (`--pr-comment`)** — plus one-line GitHub Action (`dfbustosus/llmrace-action@v1`) and LiteLLM router YAML export (`--recommend --export litellm`).
- [x] **Built-in Benchmark Packs (`--preset`)** — versioned `coding`, `reasoning`, `tool-use`, `json-strict`, and `rag-cache` suites plus `--context-tokens` prefill sweeps.
- [x] **Automated Weekly Pricing Freshness Audit & `--price-file` Overrides (#155)** — custom TOML/JSON `--price-file` and `llmrace.toml` `[pricing]` scoped via `PriceBook` across CLI, `--suite`, `--watch`, `--ui`, `--mcp`, and `--recommend`, plus weekly OpenRouter catalog drift auditing.
- [x] **Multi-Channel Distribution** — Homebrew, PyPI (`uvx llmrace` + typed Python SDK), crates.io, `cargo-binstall`, multi-arch Docker GHCR (including 3 MB scratch image), Nix flake, and SHA-256 shell/PowerShell installers.
- [x] **Native Multimodal Vision Benchmarking (#156)** — magic-byte verified PNG/JPEG/WebP/GIF attachments across CLI (`--image`), JSONL workloads (`"images"`), Rust `Race` API (`llmrace::image`), Python SDK (`images=[...]`), MCP (`data:` URIs), and all 9 streaming wires with deterministic `request_sha256` identity and zero base64 report leakage.

---

## Active Milestones

- [ ] **npm `@dfbustosus/llmrace` Automated Release** — enable 2FA-bypass publish token so `npx @dfbustosus/llmrace` publishes on every tag.
- [ ] **Optional OTLP Metric Export (#156)** — OpenTelemetry metric push alongside Prometheus Pushgateway.
- [ ] **Amazon Bedrock & Google Vertex AI GA Graduation (#126, #127)** — live cross-region verification for SigV4 EventStream and GCP OAuth2 streaming.
- [ ] **Core Module Decomposition (#158)** — split large reporting/CLI modules to keep contributor onboarding fast. Progress (v1.59): `src/main.rs` 2.6k → 1.1k lines (`src/main/resolve.rs`, `src/main/tests.rs`) and `src/mcp.rs` 2.5k → 0.9k lines (`src/mcp/schema.rs`, `src/mcp/args.rs`, `src/mcp/tests.rs`); remaining large files (`provider/request/body.rs`, `bench/summary.rs`) are rung-3 contributor slices.
- [ ] **Community Flywheel (v1.59-v1.62)** — one-command `scripts/submit.sh` leaderboard flow, seeded canonical shootouts, contributor ladder (`docs/contributing/good-first-issues.md`) with 48h review SLA, monthly themed shootouts and launch-day races (`docs/launch/launch-kit.md`). Progress (v1.60): chip+RAM auto-tags, 5-round submission bar, rounded-metric podium parity, Ollama vs llama.cpp seed, Scoop 1.59.0, in-repo winget manifests. Progress (v1.61): `--demo` first run, current default models, measured-only leaderboard. Progress (v1.62): reasoning-aware tokens/s, six-model cloud race.

---

Want to propose a feature or claim an issue? Open [GitHub Discussions](https://github.com/dfbustosus/llmrace/discussions) or pick a [`good first issue`](https://github.com/dfbustosus/llmrace/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22).
