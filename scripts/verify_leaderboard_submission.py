#!/usr/bin/env python3
"""Offline verifier and leaderboard entry builder for llmrace community submissions.

Validates raw `race.json` / `llmrace-report.json` reports (or GitHub Issue Form
events), verifies canonical built-in preset `request_sha256` digests, recomputes
exact harmonic-penalty `DEFAULT_WEIGHTS` podium scores matching `src/score.rs`
and `web/src/lib/scoring.ts`, strips untrusted control characters, prevents
Markdown/shell injection, and generates a zero-PII `#share=v1.` Studio permalink.
"""

from __future__ import annotations

import argparse
import base64
import datetime as dt
import json
import math
import os
import re
import stat
import sys
from pathlib import Path
from typing import Any

MAX_INPUT_BYTES = 1_048_576  # 1 MiB hard cap
MAX_COMMENT_CHARS = 60_000  # safely under GitHub's 65,536-char comment limit
MAX_LANES = 16
MAX_SHARE_HASH_CHARS = 12_288
MAX_TASK_PASS_TOTAL = 100_000
MIN_RUNS = 3

STICKY_MARKER = "<!-- llmrace-leaderboard-verify -->"

# Canonical `request_sha256` hashes produced by `llmrace --preset <name>` with
# default sampling (`Sampling::default()`).
CANONICAL_PRESET_HASHES: dict[str, tuple[str, int]] = {
    "a35cf745867b143abb786e6ca08653e4804dd261fb038ac47b0bb391d470af10": ("coding", 256),
    "ad191230a64530733e913e3e710e963b861b5d44490107afd51f1b5fb855b8aa": ("reasoning", 256),
    "881410e87c59dccfaebf93be72a436b9a3da36025dd1a3df647ead501f445102": ("reasoning", 1024),
    "362a3bba924e85a19dfff6098cf36e88f1cec62204dc086cce1ed8e72b1f969c": ("tool-use", 256),
    "756cbf7877c68ff95b1cc680fae4cad6459fe95129999622d498044ac8f87b31": ("json-strict", 256),
    "a189279b913de1e8aa915daaf219231e726896e7fff4b091692fd130893dfcdb": ("rag-cache", 256),
}

ALLOWED_CATEGORIES = {"local", "cloud", "reasoning"}
CATEGORY_LABELS = {
    "local": "Local Hardware",
    "cloud": "Cloud Coding",
    "reasoning": "Reasoning Split",
}

DEFAULT_WEIGHTS = {
    "ttfb": 30,
    "tps": 40,
    "p95": 30,
    "task": 40,
    "cost": 0,
    "cost_per_pass": 0,
}

# Exact allowlist mirroring `web/src/lib/share.ts`
SHARE_NONNEG_METRIC_FIELDS = (
    "concurrency",
    "measured_rounds",
    "measured_requests",
    "failed_requests",
    "mean_total_ms",
    "p50_total_ms",
    "p95_total_ms",
    "request_total_p99_ms",
    "mean_ttfb_ms",
    "ttfb_p50_ms",
    "ttfb_p95_ms",
    "cold_ttfb_ms",
    "warm_ttfb_ms",
    "itl_p95_ms",
    "mean_tokens_per_sec",
    "goodput_tokens_per_sec",
    "cost_per_run_usd",
    "cost_per_pass_usd",
    "reasoning_tokens",
    "thinking_ms_estimate",
    "stutters",
)
SHARE_UNIT_RATE_FIELDS = (
    "cache_hit_rate",
    "task_pass_rate",
    "tool_selection_rate",
    "judge_pass_rate",
    "judge_score",
    "failure_rate",
)

