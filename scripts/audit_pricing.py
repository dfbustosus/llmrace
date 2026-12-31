#!/usr/bin/env python3
"""Weekly pricing freshness audit comparing src/cost.rs against OpenRouter's public catalog.

Zero external dependencies (Python stdlib only).

Exit codes:
  0  Fresh and within drift threshold
  2  Pricing drift or PRICING_AS_OF staleness detected
  1  Fetch, parse, schema, or validation error (workflow fails without touching issues)
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import math
import os
import re
import ssl
import stat
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any

OPENROUTER_CATALOG_URL = "https://openrouter.ai/api/v1/models"
# Providers that publish their model list without an API key. A default model
# missing from its own provider's list fails on every request.
PUBLIC_MODEL_LISTS = {
    "cerebras": "https://api.cerebras.ai/public/v1/models",
    "deepinfra": "https://api.deepinfra.com/v1/openai/models",
    "sambanova": "https://api.sambanova.ai/v1/models",
}
ALLOWED_HOSTS = frozenset(
    {"openrouter.ai"} | {urllib.parse.urlparse(url).hostname for url in PUBLIC_MODEL_LISTS.values()}
)
DEFAULT_MODEL_NOTICE_DAYS = 60
MAX_RESPONSE_BYTES = 10 * 1024 * 1024  # 10 MiB
MAX_SOURCE_BYTES = 4 * 1024 * 1024     # 4 MiB
MAX_FEED_MODELS = 20_000
MAX_RENDERED_ROWS = 200
MAX_ISSUE_BODY_CHARS = 60_000
MAX_RATE_PER_MILLION_USD = 1_000_000.0
SOCKET_TIMEOUT_SECS = 15
TOTAL_DEADLINE_SECS = 30.0
EPSILON_USD = 1e-6
MIN_ABS_DRIFT_USD = 0.005
AUDIT_MARKER = "<!-- llmrace-pricing-audit -->"

# Providers whose built-in rates are host-specific (or whose OpenRouter
# entries route across third-party hosts at different rates than the direct API).
# `openrouter/<vendor>/<model>` rows are still audited directly against OpenRouter.
HOST_SPECIFIC_PROVIDERS = frozenset(
    {
        "groq",
        "cerebras",
        "together",
        "fireworks",
        "sambanova",
        "deepinfra",
        "hyperbolic",
        "bedrock",
        "deepseek",
    }
)

# Built-in `(key, bucket)` pairs where the direct first-party publisher rate
# intentionally differs from OpenRouter's routed catalog rate:
# - `openai/gpt-5-nano` `cache_read`: OpenAI's official cached-input rate is
#   $0.005/M (90% off $0.05/M), whereas OpenRouter lists $0.010/M.
FIRST_PARTY_CATALOG_EXEMPTIONS: frozenset[tuple[str, str]] = frozenset(
    {
        ("openai/gpt-5-nano", "cache_read"),
    }
)

CONTROL_RE = re.compile(
    r"[\x00-\x1f\x7f-\x9f\u061c\u200e\u200f\u2028\u2029\u202a-\u202e\u2066-\u2069\ufeff\ufffe\uffff]"
)
PRICE_STR_RE = re.compile(r"^[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]{1,3})?$")
PRICING_AS_OF_RE = re.compile(r'pub\s+const\s+PRICING_AS_OF\s*:\s*&str\s*=\s*"(\d{4}-\d{2}-\d{2})"\s*;')
TABLE_ROW_RE = re.compile(
    r'\(\s*"([^"]+)"\s*,\s*([0-9]+(?:\.[0-9]+)?)\s*,\s*([0-9]+(?:\.[0-9]+)?)\s*,\s*'
    r'CacheSchedule::(None|Anthropic|Read\(\s*([0-9]+(?:\.[0-9]+)?)\s*\))\s*,?\s*\)',
    re.DOTALL,
)
# `spec("id", "url" | &endpoint, Some("KEY"), "model", Wire::X` in src/provider/spec.rs.
# Keyless local servers and the mock provider have no hosted model to retire.
DEFAULT_MODEL_RE = re.compile(
    r'\bspec\(\s*"([a-z0-9-]+)",\s*(?:"[^"]*"|&endpoint),\s*Some\("[A-Z0-9_]+"\),\s*"([^"]+)",\s*Wire::'
)
ANTHROPIC_HYPHEN_VER_RE = re.compile(r"^(claude-[a-z]+)-(\d+)-(\d+)$")


class AuditError(Exception):
    """Fetch, parse, or schema error (causes exit code 1)."""


@dataclass(frozen=True)
class BuiltinRow:
    key: str
    input_usd: float
    output_usd: float
    cache_read_usd: float | None
    schedule_kind: str


@dataclass(frozen=True)
class DriftItem:
    builtin_key: str
    catalog_id: str
    field: str
    builtin_usd: float
    catalog_usd: float
    delta_pct: float | None


def sanitize_text(value: str, max_len: int = 128) -> str:
    """Strip control/BiDi chars, HTML comment tokens (to fixpoint), and cap length."""
    cleaned = CONTROL_RE.sub("", value)
    while "<!--" in cleaned or "-->" in cleaned:
        cleaned = cleaned.replace("<!--", "").replace("-->", "")
    cleaned = cleaned.strip()
    if len(cleaned) > max_len:
        cleaned = cleaned[:max_len]
    return cleaned


def md_code_span(value: str, *, escape_pipes: bool = True, max_len: int = 128) -> str:
    """Render untrusted text safely inside a CommonMark §6.1 code span."""
    text = sanitize_text(value, max_len=max_len)
    if escape_pipes:
        text = text.replace("|", "\\|")
    if not text:
        return "`—`"
    runs = [len(m.group(0)) for m in re.finditer(r"`+", text)]
    fence = "`" * (max(runs, default=0) + 1)
    if text.startswith("`") or text.endswith("`") or (text.startswith(" ") and text.endswith(" ")):
        return f"{fence} {text} {fence}"
    return f"{fence}{text}{fence}"


def read_regular_file_bounded(path: Path, max_bytes: int, label: str) -> str:
    """Open a regular file non-blocking (where supported) with strict size cap."""
    flags = os.O_RDONLY
    if hasattr(os, "O_NONBLOCK"):
        flags |= os.O_NONBLOCK
    if hasattr(os, "O_BINARY"):
        flags |= os.O_BINARY
    try:
        fd = os.open(str(path), flags)
    except OSError as exc:
        raise AuditError(f"failed to open {label} {path}: {exc}") from exc

    chunks: list[bytes] = []
    total = 0
    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode):
            raise AuditError(f"{label} {path} is not a regular file")
        if st.st_size > max_bytes:
            raise AuditError(f"{label} {path} exceeds {max_bytes} byte limit")
        while True:
            chunk = os.read(fd, 65536)
            if not chunk:
                break
            total += len(chunk)
            if total > max_bytes:
                raise AuditError(f"{label} {path} exceeds {max_bytes} byte limit")
            chunks.append(chunk)
    except OSError as exc:
        raise AuditError(f"failed reading {label} {path}: {exc}") from exc
    finally:
        os.close(fd)

    try:
        return b"".join(chunks).decode("utf-8")
    except UnicodeDecodeError as exc:
        raise AuditError(f"{label} {path} is not valid UTF-8: {exc}") from exc


def parse_builtin_table(cost_rs_text: str) -> tuple[str, list[BuiltinRow]]:
    """Extract PRICING_AS_OF and all rows from src/cost.rs with self-check."""
    date_match = PRICING_AS_OF_RE.search(cost_rs_text)
    if not date_match:
        raise AuditError("could not find PRICING_AS_OF constant in src/cost.rs")
    pricing_as_of = date_match.group(1)
    try:
        dt.date.fromisoformat(pricing_as_of)
    except ValueError as exc:
        raise AuditError(f"invalid PRICING_AS_OF date '{pricing_as_of}': {exc}") from exc

    start = cost_rs_text.find("let table:")
    if start < 0:
        raise AuditError("could not locate 'let table:' in src/cost.rs")
    end = cost_rs_text.find("\n    ];", start)
    if end < 0:
        raise AuditError("could not locate closing '];' for pricing table in src/cost.rs")
    table_slice = cost_rs_text[start:end]

    rows: list[BuiltinRow] = []
    for match in TABLE_ROW_RE.finditer(table_slice):
        key = match.group(1)
        inp = float(match.group(2))
        out = float(match.group(3))
        sched = match.group(4)
        read_raw = match.group(5)
        if sched == "None":
            cache_read = None
            kind = "None"
        elif sched == "Anthropic":
            cache_read = round(inp * 0.1, 10)
            kind = "Anthropic"
        else:
            cache_read = float(read_raw)
            kind = "Read"
        rows.append(
            BuiltinRow(
                key=key,
                input_usd=inp,
                output_usd=out,
                cache_read_usd=cache_read,
                schedule_kind=kind,
            )
        )

    expected_rows = table_slice.count("CacheSchedule::")
    if len(rows) != expected_rows:
        raise AuditError(
            f"src/cost.rs parser drift: parsed {len(rows)} rows, found {expected_rows} CacheSchedule entries"
        )
    if len(rows) < 20:
        raise AuditError(f"src/cost.rs parser sanity floor failed: only {len(rows)} rows parsed")
    return pricing_as_of, rows


class _NoRedirectHandler(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req: Any, fp: Any, code: int, msg: str, headers: Any, newurl: str) -> Any:
        raise AuditError(f"upstream redirect blocked (HTTP {code})")


def validate_catalog_url(url: str) -> None:
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme != "https":
        raise AuditError(f"catalog URL must use https (got '{parsed.scheme}')")
    if parsed.username is not None or parsed.password is not None:
        raise AuditError("catalog URL must not contain credentials")
    if parsed.hostname not in ALLOWED_HOSTS:
        raise AuditError(f"catalog host '{parsed.hostname}' is not allowlisted")
    if parsed.port not in (None, 443):
        raise AuditError(f"catalog port '{parsed.port}' is not allowlisted")


def fetch_openrouter_catalog(url: str = OPENROUTER_CATALOG_URL) -> str:
    """Fetch OpenRouter's public models catalog with strict SSRF/DoS bounds."""
    validate_catalog_url(url)
    ctx = ssl.create_default_context()
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    opener = urllib.request.build_opener(
        urllib.request.HTTPSHandler(context=ctx),
        _NoRedirectHandler(),
    )
    req = urllib.request.Request(
        url,
        headers={
            "Accept": "application/json",
            "Accept-Encoding": "identity",
            "User-Agent": "llmrace-pricing-audit/1.0",
        },
        method="GET",
    )
    deadline = time.monotonic() + TOTAL_DEADLINE_SECS
    try:
        with opener.open(req, timeout=SOCKET_TIMEOUT_SECS) as resp:
            status = getattr(resp, "status", 200)
            if status != 200:
                raise AuditError(f"OpenRouter catalog returned HTTP {status}")
            cl_header = resp.headers.get("Content-Length")
            if cl_header is not None:
                try:
                    if int(cl_header) > MAX_RESPONSE_BYTES:
                        raise AuditError(
                            f"OpenRouter catalog Content-Length {cl_header} exceeds {MAX_RESPONSE_BYTES} bytes"
                        )
                except ValueError as exc:
                    raise AuditError(f"invalid Content-Length header '{cl_header}'") from exc
            chunks: list[bytes] = []
            total = 0
            while True:
                if time.monotonic() > deadline:
                    raise AuditError(f"OpenRouter catalog fetch exceeded {TOTAL_DEADLINE_SECS:.0f}s deadline")
                chunk = resp.read(65536)
                if not chunk:
                    break
                total += len(chunk)
                if total > MAX_RESPONSE_BYTES:
                    raise AuditError(f"OpenRouter catalog body exceeds {MAX_RESPONSE_BYTES} byte limit")
                chunks.append(chunk)
    except AuditError:
        raise
    except urllib.error.HTTPError as exc:
        raise AuditError(f"OpenRouter catalog HTTP error {exc.code}") from exc
    except (urllib.error.URLError, OSError, TimeoutError) as exc:
        raise AuditError(f"OpenRouter catalog network error: {exc}") from exc

    try:
        return b"".join(chunks).decode("utf-8")
    except UnicodeDecodeError as exc:
        raise AuditError(f"OpenRouter catalog response is not valid UTF-8: {exc}") from exc


