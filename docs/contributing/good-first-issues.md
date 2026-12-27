# Good First Issues — The Contributor Ladder

Pick the lowest rung that interests you. Every rung lands a real, credited commit; maintainers aim for a first response within **48 hours** on every issue and PR (see `CONTRIBUTING.md`).

## Rung 1 — Data (no Rust)

1. **Leaderboard shootout on your hardware** — run `scripts/submit.sh` on any Apple Silicon, NVIDIA, AMD, or cloud rig and open the submission PR it prints. Acceptance: CI `leaderboard-verify` green; your `@handle` credited on the board.
2. **Second engine, same hardware** — repeat a shootout with a different local engine (Ollama vs llama.cpp vs MLX vs vLLM) so the board gains an engine-vs-engine pair. Acceptance: same as above, `--category local`.

## Rung 2 — Small code (one file, named tests)

3. **Pricing row** — add a provider/model price to `src/cost.rs` verified against the provider's public pricing page, following `scripts/audit_pricing.py`. Acceptance: `cargo test --locked cost` green and the audit script agrees.
4. **OpenAI-compatible provider** — add a `ProviderSpec::<name>()` constructor plus registry entry in `src/provider/spec.rs` (usually <40 lines, see `CONTRIBUTING.md`). Acceptance: `cargo test --locked provider` green; `--list` shows the provider; no key needed in tests (`ProviderSpec::mock()` pattern).
5. **Failure-path regression test** — reproduce one mishandled provider error (timeout, 429 with `Retry-After`, malformed SSE chunk) as a fixture test under `src/provider/stream/` or `tests/`. Acceptance: test fails before, passes after; no production behavior change beyond the fix.
6. **Bounded-import fixture** — add a Promptfoo/OpenAI-Evals/CSV edge case to `src/import.rs` tests (oversized file, bad header, duplicate ids). Acceptance: importer rejects or normalizes it deterministically; fuzz corpus updated if applicable.

## Rung 3 — Deep code (paired with a maintainer)

7. **Bedrock GA verification (#126)** — run the SigV4/EventStream path against a live AWS account in two regions and report gaps. Requires AWS credentials (yours); maintainer pairs on fixes.
8. **Vertex GA verification (#127)** — same for GCP service-account OAuth2 streaming. Requires a GCP project.
9. **Module extraction slice (#158)** — extract one cohesive submodule (pattern: `src/main/resolve.rs`, `src/mcp/schema.rs`) with zero public API change. Acceptance: `cargo test --locked --all-targets --all-features`, semver and schema CI green; exactly one file moved per PR.
10. **OTLP metric export spike (#156)** — prototype OpenTelemetry push beside the existing Prometheus exporter behind a feature flag; design note first, code second.

## Claiming

Comment on the GitHub issue (or open one from this list) with "I'd like to take this" — a maintainer will confirm scope and acceptance tests within 48 hours. Two weeks without a PR frees the claim for the next contributor.