CONTROL_RE = re.compile(
    r"[\x00-\x1f\x7f-\x9f\u2028\u2029\u202a-\u202e\u2066-\u2069\ufffe\uffff]"
)
HEX_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
SLUG_RE = re.compile(r"[^a-z0-9]+")
SAFE_CLI_TOKEN_RE = re.compile(r"^[a-zA-Z0-9._:=/-]+$")
BACKTICK_RUN_RE = re.compile(r"`+")
FENCE_OPEN_RE = re.compile(r"^(`{3,})(.*)$")
SECRET_LIKE_RE = re.compile(
    r"(?:"
    r"sk-[A-Za-z0-9_-]{16,}"
    r"|gsk_[A-Za-z0-9]{16,}"
    r"|xai-[A-Za-z0-9_-]{16,}"
    r"|hf_[A-Za-z0-9]{16,}"
    r"|github_pat_[A-Za-z0-9_]{20,}"
    r"|gh[pousr]_[A-Za-z0-9]{20,}"
    r"|AIza[0-9A-Za-z_-]{20,}"
    r"|(?:AKIA|ASIA)[0-9A-Z]{16}"
    r"|-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----"
    r"|https://hooks\.slack\.com/services/[A-Za-z0-9/_-]+"
    r"|https://discord(?:app)?\.com/api/webhooks/[A-Za-z0-9/_-]+"
    r"|https?://[^/\s:@]+:[^/\s@]+@"
    r"|Bearer\s+[A-Za-z0-9._-]{16,}"
    r")"
)


class ValidationError(ValueError):
    """Raised when a community leaderboard submission fails validation."""


def strip_control(value: Any, max_len: int) -> str:
    if not isinstance(value, str):
        return ""
    cleaned = CONTROL_RE.sub("", value).strip()
    return cleaned[:max_len]


def md_code_span(value: str, *, escape_pipes: bool = False) -> str:
    """CommonMark §6.1 multi-backtick code span safe against backtick/pipe breakout."""
    text = CONTROL_RE.sub(" ", value)
    if escape_pipes:
        text = text.replace("|", "\\|")
    longest = max((len(m.group(0)) for m in BACKTICK_RUN_RE.finditer(text)), default=0)
    fence = "`" * (longest + 1)
    needs_pad = (
        text.startswith("`")
        or text.endswith("`")
        or (len(text) > 0 and text.startswith(" ") and text.endswith(" ") and text.strip() != "")
    )
    if needs_pad:
        return f"{fence} {text} {fence}"
    return f"{fence}{text}{fence}"


def safe_float(value: Any) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        f = float(value)
    except (OverflowError, ValueError, TypeError):
        return None
    return f if math.isfinite(f) else None


def finite_nonneg(value: Any, upper: float = 1e12) -> float | None:
    f = safe_float(value)
    if f is None or f < 0.0 or f > upper:
        return None
    return f


def round_sig(value: float, sig: int = 6) -> float:
    """Rounds to `sig` significant figures matching `Number(n.toPrecision(6))`."""
    if value == 0.0:
        return 0.0
    return float(f"{value:.{sig}g}")


def slugify(raw: str) -> str:
    slug = SLUG_RE.sub("-", raw.lower()).strip("-")
    return (slug[:48].strip("-")) or "community-run"


def check_byte_limit(text: str, label: str = "Input") -> None:
    if len(text.encode("utf-8")) > MAX_INPUT_BYTES:
        raise ValidationError(f"{label} exceeds {MAX_INPUT_BYTES} byte limit.")


def parse_json_strict(text: str) -> Any:
    check_byte_limit(text, "JSON input")

    def _reject_constant(_const: str) -> Any:
        raise ValidationError("Non-finite JSON numbers (NaN/Infinity) are forbidden.")

    try:
        return json.loads(text, parse_constant=_reject_constant)
    except ValidationError:
        raise
    except (json.JSONDecodeError, ValueError, RecursionError) as exc:
        raise ValidationError(f"Invalid JSON report ({type(exc).__name__}).") from exc


