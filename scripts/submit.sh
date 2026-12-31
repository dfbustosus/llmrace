#!/bin/sh
# One-command leaderboard submission: race -> verify -> submission file -> PR instructions.
#
# Usage (from a fork clone):
#   CONTRIBUTOR=your-github-handle HARDWARE="Apple M3 Pro · 18GB · Ollama" scripts/submit.sh
#
# Options (flags or env):
#   --contributor HANDLE   GitHub handle credited on the leaderboard (env: CONTRIBUTOR)
#   --hardware "TAG"       Hardware/environment tag (env: HARDWARE; default: auto-detected host)
#   --category local|cloud|reasoning   (env: CATEGORY, default: local)
#   --preset NAME          Canonical preset to race (env: PRESET, default: coding)
#   --runs N               Measured rounds, >= 5 recommended (env: RUNS, default: 5)
#   --providers "a b"      Explicit provider lanes instead of --local auto-discovery (env: PROVIDERS)
#   --dry-run              Print every step without running or writing anything
#
# The race binary is $LLMRACE_BIN (default: llmrace from PATH). No API key is
# needed for local providers. Verified output lands in
# benchmarks/submissions/<slug>.json with docs/site/data/leaderboard.json synced.
set -eu
cd "$(dirname "$0")/.."

CONTRIBUTOR="${CONTRIBUTOR:-}"
HARDWARE="${HARDWARE:-}"
CATEGORY="${CATEGORY:-local}"
PRESET="${PRESET:-coding}"
RUNS="${RUNS:-5}"
PROVIDERS="${PROVIDERS:-}"
DRY_RUN=0

while [ $# -gt 0 ]; do
    case "$1" in
        --contributor) CONTRIBUTOR="$2"; shift 2 ;;
        --hardware) HARDWARE="$2"; shift 2 ;;
        --category) CATEGORY="$2"; shift 2 ;;
        --preset) PRESET="$2"; shift 2 ;;
        --runs) RUNS="$2"; shift 2 ;;
        --providers) PROVIDERS="$2"; shift 2 ;;
        --dry-run) DRY_RUN=1; shift ;;
        *) echo "submit.sh: unknown argument '$1'" >&2; exit 2 ;;
    esac
done

BIN="${LLMRACE_BIN:-llmrace}"

detect_hardware() {
    os="$(uname -s)"
    arch="$(uname -m)"
    cores="$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 1)"
    chip=""
    ram=""
    case "$os" in
        Darwin)
            chip="$(sysctl -n machdep.cpu.brand_string 2>/dev/null | tr -d '\n')"
            bytes="$(sysctl -n hw.memsize 2>/dev/null || true)"
            if [ -n "$bytes" ]; then
                ram="$(( (bytes + 536870912) / 1073741824 ))GB"
            fi
            ;;
        Linux)
            chip="$(awk -F: '/model name|Model/ {gsub(/^[ \t]+/, "", $2); print $2; exit}' /proc/cpuinfo 2>/dev/null)"
            kb="$(awk '/MemTotal:/ {print $2; exit}' /proc/meminfo 2>/dev/null)"
            if [ -n "$kb" ]; then
                ram="$(( (kb * 1024 + 536870912) / 1073741824 ))GB"
            fi
            ;;
    esac
    if [ -n "$chip" ] && [ -n "$ram" ]; then
        printf '%s · %s · %s cores' "$chip" "$ram" "$cores"
    elif [ -n "$chip" ]; then
        printf '%s · %s cores' "$chip" "$cores"
    else
        printf '%s %s · %s cores' "$os" "$arch" "$cores"
    fi
}

if [ -z "$HARDWARE" ]; then
    HARDWARE="$(detect_hardware)"
fi
if [ -z "$CONTRIBUTOR" ]; then
    CONTRIBUTOR="$(git config user.name 2>/dev/null || echo your-github-handle)"
    echo "submit.sh: no --contributor given; using '$CONTRIBUTOR' (pass --contributor <handle> for leaderboard credit)" >&2
fi

SLUG="$(printf '%s-%s' "$HARDWARE" "$PRESET" | tr '[:upper:]' '[:lower:]' | sed -E 's/[^a-z0-9]+/-/g; s/^-+//; s/-+$//' | cut -c1-60)"
SUBMISSION="benchmarks/submissions/${SLUG}.json"

if [ -n "$PROVIDERS" ]; then
    # shellcheck disable=SC2086
    RACE_CMD="$BIN $PROVIDERS --preset $PRESET -n $RUNS --warmup 1 --winner --json --out race.md --tag \"$HARDWARE\""
else
    RACE_CMD="$BIN --local --preset $PRESET -n $RUNS --warmup 1 --winner --json --out race.md --tag \"$HARDWARE\""
fi
VERIFY_CMD="python3 scripts/verify_leaderboard_submission.py --json-file race.json --hardware-tag \"$HARDWARE\" --category $CATEGORY --contributor $CONTRIBUTOR --write-submission $SUBMISSION --sync-leaderboard"

echo "1) Race:    $RACE_CMD"
echo "2) Verify:  $VERIFY_CMD"
echo "3) Then open your submission PR:"
echo "     git checkout -b leaderboard/${SLUG}"
echo "     git add $SUBMISSION docs/site/data/leaderboard.json"
echo "     git commit -m \"leaderboard: ${HARDWARE} (${PRESET})\""
echo "     git push -u origin leaderboard/${SLUG}   # then open a PR from your fork"
echo "   CI (leaderboard-verify) re-checks request_sha256 and podium math on the PR."

if [ "$DRY_RUN" = "1" ]; then
    echo "submit.sh: --dry-run, nothing executed"
    exit 0
fi

if [ -n "$PROVIDERS" ]; then
    # shellcheck disable=SC2086
    $BIN $PROVIDERS --preset "$PRESET" -n "$RUNS" --warmup 1 --winner --json --out race.md --tag "$HARDWARE"
else
    $BIN --local --preset "$PRESET" -n "$RUNS" --warmup 1 --winner --json --out race.md --tag "$HARDWARE"
fi
python3 scripts/verify_leaderboard_submission.py \
    --json-file race.json \
    --hardware-tag "$HARDWARE" \
    --category "$CATEGORY" \
    --contributor "$CONTRIBUTOR" \
    --write-submission "$SUBMISSION" \
    --sync-leaderboard
rm -f race.json race.md
echo "submit.sh: wrote $SUBMISSION and synced docs/site/data/leaderboard.json - follow step 3 above."