def _reject_json_constant(token: str) -> Any:
    raise AuditError(f"non-standard JSON constant '{token}' rejected")


def parse_per_token_to_per_million(raw: Any) -> float | None:
    """Convert an OpenRouter USD-per-token string/number to USD-per-million.

    Returns None for sentinel/invalid values (e.g. '-1', missing, bool, NaN/Inf).
    """
    if raw is None or isinstance(raw, bool):
        return None
    if isinstance(raw, (int, float)):
        try:
            val = float(raw)
        except OverflowError:
            return None
    elif isinstance(raw, str):
        s = raw.strip()
        if not s or len(s) > 32 or not PRICE_STR_RE.fullmatch(s):
            return None
        val = float(s)
    else:
        return None
    if not math.isfinite(val) or val < 0.0:
        return None
    per_m = val * 1_000_000.0
    if not math.isfinite(per_m) or per_m > MAX_RATE_PER_MILLION_USD:
        return None
    return per_m


def parse_openrouter_catalog(raw_json: str) -> dict[str, tuple[float, float, float | None]]:
    """Parse OpenRouter JSON into {lowercase_id: (input_usd_m, output_usd_m, cache_read_usd_m)}."""
    if len(raw_json.encode("utf-8")) > MAX_RESPONSE_BYTES:
        raise AuditError(f"catalog payload exceeds {MAX_RESPONSE_BYTES} byte limit")
    try:
        doc = json.loads(raw_json, parse_constant=_reject_json_constant)
    except (json.JSONDecodeError, RecursionError, ValueError) as exc:
        raise AuditError(f"invalid OpenRouter catalog JSON: {exc}") from exc
    if not isinstance(doc, dict) or not isinstance(doc.get("data"), list):
        raise AuditError("OpenRouter catalog JSON missing top-level 'data' array")

    catalog: dict[str, tuple[float, float, float | None]] = {}
    for item in doc["data"][:MAX_FEED_MODELS]:
        if not isinstance(item, dict):
            continue
        raw_id = item.get("id")
        pricing = item.get("pricing")
        if not isinstance(raw_id, str) or not isinstance(pricing, dict):
            continue
        norm_id = sanitize_text(raw_id, max_len=128).lower()
        if not norm_id or "/" not in norm_id:
            continue
        inp = parse_per_token_to_per_million(pricing.get("prompt"))
        out = parse_per_token_to_per_million(pricing.get("completion"))
        if inp is None or out is None:
            continue
        cache_read = parse_per_token_to_per_million(pricing.get("input_cache_read"))
        catalog[norm_id] = (inp, out, cache_read)

    if not catalog:
        raise AuditError("OpenRouter catalog contained zero valid priced models")
    return catalog


