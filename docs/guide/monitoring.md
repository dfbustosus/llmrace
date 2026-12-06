# Monitoring, Trends & Prometheus

## Local History & Drift Analysis

Record races to JSONL under `~/.local/share/llmrace/` (or SQLite with `--features sqlite --storage sqlite`):

```bash
llmrace openai groq --record

# Drift vs rolling median, with model-swap annotations
llmrace --trend              # last 30 days, all providers
llmrace --trend --days 7 groq

# Data-driven provider recommendation from history
llmrace --recommend
llmrace --recommend --json

# Export ranked history directly into a LiteLLM proxy router config
# (ranks by task pass rate -> reliability -> goodput -> latency; references os.environ/<VAR>, never raw keys)
llmrace --recommend --export litellm --out litellm_config.yaml

# Self-contained dark-theme static HTML trend dashboard (zero JS/external assets)
llmrace --dashboard --out site/index.html
```

`--trend` only averages rows matching the latest `request_sha256` so prompt changes never skew historical baselines.

---

## Continuous Watch Mode & Alert Webhooks

```bash
# Watch every 15 minutes, alert Slack/Discord after 2 consecutive degraded rounds
llmrace openai groq --watch --every 900 --alert-rounds 2 \
  --alert-webhook https://hooks.slack.com/services/... --record

# Desktop notification on completion (macOS / Linux / Windows)
llmrace openai groq --notify-desktop
```

In watch mode, each round persists immediately before sleeping and retains bounded alert/statistic windows in memory.

---

## Prometheus / OpenMetrics Export

Write family-grouped `# HELP` / `# TYPE` OpenMetrics gauges to a `node_exporter` textfile collector or push to Pushgateway:

```bash
llmrace openai groq --prom-output /path/to/textfile.collector/llmrace.prom
```

Exported families cover TTFT, total latency percentiles, ITL percentiles, tokens/s, goodput, achieved RPS, error rates, cost/run, `$/pass`, cache hit rate, signed `llmrace_cache_savings_usd`, tool selection/validity, and LLM-as-judge scores.
