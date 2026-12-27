#!/bin/sh
# One-command contributor gate: mirrors the checks in CONTRIBUTING.md exactly.
# Usage: scripts/check.sh [--fast]   (--fast skips doc build and contract suite)
set -eu
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features

if [ "${1:-}" = "--fast" ]; then
    echo "check.sh: fast mode - skipping doc, schema and contract checks"
    exit 0
fi

cargo test --locked --doc --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --locked --all-features --no-deps
cargo run --quiet -- --schema | diff -u docs/schema.json -
cargo build --locked --all-features

if python3 -c 'import jsonschema' 2>/dev/null; then
    python3 tests/contracts.py
else
    echo "check.sh: skipping tests/contracts.py (pip install jsonschema==4.25.1 to enable)"
fi
echo "check.sh: all checks passed"