def parse_issue_form(body: str) -> dict[str, str]:
    """Parses GitHub Issue Form markdown sections (`### Label\\n\\nValue`)."""
    check_byte_limit(body, "Issue body")

    sections: dict[str, list[str]] = {}
    current_key: str | None = None
    open_fence_len: int | None = None

    for raw_line in body.splitlines():
        stripped = raw_line.strip()
        if open_fence_len is not None:
            if stripped.startswith("`" * open_fence_len) and stripped.strip("`") == "":
                open_fence_len = None
            if current_key is not None:
                sections[current_key].append(raw_line)
            continue

        m = FENCE_OPEN_RE.match(stripped)
        if m:
            open_fence_len = len(m.group(1))
            if current_key is not None:
                sections[current_key].append(raw_line)
            continue

        if raw_line.startswith("### "):
            key = raw_line[4:].strip().lower()
            if key not in sections:
                current_key = key
                sections[current_key] = []
            else:
                current_key = None
        elif current_key is not None:
            sections[current_key].append(raw_line)

    out: dict[str, str] = {}
    for key, lines in sections.items():
        val = "\n".join(lines).strip()
        if val == "_No response_":
            val = ""
        out[key] = val
    return out


def extract_json_payload(raw_field: str) -> str:
    text = raw_field.strip()
    lines = text.splitlines()
    if len(lines) >= 2:
        m = FENCE_OPEN_RE.match(lines[0].strip())
        if m:
            fence = "`" * len(m.group(1))
            last = lines[-1].strip()
            if last.startswith(fence) and last.strip("`") == "":
                return "\n".join(lines[1:-1]).strip()
    return text


def _parse_task_pass(lane: dict[str, Any]) -> tuple[int, int] | None:
    tp = lane.get("task_pass")
    if not isinstance(tp, list) or len(tp) != 2:
        return None
    raw_ok, raw_tot = tp[0], tp[1]
    if isinstance(raw_ok, bool) or isinstance(raw_tot, bool):
        return None
    ok = finite_nonneg(raw_ok, MAX_TASK_PASS_TOTAL)
    tot = finite_nonneg(raw_tot, MAX_TASK_PASS_TOTAL)
    if ok is None or tot is None or not ok.is_integer() or not tot.is_integer():
        return None
    ok_i, tot_i = int(ok), int(tot)
    if tot_i <= 0 or ok_i > tot_i:
        return None
    return (ok_i, tot_i)


def _lane_goodput(lane: dict[str, Any]) -> float | None:
    gp = finite_nonneg(lane.get("goodput_tokens_per_sec"))
    if gp is not None:
        return gp
    return finite_nonneg(lane.get("mean_tokens_per_sec"))


def _lane_task_rate(lane: dict[str, Any]) -> float | None:
    # Matches `web/src/lib/scoring.ts::laneTaskRate` (task_pass_rate first, then task_pass).
    rate = finite_nonneg(lane.get("task_pass_rate"), 1.0)
    if rate is not None:
        return rate
    tp = _parse_task_pass(lane)
    if tp is not None:
        return tp[0] / tp[1]
    return None


