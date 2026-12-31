# Methodology, Statistics & Reports

## Metric Definitions

| Metric | Definition |
|--------|------------|
| **TTFT** | Time to first streamed content or tool-call delta (includes DNS, TCP/TLS, queueing, and reasoning prefill). Usage-only chunks never start the TTFT clock. JSON keeps `mean_ttfb_ms` and `ttft_ms`. |
| **TPOT** | Time per output token: effective generation window divided by the tokens generated in it (`tpot_p50_ms`, `tpot_p95_ms`). |
| **Tokens/s & Goodput** | Tokens generated in the effective window divided by that window, `max(total − TTFB, server_ms)`. When the provider reports no server time, hidden reasoning tokens are left out because they were generated before the window opened. Table ranking uses **goodput** (`tokens/s × success_rate`) so error-prone lanes cannot win on surviving rounds. |
| **ITL p50 / p95 / p99 & Stutters** | Distribution of inter-token arrival gaps during streaming (including tool-call argument chunks). Gaps > 250 ms count as visible stutters. Compare ITL across lanes measured in the *same* race. |
| **Latency p50 / p95 & Per-Request Tails** | Linear-interpolation percentiles across rounds plus per-request tails (`request_ttfb_p{50,95,99}_ms`, `request_total_p{50,95,99}_ms`) and `achieved_rps` / `wall_tokens_per_sec` under `--concurrency` and `--rps`. |
| **Mean ± 95% CI & Welch's t-test** | Student-t 95% confidence interval on mean latency, 3σ outlier flagging (`†`), and Welch's t-test between top two lanes (`p < 0.05`). |
| **Cost/run & `$/pass`** | Billed input (normalized to uncached + cache read + cache write) and output tokens × per-model rates. `cost_per_pass_usd` divides total successful cost by passing requests. |

---

## Measurement Integrity Guarantees

1. **Warmup isolation:** One warmup round per lane absorbs TCP/TLS handshakes. Use `--warmup-mode probe` to prevent warmup from priming your workload's KV prefix cache; mixed cache samples are labeled `Cache mix`.
2. **Reasoning model honesty:** Hidden reasoning time stays in TTFT, and effective generation window uses `max(total − TTFB, server_ms)` so burst delivery after thinking cannot inflate tok/s. Without `server_ms`, reported reasoning tokens are excluded from tok/s for the same reason. They still count toward cost. If a model streams thinking without a token count, tok/s uses an estimate from the visible text. When answers end within 150 ms of the first token, reports warn that tok/s is unreliable: compare latency instead. Gemini `thoughtsTokenCount` is billed on top of `candidatesTokenCount`; OpenAI `completion_tokens` already includes `reasoning_tokens` and is never double-counted.
3. **Every attempt retained:** Concurrent rounds record every request outcome. Partial failures count in both round and request failure rates; retries reissue only failed requests while round wall time includes retry latency and `Retry-After` backoff (capped at 30s).
4. **Open-loop arrival scheduling:** `--rps` / `--ramp-rps` (`--arrival constant|poisson`) dispatches requests on an independent wall-clock schedule (deterministic SplitMix64 Poisson Common Random Numbers across lanes) bounded by `--max-in-flight`, avoiding coordinated omission.
5. **Deterministic identity hashes:**
   - `request_sha256` hashes prompt/workload, expectations, `max_tokens`, sampling, system prompt, reasoning/cache controls, tools, and judge rubric.
   - `experiment_sha256` hashes `measurement_version`, concurrency, warmup, retries, deadlines, resolved sweep prompts, and open-loop arrival settings.
6. **Panic & timeout containment:** Per-request timeouts enforce mid-stream; single-request failures never abort the race.

---

## Report Formats

```bash
llmrace openai groq --out race.md --json --csv --html --card --junit --sarif
```

- **`race.md`** — Ranked Markdown table with mean ± 95% CI, p95, TTFT, tok/s, pass rate, cost, `$/pass`, and Welch significance verdict.
- **`race.json`** — Machine-readable report validated against [`docs/schema.json`](https://github.com/dfbustosus/llmrace/blob/main/docs/schema.json) (`llmrace --schema`).
- **`race.csv`** — Per-run rows for spreadsheets and notebooks.
- **`race.html`** — Self-contained dark-theme HTML page with podium, ranked table, inline SVG **Pareto frontier** scatter plots (TTFT vs Goodput, and `$/pass` vs Task Pass Rate when priced & graded), pure-CSS interactive side-by-side **Outputs & Judge Diff** inspector (with `All` / `Failed only` / `Passed only` toggles, zero JavaScript), and per-run latency bars (zero external assets).
- **`race.svg` (`--card` or `--out race.svg`)** — Standalone dark-theme shareable SVG race card with podium, proportional goodput bars, TTFT/p95/cost/`$/pass`, and Welch significance banner.
- **`race.xml` (`--junit`)** — Per-prompt `<testcase>` and `<testsuite name="slo">` XML for CI test reporters.
- **`race.sarif` (`--sarif`)** — SARIF 2.1.0 alerts for GitHub Code Scanning.
