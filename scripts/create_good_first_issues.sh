#!/bin/sh
# Maintainer-only: open the curated contributor-ladder issues from
# docs/contributing/good-first-issues.md on GitHub. Run once (idempotent-ish:
# check `gh issue list --label "good first issue"` first). Requires `gh auth`.
set -eu

create() {
    title="$1"; rung="$2"
    # Skip titles that already exist (open or closed) so re-runs never duplicate.
    # Note: the Bedrock/Vertex/refactor/OTLP rungs already live as #126/#127/#158/#156;
    # those are tagged with rung labels by the maintainer instead of re-created.
    if [ -n "$(gh issue list --state all --search "$title in:title" --json title --jq ".[] | select(.title == \"$title\") | .title" 2>/dev/null)" ]; then
        echo "skip (exists): $title"
        return
    fi
    gh issue create --title "$title" --label "good first issue" --label "$rung" \
        --body "Scoped contributor-ladder task. Acceptance tests and file pointers: see https://github.com/dfbustosus/llmrace/blob/main/docs/contributing/good-first-issues.md

Claim by commenting \"I'd like to take this\" — first maintainer response within 48 hours."
}

gh label create "good first issue" --color 7057ff --description "Scoped starter task with named acceptance tests" 2>/dev/null || true
gh label create "rung-1-data" --color 0e8a16 --description "Leaderboard data PR, no Rust" 2>/dev/null || true
gh label create "rung-2-small-code" --color fbca04 --description "One-file code change with named tests" 2>/dev/null || true
gh label create "rung-3-deep-code" --color d93f0b --description "Maintainer-paired deep change" 2>/dev/null || true

create "Leaderboard: submit a hardware shootout with scripts/submit.sh" rung-1-data
create "Leaderboard: engine-vs-engine pair on the same hardware (Ollama vs llama.cpp/MLX/vLLM)" rung-1-data
create "cost: add a verified pricing row for an unpriced provider model" rung-2-small-code
create "provider: add an OpenAI-compatible provider to the registry (<40 lines)" rung-2-small-code
create "stream: failure-path regression fixture (429 Retry-After / malformed SSE / timeout)" rung-2-small-code
create "import: bounded importer edge-case fixture (Promptfoo / OpenAI Evals / CSV)" rung-2-small-code
create "Bedrock GA verification across two regions (#126)" rung-3-deep-code
create "Vertex GA verification with service-account OAuth2 (#127)" rung-3-deep-code
create "refactor: one #158 module-extraction slice, zero API change" rung-3-deep-code
create "spike: OTLP metric export design note beside Prometheus exporter (#156)" rung-3-deep-code

echo "Done. Verify: gh issue list --label 'good first issue'"