def compute_default_podium(lanes: list[dict[str, Any]]) -> list[float]:
    """Recomputes harmonic-penalty podium scores matching `src/score.rs` & `web/src/lib/scoring.ts`."""
    if len(lanes) < 2:
        return [100.0 for _ in lanes]

    ttfbs = [finite_nonneg(l.get("mean_ttfb_ms")) or 0.0 for l in lanes]
    tps = [_lane_goodput(l) or 0.0 for l in lanes]
    p95s = [finite_nonneg(l.get("p95_total_ms")) or 0.0 for l in lanes]
    best_ttfb = min(ttfbs)
    best_tps = max(tps)
    best_p95 = min(p95s)
    if best_ttfb <= 0.0 or best_tps <= 0.0 or best_p95 <= 0.0:
        return [0.0 for _ in lanes]

    tasks = [_lane_task_rate(l) for l in lanes]
    all_tasked = all(t is not None for t in tasks)
    task_w = float(DEFAULT_WEIGHTS["task"]) if all_tasked else 0.0
    best_task = max((t for t in tasks if t is not None), default=0.0) if all_tasked else 0.0

    ttfb_w = float(DEFAULT_WEIGHTS["ttfb"])
    tps_w = float(DEFAULT_WEIGHTS["tps"])
    p95_w = float(DEFAULT_WEIGHTS["p95"])
    effective_total = ttfb_w + tps_w + p95_w + task_w
    if effective_total <= 0.0:
        return [0.0 for _ in lanes]

    scores: list[float] = []
    for idx in range(len(lanes)):
        penalty = (
            ttfb_w * (ttfbs[idx] / best_ttfb)
            + tps_w * (best_tps / tps[idx])
            + p95_w * (p95s[idx] / best_p95)
        )
        if task_w > 0.0:
            rate = float(tasks[idx] or 0.0)
            if best_task <= 1e-9:
                ratio = 1.0
            elif rate <= 1e-9:
                ratio = best_task / 1e-2
            else:
                ratio = best_task / rate
            penalty += task_w * ratio
        score = (100.0 * effective_total / penalty) if math.isfinite(penalty) and penalty > 0.0 else 0.0
        scores.append(round(score, 1))
    return scores


def encode_share_href(
    report: dict[str, Any],
    lanes: list[dict[str, Any]],
    hardware_tag: str,
    verdict: str,
    clean_sha: str,
) -> str:
    """Builds a zero-PII `#share=v1.` Studio permalink matching `web/src/lib/share.ts`."""
    clean_lanes: list[dict[str, Any]] = []
    for lane in lanes:
        item: dict[str, Any] = {
            "provider": strip_control(lane.get("provider"), 64) or "unknown",
            "model": strip_control(lane.get("model"), 120),
            "successful": True,
        }
        variant = strip_control(lane.get("variant"), 48)
        if variant:
            item["variant"] = variant
        for key in SHARE_NONNEG_METRIC_FIELDS:
            val = finite_nonneg(lane.get(key))
            if val is not None:
                item[key] = round_sig(val)
        for key in SHARE_UNIT_RATE_FIELDS:
            val = finite_nonneg(lane.get(key), 1.0)
            if val is not None:
                item[key] = round_sig(val)
        cs = safe_float(lane.get("cache_savings_usd"))
        if cs is not None and abs(cs) <= 1e12:
            item["cache_savings_usd"] = round_sig(cs)
        ci = lane.get("ci95_total_ms")
        if isinstance(ci, list) and len(ci) == 2:
            lo = finite_nonneg(ci[0])
            hi = finite_nonneg(ci[1])
            if lo is not None and hi is not None and hi >= lo:
                item["ci95_total_ms"] = [round_sig(lo), round_sig(hi)]
        tp = _parse_task_pass(lane)
        if tp is not None:
            item["task_pass"] = [tp[0], tp[1]]
        clean_lanes.append(item)

    payload: dict[str, Any] = {
        "v": 1,
        "r": int(report["runs"]),
        "mt": int(finite_nonneg(report.get("max_tokens"), 1_000_000) or 256),
        "tag": hardware_tag,
        "w": DEFAULT_WEIGHTS,
        "verd": verdict[:220],
        "lanes": clean_lanes,
    }
    ver = strip_control(report.get("version"), 32)
    if ver:
        payload["ver"] = ver
    if clean_sha:
        payload["sha"] = clean_sha[:16]
    sig = report.get("significance")
    if isinstance(sig, dict):
        p_val = finite_nonneg(sig.get("p_value"), 1.0)
        delta = safe_float(sig.get("delta_ms"))
        if p_val is not None and delta is not None and abs(delta) <= 1e12:
            payload["sig"] = {
                "a": strip_control(sig.get("a"), 80),
                "b": strip_control(sig.get("b"), 80),
                "delta_ms": round_sig(delta),
                "p_value": round_sig(p_val),
                "significant": bool(sig.get("significant")),
            }

    encoded = base64.urlsafe_b64encode(
        json.dumps(payload, separators=(",", ":"), ensure_ascii=True).encode("utf-8")
    ).decode("ascii").rstrip("=")
    fragment = f"#share=v1.{encoded}"
    if len(fragment) > MAX_SHARE_HASH_CHARS:
        raise ValidationError("Encoded Studio share hash exceeds 12 KiB limit.")
    return f"/llmrace/studio/{fragment}"