def candidate_catalog_ids(builtin_key: str) -> list[str] | None:
    """Return candidate OpenRouter catalog IDs for a builtin key, or None if host-specific."""
    lower = builtin_key.lower()
    if "/" not in lower:
        return None
    provider, model = lower.split("/", 1)
    if provider in HOST_SPECIFIC_PROVIDERS:
        return None
    if provider == "openrouter":
        return [model]
    if provider in ("openai", "openai-responses"):
        return [f"openai/{model}"]
    if provider in ("gemini", "vertex"):
        return [f"google/{model}"]
    if provider == "anthropic":
        candidates = [f"anthropic/{model}"]
        m = ANTHROPIC_HYPHEN_VER_RE.match(model)
        if m:
            candidates.append(f"anthropic/{m.group(1)}-{m.group(2)}.{m.group(3)}")
        return candidates
    if provider == "xai":
        return [f"x-ai/{model}"]
    if provider == "mistral":
        return [f"mistralai/{model}"]
    if provider == "cohere":
        return [f"cohere/{model}"]
    if provider == "perplexity":
        return [f"perplexity/{model}"]
    return None


def is_drifted(builtin_usd: float, catalog_usd: float, threshold_pct: float) -> tuple[bool, float | None]:
    diff = abs(catalog_usd - builtin_usd)
    if diff <= EPSILON_USD:
        return False, 0.0
    if builtin_usd <= EPSILON_USD:
        return diff >= MIN_ABS_DRIFT_USD, None
    rel_pct = ((catalog_usd - builtin_usd) / builtin_usd) * 100.0
    if diff < MIN_ABS_DRIFT_USD:
        return False, rel_pct
    return abs(rel_pct) >= threshold_pct, rel_pct


