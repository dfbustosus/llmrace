#!/bin/sh
# Install llmrace from official GitHub Releases with SHA-256 verification.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/dfbustosus/llmrace/main/install.sh | sh
#   LLMRACE_VERSION=v1.51.0 LLMRACE_INSTALL_DIR=/usr/local/bin sh install.sh

set -eu

REPO="dfbustosus/llmrace"
INSTALL_DIR="${LLMRACE_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${LLMRACE_VERSION:-}"

need_cmd() {
    if ! command -v "$1" >/dev/null 2>&1; then
        printf 'llmrace installer: required command not found: %s\n' "$1" >&2
        exit 1
    fi
}

need_cmd curl
need_cmd tar
need_cmd mktemp

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
    Darwin)
        case "$ARCH" in
            arm64|aarch64) TARGET="aarch64-apple-darwin" ;;
            x86_64)        TARGET="x86_64-apple-darwin" ;;
            *)
                printf 'llmrace installer: unsupported macOS architecture: %s\n' "$ARCH" >&2
                exit 1
                ;;
        esac
        ;;
    Linux)
        case "$ARCH" in
            x86_64|amd64)  TARGET="x86_64-unknown-linux-musl" ;;
            aarch64|arm64) TARGET="aarch64-unknown-linux-musl" ;;
            *)
                printf 'llmrace installer: unsupported Linux architecture: %s\n' "$ARCH" >&2
                exit 1
                ;;
        esac
        ;;
    *)
        printf 'llmrace installer: unsupported OS "%s" (use install.ps1 on Windows)\n' "$OS" >&2
        exit 1
        ;;
esac

if [ -z "$VERSION" ]; then
    VERSION="$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" \
        | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
        | head -n 1)"
    if [ -z "$VERSION" ]; then
        printf 'llmrace installer: could not determine latest release tag\n' >&2
        exit 1
    fi
fi

case "$VERSION" in
    v*) ;;
    *) VERSION="v$VERSION" ;;
esac

ARCHIVE="llmrace-${VERSION}-${TARGET}.tar.gz"
BASE_URL="https://github.com/$REPO/releases/download/$VERSION"

TMPDIR_WORK="$(mktemp -d)"
trap 'rm -rf "$TMPDIR_WORK"' EXIT INT TERM

printf 'Downloading llmrace %s (%s)...\n' "$VERSION" "$TARGET"
curl -fsSL "$BASE_URL/$ARCHIVE" -o "$TMPDIR_WORK/$ARCHIVE"
curl -fsSL "$BASE_URL/$ARCHIVE.sha256" -o "$TMPDIR_WORK/$ARCHIVE.sha256"

EXPECTED="$(awk '{print tolower($1)}' "$TMPDIR_WORK/$ARCHIVE.sha256")"
if command -v sha256sum >/dev/null 2>&1; then
    ACTUAL="$(sha256sum "$TMPDIR_WORK/$ARCHIVE" | awk '{print tolower($1)}')"
elif command -v shasum >/dev/null 2>&1; then
    ACTUAL="$(shasum -a 256 "$TMPDIR_WORK/$ARCHIVE" | awk '{print tolower($1)}')"
else
    printf 'llmrace installer: neither sha256sum nor shasum found to verify checksum\n' >&2
    exit 1
fi

if [ "$EXPECTED" != "$ACTUAL" ]; then
    printf 'llmrace installer: SHA-256 checksum mismatch!\n  expected: %s\n  actual:   %s\n' "$EXPECTED" "$ACTUAL" >&2
    exit 1
fi

tar -xzf "$TMPDIR_WORK/$ARCHIVE" -C "$TMPDIR_WORK"
BIN_SRC="$TMPDIR_WORK/llmrace-${VERSION}-${TARGET}/bin/llmrace"
if [ ! -f "$BIN_SRC" ]; then
    printf 'llmrace installer: binary missing in release archive\n' >&2
    exit 1
fi

mkdir -p "$INSTALL_DIR"
install -m 0755 "$BIN_SRC" "$INSTALL_DIR/llmrace"

printf 'Installed llmrace %s to %s/llmrace\n' "$VERSION" "$INSTALL_DIR"
case ":$PATH:" in
    *":$INSTALL_DIR:"*) ;;
    *)
        printf 'Add %s to your PATH, e.g.:\n  export PATH="%s:$PATH"\n' "$INSTALL_DIR" "$INSTALL_DIR"
        ;;
esac
