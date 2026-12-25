# CI Quality Gates, SLOs & Distributed Probes

## Baseline Regression Gate (`--baseline`)

Record a baseline once, commit the JSON report, and gate every PR on per-prompt pass rate, latency, TTFT, throughput, goodput, failure rate, and cost:

```bash
# 1. Record the baseline (--json writes sibling baseline/llmrace-report.json)
llmrace openai groq -n 10 --warmup 2 \
  --workload examples/workloads/short-answer.jsonl \
  --json --out baseline/llmrace-report.md

# 2. Gate in CI (exits 1 on regression, missing/dead lane, or changed request_sha256)
llmrace openai groq -n 10 --warmup 2 \
  --workload examples/workloads/short-answer.jsonl \
  --baseline baseline/llmrace-report.json \
  --max-regression 15 --require-significance \
  --json --junit --sarif --out llmrace-report.md
```

### Strict Significance & Inconclusive Handling

- `regression.status` is `pass`, `fail`, or `inconclusive`.
- A breached metric without a usable significance test (such as p95 or too-small sample size) is labeled **inconclusive**, not proof of equivalence.
- Add `--fail-on-inconclusive` alongside `--require-significance` to fail closed on missing evidence across JSON, JUnit, SARIF, Rust API (`gate_failed_with_policy`), and MCP (`fail_on_inconclusive: true`).
- If `request_sha256` or `experiment_sha256` changed between baseline and candidate, the gate fails immediately instead of comparing apples to oranges.
- A total outage (every lane failed) always exits non-zero.

### Native CI Reporters

- **JUnit (`--junit` → `race.xml`):** emits one `<testcase>` per checked prompt, so GitHub (`dorny/test-reporter`), GitLab, and Buildkite highlight the exact failing prompt as a failed test.
- **SARIF 2.1.0 (`--sarif` → `race.sarif`):** upload with `github/codeql-action/upload-sarif` to surface regressions, request mismatches, dead lanes, and SLO breaches as code-scanning alerts on the PR.
- **Sticky GitHub PR Comments (`--pr-comment <FILE>` or `-`):** renders compact GitHub-flavored Markdown prefixed with `<!-- llmrace-pr-comment -->` (status header, ranked table, Welch verdict, auto-expanded `<details open>` for failing regressions/SLO breaches, and attribution footer) ready for sticky PR comment updates in CI.

Use the official [`dfbustosus/llmrace-action@v1`](https://github.com/dfbustosus/llmrace-action) action to install a SHA-256-verified release binary in ~2 seconds and upsert sticky PR comments automatically, or scaffold `.github/workflows/llmrace-gate.yml` in one command with `llmrace --init-ci`:

```bash
# Generates .github/workflows/llmrace-gate.yml tailored to detected provider env vars
llmrace --init-ci
```

```yaml
- uses: dfbustosus/llmrace-action@v1
  with:
    providers: "openai groq"
    args: "--preset coding --baseline baseline/llmrace-report.json --max-regression 15 --require-significance"
    post-comment: "true"
```

Copy-paste workflow: [`docs/example-latency-gate.yml`](https://github.com/dfbustosus/llmrace/blob/main/docs/example-latency-gate.yml).

---

## Declarative Multi-Metric SLO Gates (`--slo`)

Enforce absolute latency, error-rate, pass-rate, and cost bounds without a baseline file:

```bash
# Simple TTFB ceiling
llmrace openai groq --max-ttfb 500 --quiet

# Full multi-metric SLO gate (repeatable; merges field-by-field over [profiles.<name>.slo])
llmrace openai groq -n 5 \
  --slo max_ttfb_p95_ms=1500,max_total_p95_ms=5000,max_itl_p95_ms=80,min_goodput_tps=40,max_error_rate=0.01,min_task_pass_rate=0.95,max_cost_per_run_usd=0.01,max_cost_per_pass_usd=0.02 \
  --json --junit --sarif
```

Supported SLO keys:
`max_ttfb_p95_ms`, `max_total_p95_ms`, `max_itl_p95_ms`, `min_goodput_tps`, `max_error_rate`, `min_task_pass_rate`, `max_cost_per_run_usd`, `max_cost_per_pass_usd`.

Breaches emit `slo_breaches` in JSON, `<testsuite name="slo">` in JUnit, and `llmrace/slo-breach` in SARIF.

---

## Offline A/B & Split-Job CI Gating (`--compare --gate`)

Compare two saved JSON reports without running a live race, or gate split-stage CI jobs offline:

```bash
# Human diff table
llmrace --compare old.json,new.json

# Offline CI gate with full JUnit/SARIF/JSON output
llmrace --compare old.json,new.json --gate \
  --require-significance --fail-on-inconclusive \
  --json --junit --sarif --out compare.json
```

---

## Pre-Commit Hook

```yaml
- repo: https://github.com/dfbustosus/llmrace
  rev: v1.57.0
  hooks:
    - id: llmrace-gate
      args: [openai, groq, --baseline, baseline/llmrace-report.json,
             --max-regression, "15", --require-significance,
             --workload, prompts/workload.jsonl, -n, "5", --warmup, "1"]
```

---

## Distributed Multi-Region Probes (`--merge`)

Run region-tagged probes using the reusable workflow in [`.github/workflows/probe.yml`](https://github.com/dfbustosus/llmrace/blob/main/.github/workflows/probe.yml):

```yaml
jobs:
  probe:
    uses: dfbustosus/llmrace/.github/workflows/probe.yml@main
    with:
      providers: groq openai
      runs: 5
    secrets: inherit
```

Merge region artifacts locally or in CI — fastest region per model is marked ⚡ (TTFB) and 🚀 (throughput):

```bash
llmrace --merge "probe-São Paulo.json,probe-Virginia.json,probe-Frankfurt.json" --json
```