def audit_pricing(
    cost_rs_text: str,
    catalog_json: str,
    *,
    threshold_pct: float = 5.0,
    max_age_days: int = 30,
    min_matches: int = 5,
    today: dt.date | None = None,
) -> dict[str, Any]:
    """Compare src/cost.rs against OpenRouter catalog and return structured audit report."""
    pricing_as_of, rows = parse_builtin_table(cost_rs_text)
    catalog = parse_openrouter_catalog(catalog_json)

    ref_today = today or dt.datetime.now(dt.timezone.utc).date()
    as_of_date = dt.date.fromisoformat(pricing_as_of)
    age_days = max(0, (ref_today - as_of_date).days)
    stale = age_days > max_age_days

    matched_rows = 0
    host_specific_skipped = 0
    unmatched_comparable: list[str] = []
    drifts: list[DriftItem] = []

    for row in rows:
        candidates = candidate_catalog_ids(row.key)
        if candidates is None:
            host_specific_skipped += 1
            continue
        matched_id = next((cid for cid in candidates if cid in catalog), None)
        if matched_id is None:
            unmatched_comparable.append(row.key)
            continue
        matched_rows += 1
        cat_in, cat_out, cat_cache = catalog[matched_id]

        for field, b_val, c_val in (
            ("input", row.input_usd, cat_in),
            ("output", row.output_usd, cat_out),
        ):
            if (row.key.lower(), field) in FIRST_PARTY_CATALOG_EXEMPTIONS:
                continue
            drifted, delta_pct = is_drifted(b_val, c_val, threshold_pct)
            if drifted:
                drifts.append(
                    DriftItem(
                        builtin_key=row.key,
                        catalog_id=matched_id,
                        field=field,
                        builtin_usd=b_val,
                        catalog_usd=c_val,
                        delta_pct=delta_pct,
                    )
                )

        if (
            row.cache_read_usd is not None
            and cat_cache is not None
            and (row.key.lower(), "cache_read") not in FIRST_PARTY_CATALOG_EXEMPTIONS
        ):
            drifted, delta_pct = is_drifted(row.cache_read_usd, cat_cache, threshold_pct)
            if drifted:
                drifts.append(
                    DriftItem(
                        builtin_key=row.key,
                        catalog_id=matched_id,
                        field="cache_read",
                        builtin_usd=row.cache_read_usd,
                        catalog_usd=cat_cache,
                        delta_pct=delta_pct,
                    )
                )

    if matched_rows < min_matches:
        raise AuditError(
            f"sanity floor failed: matched only {matched_rows} models against OpenRouter catalog (minimum {min_matches})"
        )

    return {
        "pricing_as_of": pricing_as_of,
        "today": ref_today.isoformat(),
        "age_days": age_days,
        "max_age_days": max_age_days,
        "stale": stale,
        "threshold_pct": threshold_pct,
        "builtin_rows": len(rows),
        "matched_rows": matched_rows,
        "host_specific_skipped": host_specific_skipped,
        "unmatched_comparable": unmatched_comparable,
        "drifts": [
            {
                "builtin_key": d.builtin_key,
                "catalog_id": d.catalog_id,
                "field": d.field,
                "builtin_usd": round(d.builtin_usd, 6),
                "catalog_usd": round(d.catalog_usd, 6),
                "delta_pct": None if d.delta_pct is None else round(d.delta_pct, 2),
            }
            for d in drifts
        ],
        "status": "drift" if (drifts or stale) else "fresh",
    }


