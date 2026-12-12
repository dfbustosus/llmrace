#!/usr/bin/env python3
"""Assemble npm platform packages and the root `llmrace` wrapper from GitHub
release archives.

Usage: make_packages.py <version> <archives-dir> <outdir>

Verifies each release archive's `.sha256` sidecar before extracting the native
binary into `@dfbustosus/llmrace-<os>-<arch>` packages and stamping matching
versions into the root `@dfbustosus/llmrace` package.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import stat
import sys
import tarfile
import zipfile

# Rust target triple -> (npm package name, os[], cpu[], binary filename)
TARGETS: dict[str, tuple[str, list[str], list[str], str]] = {
    "aarch64-apple-darwin": ("@dfbustosus/llmrace-darwin-arm64", ["darwin"], ["arm64"], "llmrace"),
    "x86_64-apple-darwin": ("@dfbustosus/llmrace-darwin-x64", ["darwin"], ["x64"], "llmrace"),
    "x86_64-unknown-linux-musl": ("@dfbustosus/llmrace-linux-x64", ["linux"], ["x64"], "llmrace"),
    "aarch64-unknown-linux-musl": ("@dfbustosus/llmrace-linux-arm64", ["linux"], ["arm64"], "llmrace"),
    "x86_64-pc-windows-msvc": ("@dfbustosus/llmrace-win32-x64", ["win32"], ["x64"], "llmrace.exe"),
}


def verify_checksum(archive: str) -> None:
    """Verify the `.sha256` sidecar alongside `archive`."""
    sidecar = archive + ".sha256"
    with open(sidecar, encoding="ascii") as fh:
        expected = fh.read().split()[0].lower()
    digest = hashlib.sha256()
    with open(archive, "rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    if digest.hexdigest() != expected:
        raise SystemExit(f"SHA-256 mismatch for {archive}")


def extract_binary(archive: str, bin_name: str) -> bytes:
    """Extract `bin/<bin_name>` bytes from a release `.tar.gz` or `.zip`."""
    suffix = f"bin/{bin_name}"
    if archive.endswith(".zip"):
        with zipfile.ZipFile(archive) as zf:
            for name in zf.namelist():
                if name.endswith(suffix):
                    return zf.read(name)
    else:
        with tarfile.open(archive, "r:gz") as tf:
            for member in tf.getmembers():
                if member.name.endswith(suffix):
                    extracted = tf.extractfile(member)
                    if extracted is not None:
                        return extracted.read()
    raise SystemExit(f"no {suffix} found in {archive}")


def build_all(version: str, archives_dir: str, outdir: str) -> list[str]:
    """Build all present platform packages plus the root `llmrace` wrapper."""
    repo_root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    os.makedirs(outdir, exist_ok=True)
    built_dirs: list[str] = []
    optional_deps: dict[str, str] = {}

    for target, (pkg_name, os_list, cpu_list, bin_name) in TARGETS.items():
        ext = "zip" if target.endswith("msvc") else "tar.gz"
        archive = os.path.join(archives_dir, f"llmrace-v{version}-{target}.{ext}")
        if not os.path.isfile(archive):
            continue
        verify_checksum(archive)
        binary = extract_binary(archive, bin_name)

        slug = pkg_name.split("/", 1)[1]
        pkg_dir = os.path.join(outdir, f"platform-{slug}")
        bin_dir = os.path.join(pkg_dir, "bin")
        os.makedirs(bin_dir, exist_ok=True)

        bin_path = os.path.join(bin_dir, bin_name)
        with open(bin_path, "wb") as fh:
            fh.write(binary)
        os.chmod(
            bin_path,
            stat.S_IRUSR
            | stat.S_IWUSR
            | stat.S_IXUSR
            | stat.S_IRGRP
            | stat.S_IXGRP
            | stat.S_IROTH
            | stat.S_IXOTH,
        )

        for license_name in ("LICENSE-MIT", "LICENSE-APACHE"):
            shutil.copyfile(
                os.path.join(repo_root, license_name),
                os.path.join(pkg_dir, license_name),
            )

        manifest = {
            "name": pkg_name,
            "version": version,
            "description": f"Prebuilt llmrace binary for {slug}",
            "license": "MIT OR Apache-2.0",
            "repository": {
                "type": "git",
                "url": "https://github.com/dfbustosus/llmrace.git",
            },
            "os": os_list,
            "cpu": cpu_list,
            "files": [f"bin/{bin_name}", "LICENSE-MIT", "LICENSE-APACHE"],
            "preferUnplugged": True,
        }
        with open(os.path.join(pkg_dir, "package.json"), "w", encoding="utf-8") as fh:
            json.dump(manifest, fh, indent=2)
            fh.write("\n")

        optional_deps[pkg_name] = version
        built_dirs.append(pkg_dir)

    if not optional_deps:
        raise SystemExit(f"no release archives found for v{version} in {archives_dir}")

    root_src = os.path.join(repo_root, "npm", "llmrace")
    root_out = os.path.join(outdir, "llmrace")
    os.makedirs(os.path.join(root_out, "bin"), exist_ok=True)
    launcher_dst = os.path.join(root_out, "bin", "llmrace.js")
    shutil.copyfile(os.path.join(root_src, "bin", "llmrace.js"), launcher_dst)
    os.chmod(launcher_dst, 0o755)
    for doc_name in ("README.md", "LICENSE-MIT", "LICENSE-APACHE"):
        shutil.copyfile(os.path.join(repo_root, doc_name), os.path.join(root_out, doc_name))

    with open(os.path.join(root_src, "package.json"), encoding="utf-8") as fh:
        root_manifest = json.load(fh)
    root_manifest["version"] = version
    root_manifest["optionalDependencies"] = optional_deps
    with open(os.path.join(root_out, "package.json"), "w", encoding="utf-8") as fh:
        json.dump(root_manifest, fh, indent=2)
        fh.write("\n")

    built_dirs.append(root_out)
    return built_dirs


def main() -> None:
    if len(sys.argv) != 4:
        raise SystemExit("usage: make_packages.py <version> <archives-dir> <outdir>")
    for pkg_dir in build_all(sys.argv[1], sys.argv[2], sys.argv[3]):
        print(pkg_dir)


if __name__ == "__main__":
    main()
