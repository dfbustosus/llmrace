# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Privacy page** in the docs: what llmrace sends, where it goes, and what stays on your computer.

## [1.63.0] - 2027-01-01

Clarity release: reports say when tok/s is not reliable, and `--doctor` separates optional parts from real warnings.

### Added

- **Short answer warning:** when answers end within 150 ms of the first token, the terminal and Markdown report say tok/s is not reliable and to compare latency. Ranking is unchanged.
- Built-in prices for `openrouter/openai/gpt-oss-120b` and `openrouter/x-ai/grok-4.20`.
- **Additive public library API (semver minor notice):** `report::{short_answer_warning, short_answer_note}` and `doctor::Status::Info`.

### Changed

- **`llmrace --doctor`** lists providers without a key and local servers that are not running under "Not set up (optional)" instead of marking each one as a warning. `--doctor --json` keeps the same status values.

### Fixed

- `--doctor` no longer offers an older release as an update when your build is newer than the one on crates.io.

## [1.62.0] - 2026-12-31

Measurement accuracy release: tokens/s no longer counts hidden reasoning that happened before the first visible word, and correct answers written with Unicode spaces pass.

### Changed

- **`llmrace -h`** lists the common options with examples, about 60 lines instead of 155. `--help` still lists every option.
- **README, social preview and launch posts** show a real six-model race instead of simulated provider numbers.
- **Missing API keys:** when no lane has its key, the race stops at once and names each variable, instead of printing an empty table and writing a report. Runs that write JSON, JUnit, SARIF or other report files still write them. When only some keys are missing, a note says which lanes will fail before the race starts.

### Added

- **Rate limit note:** when a lane loses rounds to HTTP 429, the terminal says how many and that the limit is on the account or key, not a model error.
- **Additive public library API (semver minor notice):** `RunMetrics::window_tokens` and `RunMetrics::reasoning_uncounted`.

### Fixed

- **Inflated tokens/s for reasoning models:** when a provider reports hidden reasoning tokens but no server time (OpenRouter, for example), those tokens were divided by only the time after the first visible word. Models that stream thinking without a count, such as Claude thinking and local models through Ollama, had the same problem. One-word answers showed over 200,000 tok/s and could win the race. Hidden tokens are now left out of tokens/s, goodput and TPOT in that case. Cost and token counts are unchanged. **If a CI baseline includes a reasoning model, record a new one:** its old tokens/s is too high, so `--baseline` can report a regression that did not happen.
- **Correct answers marked wrong:** `exact`, `contains` and `regex` checks now accept Unicode spaces such as U+202F where a plain space is expected. gpt-oss-120b writes `O(log n)` that way and failed the `coding` preset's Big-O prompt every time.
- **Studio timing bars:** time to first token was capped at 60% of the bar and finished lanes all had the same length. Bars now show the real split, and their length compares latency across lanes.
- **Shared Studio links** no longer cut the verdict off at 220 characters.

## [1.61.0] - 2026-12-31

First-run and trust release: `llmrace --demo` runs a race with no key, retired default models are replaced, and simulated numbers are no longer presented as reference results.

### Changed

- **Default models (`src/provider/spec.rs`):** several defaults had been shut down by their providers, so `llmrace anthropic groq` could fail with a valid key. New defaults: `openai`, `openai-responses` and `openrouter` use GPT-6 Luna (`gpt-4o-mini` stops on 2027-01-14), `anthropic` uses `claude-haiku-5-5`, `groq`, `cerebras` and `sambanova` use gpt-oss-120b, `together` uses `MiniMaxAI/MiniMax-M3.1-Flash`, `deepseek` uses `deepseek-flash`, `xai` uses `grok-4.20-0309-non-reasoning`, and `deepinfra` uses `Meta-Llama-3.1-8B-Instruct-Turbo`. **If a CI baseline relied on a default, pin the model (`provider=model`) or record a new baseline.**
- **Token-cap note:** the "reasoning models think first" note now also covers gpt-oss and Claude 5 and later.
- `--list` columns line up for long model names.
- **P-values below 0.001** print as `p < 0.001` instead of `p = 0.000` in the terminal, Markdown, SVG, and regression output.
- **README comparison table** rewritten against each project's current docs, with advice on when another tool fits better.

### Added

- **`llmrace --demo`:** an offline race with no key and no network. Three simulated lanes answer the `json-strict` preset, and the fastest one breaks the schema. Reports are tagged as simulated.
- Unknown provider names suggest the nearest match (`opnai` → `openai`).
- Built-in prices for the new default models. The `mistral-small-latest` input price is now $0.15.
- `llms.txt` and per-page docs entries in the sitemap.
- When every lane fails, the error names each API key that is not set.
- The weekly pricing audit also checks default models, and reports any that a provider no longer lists or that expire within 60 days.
- **Additive public library API (semver minor notice):** `demo::{lanes, PRESET, RUNS, TAG}`, `provider::thinks_by_default`.

### Fixed

- **GPT-6 requests** send `max_completion_tokens` and leave out sampling fields, as gpt-5 requests already did.
- **Claude 5 and later, and Opus from 4.7,** no longer receive `temperature` or `top_p`, on the Anthropic and Bedrock wires.
- **`--doctor` version check** always reported `could not parse crates.io response`, because the response had outgrown the 64 KiB read cap.
- **Install docs:** removed a winget command that could not work (`--manifest` needs a local path) and an npm package that is not published.
- **Simulated results shown as reference results:** the leaderboard now lists only measured runs (three simulated entries removed), the landing page shows a real Ollama vs llama.cpp race instead of made-up provider numbers, and the Studio's built-in scenarios, share cards, and links say "Simulated example".

## [1.60.0] - 2026-12-31

Leaderboard data-quality and install-channel release: `--local` now stamps chip + RAM onto hardware tags, community submissions require 5 measured rounds, podium scores are computed from the same rounded card metrics CI recomputes, a real Ollama vs llama.cpp M5 Pro seed landed, Scoop tracks 1.59.0, and a winget manifest is published in-repo. Binary- and community-facing only; no public library API, report schema, or `docs/schema.json` change.

### Changed

- **Host hardware auto-tag (`src/main/resolve.rs`):** `--local` and Studio `/api/meta` now prefer `Apple M5 Pro · 48GB · 18 cores` (chip + RAM + cores) over the previous `macos aarch64 · 18 cores` fallback. macOS reads `sysctl`; Linux reads `/proc/cpuinfo` and `/proc/meminfo`; other platforms keep the OS/arch/cores fallback. Labels stay within the 80-character `--tag` cap.
- **Leaderboard submission bar (`scripts/verify_leaderboard_submission.py`, `.github/ISSUE_TEMPLATE/hardware-shootout.yml`):** community entries now require at least 5 measured rounds (was 3), matching the README warning that a short run can pick the wrong model.

### Added