def parse_default_models(spec_rs_text: str) -> dict[str, str]:
    """Extract {provider: default model} for hosted providers in src/provider/spec.rs."""
    defaults = dict(DEFAULT_MODEL_RE.findall(spec_rs_text))
    if len(defaults) < 15:
        raise AuditError(f"src/provider/spec.rs parser drift: found only {len(defaults)} default models")
    return defaults


def parse_model_ids(raw_json: str) -> set[str]:
    """Model IDs from an OpenAI-shaped `{"data": [{"id": ...}]}` list."""
    try:
        doc = json.loads(raw_json, parse_constant=_reject_json_constant)
    except (json.JSONDecodeError, RecursionError, ValueError) as exc:
        raise AuditError(f"invalid model list JSON: {exc}") from exc
    items = doc.get("data") if isinstance(doc, dict) else None
    ids = {i["id"] for i in items or [] if isinstance(i, dict) and isinstance(i.get("id"), str)}
    if not ids:
        raise AuditError("model list contained no model IDs")
    return ids


def fetch_public_model_lists() -> dict[str, set[str]]:
    """Fetch each public list. One provider's outage must not fail the audit."""
    lists: dict[str, set[str]] = {}
    for provider, url in PUBLIC_MODEL_LISTS.items():
        try:
            lists[provider] = parse_model_ids(fetch_openrouter_catalog(url))
        except AuditError as exc:
            sys.stderr.write(f"pricing-audit warning: {provider} model list skipped: {exc}\n")
    return lists