def synthesize_safe_cli(
    lanes: list[dict[str, Any]],
    verified_preset: str | None,
    runs: int,
    max_tokens: int | None,
) -> str:
    """Always synthesizes a shell-safe reproduction command from validated fields."""
    specs: list[str] = []
    for lane in lanes:
        prov = strip_control(lane.get("provider"), 32)
        mod = strip_control(lane.get("model"), 80)
        spec = f"{prov}={mod}" if mod else prov
        if SAFE_CLI_TOKEN_RE.match(spec) and not spec.startswith("-"):
            specs.append(spec)
    parts = ["llmrace", *specs]
    if verified_preset:
        parts.extend(["--preset", verified_preset])
    if max_tokens is not None and max_tokens != 256:
        parts.extend(["--max-tokens", str(max_tokens)])
    parts.extend(["-n", str(runs), "--warmup", "1", "--winner", "--card"])
    return " ".join(parts)


def verify_submission(
    report_text: str,
    *,
    hardware_tag: str,
    category: str,
    title: str = "",
    cli_command: str = "",
    allow_mock: bool = False,
) -> dict[str, Any]:
    check_byte_limit(report_text, "JSON input")
    check_byte_limit(hardware_tag, "Hardware tag")
    check_byte_limit(title, "Title")
    check_byte_limit(cli_command, "CLI command")

    for field in (report_text, cli_command, hardware_tag, title):
        if SECRET_LIKE_RE.search(field):
            raise ValidationError(
                "Submission appears to contain an API key, private key, or webhook secret; remove secrets and retry."
            )

    doc = parse_json_strict(report_text)
    if not isinstance(doc, dict):
        raise ValidationError("Report root must be a JSON object.")

    if doc.get("tool") != "llmrace":
        raise ValidationError('Report must contain "tool": "llmrace".')

    runs = doc.get("runs")
    if isinstance(runs, bool) or not isinstance(runs, int) or runs < MIN_RUNS or runs > 10_000:
        raise ValidationError(f"Report 'runs' must be an integer between {MIN_RUNS} and 10000.")

    raw_providers = doc.get("providers")
    if not isinstance(raw_providers, list) or len(raw_providers) < 2:
        raise ValidationError("Report must contain at least 2 lanes in 'providers'.")
    if len(raw_providers) > MAX_LANES:
        raise ValidationError(f"Submission exceeds maximum {MAX_LANES} lanes.")

    ok_lanes: list[dict[str, Any]] = []
    variants: set[str] = set()
    for lane in raw_providers:
        if not isinstance(lane, dict):
            continue
        if lane.get("successful") is False:
            continue
        if isinstance(lane.get("error"), str) and lane["error"].strip():
            continue
        prov = strip_control(lane.get("provider"), 64).lower()
        if not allow_mock and prov == "mock":
            raise ValidationError("Mock provider lanes are not accepted on the public leaderboard.")
        gp = _lane_goodput(lane)
        ttfb = finite_nonneg(lane.get("mean_ttfb_ms"))
        p95 = finite_nonneg(lane.get("p95_total_ms"))
        if gp is None or gp <= 0.0 or ttfb is None or ttfb <= 0.0 or p95 is None or p95 <= 0.0:
            continue
        variants.add(strip_control(lane.get("variant"), 48))
        ok_lanes.append(lane)

    if len(ok_lanes) < 2:
        raise ValidationError(
            "At least 2 successful lanes with strictly positive finite TTFT, p95, and goodput are required."
        )
    if len(variants) > 1:
        raise ValidationError("Multi-variant sweep reports cannot be merged into a single leaderboard table.")

    ok_lanes.sort(key=lambda l: _lane_goodput(l) or 0.0, reverse=True)
    podium_scores = compute_default_podium(ok_lanes)

    clean_tag = strip_control(hardware_tag, 80)
    if not clean_tag:
        raise ValidationError("Hardware / environment tag must not be empty.")

    clean_cat = strip_control(category, 24).lower()
    if clean_cat not in ALLOWED_CATEGORIES:
        raise ValidationError(
            f"Invalid category (expected one of: {', '.join(sorted(ALLOWED_CATEGORIES))})."
        )

    raw_sha = strip_control(doc.get("request_sha256"), 64).lower()
    clean_sha = raw_sha if HEX_SHA256_RE.match(raw_sha) else ""
    max_tok_raw = doc.get("max_tokens")
    max_tokens = (
        max_tok_raw
        if isinstance(max_tok_raw, int) and not isinstance(max_tok_raw, bool) and 1 <= max_tok_raw <= 1_000_000
        else None
    )
    has_custom_sampling = bool(doc.get("sampling"))
    preset_match = CANONICAL_PRESET_HASHES.get(clean_sha) if clean_sha else None
    verified_preset = (
        preset_match[0]
        if preset_match is not None and max_tokens == preset_match[1] and not has_custom_sampling
        else None
    )

    clean_title = strip_control(title, 120).removeprefix("[Leaderboard]").strip()
    if not clean_title:
        clean_title = f"{clean_tag} — {' vs '.join(strip_control(l.get('provider'), 24) for l in ok_lanes[:4])}"

    safe_cli = synthesize_safe_cli(ok_lanes, verified_preset, runs, max_tokens)

    sig = doc.get("significance")
    welch_p: float | None = None
    significant = False
    if isinstance(sig, dict):
        welch_p = finite_nonneg(sig.get("p_value"), 1.0)
        significant = bool(sig.get("significant")) and welch_p is not None

    verdict = strip_control(doc.get("verdict"), 220)
    if not verdict:
        top = ok_lanes[0]
        verdict = (
            f"{strip_control(top.get('provider'), 32)} leads at "
            f"{(_lane_goodput(top) or 0.0):.1f} tok/s ({round(finite_nonneg(top.get('mean_ttfb_ms')) or 0.0)} ms TTFT)."
        )

    studio_href = encode_share_href(doc, ok_lanes, clean_tag, verdict, clean_sha)

    entry_lanes: list[dict[str, Any]] = []
    for lane, score in zip(ok_lanes, podium_scores):
        tp = _parse_task_pass(lane)
        pass_rate = _lane_task_rate(lane)
        if tp is not None:
            pass_text = f"{tp[0]}/{tp[1]}"
        elif pass_rate is not None:
            pass_text = f"{round(pass_rate * 100)}%"
        else:
            pass_text = "—"
        cost = finite_nonneg(lane.get("cost_per_pass_usd"))
        if cost is None:
            cost = finite_nonneg(lane.get("cost_per_run_usd"))
        entry_lanes.append(
            {
                "provider": strip_control(lane.get("provider"), 64) or "unknown",
                "model": strip_control(lane.get("model"), 120),
                "goodput_tps": round(_lane_goodput(lane) or 0.0, 1),
                "ttfb_ms": round(finite_nonneg(lane.get("mean_ttfb_ms")) or 0.0),
                "p95_ms": round(finite_nonneg(lane.get("p95_total_ms")) or 0.0),
                "pass_text": pass_text,
                "pass_rate": round_sig(pass_rate) if pass_rate is not None else None,
                "cost_per_pass_usd": round_sig(cost) if cost is not None else None,
                "podium": score,
            }
        )

    today = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d")
    entry: dict[str, Any] = {
        "id": f"community-{slugify(clean_tag)}-{today}",
        "title": clean_title,
        "category": clean_cat,
        "category_label": CATEGORY_LABELS[clean_cat],
        "provenance": "measured",
        "date": today,
        "hardware_tag": clean_tag,
        "preset": verified_preset or "custom",
        "runs": runs,
        "welch_p": round(welch_p, 4) if welch_p is not None else None,
        "significant": significant,
        "verdict": verdict,
        "cli_command": safe_cli,
        "studio_href": studio_href,
        "lanes": entry_lanes,
    }
    return {
        "valid": True,
        "verified_preset": verified_preset,
        "request_sha256": clean_sha,
        "entry": entry,
    }


