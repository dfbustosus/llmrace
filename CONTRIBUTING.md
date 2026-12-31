# Contributing to llmrace

Thanks for considering a contribution!

## Adding a provider

Providers live in `src/provider/spec.rs` (registry, endpoints, defaults) — request building lives under `src/provider/request/` and stream decoding lives under `src/provider/stream/`. To add one:

1. Add a constructor (e.g. `ProviderSpec::myprovider()`) with the endpoint, env var name, default model, and wire protocol. Any OpenAI-compatible API reuses `Wire::OpenAiCompat`.
2. Push it onto `ProviderSpec::registry()`.
3. If it has public per-token prices, add a row to the table in `src/cost.rs`.
4. Add or extend unit/CLI tests, including an independently sourced completion/error fixture for a new wire. Run the checks below.

That's it — usually under 40 lines.

## Submitting a hardware or cloud benchmark (Fork & PR)

You can publish reproducible Apple Silicon, NVIDIA RTX/H100, AMD Ryzen/ROCm, or cloud API shootouts directly to the [Open LLM Leaderboard](https://dfbustosus.github.io/llmrace/leaderboard/) with permanent `@github_handle` credit.

**One command (recommended):** fork this repository, then from the clone run:

```bash
CONTRIBUTOR=your-github-handle HARDWARE="Apple M3 Pro · 18GB · Ollama" scripts/submit.sh
```

`scripts/submit.sh` races your local engines on the canonical `coding` preset (`-n 5` minimum), auto-stamps chip + RAM when you omit `HARDWARE`, verifies `request_sha256`, writes `benchmarks/submissions/<slug>.json`, syncs the leaderboard index, and prints the exact branch/commit/push/PR commands. No API key is needed for local providers; `scripts/submit.sh --dry-run` previews every step. Community submissions with fewer than 5 measured rounds are rejected.

**Manual path:** the same flow step by step:

1. Fork this repository and run a canonical preset race (`-n 5` or more, `--json --out race.md`):
   ```bash
   llmrace --local --preset coding -n 8 --warmup 1 --winner --json --out race.md
   ```
2. Validate `request_sha256`, strip local paths/prompts, and sync the leaderboard index:
   ```bash
   python3 scripts/verify_leaderboard_submission.py \
     --json-file race.json \
     --hardware-tag "Your CPU/GPU · RAM" \
     --category local \
     --contributor YOUR_GITHUB_HANDLE \
     --write-submission benchmarks/submissions/your-hardware-slug.json \
     --sync-leaderboard
   ```
3. Commit `benchmarks/submissions/your-hardware-slug.json` and `docs/site/data/leaderboard.json` and open a pull request. CI verifies every submission entry automatically.

## Local checks

One command runs the full gate (add `--fast` to skip doc/schema/contract checks while iterating):

```bash
scripts/check.sh          # full gate, same as CI
scripts/check.sh --fast   # fmt + clippy + tests only
```

A ready-made devcontainer (`.devcontainer/devcontainer.json`, Rust 1.89 + Python 3.11) opens a green environment in minutes: in VS Code or GitHub Codespaces choose "Reopen in Container", then run `scripts/check.sh`.

Use Rust 1.89 or newer and Python 3.11+ for the all-feature checks below. Default features support Rust 1.88; SQLite's `rusqlite` dependency requires Rust 1.89. The individual commands `scripts/check.sh` runs are:

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features
cargo test --locked --doc --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --locked --all-features --no-deps
cargo run --quiet -- --schema | diff -u docs/schema.json -
cargo build --locked --all-features
# In a Python virtual environment:
python -m pip install jsonschema==4.25.1
python3 tests/contracts.py
```

The consumer contract suite validates real reports, strict gate output, single-worker terminal execution, watch persistence, and offline wheel installation without provider credentials. A useful first contribution is a new OpenAI-compatible provider, a bounded protocol fixture, or a failure-path regression test; native cloud authentication integrations should be split into smaller issues.

## Contributor ladder & review SLA

New here? Start at the lowest rung that interests you — full list with acceptance tests in [`docs/contributing/good-first-issues.md`](docs/contributing/good-first-issues.md):

- **Rung 1 (data, no Rust):** a leaderboard shootout via `scripts/submit.sh`.
- **Rung 2 (small code):** a pricing row, an OpenAI-compatible provider (<40 lines), a failure-path fixture, or an importer edge case.
- **Rung 3 (deep code):** Bedrock/Vertex GA verification (#126, #127) or a #158 module-extraction slice, paired with a maintainer.

Maintainers aim for a **first response within 48 hours** on every issue and PR. Claim an issue by commenting "I'd like to take this"; two weeks without a PR frees the claim. Contributors are credited by handle in the leaderboard and release notes.

## Bug reports

Include the provider, model, OS, and the output of `llmrace --version` plus the error line from the lane.

## Style

- `cargo fmt` formatting, `#![forbid(unsafe_code)]`, `#![deny(clippy::unwrap_used)]`, `#![deny(missing_docs)]` on library paths, typed `llmrace::error::Error` inside the library, and `anyhow` strictly at the binary edge.
- Keep the TUI dependency-light: `ratatui` + `crossterm` only.

## Module map

| Path | Responsibility |
|---|---|
| `src/provider/spec.rs` | provider registry: ids, endpoints, defaults, availability |
| `src/provider/request/` | wire request building (`body.rs`), model listing (`models.rs`), HTTP dispatch (`mod.rs`) |
| `src/provider/stream/` | event types, SSE/Bedrock/mock streaming, per-wire decoding (`decode.rs`) |
| `src/bench/metrics.rs` | run metrics, `ArrivalMode`, bench config, live progress updates |
| `src/bench/summary.rs` | per-lane aggregation and derived stats |
| `src/bench/engine.rs` | lane tasks, closed/open-loop schedulers, retries, single-request measurement |
| `src/tools/` | tool-call schemas, multi-tool selection, argument & answer evaluation |
| `src/judge.rs` | post-measurement LLM-as-judge rubric grading |
| `src/report/` | markdown, JSON, HTML, JUnit XML, CSV, and request/experiment hashing |
| `src/gates.rs` | CI quality gates (TTFB, outage detection, declarative `SloPolicy`) |
| `src/regression.rs` | baseline comparison, significance testing, and A/B evaluation |
| `src/score.rs` | composite winner scoring and podiums (including `cost_per_pass`) |
| `src/merge.rs` | cross-region probe merging |
| `src/mcp.rs` + `src/mcp/` | cancel-safe MCP stdio server (`llmrace --mcp`); `schema` = tool JSON Schemas, `args` = typed argument parsing |
| `src/main.rs` + `src/main/` | binary CLI definition + dispatch; `resolve` = provider/profile resolution and run-config building |
| `src/modes.rs` | standalone modes |
| `src/run/` | race execution: `config`, `collect` (lanes), `race`, `ramp`, `watch`, `reports` (writing + gates) |

## Releasing

Maintainers: see [`docs/release.md`](docs/release.md) — tagging is the only manual step; binaries, crates.io, PyPI wheels, Docker, and the Homebrew tap are automated.