def audit_default_models(
    spec_rs_text: str,
    catalog_json: str,
    public_lists: dict[str, set[str]],
    today: dt.date,
) -> dict[str, Any]:
    """Find default models that are gone, or that OpenRouter says will expire soon.

    Absence from OpenRouter is not evidence of retirement, because it renames
    models. Those defaults are reported as unchecked.
    """
    expirations: dict[str, str | None] = {}
    for item in json.loads(catalog_json).get("data", []):
        if isinstance(item, dict) and isinstance(item.get("id"), str):
            raw = item.get("expiration_date")
            expirations[item["id"].lower()] = raw if isinstance(raw, str) else None

    problems: list[dict[str, str]] = []
    unchecked: list[str] = []
    for provider, model in sorted(parse_default_models(spec_rs_text).items()):
        key = f"{provider}/{model}"
        if provider in public_lists:
            if model not in public_lists[provider]:
                problems.append({"key": key, "reason": "not in the provider's model list"})
            continue
        candidates = candidate_catalog_ids(key) or []
        matched = next((cid for cid in candidates if cid in expirations), None)
        if matched is None:
            unchecked.append(key)
            continue
        try:
            expires = dt.date.fromisoformat((expirations[matched] or "")[:10])
        except ValueError:
            continue
        if (expires - today).days <= DEFAULT_MODEL_NOTICE_DAYS:
            problems.append({"key": key, "reason": f"expires {expires.isoformat()}"})
    return {"problems": problems, "unchecked": unchecked}