def render_markdown_report(result: dict[str, Any]) -> str:
    entry = result["entry"]
    sha = result["request_sha256"]
    preset_status = (
        f"Verified built-in preset {md_code_span(result['verified_preset'])} (`request_sha256` + `max_tokens` match)"
        if result["verified_preset"]
        else f"Custom workload / non-default sampling ({md_code_span('request_sha256:' + (sha[:12] or 'none'))})"
    )
    lines = [
        STICKY_MARKER,
        "### ✅ llmrace Leaderboard Submission Verified",
        "",
        f"- **Hardware / Env:** {md_code_span(entry['hardware_tag'])}",
        f"- **Category:** {md_code_span(entry['category'])} · **Rounds:** `{entry['runs']}`",
        f"- **Integrity Check:** {preset_status}",
        f"- **Studio Preview:** [Open Interactive Snapshot](https://dfbustosus.github.io{entry['studio_href']})",
        "",
        "| Rank | Lane | Model | Goodput | TTFT | p95 | Pass | Podium |",
        "|---:|---|---|---:|---:|---:|---:|---:|",
    ]
    for idx, lane in enumerate(entry["lanes"], start=1):
        prov_cell = md_code_span(lane["provider"], escape_pipes=True)
        model_cell = md_code_span(lane["model"], escape_pipes=True)
        lines.append(
            f"| #{idx} | {prov_cell} | {model_cell} | "
            f"**{lane['goodput_tps']:.1f} tok/s** | {lane['ttfb_ms']} ms | "
            f"{lane['p95_ms']} ms | {lane['pass_text']} | {lane['podium']:.1f} |"
        )
    json_block = json.dumps(entry, indent=2)
    longest_tick = max((len(m.group(0)) for m in BACKTICK_RUN_RE.finditer(json_block)), default=2)
    fence = "`" * max(3, longest_tick + 1)
    lines.extend(
        [
            "",
            "<details>",
            "<summary>Ready-to-merge <code>docs/site/data/leaderboard.json</code> entry</summary>",
            "",
            f"{fence}json",
            json_block,
            fence,
            "</details>",
            "",
        ]
    )
    rendered = "\n".join(lines)
    if len(rendered) > MAX_COMMENT_CHARS:
        raise ValidationError("Rendered verification comment exceeds GitHub size limit.")
    return rendered


