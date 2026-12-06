# llmrace Roadmap

`llmrace` has a battle-tested, 100% safe Rust benchmarking and CI-gating core (`v1.51.0`). This roadmap focuses on **developer ergonomics, zero-friction distribution, shareable visualizations, high-demand 2026 LLM workflows, and community growth**.

All roadmap items follow the project's [Stability Policy](README.md#engineering--stability): additive-only Semver minors, dual MSRV (1.88 default / 1.89 `sqlite`), `#![forbid(unsafe_code)]`, and zero runtime panics.

---

## [Phase 1: Conversion & Launch Readiness](https://github.com/dfbustosus/llmrace/milestone/7)

*Goal: sharpen first-15-second clarity, publish searchable documentation, and execute the coordinated public launch.*

- [#142](https://github.com/dfbustosus/llmrace/issues/142) — Redesign `README.md` into a concise landing page and fix doc drift (`CONTRIBUTING.md`, `ROADMAP.md`)
- [#143](https://github.com/dfbustosus/llmrace/issues/143) — Publish static mdBook documentation site on GitHub Pages
- [#144](https://github.com/dfbustosus/llmrace/issues/144) — Refresh demo GIFs and launch kit for v1.51+ and execute coordinated public launch

## [Phase 2: Distribution & Viral Loops](https://github.com/dfbustosus/llmrace/milestone/8)

*Goal: eliminate installation friction across ecosystems and build natural sharing loops into every race and PR.*

- [#145](https://github.com/dfbustosus/llmrace/issues/145) — Publish `npx llmrace` npm wrapper for prebuilt platform binaries
- [#146](https://github.com/dfbustosus/llmrace/issues/146) — Add typed Python wrapper API and `pytest` helper alongside `uvx` install
- [#147](https://github.com/dfbustosus/llmrace/issues/147) — Add shareable SVG race card (`--card`) and Pareto frontier charts in HTML report
- [#148](https://github.com/dfbustosus/llmrace/issues/148) — Add sticky GitHub PR comment renderer and publish `llmrace-action` to GitHub Marketplace
- [#149](https://github.com/dfbustosus/llmrace/issues/149) — List `llmrace --mcp` in MCP registries and add one-click editor install links
- [#150](https://github.com/dfbustosus/llmrace/issues/150) — Add shell/PowerShell installer plus `mise`, `nix`, `winget`, and `scoop` recipes *(good first issue)*

## [Phase 3: Differentiators & Ecosystem Interop](https://github.com/dfbustosus/llmrace/milestone/9)

*Goal: create 10-second "wow" workflows, unlock local/self-hosted & enterprise teams, and remove migration friction.*

- [#151](https://github.com/dfbustosus/llmrace/issues/151) — Curated built-in benchmark presets (`--preset coding|reasoning|tool-use|json-strict|rag-cache`)
- [#152](https://github.com/dfbustosus/llmrace/issues/152) — Long-context prefill and prefix-cache scaling sweeps (`--context-tokens`)
- [#153](https://github.com/dfbustosus/llmrace/issues/153) — Built-in `sglang` and `mlx` (`mlx-lm`) local inference providers *(good first issue)*
- [#154](https://github.com/dfbustosus/llmrace/issues/154) — Import Promptfoo YAML, OpenAI Evals, and HuggingFace JSONL workloads *(good first issue)*
- [#155](https://github.com/dfbustosus/llmrace/issues/155) — Automated weekly pricing freshness audit and `--price-file` / `[pricing]` overrides
- [#156](https://github.com/dfbustosus/llmrace/issues/156) — Multimodal vision inputs and optional OTLP metrics export
- [#126](https://github.com/dfbustosus/llmrace/issues/126) — Live end-to-end verification and GA graduation for Amazon Bedrock
- [#127](https://github.com/dfbustosus/llmrace/issues/127) — Live end-to-end verification and GA graduation for Google Vertex AI

## [Phase 4: Traffic Engine & Contributor Scale](https://github.com/dfbustosus/llmrace/milestone/10)

*Goal: build compounding organic traffic and keep the codebase welcoming for external contributors.*

- [#157](https://github.com/dfbustosus/llmrace/issues/157) — Daily multi-region open LLM benchmark index on GitHub Pages (powered by `llmrace`)
- [#158](https://github.com/dfbustosus/llmrace/issues/158) — Decompose core hotspot modules (>1,500 LOC) to improve contributor ergonomics

---

Have a feature idea or want to claim an issue? Jump into [GitHub Discussions](https://github.com/dfbustosus/llmrace/discussions) or pick any [`good first issue`](https://github.com/dfbustosus/llmrace/issues?q=is%3Aissue+is%3Aopen+label%3A%22good+first+issue%22).