- **Windows winget manifest (`packaging/winget/`)** (#179): version/installer/locale manifests for the official `x86_64-pc-windows-msvc` zip, installable with `winget install --manifest …`.
- **Engine-vs-engine leaderboard seed (`benchmarks/submissions/apple-m5-pro-48gb-ollama-vs-llama-cpp-coding.json`):** real measured `llama3.2:3b` race, llama.cpp vs Ollama, on Apple M5 Pro 48GB, produced by `scripts/submit.sh`.

### Fixed

- **Leaderboard podium rounding (`scripts/verify_leaderboard_submission.py`):** submission scores are now computed from the same rounded TTFT/p95/goodput values stored on the card. A real Ollama vs llama.cpp race previously stored `69.0` and failed CI recompute at `68.8`.
- **Scoop manifest (`packaging/scoop/llmrace.json`):** bumped from stale 1.57.0 to 1.59.0 with the matching release SHA-256.
- **`scripts/submit.sh`:** auto-detects chip + RAM when `HARDWARE` is omitted and stamps `--tag` onto the race so the card and leaderboard label match.

## [1.59.0] - 2026-12-27

Community flywheel and contributor-quality release: core module decomposition (#158), one-command contributor checks with devcontainer, patch-coverage gating, one-command leaderboard submission (`scripts/submit.sh`), two new real Apple M5 Pro leaderboard shootouts, and the contributor ladder with a 48h review SLA. Binary- and community-facing only; no public library API, report schema, or `docs/schema.json` change.

### Changed

- **Core module decomposition (#158, `src/main.rs`, `src/mcp.rs`):** extracted provider/profile resolution and run-config building into `src/main/resolve.rs`, CLI unit tests into `src/main/tests.rs` (CLI root 2,639 → 1,113 lines), and MCP tool JSON Schemas / typed argument parsing / unit tests into `src/mcp/schema.rs`, `src/mcp/args.rs`, `src/mcp/tests.rs` (MCP root 2,551 → 867 lines). Zero behavior or API change; all existing tests pass unchanged.

### Added

- **One-command contributor gate (`scripts/check.sh`, `.devcontainer/devcontainer.json`):** runs the exact CONTRIBUTING check list (fmt, clippy x2, tests, doctests, rustdoc, schema diff, contracts) with a `--fast` iteration mode; devcontainer provides Rust 1.89 + Python 3.11.
- **Patch coverage (`codecov.yml`, `.github/workflows/coverage.yml`):** Codecov patch status targets 80% of changed lines; CI publishes per-module coverage snapshot/hotspot artifacts for `bench`, `judge`, `import`, `report`, `regression`, `score`.
- **One-command leaderboard submission (`scripts/submit.sh`):** races local engines on a canonical preset, verifies `request_sha256`, writes `benchmarks/submissions/<slug>.json`, syncs the leaderboard index, and prints exact fork/branch/PR commands (`--dry-run` previews).
- **Seeded leaderboard shootouts (`benchmarks/submissions/`):** real measured Apple M5 Pro 48GB Ollama entries for the `reasoning` and `json-strict` presets (`llama3.2:3b` vs `qwen2.5:3b`, `-n 5`), produced by dogfooding `scripts/submit.sh`; leaderboard now indexes 3 community submissions.
- **Contributor ladder (`docs/contributing/good-first-issues.md`, `scripts/create_good_first_issues.sh`, `.github/labeler.yml`, `.github/workflows/welcome.yml`):** 10 scoped rungs (data → small code → maintainer-paired deep code) each with named acceptance tests, rung labels, path-based PR labeling, first-time-contributor welcome restating the **48h first-response SLA** now published in `CONTRIBUTING.md`.
- **Launch cadence (`docs/launch/launch-kit.md`):** monthly themed shootout and 24h launch-day race playbooks plus the maintainer-only unblocker checklist (gh re-auth, npm token, Bedrock/Vertex credentials); launch claims refreshed to v1.59.0.

### Fixed

- **Leaderboard submission id collisions (`scripts/verify_leaderboard_submission.py`):** submission ids now include the preset (`community-<hardware>-<preset>-<date>`); previously two presets raced on the same hardware on the same day produced duplicate ids and failed `--sync-leaderboard`. Found by dogfooding `scripts/submit.sh`; regression test covers the id shape.

## [1.58.0] - 2026-12-26

Native Multimodal Vision Benchmarking (`--image` + JSONL `images` across CLI, Rust `Race`, Python SDK, MCP stdio, and all 9 streaming `Wire` variants, #156), Fork-to-Leaderboard contributor PR pipeline (`benchmarks/submissions/` + verified `@contributor` badges), Apple Silicon local engine shootout guide (#181), Windows Scoop manifest and `mise` install docs (#179), refreshed built-in pricing verification (#177), and automated zero-secret GitHub OIDC publishing to the Official MCP Registry. Additive minor library additions (`llmrace::image`, `WorkloadPrompt::images`, `BenchConfig::images`, `CompletionRequest::images`, `Race::{image, images}`, `report::request_sha256_with_images`, `util::read_regular_bytes_bounded`); no report schema or `docs/schema.json` change.

### Added

- **Additive public library API (semver minor notice):**
  - `util::read_regular_bytes_bounded`
  - `image::{ImageMediaType, ImageAttachment, validate_prompt_images, MAX_IMAGE_BYTES, MAX_BASE64_BYTES, MAX_IMAGES_PER_PROMPT, MAX_TOTAL_IMAGE_BYTES, MAX_WORKLOAD_IMAGE_BYTES}`
  - `workload::WorkloadPrompt::{images, with_image, with_images}`
  - `bench::BenchConfig::images`, `provider::CompletionRequest::images`, `race::Race::{image, images}`
  - `report::request_sha256_with_images`
- **Native Multimodal Vision Benchmarking (`src/image.rs`, `src/workload.rs`, `src/provider/request/`, `src/bench/`, `src/race.rs`, `src/report/`, `src/main.rs`, `src/mcp.rs`, `python/llmrace/api.py`, `examples/workloads/vision-ui-qa.jsonl`)** (#156, #203):
  - Added repeatable CLI `--image <PATH_OR_DATA_URI>` and per-prompt JSONL workload `"images"` supporting PNG, JPEG, WebP, and GIF (up to 8 images / 5 MiB each / 20 MiB per prompt / 64 MiB unique per workload) with magic-byte + positive-dimension verification, strict canonical RFC 4648 base64 validation, workload-directory containment (`O_NONBLOCK | O_NOFOLLOW` symlink-escape protection), and scheme/UNC rejection
  - Encoded multimodal user turns natively across all 9 `Wire` variants (`OpenAiCompat` & `Cohere` `image_url`, `OpenAiResponses` plain-string `input_image`, `Anthropic` base64 `image` blocks, `Gemini`/`Vertex` `inlineData`, `Bedrock` Converse `image.source.bytes`, `Ollama` raw base64 `images`, and offline `Mock`), stripping images on `WarmupMode::ConnectionProbe` warmups and mixing image digests into OpenAI `prompt_cache_key`
  - Preserved text-only `request_sha256` and `experiment_sha256` byte-for-byte while hashing `(media_type, raw_bytes_sha256)` on vision runs (so file paths and `data:` URIs match identically in `--baseline` CI gates) with zero base64 leakage across reports, `Debug`, errors, or history; wired Python `race()`/`gate()` `images=[...]` and data-URI-only MCP `"images"` on `llmrace_race` / `llmrace_gate`
- **Fork-to-Leaderboard contributor PR workflow (`scripts/verify_leaderboard_submission.py`, `benchmarks/submissions/`, `docs/site/leaderboard/`, `CONTRIBUTING.md`)** (#202):
  - Added `--contributor`, `--write-submission`, `--sync-leaderboard`, and `--check-leaderboard` (enforced in CI via `tests/test_leaderboard_submission.py`), verified GitHub `@contributor` badges on leaderboard cards, a Fork & Open PR call-to-action, and a real measured Apple M5 Pro 48GB Ollama coding shootout (`benchmarks/submissions/apple-m5-pro-ollama-coding.json`)
- **Distribution & local guides (`packaging/scoop/llmrace.json`, `docs/guide/local-apple-silicon.md`, `docs/guide/getting-started.md`, `README.md`)** (#179, #181, #202):
  - Added a Windows Scoop manifest with `autoupdate` and `mise use -g ubi:dfbustosus/llmrace` installation instructions
  - Published the [Local Apple Silicon Shootouts](docs/guide/local-apple-silicon.md) guide covering MLX, `llama.cpp`, and Ollama setup, cold-start warmup traps, and `--repeat`

### Changed

- **Built-in pricing & packaging (`src/cost.rs`, `scripts/audit_pricing.py`, `Cargo.toml`)** (#177, #202):
  - Refreshed `PRICING_AS_OF` to `2026-12-26` after first-party verification and added `FIRST_PARTY_CATALOG_EXEMPTIONS` for `openai/gpt-5-nano` cached input pricing
  - Excluded `packaging/**` and `benchmarks/**` from crates.io tarballs and updated `tokio` (`1.55.0`), `thiserror` (`2.0.24`), and `libc` (`0.2.192`) (#199, #200, #201)

### Documentation & CI

- **Automated Official MCP Registry publishing & release hardening (`.github/workflows/docker.yml`, `.github/workflows/release.yml`, `.github/workflows/ci.yml`, `.github/workflows/docs.yml`)** (#198, #202, #203):
  - Added a checksum-pinned `mcp-registry` job in `docker.yml` (`needs: [resolve, merge]`) that publishes `server.json` to the Official MCP Registry via zero-secret GitHub OIDC after each release
  - Moved npm `continue-on-error: true` to the step level (preventing non-blocking npm 2FA failures from marking commit check-runs red), moved `aarch64-apple-darwin` release builds to `macos-15-intel`, and upgraded `actions/setup-node` to `@v7`

## [1.57.0] - 2026-12-25

Studio-grade post-race terminal dashboard (Welch verdict banner, interactive Podium weighting presets, `$/pass vs Accuracy` Pareto scatter toggle, and inline `--slo` breach indicators), composite Podium ranking and SLO breach badges on `--card` SVGs, refreshed OpenRouter built-in pricing, one-click Cursor/VS Code MCP install links, and CI/release workflow hardening. Additive minor library additions (`LaneUpdate::summary`, `Tui` post-race builders/toggles, `SvgCardOptions::slo_breaches`); no report schema or `docs/schema.json` change.

### Added

- **Additive public library API (semver minor notice):**
  - `bench::LaneUpdate::summary` (`Option<Arc<LaneSummary>>`, attached on terminal `finished: true` updates with O(1) clone)
  - `tui::Tui::{with_weights, with_slo, cycle_weights, active_weight_label, toggle_scatter_mode, scatter_mode_label}`
  - `report::SvgCardOptions::slo_breaches` (forwards evaluated `--slo` breaches onto `--card` SVGs in CLI, library `RaceOutcome`, and Web Studio)

### Changed

- **Studio-grade post-race TUI (`src/tui.rs`, `src/tui/{palette,results,render}.rs`, `src/bench/{metrics,engine}.rs`, `src/run/collect.rs`)**:
  - Terminal `LaneUpdate` events now deliver each lane's authoritative `Arc<LaneSummary>` so finished lanes show exact goodput, `p95`, `±CI95`, `pass ok/n`, `$/pass` (or `$/run`), and reasoning thinking time inline
  - Adds a cached post-race results view with Welch significance `Verdict:` banner, dynamic summary tiles (`Best Goodput`, `Lowest TTFT`, `Top Accuracy` / `Shortest p95`, `Best $/pass`), interactive Composite Podium (`w` cycles `Balanced`/`Speed`/`Low TTFT`/`Value` + custom `--weights`), interactive Pareto scatter plot toggle (`p` switches `TTFT vs Goodput` ↔ `$/pass vs Accuracy`), and inline `--slo` breach indicators (omitting judge-dependent SLO rules when `--judge` runs post-TUI)
  - Hardens cross-platform key handling (`KeyEventKind::Press`) and bounds interactive post-race hold extension to a hard 5-minute ceiling
  - Decomposes `src/tui.rs` into focused `src/tui/{palette,results,render}.rs` submodules with zero public API breaks

- **Share card podium & SLO reconciliation (`src/report/svg.rs`, `src/report/pr_comment.rs`, `src/score.rs`, `src/gates.rs`, `src/race.rs`, `src/run/reports.rs`, `src/ui/runner.rs`)** (#191):
  - Single-variant `--winner --card` SVGs now rank successful rows by composite PODIUM score (`PODIUM ▼`) so row `#1` never contradicts a higher PODIUM score on row `#2`; multi-variant `--sweep` cards keep goodput ordering (`PODIUM`)
  - Lanes breaching `--slo` (such as `min_task_pass_rate`) are demoted below SLO-compliant lanes, marked with a red `SLO` badge (never highlighted green), and accompanied by a sanitized card-level SLO failure banner covering global and omitted-lane breaches
  - Fixed `find_score_for_lane` so partial provider failures and sweeps never drop a lane's podium score, and filtered non-finite podium scores before sorting
- **OpenRouter built-in pricing (`src/cost.rs`)**: refreshed `openrouter/deepseek/deepseek-chat` and `openrouter/meta-llama/llama-3.3-70b-instruct` against the OpenRouter models API as of 2026-12-24 (#180); `PRICING_AS_OF` remains `2026-11-20` for first-party rows

### Fixed

- **`--repeat` terminal summary (`src/run/repeat.rs`)**: the goodput column header was two characters wider than its column, which pushed the next header out of line

### Documentation & CI

- **README & MCP guide (`README.md`, `docs/guide/mcp-and-rust-api.md`, `docs/demo-tui.gif`, `docs/demo-tui.tape`)**: refreshed terminal demo GIF on real local Ollama models showcasing the post-race Studio TUI (Welch verdict, SLO breach badge, interactive Podium weights) plus `--repeat 3`, and added one-click **Install in Cursor** / **Install in VS Code** (+ Insiders) and **Official MCP Registry** (`io.github.dfbustosus/llmrace`) badges with zero-install `uvx llmrace --mcp` recipes (#149)
- **GitHub Actions reliability (`.github/workflows/ci.yml`, `.github/workflows/release.yml`)**: added workflow `concurrency` cancellation on superseded PR runs and consolidated macOS CI onto a single `macos-15-intel` job (default + `--features sqlite`) plus `macos-15-intel` for `x86_64-apple-darwin` releases (#195, #196)

## [1.56.0] - 2026-12-24

A redesigned live terminal race view and a fix for finished-lane numbers in it, contributed by @joshka (#184). Binary-only change: no public library API, report schema or `docs/schema.json` change.

### Changed

- **Live TUI (`src/tui.rs`)**: restyled after the web Studio, with TTFT/generation bars on a shared time axis, summary tiles, standings by raw tok/s, and a TTFT vs tok/s chart on terminals with room for them; falls back to the terminal's 16 colors when truecolor is not advertised

### Fixed

- **Finished lanes in the live TUI (`src/tui.rs`)**: show the average tokens, TTFT and tok/s of all rounds, with tok/s over the same kind of generation window as the report (widened to the server-reported time when longer); previously the average latency was shown beside the last round's values, which leader-first sorting also used

## [1.55.0] - 2026-12-24

Run-to-run spread reporting (`--repeat N`), a PASS column on the Rust share card, search-engine discoverability for the project site, and Markdown-report hardening. Binary and report additions only: no public library API, report schema or `docs/schema.json` change.

### Added

- **`--repeat N` (`src/run/repeat.rs`, `src/main.rs`)**: runs the whole race N times (2..=20) sequentially and writes a Markdown summary of each lane's median and min-max goodput, latency and TTFB across runs, how often each lane was fastest, task pass totals, and a caution when a lane's goodput varied 1.5x or more. Descriptive only (no significance claim); prints the planned request count to stderr before starting, refuses more than 50,000 planned requests, exits 1 when interrupted or any run had every lane fail, and is rejected together with gates, `--judge`, `--record`, `--duration`, structured report formats and other run modes (including values supplied by a profile). Binary-only: no library API, report schema or `docs/schema.json` change
- **Share card PASS column (`src/report/svg.rs`)**: the Rust `--card` podium layout now shows a per-lane `PASS ok/n` column (red when a lane failed tasks) whenever the card has a podium and task data
- **Site discoverability (`docs/site/`)**: `robots.txt`, `sitemap.xml`, canonical links and `SoftwareApplication` JSON-LD on the landing page and leaderboard

### Fixed

- **Markdown/terminal hardening (`src/util.rs`, `src/run/collect.rs`, `src/report/markdown.rs`, `src/report/pr_comment.rs`)**: `md_escape_cell` now escapes backslashes first so a trailing `\\` cannot neutralise the escaped pipe and split a table cell, and drops Unicode BiDi controls like `sanitize_control_chars` does; live lane progress lines strip control characters from lane names and error text; prompts, variant names, lane names and metric ids rendered in code spans now use `md_code_span` (escapes are literal inside code spans, so backticks could previously break out and backslashes would have doubled)
- **MCP Registry ownership markers (`python/make_wheel.py`, `docker/Dockerfile`, `docker/Dockerfile.scratch`, `tests/contracts.py`)**:
  - Added the `mcp-name: io.github.dfbustosus/llmrace` marker to the PyPI wheel description and the `io.modelcontextprotocol.server.name` label to both Docker images so `mcp-publisher publish` can verify ownership of the `server.json` PyPI and OCI packages (neither was verifiable on `v1.54.0`; PyPI metadata is immutable per version, so this first ships in v1.55.0), and added a contract test so the markers cannot regress

## [1.54.0] - 2026-12-19

One-command local LLM hardware shootouts (`llmrace --local`), one-command hardened CI gate scaffolding (`llmrace --init-ci`), RFC-4180 CSV evaluation workload importer (`--import-workload --import-format csv`), custom team/self-hosted pricing (`--price-file <TOML|JSON>` & `[pricing]` in `llmrace.toml`) with scoped `PriceBook` threading & automated weekly pricing freshness audit, zero-backend interactive Studio `#share=v1.` permalinks, geometric vector brand identity & Product Landing Page + verified Community Open LLM Leaderboard (`https://dfbustosus.github.io/llmrace/`), redesigned Web Studio & `--card` telemetry SVGs, and `ubuntu:24.04` Docker base CVE hardening.

### Added

- **Additive public library API (semver minor notice):**
  - `import::ImportFormat::Csv` (RFC-4180 CSV workload format variant)
  - `import::MAX_CSV_COLUMNS` (`256`-column safety bound)
  - `cost::{MAX_PRICE_FILE_BYTES, MAX_PRICE_ENTRIES, MAX_PRICE_KEY_LEN, MAX_RATE_PER_MILLION_USD}`
  - `cost::TokenRates::{validate, Deserialize}` (shorthand `"in:out[:cached[:write[:write_1h]]]"` or structured table `{ input, output, cache_read?, cache_write?, cache_write_1h? }`)
  - `cost::PriceBook::{len, is_empty, merge, from_toml_str, from_json_str, load_file}`
  - `config::Config::{pricing, is_empty, price_book}`
  - `recommend::build_profiles_with_price_book`, `tui::Tui::with_price_book`
- **Custom Price Tables (`--price-file <TOML|JSON>` & `[pricing]` in `llmrace.toml`) & Scoped `PriceBook` Threading (`src/cost.rs`, `src/config.rs`, `src/main.rs`, `src/modes.rs`, `src/ui/`, `src/mcp.rs`, `src/judge.rs`, `src/tui.rs`, `src/recommend.rs`, `src/doctor.rs`, `src/util.rs`)**:
  - Added `--price-file <PATH>` (TOML or JSON, wrapped `[pricing]` or flat `provider/model` map, 1 MiB / 4,096-entry bounds, streaming duplicate & case-collision rejection, `MAX_RATE_PER_MILLION_USD` overflow guard, secret-safe redacted parse errors) and `[pricing]` in `llmrace.toml` with deterministic precedence (`built-in` < `llmrace.toml [pricing]` < `--price-file` < `--price`)
  - Eliminated process-global `set_rate_overrides` calls in the CLI binary by threading a scoped `PriceBook` across standard races (including bare auto-detect, `--local`, and `--endpoint`), `--suite`, `--watch`, `--ramp`, `--ramp-rps`, `--ui`, `--recommend`, `Tui`, `judge::grade_summaries`, and startup-loaded `--mcp` (strictly keeping custom `[providers]` isolated from MCP), with parent-provider alias fallback (`openai-responses/` → `openai/`, `vertex/` → `gemini/`) on user overrides and `--doctor` pricing-only config reporting
- **Automated Weekly Pricing Freshness Audit (`scripts/audit_pricing.py`, `.github/workflows/pricing-audit.yml`, `tests/test_audit_pricing.py`, `.github/workflows/ci.yml`)**:
  - Added a zero-dependency stdlib Python audit comparing `src/cost.rs` built-in rates and `PRICING_AS_OF` against OpenRouter's public catalog every Monday (strict HTTPS-only allowlist, redirect blocking, 10 MiB & 30s deadline caps, `src/cost.rs` parser self-check, CommonMark Markdown/BiDi sanitization, and bot-owned GitHub Issue upsert on drift), tested offline cross-platform in CI
- **One-Command Local LLM Hardware Shootout (`--local`, `src/main.rs`, `src/ui/api.rs`)**:
  - Added `--local` to auto-discover all listening local inference servers (`ollama`, `mlx`, `llamacpp`, `vllm`, `sglang`, `lmstudio`), auto-stamp host hardware (`os arch · N cores`) into `--tag` when no explicit `--tag` is supplied, and optionally combine with explicit cloud lanes (e.g. `llmrace --local openai --winner --card`) for local-vs-cloud shootouts
  - Deduplicated host hardware summary detection into shared `host_hardware_label()` used by both `--local` and Studio `GET /api/meta`
- **One-Command CI Gate Scaffolding (`--init-ci`, `src/modes.rs`, `src/main.rs`, `tests/cli.rs`, `docs/guide/ci-gates.md`)**:
  - Added `--init-ci` (mutually exclusive with `--init` and `--ui`) generating a hardened `.github/workflows/llmrace-gate.yml` using `dfbustosus/llmrace-action@v1` (`contents: read`, `pull-requests: write`, `concurrency:` deduplication, `timeout-minutes: 15`, `persist-credentials: false`, sticky PR comments), automatically targeting detected configured cloud providers using `${{ secrets.<ENV> }}` references only (never reading or writing secret values) with offline `mock` fallback, and refusing to overwrite existing files or symlinks
- **RFC-4180 CSV Workload Importer (`src/import.rs`, `src/modes.rs`, `src/main.rs`, `tests/cli.rs`, `docs/guide/workloads-and-evals.md`)**:
  - Added zero-dependency bounded RFC-4180 CSV parsing (`ImportFormat::Csv`, `--import-format csv`, and `ImportFormat::Auto` detection) with `MAX_CSV_COLUMNS = 256`, `MAX_IMPORT_BYTES = 8 MiB`, and `MAX_IMPORT_PROMPTS = 4,096`, supporting UTF-8 BOM, quoted commas, `""` escapes, CRLF/LF/bare-CR line endings, multiline quoted prompts, flexible header aliases (`prompt|question|input|instruction`, `expect|expected|answer|target`, `match|mode`, `id`, `system`, `rubric`), and canonical `workload::parse` validation
- **Zero-Backend Interactive Studio Share Links (`#share=v1.`) & ROI Card Banner Sync (`web/src/lib/share.ts`, `web/src/lib/export.ts`, `web/src/components/{ShareCardModal,VerdictHeader,RoiSimulator}.tsx`, `web/src/App.tsx`)**:
  - Added 1-click **Share Link** buttons in Studio's Verdict Header and Share Card Modal that encode a strictly allowlisted, zero-PII metrics snapshot (no raw prompts, responses, tool args, or judge rationales; 12 KiB cap; fail-closed `sanitizeReport()` decoding) into a `#share=v1.<base64url>` Playground permalink
  - Synced the ROI simulator volume (`Off` / `100k` / `1M` / `10M` req/mo) into both `Studio Card` 2× PNG/SVG exports (matching Rust's quality/variant honesty rules) and `CLI --card SVG` server exports (`POST /api/export/card`)
- **Brand Identity, Product Landing Page, Open LLM Leaderboard & Telemetry Card Redesign (`docs/assets/`, `docs/site/`, `docs/social-preview.png`, `src/report/svg.rs`, `web/`, `.github/workflows/docs.yml`)**:
  - Created custom dark/light geometric vector banners (`docs/assets/banner-{dark,light}.svg`), telemetry favicon, and 1280×640 `docs/social-preview.png` with full Open Graph and Twitter Card metadata
  - Launched the Product Landing Page (`https://dfbustosus.github.io/llmrace/`) with an interactive 6-channel install switcher and replayable telemetry hero, the filterable Open LLM Leaderboard (`https://dfbustosus.github.io/llmrace/leaderboard/`) with real `#share=v1.` deep links and 1-click CLI reproduction, and mdBook documentation at `/docs/` with zero-JS legacy redirect stubs
  - Redesigned Rust `--card` SVGs (`src/report/svg.rs`) and Studio 2× PNG/SVG exports (`web/src/lib/export.ts`) with obsidian row cards, smart aggregator labels (`claude-haiku-4.5` / `openrouter · anthropic`), `--sweep` `[variant]` parity, concise Welch significance verdicts, Pareto Optimal Zone shading, and persistent completed `LiveTrack` telemetry
- **Verified Community Hardware Leaderboard Pipeline (`.github/ISSUE_TEMPLATE/hardware-shootout.yml`, `scripts/verify_leaderboard_submission.py`, `.github/workflows/leaderboard-verify.yml`, `tests/test_leaderboard_submission.py`, `.github/workflows/ci.yml`)**:
  - Added a GitHub Issue hardware-shootout submission template and automated verifier workflow validating canonical `request_sha256` preset digests across all 6 presets (`max_tokens` + default sampling), exact `score.rs` harmonic-penalty podium math, safely synthesized `cli_command` and allowlisted `#share=v1.` links, CommonMark Markdown/table injection and secret/NaN/mock defenses, and sticky bot comment upserts (`<!-- llmrace-leaderboard-verify -->`), tested cross-platform in CI

### Fixed

- **Docker base image CVE mitigation (`docker/Dockerfile`)**:
  - Upgraded `ubuntu:24.04` base packages (`apt-get upgrade -y`) in the runtime image stage to clear `libc-bin` CVEs flagged by Trivy scans

## [1.53.0] - 2026-12-12

Interactive local Web Studio (`llmrace --ui`) & zero-install public Browser Playground (`https://dfbustosus.github.io/llmrace/studio/`), hardware/environment badges (`--tag`) & quality-honest monthly production ROI projections (`--monthly-requests`), interactive pure-HTML Outputs & Judge Diff explorer, production LiteLLM router YAML export (`--recommend --export litellm`), scoped `@dfbustosus/llmrace` npm wrapper, Windows 1 MiB stack-safety fix, and `serde` / `serde_json` supply-chain refresh.

### Added

- **Additive public struct fields & report APIs (semver minor notice):**
  - `bench::LaneSummary::cost_per_request_usd`
  - `report::PrCommentOptions::{tag: Option<&'a str>, monthly_requests: Option<u64>}`
  - `report::{SvgCardOptions, svg_card_with_options, HtmlReportOptions, html_report_with_options, MonthlyRoiRow, MonthlyRoiSummary, monthly_roi, parse_monthly_requests, normalize_tag, format_volume, format_monthly_usd, tag_note, MAX_MONTHLY_REQUESTS, MAX_TAG_CHARS}`
  - `race::RaceOutcome::{svg_card_with_options, monthly_roi}`
- **Hardware/Environment Badges (`--tag`) & Monthly Production ROI Projections (`--monthly-requests`) (`src/report/roi.rs`, `src/report/{svg,html,pr_comment,mod}.rs`, `src/race.rs`, `src/run/`, `src/main.rs`, `src/ui/`, `web/`)**:
  - Added `--tag <LABEL>` (validated & control-char-sanitized, max 80 chars, escaped per output format) to stamp hardware or cloud environment pills onto shareable `--card` SVGs, `--html` reports, `--pr-comment` Markdown, Markdown reports, and Studio's `CLI --card SVG` exporter (`POST /api/export/card`)
  - Added `--monthly-requests <N>` (accepts integers or `k`/`m`/`b` shorthand such as `100k`, `1m`, `2.5m`, capped at `1e12`) computing quality-honest monthly/annual spend & migration ROI across priced successful lanes (never recommending a cheaper low-accuracy lane over a top-pass-rate lane), rendered across terminal output, Markdown, HTML, SVG `--card`, and `--pr-comment`
- **Public Zero-Install Browser Playground, Multi-Scenario Showcase & Frontend Test Gate (`.github/workflows/docs.yml`, `.github/workflows/ci.yml`, `web/`, `src/ui/api.rs`)**:
  - Deployed the standalone interactive Studio Playground to GitHub Pages (`https://dfbustosus.github.io/llmrace/studio/`) alongside the mdBook documentation, featuring three curated shootouts (**Frontier Coding**, **Reasoning & Thinking Split**, and **Local Apple Silicon: MLX vs Ollama vs llama.cpp**), URL-hash deep linking (`#scenario=local-apple-silicon`, `#tab=compare`), 7-day sample history + LiteLLM router preview, client-side `race.json` drop-in inspection, and a 1-click **Run Locally** install modal
  - Added automated Node unit test suite (`web/tests/studio.test.ts`, zero new npm packages) covering `score.rs` parity, hostile `race.json` sanitization, CLI/GitHub Action injection hardening, and regression diffs, plus a dedicated `web-studio` CI job enforcing TypeScript checks, unit tests, and zero drift on embedded `src/ui/assets/` (now sharing single-source `web/public/favicon.svg`)
- **Scoped npm Package Migration (`npm/`, `tests/contracts.py`, `README.md`, `docs/`)**:
  - Migrated the npm wrapper from the already-occupied unscoped `llmrace` name to `@dfbustosus/llmrace` (with `@dfbustosus/llmrace-<os>-<arch>` platform packages) and enforced the scoped manifest contract in `tests/contracts.py`

- **Interactive Local Web Studio (`llmrace --ui`, `src/ui/`, `web/`, `src/main.rs`, `src/sqlite.rs`, `tests/ui.rs`)**:
  - Added `--ui` (with `--ui-port <PORT>` defaulting to `7878` and `--no-open`) launching an embedded, zero-external-crate, `#![forbid(unsafe_code)]`, `#[deny(clippy::unwrap_used)]` loopback-only (`127.0.0.1`) HTTP/1.1 + SSE Web Studio directly from the single static binary (feature-gating `tokio/net` and `tokio/io-util` strictly under `cli` so `--no-default-features` library builds stay lean), plus additive read-only `sqlite::load_recent_readonly()` for bounded history queries without creating missing databases
  - Hardened transport & isolation: strict `Host` / same-origin `Origin` / `Sec-Fetch-Site` validation, OS CSPRNG 256-bit `X-Llmrace-Token` authentication required on all `/api/*` endpoints (streamed via `fetch()` + `ReadableStream`, zero query-string tokens), strict self-only CSP (`default-src 'none'; script-src 'self'; style-src 'self'`, zero `'unsafe-inline'`), sandboxed `/favicon.svg`, CORP/COOP headers, `Connection: close`, 16 KiB header / 64 KiB body / 10s read / 5s SSE write bounds, 32-connection & 4-SSE semaphores, combined 512-call / 256-judge / 8192-thinking-token caps, built-in/configured provider allowlist, and redacted custom provider metadata
  - Modular React 19 + TypeScript + Tailwind CSS v4 + Lucide frontend (`web/`, compiled into `src/ui/assets/{index.html,app.js,app.css}` — 112 KB gzipped total, zero runtime CDN dependencies; `web/**` and `docs/studio-preview.png` excluded from crates.io tarballs): 1-click 4-model interactive showcase (zero API keys), concurrent local-daemon detection (`ollama`, `vllm`, `sglang`, `mlx`, `lmstudio`, `llamacpp`), live SSE race track with dual-phase TTFT/decode bars & sparklines, interactive decision weight sliders (exact `score.rs` goodput & sweep-variant parity), interactive SVG Pareto frontier (`TTFT vs Goodput` & `$/pass vs Accuracy`) with hover crosshairs, stacked Latency Decomposition + 95% CI whiskers & p95 markers, Production Cost & Migration ROI Simulator, sortable telemetry matrix, side-by-side Prompt × Model Output & Judge Diff inspector, offline `baseline.json` vs `candidate.json` Regression Diff workbench, customizable **2× Retina PNG** & sandboxed SVG Shareable Race Card Designer, hardened CLI / GitHub Action / LiteLLM YAML generators, History & Router tab, dark/light theme toggle, and drag-and-drop `race.json` inspection
- **Supply-chain lockfile refresh (`Cargo.lock`, `fuzz/Cargo.lock`)**:
  - Updated `serde` / `serde_core` / `serde_derive` `1.0.229 → 1.0.230` (yanked crate) and `serde_json` `1.0.154 → 1.0.157` (`RUSTSEC-2026-0649`, `RUSTSEC-2026-0650`, `RUSTSEC-2026-0659`) across both root and fuzz lockfiles so `cargo-deny` stays green
- **Interactive HTML Outputs & Judge Diff Inspector (`src/bench/engine.rs`, `src/report/html.rs`)**:
  - Captured bounded per-round response previews (up to 2 KiB per run, capped at the first 50 measured rounds per lane, strictly `#[serde(skip)]` so `race.json` and `docs/schema.json` stay unchanged)
  - Embedded a zero-JavaScript, pure-HTML/CSS side-by-side **Outputs & Judge Diff** section inside `race.html` with collapsible round cards (capped at 40 rounds), pure-CSS `All` / `Failed only` / `Passed only` filter toggles, tool call previews, and `--judge` score + rationale badges (100% HTML-escaped)
- **Production LiteLLM router export (`src/recommend.rs`, `src/modes.rs`, `src/main.rs`)**:
  - Added `recommend::render_litellm_config()` and CLI `--recommend --export litellm [--out litellm_config.yaml]`, ranking recorded history by task pass rate, reliability, goodput, and latency, and generating a YAML-safe LiteLLM `model_list` + `router_settings` fallback chain referencing `os.environ/<VAR>` (never raw secrets)
- **Zero-key onboarding & visual documentation (`src/main.rs`, `README.md`, `docs/sample-card.svg`, `docs/guide/benchmarks.md`, `.github/workflows/benchmark-index.yml`, `docs/launch/submissions.md`)**:
  - Upgraded the zero-provider error into a crisp first-run onboarding guide pointing straight to `llmrace mock mock --preset coding --winner --card`, local servers, and `llmrace --doctor`
  - Embedded a real `llmrace --card` SVG preview (`docs/sample-card.svg`) and sticky PR comment preview in `README.md`, launched the reproducible [Open LLM Benchmark Index](docs/guide/benchmarks.md) + weekly `.github/workflows/benchmark-index.yml` workflow, and added external directory submission templates in `docs/launch/submissions.md`

### Fixed

- **Windows 1 MiB stack overflow on `--completions` / `--man` (`src/main.rs`, `src/modes.rs`)**:
  - Parsed `Cli` synchronously on a clean stack before starting the Tokio runtime, heap-boxed the `dispatch` async future (`Box::pin`), and passed the prebuilt `clap::Command` into `modes::completions` / `modes::man` so `Cli::command()` is never reconstructed inside the async dispatch stack frame

## [1.52.0] - 2026-12-06

Shareable SVG race cards (`--card`) & HTML Pareto frontier charts, sticky GitHub PR comment renderer (`--pr-comment`), curated built-in benchmark presets (`--preset`), long-context prefill & cache scaling sweeps (`--context-tokens`), external eval importers (`--import-workload`), built-in `sglang`/`mlx` local providers, typed Python SDK (`llmrace.race`/`gate`/`assert_gate_passes`), `npx llmrace` npm wrapper, `install.sh`/`install.ps1`/`flake.nix`, MCP Registry `server.json`, and GitHub Pages mdBook documentation.

### Added

- **Additive public struct fields (semver minor notice):**
  - `config::Profile::preset: Option<String>`
  - `suite::SuiteEntry::preset: Option<String>`
- **Long-context prefill & cache scaling sweeps (`src/context.rs`, `src/main.rs`)**:
  - Added `llmrace::context` (`parse_sizes`, `format_size_label`, `build_prompt`, `build_variants`, capped at `256_000` tokens / `16` levels) and CLI `--context-tokens <SIZES>` (e.g. `1k,4k,16k`), running deterministic synthetic context prompts as named variants (`ctx-1k`, `ctx-4k`, `ctx-16k`) compatible with `--prompt-cache`, `--warmup-mode probe`, HTML/SVG/PR-comment reports, and `--baseline` gates
- **External eval workload importers (`src/import.rs`, `src/modes.rs`, `src/main.rs`)**:
  - Added zero-dependency `llmrace::import` (`ImportFormat`, `import_str`, `import_file`, `to_jsonl`) and CLI `--import-workload <FILE>` / `--import-format <auto|promptfoo|openai-evals|huggingface>` converting Promptfoo (YAML/JSON), OpenAI Evals (JSONL), and HuggingFace Datasets (JSONL) into validated `llmrace` JSONL workloads
- **Multi-channel installers (`install.sh`, `install.ps1`, `flake.nix`)**:
  - Added SHA-256-verified POSIX shell and Windows PowerShell installers plus a Nix `flake.nix` (`nix run github:dfbustosus/llmrace`), excluded from crates.io tarballs
- **Typed Python SDK & `pytest` gate helper (`python/llmrace/`, `python/make_wheel.py`, `tests/contracts.py`)**:
  - Added zero-dependency PEP 561 typed Python API (`llmrace.race()`, `llmrace.gate()`, `llmrace.assert_gate_passes()`, `llmrace.doctor()`, `llmrace.presets()`, `llmrace.providers()`, and dataclasses `RaceResult`, `LaneResult`, `SloBreach`, `DoctorCheck`, `LlmRaceError`) bundled directly into every PyPI wheel alongside `uvx llmrace`
- **`npx llmrace` npm wrapper & MCP Registry manifest (`npm/`, `server.json`, `.github/workflows/release.yml`)**:
  - Added thin platform-binary npm wrapper (`npm/llmrace/`) and SHA-256-verified multi-target packager (`npm/make_packages.py`) wired into `release.yml` (gated on `NPM_TOKEN`)
  - Added official MCP Registry `server.json` manifest and quick setup snippets for Claude Code, Cursor, Windsurf, and VS Code
- **Curated built-in benchmark presets (`src/presets.rs`, `src/config.rs`, `src/suite.rs`, `src/race.rs`, `src/main.rs`, `src/modes.rs`, `src/mcp.rs`)**:
  - Added `llmrace::presets` (`PresetInfo`, `list`, `find`, `load`) with five deterministic, versioned built-in workloads (`coding`, `reasoning`, `tool-use`, `json-strict`, `rag-cache`) validated through `workload::parse` for identical `request_sha256` and `--baseline` gate behavior
  - Wired CLI `--preset <NAME>` (mutually exclusive with `--workload` / `--prompt-file`) and `--list-presets [--json]`, `Profile::preset`, `SuiteEntry::preset`, `Race::preset()`, and MCP `"preset"` on `llmrace_race` / `llmrace_gate`
- **Sticky GitHub PR comment renderer (`src/report/pr_comment.rs`, `src/race.rs`, `src/run/reports.rs`, `src/main.rs`)**:
  - Added `report::PR_COMMENT_MARKER`, `report::PrCommentOptions`, `report::pr_comment_markdown`, `RaceOutcome::pr_comment`, and CLI `--pr-comment <FILE|->` emitting compact GitHub-flavored Markdown with pass/fail/inconclusive header, ranked summary table, Welch verdict, collapsible `<details>` (auto-expanded on failures/SLO breaches), and attribution footer
- **Shareable SVG race cards & HTML Pareto frontier charts (`src/report/svg.rs`, `src/report/html.rs`, `src/race.rs`, `src/main.rs`)**:
  - Added `report::svg_card`, `report::svg_card_with_sampling`, `RaceOutcome::svg_card`, and CLI `--card` (plus auto-detection on `--out *.svg`) rendering a standalone, XML-1.0-escaped dark-theme SVG benchmark card with proportional goodput bars, TTFT/p95/cost/`$/pass`, podium scores, and the Welch significance verdict
  - Added inline SVG **Pareto frontier** scatter plots to `race.html` (**TTFT vs Goodput**, plus **`$/pass` vs Task Pass Rate** when priced and graded) highlighting non-dominated frontier models with zero external JS/CDN dependencies
- **Built-in `sglang` and `mlx` local inference providers (`src/provider/spec.rs`)**:
  - Added opt-in `ProviderSpec::sglang()` (`http://localhost:30000/v1/chat/completions`) and `ProviderSpec::mlx()` (`http://localhost:8080/v1/chat/completions`) to `ProviderSpec::registry()`, automatically wired into `--list`, `--models`, `--doctor`, and `--mcp`
- **Documentation site & roadmap (`README.md`, `ROADMAP.md`, `docs/book.toml`, `docs/guide/`, `.github/workflows/docs.yml`)**:
  - Streamlined `README.md` into a high-conversion landing page with updated 2026 peer comparison, moved deep guides into an mdBook documentation site with automated GitHub Pages deployment, added `ROADMAP.md`, refreshed `docs/launch/launch-kit.md`, and fixed stale paths in `CONTRIBUTING.md`

## [1.51.0] - 2026-11-30

Declarative multi-metric SLO gates (`--slo`, `[profiles.<name>.slo]`), split-job CI `--compare --gate`, family-grouped Prometheus/OpenMetrics parity, live TUI leader sorting & hardening, cancel-safe structured JSON MCP, and an expanded Criterion benchmark suite.

### Added

- **Declarative multi-metric SLO gates (`src/gates.rs`, `src/config.rs`, `src/race.rs`, `src/sarif.rs`, `src/report/junit.rs`, `src/report/json.rs`, `docs/schema.json`)**:
  - Added `Copy` `gates::SloPolicy` (`#[serde(deny_unknown_fields)]`, format-agnostic `util::de_opt_f64`) supporting `max_ttfb_p95_ms`, `max_total_p95_ms`, `max_itl_p95_ms`, `min_goodput_tps`, `max_error_rate`, `min_task_pass_rate`, `max_cost_per_run_usd`, and `max_cost_per_pass_usd` with `validate()`, `parse_spec()`, and `merge()`
  - Added `gates::SloBreach`, fail-closed `evaluate_slo()` (single `"availability"` breach per failed lane; missing/non-finite observed metrics and invalid thresholds always fail closed), and `render_slo_verdict()`
  - Wired repeatable CLI `--slo <SPEC>` overlaying `[profiles.<name>.slo]` field-by-field (enforced in race, watch, and MCP; rejected fail-closed in `--compare`, `--ramp`, `--ramp-rps`, and `--suite`), `RaceOutcome::{slo_breaches, json_with_slo}` (preserving `GatePolicy: Copy`), `"slo_breaches"` in `race.json` and `docs/schema.json`, `sarif::sarif_with_slo()` (`llmrace/slo-breach` rule), and `report::junit_xml_with_slo()` (`<testsuite name="slo">`)
- **Split-job CI `--compare a.json,b.json --gate` (`src/modes.rs`, `src/main.rs`, `src/regression.rs`, `src/report/junit.rs`)**:
  - Added `--gate` for `--compare`, evaluating baseline reports offline with exact `--require-significance` / `--fail-on-inconclusive` parity, optional `--json` (including `--out -`), `--junit` (emitting a passing `regression gate` testcase on empty-lane green runs), and `--sarif` artifacts, pre-flight input-file overwrite refusal, and sanitized terminal output
  - Fixed latent `--compare` `len() >= 3` fallthrough bug and hardened `regression::compare_baselines()` to fail closed on non-finite or negative `max_regression_pct`
- **Prometheus/OpenMetrics parity, live TUI, cancel-safe JSON MCP, 9th fuzz target & Criterion suite (`src/prom.rs`, `src/tui.rs`, `src/mcp.rs`, `benches/core.rs`, `fuzz/fuzz_targets/prom_render.rs`)**:
  - Refactored `prom::render_metrics()` to emit contiguous family-grouped `# HELP` / `# TYPE <name> gauge` headers covering all v1.41–v1.50 telemetry (including negative-capable `llmrace_cache_savings_usd`), fixed the `\r` label escape bug, normalized `-0.0`, set `Content-Type: text/plain; version=0.0.4; charset=utf-8`, and validated `prom::push` gateway URLs
  - Hardened `src/tui.rs` (sanitizing `ratelimit`/labels, zero-area `0x0` guard, finite sparkline guard) and added lossless `s` key leader-first sorting (`Tui::{toggle_sort, is_sorted_by_leader}`) with honest `live_tps`
  - Upgraded `src/mcp.rs` with a cancel-safe dedicated stdin reader task (`mpsc::channel(64)`, bounded `FrameQueue`, `stdin_eof` batch guard, immediate `notifications/cancelled` abort via `RaceHandle::drop` for int/string `requestId`), optional `"format": "json"` (`structuredContent` + standalone JSON), and optional `"slo"` gating
  - Added `benches/core.rs` (benchmarking `NdjsonParser`, `decode_payload`, `parse_judge_verdict`, `value_matches_schema`, `bootstrap_percentile_p`, `render_metrics`) and 9th fuzz target `fuzz/fuzz_targets/prom_render.rs`

## [1.50.0] - 2026-11-30

Multi-tool selection with wrong-tool detection across all 7 streaming wires, built-in post-measurement LLM-as-judge grading (`--judge`, `--rubric`), and exact per-request cost-per-correct-answer (`$/pass`) telemetry and scoring.

### Added

- **Multi-tool selection & wrong-tool detection (`src/tools/`, `src/workload.rs`, `src/provider/`)**:
  - Added `tools::tools_body(wire, tools)` encoding multi-tool arrays natively across all wires (single `function_declarations` wrapper on Gemini/Vertex, `toolConfig` on Bedrock, skipping empty slices) while keeping `tool_body` and `registry()` backward-compatible
  - Added `StreamEvent::tool_name` (included in `has_payload()`) decoded across all 7 streaming wires (`OpenAiCompat`, `OpenAiResponses`, `Anthropic`, `Gemini`/`Vertex`, `Cohere`, `Bedrock`, `Ollama`), with stateful first-tool-block locking in `SseStream` and `BedrockStream` so reasoning-before-tool (`output_index: 1`) succeeds while parallel tool call #2 is suppressed, plus zero-argument tool-call (`{}`) fallback without distorting TTFT/ITL
  - Added additive `WorkloadPrompt::{tools, expect_tool, rubric}` with cumulative schema node/regex budgets (`MAX_TOOLS_PER_PROMPT = 64`, `MAX_PROMPT_SCHEMA_NODES = 4096`, `MAX_PROMPT_SCHEMA_PATTERNS = 64`, `MAX_WORKLOAD_SCHEMA_PATTERNS = 256`, `MAX_RUBRIC_BYTES = 8192`) and `tools::{ToolEval, TaskEvalOutcome, evaluate_task}` distinguishing tool selection (`tool_selected_ok`, `LaneSummary::tool_selection_rate()`) from argument schema validity
- **Built-in LLM-as-judge grading (`src/judge.rs`, `src/race.rs`, `src/config.rs`, `src/main.rs`, `src/mcp.rs`)**:
  - Added `llmrace::judge` (`JudgeConfig`, `JudgeVerdict`, `JudgeReport`, `validate_rubric`, `parse_judge_spec`, `parse_judge_verdict`, `grade_summaries`) running strictly post-measurement so candidate TTFT, total latency, ITL, `measured_wall_ms`, `achieved_rps`, and `cost_per_run_usd` are never contaminated
  - Hardened judge prompts with system/user role separation, per-call unpredictable 64-bit nonce delimiters neutralizing embedded nonces and control characters, 16 KiB input/output caps, non-clamping `0.0..=1.0` JSON validation, fail-closed `task_ok = Some(false)` + `LaneSummary::judge_errors` on HTTP/timeout/parse/task errors, preflight `check_available()`, Gemini/Vertex JSON mode compatibility, and offline deterministic `Wire::Mock` grading
  - Added CLI `--judge <provider[=model]>` and `--rubric <TEXT>` (supporting colon model IDs like `ollama=llama3.2:1b`, rejecting `--ramp`/`--ramp-rps`/`--watch`, clearing per `--suite` entry), `Profile::{judge, rubric}`, `Race::{judge, judge_config, rubric}`, `RaceOutcome::judge_report()`, and MCP `judge`/`rubric` with SSRF (built-in providers only) and 256-call amplification caps
- **Cost-per-correct-answer (`$/pass`), quality-adjusted scoring, reports, schema & 8th fuzz target (`src/bench/summary.rs`, `src/score.rs`, `src/report/`, `docs/schema.json`, `fuzz/`)**:
  - Added exact per-request `LaneSummary::cost_per_pass_usd()` (accurate under `--concurrency > 1`, partial failures, mixed workloads, `$0.00` models, and `None` on zero passes), `mean_judge_score()`, `judge_pass_rate()`, and `judge_errors`
  - Added `Weights::cost_per_pass` (`--weights cost_per_pass=...`, default `0.0`) with monotonic 0%-pass penalty (`(worst_pass_ratio * 2.0).max(100.0)`) and full `applied_weights()` parity
  - Conditionally hashed multi-tools, `expect_tool`, `rubric`, `rubric_sha256`, `judge_provider`, and `judge_model` while keeping legacy `request_sha256` and `experiment_sha256` byte-for-byte unchanged; synced `docs/schema.json`; surfaced conditional `$/pass` and escaped Judge/Tool selection callouts in Markdown; added 8th fuzz target `fuzz/fuzz_targets/judge_response.rs`

## [1.49.0] - 2026-11-29

Open-loop arrival-rate load testing (`--rps`, `--arrival constant|poisson`, `--max-in-flight`, `--ramp-rps`) and per-request end-to-end & ITL tail distributions (`p50`/`p95`/`p99`) across the engine, CLI, TOML profiles, Rust library, reports, JSON Schema, and MCP.

### Added

- **Open-loop arrival-rate benchmark engine (`src/bench/metrics.rs`, `src/bench/engine.rs`)**:
  - Added `bench::ArrivalMode` (`ClosedLoop`, `ConstantRps(f64)`, `PoissonRps(f64)`) with shared bounds (`MIN_RPS = 0.01`, `MAX_RPS = 10_000.0`, `DEFAULT_MAX_IN_FLIGHT = 64`, `MAX_IN_FLIGHT = 1024`) and validation helpers (`checked`, `check_max_in_flight`, `from_kind_and_rps`)
  - Added additive `BenchConfig::{arrival_mode, max_in_flight}`, `effective_max_in_flight()`, `effective_pool_size()`, and `validate_arrival()`
  - Implemented `run_open_loop_lane`: sequential warmups first, post-warmup `checked_add` deadline (overriding `runs` consistently in both closed-loop and open-loop modes), drift-free constant scheduling, deterministic 52-bit exact open-interval SplitMix64 Poisson scheduling (Common Random Numbers across head-to-head providers), bounded `tokio::sync::Semaphore` + continuous `JoinSet` reaping with non-blocking `stop`/deadline cancellation, `AssertUnwindSafe` panic containment holding each `OwnedSemaphorePermit`, and deterministic dispatch-index ordering
  - Deduplicated `token` and `tool_args` output frames for TTFT/ITL measurement so tool-call-only streams record inter-token latency and combined `token + tool_args` frames never emit synthetic `0.0 ms` gaps
- **Per-request tail-latency distributions & wall-clock throughput (`src/bench/summary.rs`, `src/report/`, `docs/schema.json`)**:
  - Added additive `LaneSummary::measured_wall_ms`, `request_ttfb_p99_ms()`, `request_total_p50_ms()`, `request_total_p95_ms()`, `request_total_p99_ms()` (matching `request_ttfb_sample` retry-inclusive elapsed semantics), `itl_p99_ms()` (with finite/non-negative filtering on `itl_sample`), `achieved_rps()` (successful requests per wall second), and `wall_tokens_per_sec()` (aggregate system throughput)
  - Preserved byte-for-byte closed-loop `experiment_sha256` stability while conditionally hashing `arrival_mode`, `target_rps`, and resolved `max_in_flight` in open-loop mode
  - Extended `race.json`, `docs/schema.json`, and Markdown reports with the new tail/throughput fields, and capped `html.rs` per-run SVG bars at 200 rows for large open-loop runs
- **CLI, TOML profiles, library `Race`, `--ramp-rps`, suite & MCP parity (`src/config.rs`, `src/race.rs`, `src/main.rs`, `src/run/ramp.rs`, `src/modes.rs`, `src/mcp.rs`)**:
  - Added CLI `--rps`, `--arrival <constant|poisson>`, `--max-in-flight`, `--ramp-rps <RATES>` (evaluating saturation peaks on aggregate `wall_tokens_per_sec()` with shared terminal/Markdown/HTML/SVG renderers), eager `--duration 0` validation, and conflict-aware `llmrace.toml` profile merging
  - Added `Profile::{rps, arrival, max_in_flight}` (supporting integer or float `rps` in TOML) and `Race::{arrival_mode, max_in_flight, duration}` fluent builders, sized `benchmark_client` pools via `effective_pool_size()`, and cleared open-loop state per `--suite` entry
  - Added `rps` (`0.01..=100`), `arrival`, and `max_in_flight` (`1..=64`) to MCP `llmrace_race` / `llmrace_gate` with a 600s schedule-duration DoS budget cap, plus extended `config_toml` fuzzing, loopback SSE/tool-call tests, CLI tests, and `tests/contracts.py`

## [1.48.0] - 2026-11-29

First-class prompt caching benchmarks with cross-wire cache breakpoints (`5m` / `1h`), per-request cold-vs-warm TTFT splits, and exact prefix-cache savings telemetry.

### Added

- **Unified prompt-cache controls (`PromptCache`, `Sampling`, `Race`, CLI, Profile, MCP)**:
  - Added `provider::PromptCache` (`Ephemeral5m` / `"5m"`, `Ephemeral1h` / `"1h"`) with `as_str()`, `parse()`, `Display`, and `FromStr`
  - Added additive `Sampling::prompt_cache`, `Race::prompt_cache(...)`, `Profile::prompt_cache`, CLI `--prompt-cache <5m|1h>` (`--cache-prefix` alias under `"Prompt shaping"`), and MCP `prompt_cache` on `llmrace_race` / `llmrace_gate`
  - Stripped `prompt_cache` on `WarmupMode::ConnectionProbe` warmups so probes never create cache entries or pay write premiums, and conditionally hashed `prompt_cache` in `request_sha256` only when set (preserving byte-identical default baseline hashes)
- **Native cross-wire cache breakpoints & routing keys (`src/provider/request/`)**:
  - Anthropic (`/v1/messages`): `cache_control: {"type":"ephemeral"[, "ttl":"1h"]}` on non-blank `system`, last `tools` entry, or reverse non-blank `messages` fallback, plus comma-merged, deduplicated, sensitivity-preserving `anthropic-beta: extended-cache-ttl-2025-04-11` for `1h`
  - Amazon Bedrock Converse: sibling `{"cachePoint":{"type":"default"[, "ttl":"1h"]}}` (gating `"ttl":"1h"` strictly to Claude models) on non-blank `system`, `toolConfig.tools`, or reverse non-blank `messages` fallback
  - OpenAI Chat (`*spec.id == "openai"`) & Responses: deterministic 40-char `prompt_cache_key` (`llmrace-<32-hex>`) hashed from the static `(model, system, tools)` prefix (stable across multi-prompt workloads, zero raw prompt text, never sent to strict third-party OpenAI-compat gateways)
- **Cold-vs-warm & cache-savings telemetry (`src/cost.rs`, `src/bench/summary.rs`, `src/report/`, `docs/schema.json`)**:
  - Added `cost::cache_savings_usd` (sharing `clamped_buckets` with `usage_cost_usd` and `cache_rates_cover`, preserving negative write premiums) and `cost::format_signed_usd`
  - Added `LaneSummary::cache_hit_rate()` (overflow-safe `u128` with per-request clamping), `LaneSummary::cold_vs_warm_ttfb_ms()` (per-request median cold/warm split under concurrency), and `LaneSummary::cache_savings_usd()`
  - Stamped `sampling.prompt_cache`, `cache_hit_rate`, `cold_ttfb_ms`, `warm_ttfb_ms`, and `cache_savings_usd` in `race.json` and `docs/schema.json`, rendered `cache 5m`/`cache 1h` in `sampling_inline`, and added escaped `> Prompt cache:` summaries to Markdown reports

## [1.47.0] - 2026-11-29

Unified cross-provider reasoning effort and thinking budget controls across wires, CLI, profiles, Rust library, reports, JSON Schema, and MCP.

### Added

- **Unified reasoning controls (`ReasoningEffort`, `Sampling`, `Race`)**:
  - Added `provider::ReasoningEffort` (`Off`, `Minimal`, `Low`, `Medium`, `High`) with `as_str()`, `parse()`, `conflicts_with_budget()`, `Display`, and `FromStr`
  - Added additive `Sampling::reasoning_effort`, `Sampling::thinking_budget`, and `Sampling::MAX_THINKING_BUDGET` (`1_000_000`) validated symmetrically across `Sampling::checked()`, `llmrace.toml` profiles, CLI, `Race`, and MCP (rejecting over-cap budgets and both `Off + budget > 0` and `!Off + budget == 0` contradictions)
  - Added `Race::reasoning_effort(...)` and `Race::thinking_budget(...)` fluent builders
- **Native cross-wire reasoning encoding (`src/provider/request/body.rs`)**:
  - OpenAI Chat (`reasoning_effort`, mapping `Off` / `budget == 0` → `"none"`) and OpenAI Responses (`reasoning.effort`) while preserving existing `requires_completion_tokens` sampling guards
  - Anthropic (`/v1/messages`) and Bedrock Claude (`additionalModelRequestFields`): `thinking: {"type":"disabled"}`, manual `{"type":"enabled","budget_tokens":N}`, adaptive `{"type":"adaptive"}` + `output_config.effort` (composing cleanly with `output_config.format` structured outputs), automatically omitting `temperature`/`top_p` when thinking is active and adding a helpful `--max-tokens` hint on HTTP 400 `budget_tokens` errors
  - Gemini & Vertex (`generationConfig.thinkingConfig`): strict mutual exclusion between `thinkingBudget` (`0` for disabled or explicit budget) and `thinkingLevel`
  - Native Ollama (`/api/chat`): `think` (`false`, `"low" | "medium" | "high"`, or `true`)
- **Full CLI, config, report, schema, warmup & MCP parity**:
  - Added `--reasoning-effort` and `--thinking-budget` CLI flags (`help_heading = "Prompt shaping"`), `Profile::{reasoning_effort, thinking_budget}` with conflict-aware CLI/profile merging, and `reasoning_effort` / `thinking_budget` on MCP `llmrace_race` and `llmrace_gate`
  - Conditionally hashed `reasoning_effort` and `thinking_budget` in `request_sha256` only when set (100% byte-identical baseline hashes when unset, distinct digests for `Off` vs `None` vs `0`)
  - Stamped `sampling.reasoning_effort` and `sampling.thinking_budget` in JSON/Markdown/HTML reports and updated `docs/schema.json` (Draft 2020-12)
  - Stripped `reasoning_effort` and `thinking_budget` in `WarmupMode::ConnectionProbe` so connection probes never burn thinking tokens or trigger Anthropic/Bedrock `max_tokens: 16` HTTP 400s
  - Updated `fuzz/fuzz_targets/config_toml.rs`, `tests/sse_server.rs`, `tests/cli.rs`, `tests/contracts.py`, `examples/llmrace.toml`, and `README.md`

## [1.46.0] - 2026-11-29

Enterprise gateway custom headers, multi-endpoint `[providers.<name>]` config, injectable `Race::client`, unified FIFO-safe bounded file I/O, and internal modular splits of `provider/request`, `provider/stream`, and `tools`.

### Added

- **Custom HTTP headers & gateway auth (`ProviderSpec.headers`, `ProviderSpec.header_envs`, `--header`, `--auth-header`)**:
  - Added `ProviderSpec.headers`, `ProviderSpec.header_envs`, `with_header`, `with_header_env`, and manual `Debug` redacting all static header values as `"[REDACTED]"` (`ProviderSpec::is_available` checks both `api_key_env` and `header_envs`)
  - Added repeatable `--header KEY:VALUE` and `--auth-header <bearer|api-key>` (scoped to `--endpoint`) and `CustomEndpointSpec` + `build_custom_provider_spec` in `src/config.rs`
  - Validated custom headers consistently across `send_wire_request`, `send_vertex`, `send_bedrock`, `list_models`, and `list_bedrock_models` with framing/hop-by-hop denylist, duplicate rejection, wire/auth/SigV4 collision checks, and `HeaderValue::set_sensitive(true)` on every custom header
- **Multi-endpoint `[providers.<name>]` & expanded `Profile` config (`src/config.rs`, `examples/llmrace.toml`)**:
  - Added `[providers.<name>]` (`CustomProviderConfig` with `endpoint`, `model`, `api_key_env`, `wire`, `auth`, `headers`, and env-backed `header_envs`) resolved lazily in races, `--models`, and `--suite` (never shadowing built-in providers, forced `opt_in = true`, never auto-loaded in `--mcp`)
  - Expanded `Profile` with `warmup_mode`, `reproducible`, `json_output`, `response_schema`, `workload`, `tools`, `max_ttfb`, `max_regression`, `require_significance`, `fail_on_inconclusive`, and `weights` with full CLI conflict validation
  - Added `#[serde(deny_unknown_fields)]` on root `Config` and `CustomProviderConfig` so top-level config typos fail loudly
- **Embedder & telemetry parity**:
  - Added `Race::client(reqwest::Client)` for custom corporate CA / mTLS / proxy clients and fail-fast unknown `tool_task` validation in `Race::spawn`
  - Added `BedrockStream::server_timing()` (`x-amzn-requestid` fallback in `extract_server_timing`) wired into `EventStream::server_timing()`
- **Shared FIFO-safe bounded file & stdin readers (`src/util.rs`)**:
  - Added `util::read_utf8_bounded` and `util::read_regular_file_bounded` (Unix `libc::O_NONBLOCK` + post-open `fstat` regular-file check, zero `unsafe`) and migrated `--response-schema`, `--prompt-file` (and bounded `-` stdin), `--baseline`, `--compare`, `--merge`, `Config::discover`, `suite::load`, `workload::load`, `gcp_oauth::load_service_account`, `run_suite`, and `mcp.rs`
- **Cross-platform path fallbacks**:
  - Added non-empty env filtering and Windows `APPDATA` / `LOCALAPPDATA` / `USERPROFILE` fallbacks in `config.rs` and `history.rs`

### Changed

- **Internal modular splits (zero public API changes)**: decomposed `src/provider/request.rs` → `src/provider/request/{mod,body,models}.rs`, `src/provider/stream.rs` → `src/provider/stream/{mod,decode,sse,bedrock,mock}.rs`, and `src/tools.rs` → `src/tools/{mod,schema,match_eval}.rs`
- Moved the `apply_profile` `"profile '…' loaded"` banner from `stdout` to `stderr`, suppressed under `--quiet`/`--mcp`, and sanitized profile names via `sanitize_control_chars`
- Fixed `doctor::host()` to parse URLs via `reqwest::Url::parse` (never leaking embedded userinfo) and updated `doctor::check_config()` to recognize provider-only and variant-only `llmrace.toml` files

## [1.45.0] - 2026-11-29

Native Ollama NDJSON streaming wire protocol (`Wire::Ollama`), SambaNova Cloud and local vLLM registry entries, NDJSON fuzzing, and `--doctor`/`--models` hardening.

### Added

- **Native Ollama `/api/chat` NDJSON wire (`Wire::Ollama`, `NdjsonParser`, `NdjsonStream`, `EventStream::Ndjson`)**:
  - Bounded `NdjsonParser` (1 MiB `MAX_BUFFER_BYTES` enforced pre-allocation, $O(n)$ `scanned` cursor, CRLF/LF trimming, strict UTF-8 validation per line, >64 KiB compaction) and `NdjsonStream` transport in `src/provider/ndjson.rs`
  - Full request/stream parity: `options` (`num_predict`, `temperature`, `top_p`, `seed`), prepended `system` messages, native structured outputs (`format: "json"` and `format: <schema>`), OpenAI-style `tools`, `message.thinking` (`reasoning_seen` without starting TTFT), `message.tool_calls` (object and string arguments), `done: true` completion markers with `prompt_eval_count`, `eval_count`, and bounded `total_duration` → `server_total_ms`, `/api/tags` model discovery preserving namespaced tags verbatim, and `--wire ollama` for custom endpoints
- **Three new built-in providers (`ProviderSpec::registry()`)**:
  - `ollama-native` (`ProviderSpec::ollama_native()`, opt-in local `http://localhost:11434/api/chat` on `Wire::Ollama`, leaving legacy `ollama` untouched)
  - `sambanova` (`ProviderSpec::sambanova()`, `SAMBANOVA_API_KEY`, `Meta-Llama-3.3-70B-Instruct`, with published `$0.60 / $1.20` per-1M pricing in `src/cost.rs`)
  - `vllm` (`ProviderSpec::vllm()`, opt-in local `http://localhost:8000/v1/chat/completions`)
- **NDJSON & Ollama fuzzing and loopback tests**:
  - New `fuzz/fuzz_targets/ndjson_parser.rs` target registered in `fuzz/Cargo.toml` and `.github/workflows/fuzz.yml` (7 fuzz targets total), plus `Wire::Ollama` and `StreamEvent` invariant checks in `fuzz/fuzz_targets/decode_payload.rs`
  - End-to-end loopback HTTP tests in `tests/sse_server.rs` covering chunked NDJSON streaming, thinking-frame TTFT isolation, `server_total_ms`, truncation/error/404-hint handling, and `/api/tags` namespaced model preservation

### Fixed

- Shared custom-provider construction across `resolve_providers` and `modes::models_for_cli` so `llmrace --models ... --endpoint ... --wire ollama` routes to `/api/tags` instead of `/models`
- Restricted `list_models` `/` path stripping to `Wire::Gemini | Wire::Vertex` so namespaced Ollama tags (e.g. `hf.co/org/model:tag`) are preserved verbatim, and sanitized control characters in `modes::models` output and error messages
- Tightened `modes::doctor` local-daemon probes to opt-in keyless `Wire::OpenAiCompat` providers and skipped keyless local specs in `doctor::check_providers` so `openai-responses` is not probed as a local daemon and `ollama` is not double-probed
- Made `is_sensitive_header` ASCII case-insensitive and eliminated remaining wildcard `Wire` matches in `src/provider/request.rs` and `src/provider/stream.rs`

## [1.44.0] - 2026-11-28

Expanded fuzzing coverage across untrusted parsers, end-to-end MCP/SQLite/musl consumer contracts, and fast-fail loopback tests.

### Added

- **`suite::parse(&str) -> Result<SuiteFile>`**: disk-free TOML suite parser (additive minor API; `suite::load` delegates to it) with `warmup.checked_add(runs.max(1))` overflow alignment
- **Three new fuzz targets** (`fuzz/Cargo.toml` + `.github/workflows/fuzz.yml`, all 6 targets fuzzed with `-timeout=15 -max_len=16384`):
  - `workload_schema`: fuzzes `workload::parse`, `tools::check_schema`, `tools::value_matches_schema`, and `tools::answer_matches_mode` across all 4 `ExpectMatch` modes with UTF-8 char-boundary-safe splitting
  - `baseline_report`: fuzzes `BaselineReport::from_json_str`, two-half non-identical `compare_baselines`, `verdict_json_with_policy`, `markdown_section`, and `sarif::sarif_with_policy` across all significance/inconclusive policy modes
  - `config_toml`: fuzzes `Config::from_toml_str`, `Sampling::checked()`, and `suite::parse`
- **Expanded offline consumer contracts** (`tests/contracts.py` + `.github/workflows/ci.yml`):
  - `test_mcp_stdio_contract_and_schema_parity`: validates every `tools/list` `inputSchema` against Draft 2020-12, `llmrace_list`, `llmrace_race` inline `response_schema`, `llmrace_gate` pass/fail parity, malformed/unknown/oversized JSON-RPC error recovery, and `llmrace_doctor` synthetic API-key non-leakage
  - `test_storage_sqlite_and_doctor_contract`: verifies both `--features sqlite` (`history.sqlite3`, `--doctor --json`, `--recommend`, `--trend`) and default-feature error/warn paths, enforced in CI via `LLMRACE_EXPECT_SQLITE`
  - Cross-OS Linux `musl` wheel verification (`x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` PEP 425 `manylinux_2_17` tags, `RECORD`, dual licenses, and `0o755` executable mode) plus PR `fuzz/Cargo.lock` drift checks in CI

### Fixed

- Enforced `MAX_REGEX_PATTERN_BYTES` (4096) fail-closed inside `tools::value_matches_schema` so unvalidated schemas cannot bypass the compiled-regex cache and amplify CPU work
- Bounded all loopback integration tests (`tests/sse_server.rs`, `tests/tool_calls.rs`, `tests/prom.rs`) with 5s `listener.accept()` and `.no_proxy()` client timeouts plus a missing EOF break in `azure_style_auth_sends_api_key_header_not_bearer`
- Routed `FUZZ_TARGET` via `env:` in `.github/workflows/fuzz.yml` and added `--locked` to remaining CI schema/bench steps

## [1.43.0] - 2026-11-28

Lean library-embedder feature gating, modularized single-pass report rendering, read-only SQLite diagnostics, and cleaner CLI mode boundaries.

### Added

- **Lean library embedder feature (`default = ["cli"]`)**: `clap`, `clap_complete`, and `clap_mangen` are now gated behind the default-on `cli` Cargo feature (`[[bin]] required-features = ["cli"]`). Library embedders can set `default-features = false` to drop 14+ CLI parsing crates while preserving full library and TUI APIs; `fuzz/Cargo.toml` also builds with `default-features = false`, and CI verifies `--no-default-features` clippy and tests on every push
- **Single-pass JSON & HTML report APIs**: `report::JsonReportOptions`, `report::render_json_report`, and `report::html_report_with_sampling` (used by `RaceOutcome::json()` and CLI report writing) eliminate 3× JSON serialize/deserialize round-trips, duplicate experiment manifest construction, and brittle HTML `replacen` patching while preserving all legacy `report::*` functions
- **Read-only SQLite diagnostics**: `history::sqlite_history_path()` (single source of truth for `history.sqlite3`) and `sqlite::count_records()` (`SQLITE_OPEN_READ_ONLY`, zero WAL/DDL/file creation) power `doctor::check_history()` to inspect both JSONL and SQLite stores safely across `--features sqlite` and default builds

### Changed

- Split monolithic `src/report.rs` (~1,580 lines) into focused internal submodules `src/report/{mod,identity,markdown,json,html,junit}.rs` re-exporting all public items identically (zero breaking changes)
- Removed unused direct `crossterm = "0.29"` manifest dependency (`src/tui.rs` imports `ratatui::crossterm`)
- Moved standalone `--models`, `--version-json`, `--alert-test`, and `--recommend` handlers from `main::dispatch()` into narrow-parameter helpers in `src/modes.rs`

## [1.42.0] - 2026-11-28

Anthropic native structured outputs, richer JSON Schema validation with bounded compiled-regex caching, and inline MCP `response_schema` parity.

### Added

- **Anthropic native structured outputs**: `--response-schema` (`Sampling::json_output = Some(JsonOutput::Schema(schema))`) now emits `output_config.format` (`{"type": "json_schema", "schema": ...}`) on `Wire::Anthropic` (composing cleanly with `--reproducible`, `--system`, and `--tools`; bare `--json-output` without a schema remains omitted on Anthropic since `output_config.format` requires a schema)
- **Richer JSON Schema validation** (`tools::check_schema` and `tools::value_matches_schema`):
  - Union `"type"` arrays (e.g., `["string", "null"]` required by OpenAI strict mode for optional properties; 1–7 unique valid primitive types)
  - `"const"` and `"enum"` with lossless `i128` / IEEE-754 numeric equality (`5 == 5.0` without `2^53` integer collisions)
  - `"pattern"` validated at load time via the 1 MiB DFA-capped Rust regex compiler (`<= 4096` bytes, `<= 32` patterns per schema)
  - `"minItems"` and `"maxItems"` array bounds (32-bit safe `u64` comparisons) plus `min <= max` validation across `minimum`/`maximum`, `minLength`/`maxLength`, and `minItems`/`maxItems`
- **Bounded compiled-regex cache**: internal 64-entry FIFO `RwLock` cache in `tools` shared by `ExpectMatch::Regex` (`answer_matches_mode`) and JSON Schema `"pattern"` validation, compiling outside the lock and eliminating per-round regex recompilation
- **MCP `response_schema` parity**: `llmrace_race` and `llmrace_gate` now accept an optional **inline JSON Schema object** (`response_schema`, mutually exclusive with `json_output: true`, zero filesystem read surface, validated via `Sampling::checked()`)

### Fixed

- Hardened `tools::value_matches_schema` and `json_values_equal` with explicit recursion depth caps (`32` / `64`), schema node/value depth limits (`1024` nodes / `16` levels), and fail-closed handling on malformed unvalidated schemas
- Bounded `--response-schema` CLI file loading (`<= 256 KiB` regular-file check preventing FIFO blocking and OOM) and enforced a 256 KiB serialized cap in `Sampling::checked()`
- Made `apply_json_output` exhaustive on `Wire` so future wire protocols cannot silently drop structured output enforcement

## [1.41.0] - 2026-11-28

Statistical tail-latency gates, per-request saturation TTFT visibility, reasoning-starvation diagnostics, and Bedrock server-duration reporting.

### Added

- **Conclusive `p95` regression gates**: `stats::bootstrap_percentile_p` (`MIN_BOOTSTRAP_SAMPLES = 20`, `MAX_BOOTSTRAP_SAMPLES = 10_000`) runs a deterministic fixed-seed SplitMix64 bootstrap (`B = 2000`, O(n) quickselect linear interpolation) wired into `regression` `p95 latency` comparisons with directional protection, so `--require-significance --fail-on-inconclusive` can evaluate tail-latency regressions conclusively at `n >= 20` while keeping smaller samples explicitly `inconclusive`
- **Per-request saturation TTFT percentiles**: `RequestOutcome::effective_ttfb_ms()`, `LaneSummary::request_ttfb_p50_ms()`, and `LaneSummary::request_ttfb_p95_ms()` report true per-request TTFT distributions (including retry delays) under `--concurrency N` and `--ramp`, serialized as additive `request_ttfb_p50_ms` / `request_ttfb_p95_ms` fields in `race.json` and `docs/schema.json`, shown as a Markdown saturation footnote, and rendered as a dedicated `Request TTFT p95 (ms)` table across `--ramp` terminal, Markdown, JSON (`request_ttfb_p50_ms_by_concurrency` / `request_ttfb_p95_ms_by_concurrency`), and HTML outputs
- **Bedrock end-to-end server duration**: `StreamEvent.server_total_ms` and `RunMetrics.server_total_ms` (additive minor public struct fields) capture bounded Bedrock `metadata.metrics.latencyMs` independently of `usage`, exposed via `LaneSummary::median_server_total_ms()` and `server_total_ms` in `race.json` / `docs/schema.json` without corrupting pre-stream `server_ms`, `effective_gen_ms()`, or `network_overhead_ms()`
- **Reasoning-starvation diagnostics**: `StreamEvent.reasoning_seen` (additive minor public struct field) detects hidden reasoning/thinking activity across OpenAI Chat, OpenAI Responses, Anthropic, Gemini, Vertex, and Bedrock (coalesced per stream to prevent memory amplification and never starting the TTFT clock). Streams that exhaust their reasoning budget with zero visible tokens now fail with a clear, non-retryable `reasoning budget exhausted before first visible token (increase --max-tokens=...)` protocol error instead of `empty response stream`
- Public helper `util::sanitize_control_chars` and `Wire::Vertex` coverage in `fuzz/fuzz_targets/decode_payload.rs`

### Changed

- `provider::stream::decode_payload` now returns `Some(StreamEvent { token: None, reasoning_seen: true, .. })` for reasoning/thought-only frames (including Gemini/Vertex `thought: true` parts) so downstream consumers can distinguish hidden reasoning from empty streams without starting TTFT

### Fixed

- Escaped sub-millisecond `fmt_ms` (`<1` → `&lt;1`) via `html_escape` in `report::html_report_grouped` and `ramp` HTML outputs and via `md_escape_cell` in Markdown saturation TTFT notes

## [1.40.0] - 2026-11-27

Security hardening, wire-protocol fidelity, TUI/concurrency reliability, MCP/library parity, and release-pipeline hygiene.

### Added

- Public library additions (additive minor release):
  - `race::DEFAULT_PROMPT` shared by the CLI, MCP server, and library callers
  - `Race::warmup_mode(WarmupMode)` builder method for library and MCP callers
  - `GatePolicy.fail_on_inconclusive` (plus `Default` and `GatePolicy::failed`) — additive public struct field
  - `ProviderComparison.variant` — additive public struct field identifying regressed sweep variants
  - `Tui::is_all_done()` for distinguishing completed TUI sessions from user-interrupted exits
  - `util::xml_escape`, `util::md_escape_cell`, and `util::redact_url` helpers
- MCP `llmrace_race` and `llmrace_gate` parity options: `reproducible`, `system`, `tools`, `concurrency`, `warmup_mode`, `retries`, `timeout_secs`, and `json_output`
- Built-in pricing coverage for `openai-responses/*` (inheriting `openai/*`), `vertex/*` (inheriting `gemini/*`), DeepSeek prefix cache-hit discounts (`prompt_cache_hit_tokens`), `openai/o3`, `openai/o3-mini`, `openai/o4-mini`, `anthropic/claude-opus-4-5`, and `anthropic/claude-opus-4-6`
- Complete Draft 2020-12 JSON Schema definitions in `docs/schema.json` for `providers[].runs[]`, `providers[].failures[]`, nested `requests[].attempts[]`, and `regression.inconclusive`

### Fixed

- **Security & untrusted-input hardening**:
  - Eliminated OS command/script injection in `notify::desktop_notification` across macOS (`osascript` `on run argv`), Linux (`notify-send --`), and Windows (static PowerShell reading environment variables)
  - Eliminated remote panic in `Retry-After` float parsing (`Duration::try_from_secs_f64` capped at 30s)
  - Dispatched Bedrock strictly on `spec.wire == Wire::Bedrock` (stopping accidental AWS SigV4 signing against non-Bedrock `bedrock-runtime.*` URLs) and validated AWS/GCP/Azure URL segments against a strict allowlist
  - Disabled automatic HTTP redirects on `benchmark_client` and marked auth headers sensitive so custom API keys cannot leak across redirects; redacted secrets in `Debug` impls (`AwsCredentials`, `SignedHeaders`, `ServiceAccount`, `CachedToken`, `RequestAuth`), `reqwest::Error::without_url()`, and `--alert-test` / Pushgateway logs
  - Eliminated O(N²) scanning in `SseParser::feed` and `BedrockStream`, capped HTTP response/error reads, capped per-request `answer`/`tool_args`/`itl_gaps_ms` buffers, bounded MCP stdin lines (1 MiB), provider arrays (64), numeric ranges, and regular-file reads (10 MiB), and sanitized `--suite` entry filenames against path traversal
  - Hardened JUnit XML (stripping illegal XML 1.0 control chars), Markdown reports/tables, Prometheus non-finite floats, and TUI terminal strings; replaced `partial_cmp` sorting with `f64::total_cmp` and removed the last runtime `.expect()` lock call
- **Wire protocols & measurement integrity**:
  - Omitted `top_p` when `temperature` is set on Anthropic and Bedrock Claude models so `--reproducible` no longer triggers HTTP 400
  - Added Cohere v2 `tool-call-delta` argument decoding and fixed Cohere `--response-schema` wire payload (`{"type": "json_object", "schema": ...}`)
  - Iterated all Gemini/Vertex response `parts` while skipping `"thought": true` reasoning parts from visible output/TTFT, and handled `Wire::Vertex` directly in `decode_payload` and `SseStream`
  - Fixed `list_models` for Anthropic (`/v1/models`), Vertex (async GCP OAuth bearer token), and Azure (`AuthKind::ApiKeyHeader`)
  - Updated `--warmup-mode probe` to use `max_tokens: 16` and strip `json_output`/`messages`/`tools`/`tool`/`expect` for OpenAI Responses and structured-output compatibility
  - Allowed standard JSON Schema annotation keywords (`description`, `title`, `$schema`, `$comment`, `default`) and whole-float integers in `tools::check_schema` / `value_matches_schema`
  - Fixed concurrent partial-failure goodput (`c > 1`), separately-billed Gemini `thinking_ms_estimate`, mixed-workload `task_pass`, custom workload `tool_validity`, non-reasoning model `reasoning_tokens` fallback, directional Welch t-test gating, failed-baseline handling, NaN-safe scoring (`score_group`), and `recommend` failure/unit consistency
- **Async reliability, TUI, SQLite & CLI parity**:
  - Fixed TUI hang on early stop/disconnect, added `Ctrl+C` quit handling in raw mode, fixed repeat `Tui::run` terminal restore, eliminated TUI exit TOCTOU race, and propagated quit to stop running lanes
  - Retried Anthropic HTTP 529 and Cloudflare 520–524 responses; classified reqwest timeouts reliably; keyed GCP OAuth token cache per service account with singleflight async refresh and `spawn_blocking` RSA signing
  - Hardened SQLite with `busy_timeout(5s)`, WAL mode, `BEGIN IMMEDIATE`, `PRAGMA table_info` schema migrations, `ORDER BY timestamp_unix, rowid`, and non-negative clamps; fixed `history::append` for bare filenames
  - Fixed sweep podiums in Markdown/HTML reports, unified `--ramp` goodput peaks & connection-pool sizing, preserved failing `--suite` lane tables & per-entry validation, wrote reports and `--prom-output` atomically, replaced per-lane forwarder threads in `Race::spawn`, and deduplicated `Ctrl+C` listeners via `SignalGuard`
- **CI, Docker, fuzzing & release hygiene**:
  - Eliminated shell injection in `probe.yml`, scoped least-privilege workflow `permissions`, pinned `twine==6.1.0` with `twine check`, fixed `docker.yml` checkout `ref:`, ran non-root `USER 65532:65532` in Dockerfiles, enabled default-feature doc-tests in `ci.yml`, isolated test temp directories, aligned `RELEASE.md`/`docs/release.md`, and expanded `sse_parser` fuzz chunking

## [1.39.0] - 2026-11-26

Measurement integrity, consistent gates, and reproducible execution records.

### Added

- Per-request attempt records on round metrics and failures, request-level failure counts, and end-to-end output throughput. New public `RequestOutcome` / `RequestAttempt` types; `RunMetrics.requests`, `RoundFailure.requests` / `task_checked`, and `PromptRow.failed_rounds` are additive library fields in this minor release
- `experiment_sha256` and `measurement_version` identify execution settings as well as request content; model-aware baseline matching and explicit availability/configuration gate failures
- `regression.status` and missing-evidence details; `--fail-on-inconclusive`, MCP's matching option, and `gate_failed_with_policy` allow strict gates without calling untestable changes noise
- Consumer contract checks for real JSON Schema validation, CLI/JSON/JUnit/SARIF agreement, single-worker TUI execution, watch persistence, and offline wheel installation

### Fixed

- Concurrent failures are retained and only failed requests retry; round timings include failed attempts and backoff
- Usage-only events no longer start TTFT; malformed, errored and unterminated provider streams fail instead of accepting partial text as completion
- AWS event-stream CRC-32, header layout and value lengths now match the protocol, with an independently encoded fixture; invalid frames and exception events propagate immediately
- Fully failed and missing baseline lanes/prompts fail in the CLI, library and MCP; failed-only workload prompts remain in JSON and JUnit. Baseline structs gain optional execution/outcome fields, including `BaselinePrompt.rounds`
- Verdicts distinguish goodput leadership from mean latency and correctly describe slower leaders; Student-t confidence intervals use finite-sample critical values beyond 30 degrees of freedom
- Concurrent workload citations count rounds correctly; schema accepts unavailable confidence intervals and failed-only prompt rows; reports retain failure prompt IDs and raw attempt data
- TUI progress forwarding no longer blocks Tokio workers; unused library progress queues are closed
- Unbounded watch has bounded retention, alerts on outages, persists rounds immediately with their own timestamps through the chosen backend, and interrupts long sleeps promptly; Prometheus exports availability for failed lanes
- Recommendations use matching model/workload/variant/concurrency history, exclude currently unavailable providers, and price 30 days at 1,000 requests/day correctly
- Docker builds and manifest publication share one resolved release version; old-version backfills do not update rolling aliases. Release builds use the lockfile and verify tag/version identity
- Container and wheel packaging verify archive checksums; wheels include both license texts. CI installs the generated wheel and denies rustdoc warnings
- MSRV checks cover default features on Rust 1.88 and SQLite on Rust 1.89, documenting the existing `rusqlite 0.42` compiler requirement
- Consumer checks explicitly read UTF-8 on Windows; the fuzz workflow explicitly installs its pinned tool and preserves separate crash artifacts per target


## [1.38.0] - 2026-11-25

The first question every user asks — who won, by how much, and should I trust it — is now one sentence.

### Added

- A **Verdict line** after the terminal table and in the markdown report: the leader, its throughput and TTFT, prompts passed, how many times faster than the runner-up (or "within 10%"), and whether the gap is significant or could be noise — with "more rounds would tell" when it could not be called
- `race.json` carries the same sentence as an optional `verdict` string, so agents and pipelines read the conclusion without parsing the table

## [1.37.2] - 2026-11-25

### Fixed

- The PyPI project page now carries a real description: quick start, the race/gate/CI/MCP capability story, keywords, classifiers and issue links, instead of one bare paragraph

### Added

- `docs/demo-mcp.gif` in the README's MCP section and `examples/mcp-demo.sh` it records: `tools/list`, then a mock race returned as a tool result, runnable offline

## [1.37.1] - 2026-11-25

### Fixed

- `--suite` ignored `--weights` (it hardcoded the default podium weights), and its hand-rolled config could drift from the race path again. Suites now clone the one `RunConfig` the race builder produces and override only what an entry defines, so every flag reaches suites automatically

## [1.37.0] - 2026-11-25

An audit pass: three duplicated code paths are now one each, and the two unifications are public helpers.

### Added

- `ProviderSpec::parse("id" | "id=model")` — the one provider-argument parser the CLI, `--suite` and the MCP server all delegate to
- `report::insert_note` — the one way metadata notes (sampling, cache mix) reach a markdown report

### Changed

- The terminal table builds its header and rows from one shape, splicing the Pass column, instead of two near-identical format branches

## [1.36.0] - 2026-11-25

Agents can race providers as tools now, and any repo can gate prompts on commit.

### Added

- `llmrace --mcp`: an MCP server on stdio (newline-delimited JSON-RPC). Four tools — `llmrace_race` (markdown report), `llmrace_gate` (verdict JSON plus the regression section; `isError` when the gate fails), `llmrace_doctor` (configured providers, never key values), `llmrace_list` (the registry). Keys come from the environment; `mock` races offline
- `.pre-commit-hooks.yaml`: `llmrace-gate` runs the installed binary against your committed baseline in any repository using pre-commit

## [1.35.1] - 2026-11-24

### Fixed

- `--suite` now propagates `--warmup-mode` and `--retries` into every entry instead of silently resetting them to defaults; the CLI has one shared warmup-mode mapping
- The live OpenAI lane test asks for a paragraph, not a single word — a one-token answer can honestly measure under 10 tok/s, which is a test bug, not a measurement bug

### Added

- `tests/live_openrouter.rs`: env-gated live smoke tests for the OpenRouter wire (stream, honest TTFB, priced cost), mirroring `tests/live_openai.rs`. Both suites pass against the real APIs today

## [1.35.0] - 2026-11-24

Embedders can now watch a race live and stop it cleanly, through the public API.

### Added

- `Race::spawn()` returns a `RaceHandle`: `progress()` is a merged live stream of every lane's updates on a plain `std::sync::mpsc` channel (no async needed on the reading thread), `stop()` ends every lane after its in-flight round, and `finish()` awaits the usual `RaceOutcome`. `Race::run()` is now `spawn().finish()` — same behavior, one code path

## [1.34.0] - 2026-11-24

Structured output is now raceable: force JSON mode and measure what it costs, then grade whether the answer complied.

### Added

- `--json-output` sets `response_format: json_object` (OpenAI chat, Cohere), `text.format` (Responses API) or `responseMimeType: application/json` (Gemini, Vertex)
- `--response-schema FILE` sends a JSON Schema instead: `json_schema` with `strict: true` on OpenAI wires, `responseSchema` on Gemini wires. An invalid or non-object schema fails before any request
- `Sampling::json_output` (`llmrace::provider::JsonOutput`) for library callers; the request hash changes only when enforcement is set, and `race.json` stamps it under `sampling.json_output`
- Anthropic, Bedrock and the mock have no such field and ignore the control — documented so races stay comparable

## [1.33.0] - 2026-11-24

Races through OpenRouter price every lane now.

### Added

- OpenRouter price rows, read from the live models API on 2026-11-24: `anthropic/claude-haiku-4.5` ($1.00/$5.00, cache read $0.10), `anthropic/claude-haiku-5.5`, `deepseek/deepseek-chat-v3.1`, `deepseek/deepseek-chat`, and `meta-llama/llama-3.3-70b-instruct`. The report footnote names the API and the date
- A regression test locks the rows behind the four-model demo race so the cost column cannot silently empty again

## [1.32.1] - 2026-11-24

### Fixed

- The markdown per-prompt table names the model (`openrouter/anthropic/claude-haiku-4.5`) when several lanes share a provider, instead of repeating the bare provider name — the same rule the significance line already used

## [1.32.0] - 2026-11-24

The terminal table shows what the workload proved, and the demo is a real model giving a real wrong answer.

### Added

- The terminal table gains a **Pass** column whenever the race had a task (`--workload` with `expect`, or `--tools`). A race with no task keeps today's shape
- `examples/workloads/demo-local.jsonl`: three short prompts with `contains`, `exact` and `contains` matching, sized so a small local model passes two and honestly fails one

### Changed

- The demo GIF is a real Ollama race (llama3.2:1b, no API key) on that workload: per-lane Pass counts, the significance line, and the podium

## [1.31.0] - 2026-11-24

Gate failures can now land in the Security tab and on the PR checks pane, with no bot.

### Added

- `--sarif` writes `race.sarif` (SARIF 2.1.0): every condition that fails a gate — a regression beyond the threshold, a changed request, a TTFB breach, a lane that never succeeded — is one `result` with the provider, the metric, and the prompt id. Upload with `github/codeql-action/upload-sarif`
- `llmrace::sarif::sarif` for library callers, and `MetricComparison::fails_the_gate` is now public so embedders apply the same rule the exit code uses
- `--out race.sarif` implies `--sarif`, matching the other report extensions

## [1.30.0] - 2026-11-24

The race now speaks the one format every CI system already understands.

### Added

- `--junit` writes `race.xml`: one `<testsuite>` per lane and one `<testcase>` per checked prompt (per lane when the race had no task). A prompt whose task did not pass every measured round, or that had HTTP failures, is a failing test — so GitHub, GitLab and Buildkite test reporters show it on the pull request with no bot
- `RaceOutcome::junit()` in the library
- `--out race.xml` implies `--junit` and writes markdown to `race.md`, matching the other report extensions

## [1.29.0] - 2026-11-23

Warmup can no longer secretly prime the cache, a mixed cache sample says so, and OpenAI's Responses API is a first-class wire.

### Added

- `--warmup-mode probe`: warmup sends a minimal `ping` (`max_tokens: 1`, no system prompt) so the connection warms without priming the provider's prefix cache for a workload prompt. The default `same-prompt` behavior is unchanged
- `cache_hit_rounds` per lane in `race.json`, and a `Cache mix` note in the markdown report when a lane mixes cold and warm rounds — the latency sample is then not homogeneous
- `Wire::OpenAiResponses`: the OpenAI `/v1/responses` API, decoding `response.output_text.delta`, streamed tool arguments, and `response.completed` usage (cached input, reasoning tokens). Available as the opt-in `openai-responses` provider and as `--wire responses` on a custom endpoint

## [1.28.0] - 2026-11-23

The crate is now a library a Rust test suite can drive: one builder runs the whole race, and price overrides no longer live in a process-global map.

### Added

- `llmrace::race`: `Race::new(providers)` builder (`prompt`, `workload`, `runs`, `warmup`, `concurrency`, `max_tokens`, `timeout`, `retries`, `sampling`, `reproducible`, `tools`, `models`, `price_book`, `region`, `winner`) returning a `RaceOutcome` with `summaries`, `request_sha256`, `podium()`, `markdown()`, `json()` and `gate(baseline, GatePolicy)`
- `llmrace::cost::PriceBook`: scoped per-race rate overrides. A lane stamped with a book prices itself from the book plus the built-in table; the process-global override map is not consulted, so parallel races and tests cannot leak prices into each other
- `examples/cargo_test_gate.rs`: a workload race gated against its own baseline, the shape of a `#[tokio::test]`

## [1.27.0] - 2026-11-23

A workload prompt can be a conversation, a JSON document, or a tool call. A line that uses none of those stays the request it was.

### Added

- A workload line may set `messages` (a conversation ending on a user turn) and `system` (this round only). OpenAI-compatible, Anthropic, Cohere, Gemini, Vertex, and Bedrock each send that conversation in their own message shape
- `match: json_schema` checks the trimmed answer against the schema in `expect`. The schema is rejected before any request when it uses a keyword this crate does not evaluate
- A workload line may set `tool` with a name, description, and JSON Schema. The streamed arguments are checked against that schema on every wire, including Bedrock and Vertex
- `request_sha256` records `system`, `messages`, and `tool` only when the line sets them, so an exact short-answer workload keeps its hash

## [1.26.0] - 2026-11-23

The gate can fail on one prompt's latency, and the markdown report carries the same verdict as `race.json`.

### Added

- `providers[].runs[]` includes `prompt_id` when the round came from a workload
- A baseline that recorded a prompt's `mean_total_ms` or `mean_ttfb_ms` fails the gate when that prompt's latency or time to first token rises past the threshold. The comparison uses Welch's test on the rounds of that prompt when both sides have at least two. A baseline that omitted the fields skips them
- The markdown report includes a `## Regression` section when `--baseline` is set, with the same pass or fail as `regression.ok`

## [1.25.1] - 2026-11-23

Fixes output footguns on piped and extension-typed report paths, HTML `--duration` metadata, and stale architecture/example files.

### Fixed

- `--out -` now routes banners, terminal tables, and file-save notices to `stderr` so `stdout` receives pure Markdown even without `--quiet`
- `--out foo.json` (and `.csv` / `.html`) writes that format directly to the requested path and writes Markdown to `foo.md`, instead of writing Markdown into a `.json` file or overwriting it twice when `--json` is also set
- `--html` now records the rounds actually measured (preventing the `100000` sentinel on `--duration` runs) and applies automatic task/cost podium weights identically to terminal and Markdown reports
- The `--suite` report footer now states that tables are ranked by goodput (`tokens/s × success rate`), matching `report::variant_table`

### Changed

- The README no longer shows a drawn terminal. The demo GIF is the picture of the race
- Updated `examples/ci-gate.yml`, `ARCHITECTURE.md`, `RELEASE.md`, and `llmrace.example.toml` to match current behavior and workflows

## [1.25.0] - 2026-11-22

The front of the repo shows the race a stranger can run, and what the crate decides.

### Changed

- The README opens on the race, the per-prompt answer, the gate that names the prompt, and the noise check. Quick start begins with `llmrace mock mock --winner`, which needs no API key
- The demo records that no-key race: the table, the significance line, and the podium. It no longer needs `OPENAI_API_KEY`
- The crates.io description and keywords say latency and the gate, which is what people search for

## [1.24.0] - 2026-11-21

The JSON a pipeline uploads now carries the gate verdict. The README's first CI commands are the workload race.

### Added

- When `--baseline` is set, `race.json` writes `regression`: `ok`, `request_mismatch`, `threshold_pct`, and `failures` with `provider`, `metric`, `prompt_id`, `baseline`, `current`, and `delta_pct`. `ok` is false exactly when the process exits 1 for the gate. A request mismatch leaves `failures` empty. The field is optional, so an older report still validates
- The terminal table stays for a person. A pipeline reads `regression`

### Changed

- The CI section records a workload baseline and compares the same workload. A race with no `expect` still has no task-success metric

## [1.23.0] - 2026-11-21

`--reproducible` pins sampling only when asked. A race that omits it still uses each provider's own default.

### Added

- `--reproducible` fills whichever of temperature, top-p and seed are still unset, after the profile is applied: `0`, `1` and `0`. A flag or a profile value already set wins
- Those three values are already part of the request hash, so a pinned race and an unpinned race hash differently and the gate refuses the comparison

OpenAI reasoning models still ignore temperature, top-p and seed on the wire.

## [1.22.0] - 2026-11-21

`expect` can be a substring or a regex. A line that only has `expect` stays an exact check, and its request hash does not change.

### Added

- A workload line may set `match` to `exact` (the default), `contains`, or `regex`. An unknown value is rejected when the file is read
- `contains` is a case-sensitive substring of the trimmed answer. `regex` is compiled then, with a 1 MiB size limit, against the trimmed answer. An invalid pattern fails before any request
- The request hash records `match` only when it is not `exact`, so a 1.19 baseline of an unchanged exact file still compares

## [1.21.0] - 2026-11-21

A lane score of 2/3 no longer hides which prompt missed. The per-prompt table names the pass count, and the gate fails when one prompt's success falls.

### Added

- The markdown per-prompt table has a Pass column (`ok/n`, or `—` when that prompt had no task). JSON `prompts` items carry `task_pass` as `[ok, n]` or null, and `task_pass_rate`. Both fields are optional, so an older report still validates
- A failed round records its prompt id. That round counts in the prompt's denominator, so a dropped round is not a pass
- The regression gate compares `prompts[].task_pass_rate` for every id present on both sides, beside the lane's task success, using the same threshold. A missing p-value counts. A prompt the baseline omitted is skipped. A baseline with no per-prompt rates still gates the lane only

## [1.20.0] - 2026-11-21

The repository's own CI now runs the task-success gate, and a tag whose crate is already on crates.io no longer fails the publish job.

### Added

- CI races the mock provider. A drop in task success fails the job. The same request passes

### Changed

- The crates.io publish job skips a version that is already published, instead of failing the tag

## [1.19.0] - 2026-11-21

A saved race and a new race are compared only when they made the same request. `prompt_sha256` is still the prompt texts. `request_sha256` also covers `expect`, `max_tokens`, sampling, the system prompt, and the tool task.

### Added

- `race.json` writes `request_sha256`. History and the optional SQLite store keep it. Older files still load
- The regression gate fails, and does not compare metrics, when both sides recorded the hash and they differ. A baseline that omitted it still compares
- `--trend` averages only the rows that share the latest request, and notes when the window also held another one

## [1.18.0] - 2026-11-21

`llmrace gemini` and `llmrace vertex` call `gemini-3.5-flash-lite`. On 2026-12-01 Google routes `gemini-2.5-flash` to that id and bills it at the Flash-Lite rate. `gpt-4o-mini` and `claude-3-5-haiku-latest` stay the OpenAI and Anthropic defaults.

### Changed

- Gemini and Vertex default model id is `gemini-3.5-flash-lite`. The paid text rate, read 2026-11-21, is $0.30 in, $2.50 out, cache read $0.03. `gemini-2.5-flash` stays in the price table
- Vertex stays experimental. The live path was not run

## [1.17.0] - 2026-11-21

`race.json` names the price date, the workload, and the prompts that were sent. The 2026-11-15 results table was not re-run.

### Added

- `pricing_as_of` is the price-table date (`2026-11-20`)
- `workload` is the prompt ids in measured-round order. It is empty when the race was one string
- `prompt_sha256` is the hex SHA-256 of the prompt texts those rounds sent, joined with a newline. It identifies the workload; it is not a signature

## [1.16.0] - 2026-11-21

`llmrace gemini` and `llmrace vertex` call `gemini-2.5-flash`. Google shut `gemini-2.0-flash` down on 2026-06-01. `gpt-4o-mini` and `claude-3-5-haiku-latest` stay the OpenAI and Anthropic defaults: both still serve, and changing them would change every existing race's latency and bill.

### Changed

- Gemini and Vertex default model id is `gemini-2.5-flash`. The old id stays in the price table so a saved race still prices
- Vertex stays experimental. The live path was not run; no Google credentials were available

## [1.15.0] - 2026-11-21

A wrong answer now fails the CI gate for the same reason it loses the report. A race with no task still has no task metric, so a plain latency gate does not move.

### Added

- History and the optional SQLite store keep `task_pass_rate` (ok/measured). Older JSONL and older databases still load
- The regression gate fails when task success falls, in percentage points, beside failure rate. A baseline that omitted the field skips it. A missing p-value counts, because it is a ratio of the whole sample
- `--recommend` says when a provider led on goodput and lost on task success
- `race.json` writes `task_pass_rate` next to `task_pass`

### Changed

- The example CI workflow races `examples/workloads/short-answer.jsonl` with `--json` and `--require-significance`, and uploads the JSON that command writes

## [1.14.0] - 2026-11-20

The price table now says when it was read and which page it came from. Bedrock and Vertex stay experimental: no live account was available to run them.

### Added

- OpenAI, Anthropic and Gemini rates are stamped 2026-11-20, from the providers' pricing pages. The report prints that stamp under the cost column
- Rows for the models people race now, without a row for every new id: `gpt-5.4`, `gpt-5.4-mini`, `gpt-5.4-nano` (short context), `claude-sonnet-4-6`, `claude-haiku-4-5`, `gemini-2.5-flash`
- `cost::PRICING_AS_OF`, `cost::pricing_sources` and `cost::pricing_stamp`

## [1.13.0] - 2026-11-20

A fast wrong answer can lose. Task success is a successful request that failed the check, not a failed HTTP call, and a race with no task keeps the previous podium.

### Added

- Pass column (`ok/measured`) in the markdown and HTML tables. JSON adds `task_pass`. `—` when the race had no task
- `--tools` checks tool-argument validity. A workload `expect` checks an exact short answer: the trimmed text, a JSON object (key order does not matter), or a number
- `--winner` weights gain `task` (default 40). It is ignored when no scored lane had a task, the same way `cost` is ignored when a lane has no price. A plain latency race scores as before
- `tools::answer_matches`, `tools::task_ok`, `LaneSummary::task_pass` and `LaneSummary::task_rate`
- `RunMetrics::task_ok`

## [1.12.0] - 2026-11-20

One prompt is a demo. A race, a suite and a ramp can now share a workload, and a slow prompt shows up on its own row.

### Added

- `--workload FILE` reads a JSONL file, one `{"id","prompt","expect"?}` per line. Every lane draws the same prompt on a given round, in order, and wraps. `--ramp` uses that file. A suite entry sets `workload` to the same path. `--prompt-file` is still one prompt
- The markdown report gains a Per prompt table. JSON gains a `prompts` array on each lane (`id`, rounds, mean latency, TTFT, tokens/s) when a workload was used
- `workload::parse`, `workload::load` and `BenchConfig::workload`
- Built-in files `examples/workloads/short-answer.jsonl` and `examples/workloads/tool-call.jsonl`. `expect` is stored and not scored yet

## [1.11.0] - 2026-11-20

The number on the screen and the number in CI are the same number. Failure rate, goodput, retries and cost now survive `--record`, `--baseline` and `--recommend`, and a reasoning model's bill includes the tokens the provider actually charged.

### Fixed

- **The production loop keeps failed rounds.** History records `failure_rate`, `goodput_tokens_per_sec`, `retry_attempts` and `cost_per_run_usd`. Older JSONL still loads. SQLite adds the same columns
- `--baseline` fails when the failure rate rises (percentage points), when goodput falls, or when a priced cost/run rises, beside the latency and tokens/s checks. A baseline that never recorded the field skips it. `--require-significance` still filters the noisy means; failure rate, goodput and cost are whole-sample ratios, so a threshold breach on those counts
- `--recommend` ranks throughput on goodput and says when a provider's failure rate is why it lost the lead. A recorded cost is used instead of re-estimating one
- **Gemini thoughts are billed as output.** `thoughtsTokenCount` is not inside `candidatesTokenCount`, so it is added to the output bill. OpenAI `completion_tokens` already includes `reasoning_tokens`, which is recorded and not added twice. The visible-stream estimate remains only when the provider sent no count
- `--ramp` marks the concurrency where goodput peaks, and JSON names the first level whose failure rate crosses 5%

### Added

- Reports print TTFT for the existing TTFB clock. JSON adds `ttft_ms`, `tpot_p50_ms` and `tpot_p95_ms` (time per output token: the generation window divided by completion tokens)
- `HistoryRecord` and `BaselineProvider` carry the new fields, all serde-default
- `ProviderProfile::median_goodput`, `median_failure_rate` and `rank_throughput`
- `StreamEvent` and `RunMetrics` carry `reasoning_tokens` and `reasoning_billed_separately`
- `LaneSummary::tpot_ms`

## [1.10.0] - 2026-11-20

A failed round used to disappear. Latency, tokens/s and the winner were computed from whatever survived, so a provider that timed out half its calls could beat one that answered every call.

### Fixed

- **Failed measured rounds are kept.** Each one records its class (`timeout`, `rate_limit`, `server`, `client`, `stream`, `protocol`, `io`, `config`), the wall time of the attempt that failed, and how many attempts the round used. Warmup failures stay outside the sample
- Rank and `--winner` use goodput: successful-round tokens/s × the success rate. A race with no failures ranks exactly as before. Latency, tokens/s and cost/run stay on the successful rounds and the report says so
- A retry that later succeeds increments `retry_attempts` and is not a failed round. Retries are counted and not priced, because a failed attempt does not return token usage

### Added

- `LaneSummary::failures`, `retry_attempts`, `measured_rounds`, `failure_rate` and `goodput_tokens_per_sec`
- `FailureClass` and `RoundFailure`
- Markdown, terminal and HTML tables gain a Fail column (`failed/measured`). JSON adds the same counts plus the failure list. Prometheus gains `llmrace_failure_rate`, `llmrace_goodput_tokens_per_second` and `llmrace_retry_attempts`

## [1.9.0] - 2026-11-20

Cost follows the cache split the provider already billed. A cache read was priced as a fresh input token, and Anthropic's `input_tokens` (which excludes cache reads and cache writes) was treated as the whole prompt.

### Fixed

- **Cache-aware cost.** OpenAI `prompt_tokens_details.cached_tokens` and Gemini `cachedContentTokenCount` are subsets of the reported prompt count and are priced at the published cached-input rate. Anthropic `input_tokens`, `cache_read_input_tokens` and `cache_creation_input_tokens` are added into the prompt total, with the 5-minute and 1-hour write buckets priced at 1.25× and 2× the base input rate for the Claude models in the table. Bedrock Converse `inputTokens` follows the same split. A usage event that only carries output tokens does not clear a cache count from `message_start`, and it still does not start the TTFB clock
- A model that reports cache tokens but has no cached price in the table is billed at the input rate, and the markdown report says so. Hourly cache storage is not in the per-request usage and is not included
- `--price` rejects non-finite values

### Added

- `StreamEvent` and `RunMetrics` carry `cache_read_tokens`, `cache_write_tokens` and `cache_write_1h_tokens`
- `cost::TokenRates`, `cost::UsageTokens`, `cost::token_rates`, `cost::usage_cost_usd` and `cost::parse_price_override`
- `--price provider/model=in:out[:cached[:write[:write_1h]]]`. A two-part override still means input and output only, and it no longer inherits a built-in cache discount
- JSON reports add the three cache counts on each run and lane, plus `cache_discount_applied`

## [1.8.0] - 2026-11-20

Cost uses the bill the provider sent. Input tokens were previously a
character estimate of the user prompt, so a system prompt or a tool schema
never appeared in the dollar figure.

### Fixed

- **Billed input tokens.** OpenAI `usage.prompt_tokens`, Anthropic `message_start` / `message_delta` `input_tokens`, Gemini `promptTokenCount`, Cohere billed input units, and Bedrock `usage.inputTokens` are kept on the run. `cost_per_run_usd` uses that count when any round reported it. A usage-only event does not start the TTFB clock
- Markdown cost cells that still fall back to the prompt-text estimate are marked with a trailing `~`. The estimate does not include a system prompt or tool schemas

### Added

- `StreamEvent::prompt_tokens`, `LaneSummary::mean_prompt_tokens` and `LaneSummary::prompt_tokens_measured`
- JSON reports add per-run `prompt_tokens` plus lane `prompt_tokens` and `prompt_tokens_measured`

## [1.7.0] - 2026-11-20

Reproducible races. Sampling is now part of the measurement, retries behave
like a production client, and the experimental cloud providers send real
request bodies instead of JSON `null`.

### Added

- **Reproducible sampling**: `--temperature`, `--top-p`, `--seed` and `--system`, plus the same keys on `llmrace.toml` profiles (integer temperatures are accepted). Unset controls are omitted, so a race that does not pass them still measures each provider's own default. Set controls are encoded in the wire's native shape — Cohere's `p`, Anthropic's top-level `system`, Gemini `generationConfig` / `systemInstruction`, Bedrock `inferenceConfig` — and stamped into the markdown, JSON, HTML and ramp reports. OpenAI reasoning models (gpt-5, o-series) keep the system prompt and drop temperature, top-p and seed, because those APIs reject the fields. Out-of-range values fail before the first request
- `Error::Http` carries an optional `retry_after` parsed from a `Retry-After` delay in seconds, and `Error::is_retryable` separates permanent client errors from timeouts, 429 and 5xx
- `provider::benchmark_client`: connect timeout capped at 10 seconds, idle pool sized to the race concurrency, TCP keepalive, and HTTP/2 when the server offers it
- Starter profile `repro` (`temperature = 0`, fixed seed, system prompt)

### Fixed

- **Bedrock and Vertex were sending `null` bodies.** Bedrock now calls Converse Stream — the operation the event-stream decoder already reads (`contentBlockDelta`, `metadata`) — with a real document, percent-encoded model id, `toolConfig` when `--tools` is set, and `Accept: application/vnd.amazon.eventstream`. Vertex now sends the Gemini `streamGenerateContent` document. Both remain experimental until a live account confirms the path ([#126](https://github.com/dfbustosus/llmrace/issues/126), [#127](https://github.com/dfbustosus/llmrace/issues/127))
- **`--retries` retried permanent failures.** A 400, 401, 403 or 404 now fails the round immediately. Retryable failures wait with full-jitter exponential backoff, and a `Retry-After` hint wins (capped at 30 seconds so a hostile header cannot stall the race)

### Changed

- The HTTP client negotiates HTTP/2 when the endpoint offers it, so a concurrency sweep against a cloud API multiplexes on one connection instead of one TCP connection per stream. HTTP/1.1 servers (local daemons) are unchanged. Saturation numbers against HTTP/2 providers can differ from 1.6.0 for that reason

## [1.6.0] - 2026-11-19

The platform release: llmrace grows from a benchmark CLI into a complete
provider evaluation and monitoring platform — define suites, measure with
statistics, gate CI on significance, monitor with alerts, and decide with
data-driven recommendations.

### New capabilities

- **Benchmark suites** (`--suite file.toml`): multiple named races with a combined report — different prompts, concurrency levels, token budgets, sweeps, tool tasks — as one command
- **Provider recommendation** (`--recommend`): analyzes accumulated history and answers "which provider should I use?" — ranked on speed, throughput, stability, cost, and value-for-money (tokens/s per $/M), with cost projections and `--json` for CI
- **Alert webhooks** (`--alert-webhook URL`): watch alerts page Slack/Discord (fire-and-forget, non-blocking); `--alert-test` verifies the pipeline
- **Desktop notifications** (`--notify-desktop`): native notifications on race completion and alerts (macOS/Linux/Windows)
- **Prometheus file export** (`--prom-output`): text-format metrics to a file for node_exporter textfile collector
- **`--version-json`**: machine-readable version info for CI scripts
- Suite entries support `sweep`, `tools`, and `tool_task`

### Quality improvements

- Suite combined reports show real data tables (was empty — run_race now returns LaneSummary results)
- Suite runner propagates all output flags (`--prom-output`, `--alert-webhook`, `--notify-desktop`, `--push-gateway`)
- Comparison table: 17 capability rows, every one a feature no competitor has
- Demo GIF re-recorded with current features (significance, recommendation, doctor)
- `--weights` errors include the actual invalid spec
- Pre-flight credential checks for experimental providers (bedrock/vertex fail immediately, not on first request)
- Vertex token + credentials cached process-wide (was re-authenticating per request)
- Amazon Bedrock provider (experimental): SigV4 + binary event-stream, vector-verified, fuzzed
- Google Vertex AI provider (experimental): service-account JWT RS256, Gemini SSE reuse


### Added

- `--recommend --json`: structured recommendation output for CI and tooling consumers — provider profiles with all metrics, costs, and value-for-money as machine-readable JSON
- `--alert-test`: sends a test alert to your `--alert-webhook` URL (and fires a desktop notification with `--notify-desktop`) so you can verify the pipeline before relying on it in production
- Suite entries support `sweep` (prompt-variant sweeps per suite) and `tools`/`tool_task` (tool-calling benchmarks per suite)

### Improved (professional polish)

- Comparison table expanded to 17 capability rows, including value-for-money, saturation curves, cross-region merging, reasoning honesty, and distribution channels — every row is a feature no competitor has
- Demo GIF re-recorded with the current binary: significance verdict, provider recommendation, and doctor diagnostics
- `--weights` errors now include the actual invalid spec (was just "parsing --weights")
- **Pre-flight credential checks**: `bedrock` and `vertex` fail immediately with the exact env vars needed, instead of starting the race and failing on the first request


### Added

- **`llmrace --recommend`** (enhanced): value-for-money axis (tokens/s per $/M tokens — the metric procurement actually needs), cost projections ("cheapest provider saves ≈$X/mo at 1k req/day"), and a helpful note listing unpriced providers with the exact `--price` command to fix them
- Suite runner now propagates `--prom-output`, `--alert-webhook`, `--notify-desktop`, and `--push-gateway` to each suite's races (previously silently dropped)
- Analyzes accumulated `--record` history and answers the question every benchmark leads to — *which provider should I use?* Ranks providers on four axes (fastest, highest throughput, most stable, cheapest) with a plain-language recommendation for latency-sensitive vs batch workloads. No competitor does this
- **Benchmark suites** (fixed): combined report now includes real data tables per suite (latency, TTFB, throughput, ITL, cost) — previously the tables were empty because the suite runner discarded LaneSummary results. `run_race` refactored to return `(exit_code, Vec<LaneSummary>)`: `llmrace --suite file.toml` runs multiple named races sequentially (different prompts, concurrency levels, token budgets) and produces a combined markdown report with one ranked table per suite. Suite entries support `providers`, `runs`, `warmup`, `concurrency`, `max_tokens`, `prompt`, and `prompt_file` — see `examples/llmrace.suite.toml`. Exit code reflects all suites (any failure → 1)
- **Watch alert webhooks**: `--alert-webhook URL` POSTs alerts (fire-and-forget, non-blocking) as JSON with both `text` (Slack) and `content` (Discord) fields — one URL serves either platform. Turns `--watch` into a production on-call tool: degraded providers page you through your existing alerting stack
- **Desktop notifications**: `--notify-desktop` sends native notifications (macOS Notification Center, Linux `notify-send`, Windows toast) on race completion ("mock won at 87 tok/s — 4 lanes raced") and on every watch alert — no terminal-watching required
- `--prom-output <file>`: writes Prometheus text-format metrics to a file after the race — no pushgateway needed. Pairs with node_exporter's textfile collector or any file-based scrape setup; complements the existing `--push-gateway`


## [1.5.1] - 2026-11-18

Vertex performance fix: per-request auth overhead eliminated (token
exchange, HTTP client creation, and credentials file re-read were all
happening on every streamed completion). No behavioral changes otherwise.


### Fixed

- **Vertex per-request overhead eliminated**: every streamed completion was doing a full OAuth2 token exchange (~500 ms), creating a fresh HTTP client, AND re-reading the credentials JSON from disk. Tokens are now cached process-wide (refreshed within 60 s of expiry), `fetch_token` reuses the caller's client, and the ServiceAccount file is read once per process (errors not cached, so fixes are picked up)


## [1.5.0] - 2026-11-17

The enterprise-cloud release: both remaining provider gaps — Amazon Bedrock
and Google Vertex AI — implemented with the same honest discipline (verified
crypto primitives, fuzzed parsers, experimental labels where live
verification is pending). Eighteen providers total.


### Added

- **Provider: Google Vertex AI** (`vertex`, **experimental**): service-account OAuth2 (JWT RS256 construction structurally tested against a real 2048-bit key; token exchange not yet live-verified — #127), reusing the Gemini SSE wire for streaming and `--models`. Credentials: `GOOGLE_APPLICATION_CREDENTIALS` + `GOOGLE_CLOUD_PROJECT` + `GOOGLE_CLOUD_REGION`. The RSA decision: RustCrypto's audited `rsa` crate (pure Rust, no unsafe) — vendoring big-integer RSA would be reckless
- `--models bedrock` calls the SigV4-signed ListFoundationModels API (AWS-confirmed signature format with fake creds → HTTP 403 "invalid security token")

### Fixed

- `--models bedrock` panicked (`unreachable!` in the discovery URL match)
- README comparison table: provider count refreshed (18 + custom)


### Fixed

- `--models bedrock` panicked (`unreachable!` in the discovery URL match); it now calls the SigV4-signed ListFoundationModels API — and with fake credentials AWS answers HTTP 403 "invalid security token", which live-confirms the signature *format* is well-formed even before real-account verification (#126)
- README comparison table: provider count refreshed (17 + custom)


### Added

- **Provider: Amazon Bedrock** (`bedrock`, **experimental**): SigV4 request signing and the AWS binary event-stream wire format, both implemented dependency-free (vendored SHA-256/HMAC/CRC-32C) and verified against published test vectors (FIPS 180-4, RFC 4231, iSCSI CRC-32C); the frame parser is a new fuzz target (148k clean runs locally). Credentials from `AWS_ACCESS_KEY_ID`/`AWS_SECRET_ACCESS_KEY`/`AWS_SESSION_TOKEN` + `AWS_REGION`. **The end-to-end path is not yet live-verified against a real account** — labeled experimental in `--list` and the README; reports welcome on #126
- Fuzz matrix now covers all three parser boundaries: SSE, provider JSON, event-stream frames


### Verified (post-1.3.2 acceptance)

- Scratch image raced a **live cloud API**: gpt-4o-mini at 167 tok/s from inside the 2.9 MB `FROM scratch` container — full streaming TLS path, not just mock
- GitHub Action self-test green against 1.3.2 (latest-path and pinned-version jobs)
- 40-second watch soak: alternating mock + local-Ollama rounds, `--alert-rounds 2` debounce armed, graceful SIGINT, both providers recorded to history and rendered in the final report


## [1.3.2] - 2026-11-16

Static everything: musl builds for linux amd64+arm64 (seven release
targets), a 2.9 MB `FROM scratch` Docker image, and the Bedrock/Vertex
contribution designs. No behavioral changes.


### Added

- **musl static builds** for linux amd64+arm64 (release matrix now 7 targets) and a `FROM scratch` Docker image — **2.9 MB total**, zero glibc surface, verified live in-container (race + TLS doctor); the ubuntu image remains as the `latest` tag, scratch ships as `:scratch`
- Provider design issues for **Amazon Bedrock** (#126: SigV4 signer testable against AWS's public vectors + the AWS binary event-stream parser) and **Google Vertex AI** (#127: service-account OAuth2, SSE decoding already done) — both `good first issue`, scoped for contributors with credentials
- `docs/launch/launch-kit.md`: Show HN + Reddit posts and launch checklist


## [1.3.1] - 2026-11-16

The reliability patch: two live-found correctness fixes, compile-time safety
guarantees, enforced contracts, two new distribution channels, and graceful
degradation everywhere. No new concepts to learn — everything gets more
honest or more robust.

### Fixed

- **Reports state the rounds actually measured**: `--duration` previously wrote its internal 100,000-round sentinel into markdown/JSON metadata (and a graceful interrupt would overstate too); metadata now reflects reality
- **Tool-mode reasoning attribution fixed** (live-found): streamed tool-argument tokens never counted toward the visible estimate, so classic models showed phantom `🧠` annotations in `--tools` mode (gpt-4o-mini: 🧠45); argument fragments and their characters now count, and the 🧠 annotation only renders for known reasoning models — live-verified: gpt-4o-mini clean at 53 tok/s, gpt-5-nano honestly 🧠499 in the same race
- **Two new distribution channels**: `dfbustosus/llmrace-action@v1` — a composite GitHub Action (one-line CI adoption, self-tested with zero-key mock and pinned-version jobs) — and `ghcr.io/dfbustosus/llmrace` multi-arch Docker images built on every release tag (glibc-matched ubuntu 24.04 base; verified locally through race/doctor in-container)
- Release matrix gains **Linux ARM64** (`aarch64-unknown-linux-gnu`, native runner) — the binary the ARM Docker image needs
- **CLI contract test**: the README's "flags are a contract" stability promise is now mechanically enforced — a test asserts all fifty documented flags exist in `--help`, so removing or renaming any of them fails CI
- `--help` is organized into sections (Race, Custom endpoint, Prompt shaping, Output, Scoring, CI gates, History & monitoring, Modes) — forty-plus flags were previously a single unstructured wall
- `#![forbid(unsafe_code)]` at crate level (library and binary): the zero-unsafe audit result is now a compile-time guarantee, not a snapshot; the binary's single guarded `expect` replaced with a pattern match — runtime paths are panic-free by construction
- **Crates.io tarball slimmed by 2.5 MB**: the demo GIF, social preview and `.github` machinery shipped inside every `cargo install llmrace` download since 0.5 — now excluded (95 → 79 files; the schema, example workflow and release guide still ship)
- **Distributed pipeline validated end-to-end with real region diversity**: the probe workflow dispatched on a GitHub runner auto-detected "California", stamped it via `--region`, and its artifact merged with a "SouthAmerica" local report — the full probe → artifact → `--merge` story is proven, not just tested
- Demo GIF re-recorded with the significance verdict in the closing table (a real p = 0.85 "could be noise" call — the honesty is the feature)
- README real-world results refreshed with significance-era data (the p=0.010 verdict leads the story); `--duration` memory characteristics documented (~2 KB/round/lane; prefer `--watch` for horizon monitoring)
- TUI lanes flag reasoning models (🧠) when finished, matching the tables; `--histogram` gains a TTFB distribution ladder alongside the latency ladder
- `--models` works with custom endpoints: `--models myvllm --endpoint … --provider-name myvllm` lists any OpenAI-compatible server's models (bare `--models` includes the custom endpoint too)
- `--ramp` handles SIGINT gracefully: the in-flight phase finishes, remaining levels are skipped, and the partial curve is still reported
- **Graceful interrupt for headless races**: SIGINT during `--no-tui` (or piped-output) races now finishes in-flight rounds and writes partial reports instead of losing everything — previously only `--watch` handled Ctrl-C; additive `spawn_lane_stoppable` API
- `list_models` derives its URL with RFC 3986 `Url::join` semantics instead of string surgery — custom endpoints with ports, query strings or unusual paths resolve correctly (live-verified against OpenAI and Ollama)
- New `decode_payload` fuzz target: the provider-JSON decoder (an untrusted parser boundary) is now fuzzed alongside the SSE parser in CI
- README documents the ITL local-scheduling caveat

- Significance verdicts label same-provider multi-model races as `openai/gpt-4o-mini vs openai/gpt-4.1` (previously an ambiguous `openai vs openai`), mirroring the podium


## [1.3.0] - 2026-11-15

The breadth-and-reliability release: two more providers, price-aware podiums, watch hardening, and CI ergonomics end to end.

### Added

- Providers: **DeepInfra** (`deepinfra`) and **Hyperbolic** (`hyperbolic`), OpenAI-compatible with default-model pricing locked by the coverage test
- **Cost as a podium weight**: `--weights tps=60,cost=40` ranks price-aware; the cost axis applies only when every scored lane has pricing data (otherwise the weight is renormalized away, never silently favoring unpriced lanes)
- `--out -` streams the markdown report to stdout (siblings keep conventional filenames) — pipe straight into `$GITHUB_STEP_SUMMARY`
- **TTFB p50/p95** in JSON reports (`ttfb_p50_ms`, `ttfb_p95_ms`): tail first-token latency, not just the mean
- `--alert-rounds N` (with `--watch`): alerts fire only after N consecutive degraded rounds — one-off network blips no longer page you (default 1 keeps the immediate behavior)
- Model-not-found HTTP errors append a `llmrace --models <provider>` hint pointing at live discovery
- `--trend` shows the median ITL p95 column for providers whose recorded history carries it
- **Non-terminal stdout runs headless automatically**: forgetting `--no-tui` in CI no longer garbles output — llmrace detects piped stdout, runs headless and prints a one-line note
- History records reasoning data (`reasoning_tokens`, `thinking_ms_estimate`); the dashboard renders a thinking-time series for reasoning models; sqlite migrates additively
- The `race.json` schema is committed at [`docs/schema.json`](docs/schema.json) with a CI drift check, so CI consumers can reference a stable URL
- End-to-end `--baseline --require-significance` gate test through the real binary (record → replay → pass with an explanatory verdict; platform jitter is absorbed by the significance requirement)
- Maintainer release guide (`docs/release.md`) and a `cargo publish` dry-run before the real publish

### Fixed

- **`--watch` resolved one model from the first provider and raced every lane with it** — `openai=gpt-4o-mini ollama=llama3.2:1b --watch` asked Ollama for `gpt-4o-mini` and 404'd. New additive `watch_with_models` API races each lane with its own resolved model (regression-tested end-to-end)

## [1.2.0] - 2026-11-15

The statistics release: race rankings carry error bars, CI gates distinguish real regressions from noise, and `--ramp` finds each provider's saturation point.

### Added

- **Statistical significance verdicts**: reports run Welch's t-test on per-run latencies between the top two lanes — `⚖ groq vs openai: Δ -172 ms, significant (p=0.012)` in the terminal and markdown, structured in JSON (`significance.p_value`) — so rankings based on noise are called out as such
- **Significance-aware CI gates**: `--baseline`/`--compare` compute per-metric Welch p-values from per-run data (rendered inline: `p=0.012` / `p=0.61 n.s.`); `--require-significance` fails the gate only on statistically significant breaches — flaky thresholds over noise no longer fail pipelines
- **`--ramp 1,2,4,8` saturation-curve mode**: races every provider at each concurrency level and reports throughput per level with each provider's peak marked (⬇ on >10% degradation past it). Markdown curve, structured JSON (`mode: "ramp"`) and `--html` with an SVG per-provider saturation chart; conflicts with `-c`/`--sweep`/`--watch`
- **Custom prompt variants**: `[variants] sql = "…"` in `llmrace.toml` defines sweep shapes of your own; `--sweep sql,short` mixes them with built-ins (customs override built-ins by name)
- `--prompt-file <path>` (or `-` for stdin) for long prompts
- `docs/example-latency-gate.yml`: ready-to-copy GitHub Actions workflow for the significance-aware CI gate

### Changed

- Lane orchestration extracted into a shared `race_collect` core used by both the standard race and ramp phases

## [1.1.1] - 2026-11-15

### Fixed

- **Markdown reasoning lanes rendered `*****` instead of tokens/s**: the 🧠-annotated value was passed pre-formatted into the template's `{:.1}` slot, where precision truncated the string to one character; the value and marker now render (`**131.0** 🧠510`), regression-tested on the markdown path

### Added

- `llmrace --models [provider]`: lists the models a provider currently offers (OpenAI-compat `/v1/models`, Anthropic, Gemini and Cohere shapes); bare `--models` queries every auto-detected provider — no more guessing `-m` values
- `llmrace --schema`: prints the JSON Schema (draft 2020-12) for `race.json`, so CI consumers can validate reports with standard tooling; a test keeps the schema and real reports in sync
- `--tools` now conflicts with `--sweep` (both control the prompt; the tool prompt was silently discarded before)
- TUI lanes past 800 ms without a first token show `⏳ thinking… 1.9s` instead of the misleading `▶ streaming…` (reasoning models think before the first visible token)
- `--doctor` reports available llmrace upgrades from crates.io (one user-initiated GET; the race path never phones home)

## [1.1.0] - 2026-11-15

The metrics-honesty and hardening release: reasoning models measured truthfully end-to-end, distributed probes completed with cross-region merging, three security fixes, and six correctness fixes — including two where the tool silently reported wrong data (a pricing row that never matched, Prometheus series that overwrote each other).

### Added

- **Reasoning metrics end-to-end**: reports split `visible_tokens` from hidden `reasoning_tokens` (🧠n annotations in tables), tokens/s uses the effective generation window so burst delivery cannot inflate throughput (live-verified: gpt-5-nano 19,000 → 200 tok/s), and `thinking_ms_estimate` scales server time by the reasoning-token share
- **Cross-region merge**: `llmrace --merge a.json,b.json,…` renders a per-provider region table with ⚡ (best TTFB) and 🚀 (best throughput); `--region` stamps reports (probe workflow updated), `--merge --json` writes machine-readable output
- **Tool-task registry**: `--tools [weather|math|lookup]` — per-wire schemas and per-task argument validators; tool validity is scored against the lane's own task
- Providers: **LM Studio** (`lmstudio`, :1234) and **llama.cpp llama-server** (`llamacpp`, :8080) — opt-in locals excluded from auto-detect, with `--doctor` checks
- `provider=model` positional lanes race several models of one provider head-to-head (podium and tables disambiguate with `provider/model` labels)
- Inter-token latency (ITL p50/p95, stutter count >250ms) in tables and JSON; history records `itl_p95_ms`; dashboard renders an ITL series; sqlite migrates additively
- `--retries N` with linear backoff; `--winner` + `--weights`; `--compare a.json,b.json`; `--html` shareable report; `--region`
- `--watch --record`: watch sessions feed the trend history
- Library: `llmrace::gates` (TTFB gate, outage detection), `Sample::percentiles`, `provider::is_reasoning_model`, public `Tui::render`
- Racing a reasoning model with `--max-tokens` under 512 prints a starvation hint

### Changed

- **Honest throughput for reasoning models** (#125): tokens/s divides usage tokens by the effective generation window (observed window widened to provider-reported server time when longer); no-usage token fallback estimates from delivered characters instead of SSE event count
- Profile precedence uses clap `ValueSource` (no argv scanning; `-n 1`, `--runs 1`, `--runs=1` all reliably win); profiles accept `retries`
- `--doctor`: concurrent endpoint probes, spec-derived local-daemon checks, opt-in locals no longer report as failed when not running; `--list --json` includes `opt_in`
- SSE parser O(n) per block (bench-proven); percentile ladders single-sort (7× on 10k samples)
- `provider` split into `spec`/`request`/`stream`, `bench` into `metrics`/`summary`/`engine` — public API unchanged
- `--record` skips failed lanes (matching `--watch`); markdown notes lanes without pricing data
- Mid-stream timeouts name model, window and tokens received; README documents same-provider multi-model rate-limit sharing

### Fixed

- **Pricing lookups were case-sensitive**: the Together row never matched its lowercased key — its cost column has been empty since the table was added; a coverage test now locks every cloud default model to a pricing row
- **Total-outage runs exit non-zero**: `--max-ttfb`/`--baseline` previously passed when every provider failed (a green pipeline over a complete outage)
- Prometheus export: sweep variants carry a `variant` label (series no longer overwrite each other); provider names are label-escaped
- `--baseline` + `--sweep`: variant lanes match their variant baseline entry (fallback to plain) instead of all matching the first entry
- `--sweep --winner`: per-variant podiums — variants race different prompts and must not compete head-to-head
- TUI header showed `100000 rounds` with `--duration`; CSV injection (RFC-4180 quoting); `--json --out x.json` no longer writes `x.json.json`
- SSE parser accepts bare-CR separators per spec

### Security

- **Stored XSS in `--html` reports and the dashboard**: provider/model/prompt/error text landed raw in HTML; a model id like `<script>` executed in any shared report. All interpolations escaped, regression-tested with hostile inputs
- API keys never appear in any output — enforced by a leak-guard test over stdout/stderr/md/json/csv/html
- CSV fields with commas/quotes/newlines are RFC-4180 quoted

## [1.0.0] - 2026-11-14

First stable release. The surface is frozen: CLI flags are a contract, library changes follow semver, report schemas only change additively, and `--baseline`/`--compare` keep parsing reports written since 0.3. No functional changes since 0.8.0 — this tag is the freeze.

## [0.8.0] - 2026-11-14

### Added

- `--html`: self-contained shareable race report — podium (with `--winner`), ranked table and per-run latency bars showing the TTFB vs generation split, no server or external assets

### Fixed

- **Honest throughput for reasoning models** (#125): tokens/s now divides usage tokens by the *effective* generation window — the observed streaming window widened to the provider-reported server processing time when longer. gpt-5/o-series runs previously reported burst artifacts (e.g. 30,000 tok/s); live-verified gpt-5-nano now reports ~200 tok/s, in line with gpt-4o-mini. TTFB was already honest (includes thinking time)
- Token-count fallback (when a provider reports no usage) estimates from delivered characters instead of counting SSE events, so coalesced multi-token deltas are no longer undercounted
- SSE parser accepts bare-CR line endings per spec (`\r\r` is a valid event separator)
- `--profile` now detects combined short flags (`-n5`, `-c8`) as explicit CLI overrides that win over profile values
- Docs: `--baseline` + `--sweep` comparison semantics documented

## [0.7.0] - 2026-11-14

### Added

- `provider=model` positional lanes: `llmrace openai=gpt-4o-mini openai=gpt-4.1` races several models of the same provider head-to-head in one run — TUI lanes, tables and the podium disambiguate them with `provider/model` labels

## [0.6.0] - 2026-11-14

### Added

- **Inter-token latency (ITL) metrics**: p50/p95 of the gaps between consecutive streamed tokens, plus a stutter count (gaps over 250 ms) — streaming *smoothness* alongside raw throughput. Shown in the terminal and markdown tables, and as `itl_p50_ms`/`itl_p95_ms`/`stutters` in JSON reports
- `--retries N`: retry a failed round up to N additional times before it counts as failed — resilience against transient provider errors in CI runs
- `--winner` (+ `--weights ttfb=30,tps=40,p95=30`): composite podium scoring across successful lanes, best-normalized per metric (winner scores 100); included in the markdown report as a Podium section
- `--compare a.json,b.json`: side-by-side diff of two saved JSON reports without racing — before/after deploy comparisons reusing the regression table

### Fixed

- Markdown report table was misaligned: the header lacked the Server and Network columns, so every value after Latency rendered one column left and cost dangled outside the table
- TUI: a transient round error permanently marked the lane red even when later rounds succeeded — errors now clear when the lane recovers

## [0.5.1] - 2026-11-14

### Changed

- Dependencies: toml 1.2.0 → 1.2.1, rusqlite 0.41 → 0.42 (`sqlite` feature), clap_mangen 0.2 → 0.3
- CI: actions/checkout v7, actions/upload-artifact v7, codecov-action v7, action-gh-release v3

## [0.5.0] - 2026-11-10

## [0.4.2] - 2026-11-09

## [0.4.1] - 2026-11-08

### Added

- TUI: live streaming token preview — lanes show the actual generated text (`▊ The lighthouse stands...`) while streaming, and the provider rate limit (`ratelimit: 29999 left`) when finished
- `--max-ttfb <ms>`: CI gate that exits 1 when any provider's mean TTFB exceeds the threshold — simpler than a full baseline for basic latency alerting
- `llmrace --init`: creates a starter `llmrace.toml` with annotated profiles (fast, overnight, saturation, ci)
- `--quiet`: suppresses banner, progress lines and result table — for scripts and CI pipelines
- TUI: finished lanes display provider-reported server time (`⚡327ms sv`)
- **Server vs network latency breakdown**: llmrace now captures provider-reported server-side processing time from response headers (OpenAI's `openai-processing-ms`), plus request IDs and rate-limit status. Reports show `Server` (provider-side) and `Network` (measured TTFB minus server time) columns, letting users distinguish "slow model" from "far away server"
- Per-provider model overrides: `-m ollama=llama3.2:1b -m gpt-4o-mini` — plain entries stay global, `provider=model` entries target one lane, enabling mixed cloud/local races
- Live-API smoke tests (opt-in): `cargo test --test live_openai -- --ignored` validates the full HTTP+SSE path and honest cloud TTFB against real OpenAI
- TUI: finished lanes show an estimated blended price per million tokens when the model has known pricing
- Man page: `llmrace --man` emits roff for packaging (`llmrace --man > llmrace.1`)
- Machine-readable outputs: `--list --json` (full registry with availability) and `--doctor --json` (structured check results)
- `--price provider/model=input:output` (repeatable): override stale per-model pricing from the CLI; takes precedence over the built-in table
- `llmrace --doctor`: environment diagnostics — API keys, endpoint egress (any HTTP status counts), local Ollama, config discovery and history validity, with a bug-report-ready summary
- `--price provider/model=input:output` (repeatable): override stale per-model pricing from the CLI; takes precedence over the built-in table
- Shell completions: `llmrace --completions <bash|zsh|fish|powershell|elvish>`

### Changed

- `--duration N` now runs measured rounds until N seconds have actually elapsed (previously a round-count estimate)

### Fixed

- Markdown report TTFB column rendered empty (format specifier truncated the formatted string to zero characters)
- Trend deltas now capped at ±9999% and display as integer percentages (previously raw `+86088.6%` from comparing across the TTFB measurement fix boundary)
- Trend analysis excludes records with zero throughput or zero TTFB (failed runs no longer pollute trend windows)
- Demo GIF: now a real mixed race — cloud OpenAI lane vs local Ollama vs mock with per-provider models
- **gpt-5 / o-series support**: these models reject `max_tokens`; llmrace now sends `max_completion_tokens` for them (verified live against gpt-5-nano — previously HTTP 400, now races)
- Pricing table: removed models deprecated by OpenAI (gpt-4.1-nano, o3-mini), verified against the live API
- **TTFB measurement**: the clock now starts immediately before the request is sent, including connection, TLS and queueing — previously it started when response headers arrived, which reported impossible sub-millisecond cloud TTFB
- Security: rusqlite 0.32 → 0.41 — bundled SQLite updated past RUSTSEC-2026-0459 / CVE-2026-119375 (caught by the supply-chain workflow)
- README real-world results refreshed with honest cloud-vs-local data (OpenAI gpt-4o-mini vs local Ollama), including tool-call validity rates
- `llmrace.toml` profiles reject unknown keys — typos like `run` instead of `runs` now fail with the expected key named instead of silently using defaults
- Ollama 404 model-not-found errors now append an actionable hint (`ollama pull <model>` or pass `-m <model>`)
- Demo GIF: lanes now race with an explicitly pulled model (`-m llama3.2:1b`) — the previous recording failed both Ollama lanes with red 404 model-not-found errors
- Demo GIF tightened: four-lane sweep race (Ollama vs mock, short/json variants) and doctor closing scene; smaller canvas, no dead air, no table wrapping
- Demo GIF re-recorded against the live TUI (real Ollama lane streaming against the instant mock lane, finish flags, post-race table, trend output)
- TUI: lanes in `--sweep` runs are now keyed by provider **and** variant; before, all variants of one provider streamed into a single lane and token counts collided

## [0.4.0] - 2026-11-08

### Added

- README: real-world benchmark section (local Ollama llama3.2:1b: 60.2 tok/s, sub-ms TTFB, 3/3 valid tool calls)
- Optional SQLite history backend: build with `--features sqlite` and run with `--storage sqlite` (transactional writes, `(provider, timestamp)` index); JSONL remains the default
- Static HTML dashboard: `llmrace --dashboard [--out file.html]` renders recorded history into a self-contained dark-theme page with per-provider SVG time series, median guides, model-swap annotations and last-run tables — no server, no JavaScript
- Prometheus pushgateway export: `--push-gateway URL` PUTs gauges (TTFB, latency mean/median/p95, tokens/s, cost, tool validity) in text exposition format after each race
- Tool-call benchmark mode: `--tools` races a weather-function task with per-wire tool schemas (OpenAI, Anthropic, Gemini, Cohere), decodes streamed argument fragments, and reports `tool_validity` (valid JSON containing `city`) per provider in JSON reports
- Provider: Cohere (native v2 chat streaming with legacy v1 decoding)
- Providers: xAI Grok, Perplexity Sonar
- Azure OpenAI support via `AuthKind::ApiKeyHeader` (`ProviderSpec::azure_openai`)
- Percentile histograms: `--histogram` renders p10–p99 ladders and block-bar latency distributions
- Doc-tests across cost, variants, regression and history modules

## [0.3.0] - 2026-11-07

### Added

- Persistent history and trends: `--record` appends every race to `~/.local/share/llmrace/history.jsonl`; `--trend [--days N] [providers…]` renders per-provider TTFB/throughput drift versus the rolling median with model-swap annotations
- Homebrew distribution: `brew install dfbustosus/tap/llmrace` ([tap](https://github.com/dfbustosus/homebrew-tap))
- Watch mode: `llmrace --watch --every 900` re-runs the race on an interval, compares TTFB and p95 against rolling medians, prints `⚠ ALERT` lines on degradation, and exits gracefully on Ctrl+C with a session summary and final report
- Prompt-variant sweeps: `--sweep short,long,code,json,reasoning` runs the full race once per prompt shape; reports emit one ranked table per variant and JSON entries carry a `variant` label
- `--profile <name>`: benchmark profiles loaded from `llmrace.toml` (repo root or XDG config), explicit CLI flags win (#20)
- Regression mode: `--baseline <report.json> --max-regression <pct>` compares fresh results against a saved report, prints an old → new diff table and exits `1` when any provider regresses (#16)
- Providers: Google Gemini native streaming (#17); DeepSeek, Mistral, Together, Fireworks, Cerebras (#18)
- Supply-chain CI: cargo-deny (advisories, licenses, sources) and dependabot for cargo + actions (#23, #24)

### Changed

- MSRV raised from 1.82 to **1.88**: the 2026 dependency graph (clap 4.6 / darling, ICU4X, ratatui) requires edition-2024-capable toolchains (#22)
- **Breaking (pre-1.0)**: `SseParser::feed` returns `Result` and enforces a 1 MiB buffer cap, erroring on separatorless floods (#48)

### Fixed

- Saturation-throughput aggregation under `--concurrency N`: rounds now aggregate wall-clock window instead of averaging per-stream rates

## [0.2.0] - 2026-11-07

### Added

- Live TUI race with per-lane streaming token counts, TTFB and finish times
- Benchmarks: TTFB, tokens/s over the generation window, p50/p95 with linear interpolation, 95% Student-t confidence intervals, 3σ outlier flagging, warmup rounds excluded from stats
- `--concurrency` saturation mode, `--timeout` mid-stream enforcement, panic containment per request
- Reports: markdown (paste-ready), JSON (full per-run data), CSV
- Custom OpenAI-compatible endpoints via `--endpoint` / `--provider-name` / `--api-key-env` (vLLM, LiteLLM, Together…)
- Library-grade core: typed `thiserror` errors, `#![deny(missing_docs)]`, `#![deny(clippy::unwrap_used)]`, zero-copy SSE parser with exhaustive chunk-boundary tests
- Criterion benchmarks for SSE parsing and statistics
- Cross-platform CI (Linux, macOS, Windows): fmt, clippy `-D warnings`, tests, benches, docs, end-to-end mock race
- Release pipeline: tagged builds ship binaries for 4 targets with SHA-256 checksums and auto-publish to crates.io

## [0.1.0] - 2026-11-07

### Added

- Initial release: race OpenAI, Anthropic, Groq, OpenRouter and local Ollama with a live TUI and markdown/JSON reports.

[Unreleased]: https://github.com/dfbustosus/llmrace/compare/v1.63.0...HEAD
[1.63.0]: https://github.com/dfbustosus/llmrace/compare/v1.62.0...v1.63.0
[1.62.0]: https://github.com/dfbustosus/llmrace/compare/v1.61.0...v1.62.0
[1.61.0]: https://github.com/dfbustosus/llmrace/compare/v1.60.0...v1.61.0
[1.60.0]: https://github.com/dfbustosus/llmrace/compare/v1.59.0...v1.60.0
[1.59.0]: https://github.com/dfbustosus/llmrace/compare/v1.58.0...v1.59.0
[1.58.0]: https://github.com/dfbustosus/llmrace/compare/v1.57.0...v1.58.0
[1.57.0]: https://github.com/dfbustosus/llmrace/compare/v1.56.0...v1.57.0
[1.56.0]: https://github.com/dfbustosus/llmrace/compare/v1.55.0...v1.56.0
[1.55.0]: https://github.com/dfbustosus/llmrace/compare/v1.54.0...v1.55.0
[1.54.0]: https://github.com/dfbustosus/llmrace/compare/v1.53.0...v1.54.0
[1.53.0]: https://github.com/dfbustosus/llmrace/compare/v1.52.0...v1.53.0
[1.52.0]: https://github.com/dfbustosus/llmrace/compare/v1.51.0...v1.52.0
[1.51.0]: https://github.com/dfbustosus/llmrace/compare/v1.50.0...v1.51.0
[1.50.0]: https://github.com/dfbustosus/llmrace/compare/v1.49.0...v1.50.0
[1.49.0]: https://github.com/dfbustosus/llmrace/compare/v1.48.0...v1.49.0
[1.48.0]: https://github.com/dfbustosus/llmrace/compare/v1.47.0...v1.48.0
[1.47.0]: https://github.com/dfbustosus/llmrace/compare/v1.46.0...v1.47.0
[1.46.0]: https://github.com/dfbustosus/llmrace/compare/v1.45.0...v1.46.0
[1.45.0]: https://github.com/dfbustosus/llmrace/compare/v1.44.0...v1.45.0
[1.44.0]: https://github.com/dfbustosus/llmrace/compare/v1.43.0...v1.44.0
[1.43.0]: https://github.com/dfbustosus/llmrace/compare/v1.42.0...v1.43.0
[1.42.0]: https://github.com/dfbustosus/llmrace/compare/v1.41.0...v1.42.0
[1.41.0]: https://github.com/dfbustosus/llmrace/compare/v1.40.0...v1.41.0
[1.40.0]: https://github.com/dfbustosus/llmrace/compare/v1.39.0...v1.40.0
[1.39.0]: https://github.com/dfbustosus/llmrace/compare/v1.38.0...v1.39.0
[1.38.0]: https://github.com/dfbustosus/llmrace/compare/v1.37.2...v1.38.0
[1.37.2]: https://github.com/dfbustosus/llmrace/compare/v1.37.1...v1.37.2
[1.37.1]: https://github.com/dfbustosus/llmrace/compare/v1.37.0...v1.37.1
[1.37.0]: https://github.com/dfbustosus/llmrace/compare/v1.36.0...v1.37.0
[1.36.0]: https://github.com/dfbustosus/llmrace/compare/v1.35.1...v1.36.0
[1.35.1]: https://github.com/dfbustosus/llmrace/compare/v1.35.0...v1.35.1
[1.35.0]: https://github.com/dfbustosus/llmrace/compare/v1.34.0...v1.35.0
[1.34.0]: https://github.com/dfbustosus/llmrace/compare/v1.33.0...v1.34.0
[1.33.0]: https://github.com/dfbustosus/llmrace/compare/v1.32.1...v1.33.0
[1.32.1]: https://github.com/dfbustosus/llmrace/compare/v1.32.0...v1.32.1
[1.32.0]: https://github.com/dfbustosus/llmrace/compare/v1.31.0...v1.32.0
[1.31.0]: https://github.com/dfbustosus/llmrace/compare/v1.30.0...v1.31.0
[1.30.0]: https://github.com/dfbustosus/llmrace/compare/v1.29.0...v1.30.0
[1.29.0]: https://github.com/dfbustosus/llmrace/compare/v1.28.0...v1.29.0
[1.28.0]: https://github.com/dfbustosus/llmrace/compare/v1.27.0...v1.28.0
[1.27.0]: https://github.com/dfbustosus/llmrace/compare/v1.26.0...v1.27.0
[1.26.0]: https://github.com/dfbustosus/llmrace/compare/v1.25.1...v1.26.0
[1.25.1]: https://github.com/dfbustosus/llmrace/compare/v1.25.0...v1.25.1
[1.25.0]: https://github.com/dfbustosus/llmrace/compare/v1.24.0...v1.25.0
[1.24.0]: https://github.com/dfbustosus/llmrace/compare/v1.23.0...v1.24.0
[1.23.0]: https://github.com/dfbustosus/llmrace/compare/v1.22.0...v1.23.0
[1.22.0]: https://github.com/dfbustosus/llmrace/compare/v1.21.0...v1.22.0
[1.21.0]: https://github.com/dfbustosus/llmrace/compare/v1.20.0...v1.21.0
[1.20.0]: https://github.com/dfbustosus/llmrace/compare/v1.19.0...v1.20.0
[1.19.0]: https://github.com/dfbustosus/llmrace/compare/v1.18.0...v1.19.0
[1.18.0]: https://github.com/dfbustosus/llmrace/compare/v1.17.0...v1.18.0
[1.17.0]: https://github.com/dfbustosus/llmrace/compare/v1.16.0...v1.17.0
[1.16.0]: https://github.com/dfbustosus/llmrace/compare/v1.15.0...v1.16.0
[1.15.0]: https://github.com/dfbustosus/llmrace/compare/v1.14.0...v1.15.0
[1.14.0]: https://github.com/dfbustosus/llmrace/compare/v1.13.0...v1.14.0
[1.13.0]: https://github.com/dfbustosus/llmrace/compare/v1.12.0...v1.13.0
[1.12.0]: https://github.com/dfbustosus/llmrace/compare/v1.11.0...v1.12.0
[1.11.0]: https://github.com/dfbustosus/llmrace/compare/v1.10.0...v1.11.0
[1.10.0]: https://github.com/dfbustosus/llmrace/compare/v1.9.0...v1.10.0
[1.9.0]: https://github.com/dfbustosus/llmrace/compare/v1.8.0...v1.9.0
[1.8.0]: https://github.com/dfbustosus/llmrace/compare/v1.7.0...v1.8.0
[1.7.0]: https://github.com/dfbustosus/llmrace/compare/v1.6.0...v1.7.0
[0.5.0]: https://github.com/dfbustosus/llmrace/compare/v0.4.2...v0.5.0
[0.4.2]: https://github.com/dfbustosus/llmrace/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/dfbustosus/llmrace/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/dfbustosus/llmrace/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/dfbustosus/llmrace/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/dfbustosus/llmrace/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/dfbustosus/llmrace/releases/tag/v0.1.0