def read_regular_file_bounded(path: Path) -> str:
    try:
        with path.open("rb") as fh:
            st = os.fstat(fh.fileno())
            if not stat.S_ISREG(st.st_mode):
                raise ValidationError("Input path must be a regular file.")
            raw = fh.read(MAX_INPUT_BYTES + 1)
    except ValidationError:
        raise
    except OSError as exc:
        raise ValidationError(f"Could not read input file ({type(exc).__name__}).") from exc
    if len(raw) > MAX_INPUT_BYTES:
        raise ValidationError(f"Input file exceeds {MAX_INPUT_BYTES} byte limit.")
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise ValidationError("Input file is not valid UTF-8.") from exc


def read_stdin_bounded() -> str:
    raw = sys.stdin.buffer.read(MAX_INPUT_BYTES + 1)
    if len(raw) > MAX_INPUT_BYTES:
        raise ValidationError(f"Stdin input exceeds {MAX_INPUT_BYTES} byte limit.")
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise ValidationError("Stdin input is not valid UTF-8.") from exc


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Verify llmrace community leaderboard submissions.")
    parser.add_argument("--json-file", help="Path to llmrace-report.json")
    parser.add_argument("--from-issue-body", action="store_true", help="Parse GitHub Issue Form from stdin")
    parser.add_argument("--from-github-event", action="store_true", help="Parse GitHub Issue Form directly from $GITHUB_EVENT_PATH")
    parser.add_argument("--hardware-tag", default="", help="Hardware or environment tag")
    parser.add_argument("--category", default="local", help="Leaderboard category (local|cloud|reasoning)")
    parser.add_argument("--title", default="", help="Optional benchmark title")
    parser.add_argument("--cli-command", default="", help="Optional CLI command hint (ignored if unsafe)")
    parser.add_argument("--markdown", action="store_true", help="Emit Markdown verification comment")
    args = parser.parse_args(argv)

    try:
        if args.from_github_event:
            event_path = os.environ.get("GITHUB_EVENT_PATH")
            if not event_path:
                raise ValidationError("GITHUB_EVENT_PATH environment variable is not set.")
            event = parse_json_strict(read_regular_file_bounded(Path(event_path)))
            issue = event.get("issue") if isinstance(event, dict) else None
            if not isinstance(issue, dict):
                raise ValidationError("GitHub event payload does not contain an issue object.")
            raw_body = issue.get("body") if isinstance(issue.get("body"), str) else ""
            sections = parse_issue_form(raw_body)
            report_text = extract_json_payload(
                sections.get("llmrace-report.json output", sections.get("race.json output", ""))
            )
            hardware_tag = sections.get("hardware / environment tag", args.hardware_tag)
            category = sections.get("leaderboard category", args.category)
            cli_cmd = sections.get("exact cli command", args.cli_command)
            title = issue.get("title") if isinstance(issue.get("title"), str) else args.title
        elif args.from_issue_body:
            raw_body = read_stdin_bounded()
            sections = parse_issue_form(raw_body)
            report_text = extract_json_payload(
                sections.get("llmrace-report.json output", sections.get("race.json output", ""))
            )
            hardware_tag = sections.get("hardware / environment tag", args.hardware_tag)
            category = sections.get("leaderboard category", args.category)
            cli_cmd = sections.get("exact cli command", args.cli_command)
            title = args.title
        elif args.json_file:
            report_text = read_regular_file_bounded(Path(args.json_file))
            hardware_tag = args.hardware_tag
            category = args.category
            cli_cmd = args.cli_command
            title = args.title
        else:
            raise ValidationError("Pass --json-file <path>, --from-issue-body, or --from-github-event.")

        result = verify_submission(
            report_text,
            hardware_tag=hardware_tag,
            category=category,
            title=title,
            cli_command=cli_cmd,
        )
        if args.markdown:
            print(render_markdown_report(result))
        else:
            print(json.dumps(result, indent=2))
        return 0
    except ValidationError as exc:
        safe_msg = md_code_span(strip_control(str(exc), 240))
        if args.markdown:
            print(
                f"{STICKY_MARKER}\n"
                "### ❌ llmrace Leaderboard Submission Needs Fixes\n\n"
                f"**Validation error:** {safe_msg}\n\n"
                "Please paste a valid `llmrace-report.json` from "
                "`llmrace --local --preset coding -n 5 --warmup 1 --winner --json` "
                "(at least 3 measured rounds, at least 2 successful non-mock lanes, and zero API keys)."
            )
            return 1
        print(f"error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