def render_markdown(report: dict[str, Any]) -> str:
    """Render a sanitized Markdown report safe for GitHub Issues."""
    lines = [
        AUDIT_MARKER,
        "## Weekly Pricing Freshness Audit",
        "",
        f"- **`PRICING_AS_OF`:** `{report['pricing_as_of']}` ({report['age_days']} day(s) old; threshold {report['max_age_days']}d)",
        f"- **Checked:** {report['matched_rows']} / {report['builtin_rows']} built-in rows matched against OpenRouter public catalog ({report['host_specific_skipped']} host-specific rows skipped)",
        f"- **Drift threshold:** >= {report['threshold_pct']:.1f}% and >= ${MIN_ABS_DRIFT_USD:.3f}/M",
        "",
    ]

    if report["stale"]:
        lines.append(
            f"> **Staleness notice:** `PRICING_AS_OF` (`{report['pricing_as_of']}`) is older than {report['max_age_days']} days. Review first-party pricing pages and refresh `src/cost.rs`."
        )
        lines.append("")

    defaults = report.get("default_models")
    if defaults is not None:
        if defaults["problems"]:
            lines.extend(["### Default models to replace", "", "| Default | Problem |", "| :--- | :--- |"])
            lines.extend(
                f"| {md_code_span(p['key'])} | {sanitize_text(p['reason'])} |" for p in defaults["problems"]
            )
        else:
            lines.append("No default model is known to be retired or about to expire.")
        if defaults["unchecked"]:
            listed = ", ".join(md_code_span(key) for key in defaults["unchecked"])
            lines.extend(["", f"Not checked automatically: {listed}"])
        lines.append("")

    drifts = report["drifts"]
    if drifts:
        lines.extend(
            [
                f"### Detected Rate Deltas ({len(drifts)})",
                "",
                "| `src/cost.rs` key | OpenRouter ID | Bucket | Built-in ($/M) | Catalog ($/M) | Delta |",
                "| :--- | :--- | :--- | ---: | ---: | ---: |",
            ]
        )
        for item in drifts[:MAX_RENDERED_ROWS]:
            pct = "new" if item["delta_pct"] is None else f"{item['delta_pct']:+.1f}%"
            lines.append(
                f"| {md_code_span(item['builtin_key'])} "
                f"| {md_code_span(item['catalog_id'])} "
                f"| {md_code_span(item['field'])} "
                f"| ${item['builtin_usd']:.4f} "
                f"| ${item['catalog_usd']:.4f} "
                f"| {pct} |"
            )
        if len(drifts) > MAX_RENDERED_ROWS:
            lines.append("")
            lines.append(
                f"_Truncated {len(drifts) - MAX_RENDERED_ROWS} additional drift row(s) to fit GitHub Issue limits._"
            )
    else:
        lines.append("No pricing deltas exceeded the configured threshold.")

    lines.extend(
        [
            "",
            "---",
            "Verify changes against publisher pricing pages before updating `src/cost.rs` (or override locally via `--price-file` / `[pricing]` in `llmrace.toml`).",
        ]
    )

    body = "\n".join(lines) + "\n"
    if len(body) > MAX_ISSUE_BODY_CHARS:
        suffix = "\n\n_(Report truncated to fit GitHub Issue size limits.)_\n"
        limit = MAX_ISSUE_BODY_CHARS - len(suffix)
        cut = body.rfind("\n", 0, limit)
        body = (body[:cut] if cut > 0 else body[:limit]) + suffix
    return body


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Audit src/cost.rs pricing freshness against OpenRouter.")
    parser.add_argument("--cost-rs", type=Path, default=Path("src/cost.rs"))
    parser.add_argument("--spec-rs", type=Path, default=None, help="Also audit default models in this registry file")
    parser.add_argument("--fixture", type=Path, default=None, help="Offline OpenRouter JSON catalog fixture")
    parser.add_argument("--threshold-pct", type=float, default=5.0)
    parser.add_argument("--max-age-days", type=int, default=30)
    parser.add_argument("--min-matches", type=int, default=5)
    parser.add_argument("--today", type=str, default=None, help="Override UTC date (YYYY-MM-DD) for tests")
    parser.add_argument("--md-out", type=Path, default=None)
    parser.add_argument("--json-out", type=Path, default=None)
    args = parser.parse_args(argv)

    try:
        if not math.isfinite(args.threshold_pct) or args.threshold_pct < 0.0:
            raise AuditError("--threshold-pct must be finite and non-negative")
        if args.max_age_days < 0 or args.min_matches < 1:
            raise AuditError("--max-age-days must be >= 0 and --min-matches >= 1")
        ref_today = dt.date.fromisoformat(args.today) if args.today else None

        cost_rs_text = read_regular_file_bounded(args.cost_rs, MAX_SOURCE_BYTES, "src/cost.rs")
        if args.fixture is not None:
            catalog_json = read_regular_file_bounded(args.fixture, MAX_RESPONSE_BYTES, "catalog fixture")
        else:
            catalog_json = fetch_openrouter_catalog(OPENROUTER_CATALOG_URL)

        report = audit_pricing(
            cost_rs_text,
            catalog_json,
            threshold_pct=args.threshold_pct,
            max_age_days=args.max_age_days,
            min_matches=args.min_matches,
            today=ref_today,
        )
        if args.spec_rs is not None:
            report["default_models"] = audit_default_models(
                read_regular_file_bounded(args.spec_rs, MAX_SOURCE_BYTES, "src/provider/spec.rs"),
                catalog_json,
                {} if args.fixture is not None else fetch_public_model_lists(),
                ref_today or dt.datetime.now(dt.timezone.utc).date(),
            )
            if report["default_models"]["problems"]:
                report["status"] = "drift"
        markdown = render_markdown(report)
        if args.md_out is not None:
            args.md_out.write_text(markdown, encoding="utf-8")
        else:
            sys.stdout.write(markdown)
        if args.json_out is not None:
            args.json_out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")

        return 2 if report["status"] == "drift" else 0
    except (AuditError, ValueError, OSError) as exc:
        sys.stderr.write(f"pricing-audit error: {exc}\n")
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
