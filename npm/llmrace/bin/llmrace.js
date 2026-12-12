#!/usr/bin/env node
"use strict";

const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");

const PLATFORM_PACKAGES = {
  "darwin-arm64": ["@dfbustosus/llmrace-darwin-arm64", "bin/llmrace"],
  "darwin-x64": ["@dfbustosus/llmrace-darwin-x64", "bin/llmrace"],
  "linux-x64": ["@dfbustosus/llmrace-linux-x64", "bin/llmrace"],
  "linux-arm64": ["@dfbustosus/llmrace-linux-arm64", "bin/llmrace"],
  "win32-x64": ["@dfbustosus/llmrace-win32-x64", "bin/llmrace.exe"],
};

function resolveBinary() {
  const override = process.env.LLMRACE_BIN;
  if (override && fs.existsSync(override)) {
    return override;
  }

  const key = `${process.platform}-${process.arch}`;
  const entry = PLATFORM_PACKAGES[key];
  if (!entry) {
    process.stderr.write(
      `llmrace: unsupported platform ${key}.\n` +
        "See https://github.com/dfbustosus/llmrace#install for Cargo, Homebrew, Docker, or source installs.\n"
    );
    process.exit(1);
  }

  const [pkg, relBin] = entry;
  try {
    const pkgJson = require.resolve(`${pkg}/package.json`);
    const binPath = path.join(path.dirname(pkgJson), relBin);
    if (!fs.existsSync(binPath)) {
      throw new Error(`missing binary at ${binPath}`);
    }
    return binPath;
  } catch (err) {
    process.stderr.write(
      `llmrace: could not locate platform package ${pkg} (${err.message}).\n` +
        "Reinstall without --omit=optional or install directly via Homebrew, uvx/pip, or Cargo.\n"
    );
    process.exit(1);
  }
}

const binPath = resolveBinary();
const res = spawnSync(binPath, process.argv.slice(2), { stdio: "inherit" });
if (res.error) {
  process.stderr.write(`llmrace: failed to launch ${binPath}: ${res.error.message}\n`);
  process.exit(1);
}
if (res.signal) {
  process.kill(process.pid, res.signal);
}
process.exit(res.status === null ? 1 : res.status);
