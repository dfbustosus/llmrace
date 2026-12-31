"""Offline unit tests for scripts/audit_pricing.py."""

from __future__ import annotations

import datetime as dt
import json
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO_ROOT / "scripts"))

import audit_pricing as ap  # noqa: E402


def _make_catalog(entries: list[dict[str, object]]) -> str:
    return json.dumps({"data": entries})


class PricingAuditTests(unittest.TestCase):
    def test_parses_real_cost_rs_table_completely(self) -> None:
        raw = (REPO_ROOT / "src/cost.rs").read_text(encoding="utf-8")
        as_of, rows = ap.parse_builtin_table(raw)
        self.assertRegex(as_of, r"^\d{4}-\d{2}-\d{2}$")
        self.assertGreaterEqual(len(rows), 40)

        by_key = {r.key: r for r in rows}
        mini = by_key["openai/gpt-4o-mini"]
        self.assertEqual((mini.input_usd, mini.output_usd, mini.cache_read_usd), (0.15, 0.60, 0.075))
        haiku = by_key["anthropic/claude-haiku-4-5"]
        self.assertEqual((haiku.input_usd, haiku.output_usd, haiku.cache_read_usd), (1.0, 5.0, 0.1))
        self.assertEqual(haiku.schedule_kind, "Anthropic")
        self.assertIn("openrouter/openai/gpt-4o-mini", by_key)

    def test_fresh_run_handles_float_rounding_and_anthropic_dot_mapping(self) -> None:
        raw_cost = (REPO_ROOT / "src/cost.rs").read_text(encoding="utf-8")
        catalog = _make_catalog(
            [
                # 0.00000015 * 1e6 == 0.15000000000000002 in IEEE-754 -> must NOT drift
                {
                    "id": "openai/gpt-4o-mini",
                    "pricing": {
                        "prompt": "0.00000015",
                        "completion": "0.0000006",
                        "input_cache_read": "0.000000075",
                    },
                },
                {
                    "id": "openai/gpt-5",
                    "pricing": {
                        "prompt": "0.00000125",
                        "completion": "0.00001",
                        "input_cache_read": "0.000000125",
                    },
                },
                {
                    "id": "anthropic/claude-haiku-4.5",
                    "pricing": {
                        "prompt": "0.000001",
                        "completion": "0.000005",
                        "input_cache_read": "0.0000001",
                    },
                },
                {
                    "id": "google/gemini-2.5-flash",
                    "pricing": {
                        "prompt": "0.0000003",
                        "completion": "0.0000025",
                        "input_cache_read": "0.00000003",
                    },
                },
                {
                    "id": "deepseek/deepseek-chat",
                    "pricing": {
                        "prompt": "0.0000002574",
                        "completion": "0.0000010287",
                    },
                },
                # OpenRouter's $0.01/M cached rate on gpt-5-nano is 2x OpenAI's
                # official $0.005/M first-party cached rate and must be exempted.
                {
                    "id": "openai/gpt-5-nano",
                    "pricing": {
                        "prompt": "0.00000005",
                        "completion": "0.0000004",
                        "input_cache_read": "0.00000001",
                    },
                },
                # Dynamic/invalid rows ignored cleanly without crashing
                {
                    "id": "openrouter/auto",
                    "pricing": {"prompt": "-1", "completion": "-1"},
                },
                {
                    "id": "bad/bool-and-exp",
                    "pricing": {"prompt": True, "completion": "1e999999"},
                },
                {
                    "id": "bad/huge-int",
                    "pricing": {"prompt": 10**400, "completion": "0.000001"},
                },
            ]
        )
        report = ap.audit_pricing(
            raw_cost,
            catalog,
            threshold_pct=5.0,
            max_age_days=30,
            min_matches=5,
            today=dt.date(2026, 12, 26),
        )
        self.assertEqual(report["status"], "fresh")
        self.assertEqual(report["drifts"], [])
        self.assertFalse(report["stale"])
        self.assertGreaterEqual(report["matched_rows"], 5)

    def test_default_models_flags_missing_and_expiring_but_not_unknown(self) -> None:
        spec = (REPO_ROOT / "src/provider/spec.rs").read_text(encoding="utf-8")
        defaults = ap.parse_default_models(spec)
        for provider in ("openai", "anthropic", "groq", "bedrock", "vertex"):
            self.assertIn(provider, defaults)
        self.assertNotIn("ollama", defaults)

        openai = f"openai/{defaults['openai']}"
        catalog = json.dumps({"data": [{"id": openai, "expiration_date": "2027-01-14"}]})
        lists = {"cerebras": {"some-other-model"}, "sambanova": {defaults["sambanova"]}}

        def problems(today: dt.date) -> dict[str, str]:
            result = ap.audit_default_models(spec, catalog, lists, today)
            self.assertIn(f"groq/{defaults['groq']}", result["unchecked"])
            return {p["key"].split("/")[0]: p["reason"] for p in result["problems"]}

        soon = problems(dt.date(2026, 12, 31))
        self.assertEqual(soon["openai"], "expires 2027-01-14")
        self.assertIn("not in the provider", soon["cerebras"])
        self.assertNotIn("sambanova", soon)
        self.assertNotIn("openai", problems(dt.date(2026, 10, 1)))

        with self.assertRaises(ap.AuditError):
            ap.parse_default_models("fn nothing() {}")

    def test_detects_rate_drift_staleness_and_cli_exit_codes(self) -> None:
        raw_cost = (REPO_ROOT / "src/cost.rs").read_text(encoding="utf-8")
        catalog = _make_catalog(
            [
                {
                    "id": "openai/gpt-4o-mini",
                    "pricing": {"prompt": "0.00000010", "completion": "0.00000060", "input_cache_read": "0.00000005"},
                },
                {
                    "id": "openai/gpt-5",
                    "pricing": {"prompt": "0.00000125", "completion": "0.00001"},
                },
                {
                    "id": "anthropic/claude-haiku-4.5",
                    "pricing": {"prompt": "0.000001", "completion": "0.000005"},
                },
                {
                    "id": "google/gemini-2.5-flash",
                    "pricing": {"prompt": "0.0000003", "completion": "0.0000025"},
                },
                {
                    "id": "deepseek/deepseek-chat",
                    "pricing": {"prompt": "0.0000002574", "completion": "0.0000010287"},
                },
            ]
        )
        with tempfile.TemporaryDirectory() as tmp:
            fixture = Path(tmp) / "catalog.json"
            md_out = Path(tmp) / "audit.md"
            json_out = Path(tmp) / "audit.json"
            fixture.write_text(catalog, encoding="utf-8")

            rc = ap.main(
                [
                    "--cost-rs",
                    str(REPO_ROOT / "src/cost.rs"),
                    "--fixture",
                    str(fixture),
                    "--today",
                    "2026-11-25",
                    "--md-out",
                    str(md_out),
                    "--json-out",
                    str(json_out),
                ]
            )
            self.assertEqual(rc, 2)
            md = md_out.read_text(encoding="utf-8")
            self.assertIn(ap.AUDIT_MARKER, md)
            self.assertIn("openai/gpt-4o-mini", md)
            parsed = json.loads(json_out.read_text(encoding="utf-8"))
            self.assertEqual(parsed["status"], "drift")
            self.assertTrue(any(d["field"] == "input" for d in parsed["drifts"]))

            # Sanity floor failure (0 matched models) exits 1, NOT 0 or 2.
            empty_fixture = Path(tmp) / "empty.json"
            empty_fixture.write_text(
                _make_catalog([{"id": "other/model", "pricing": {"prompt": "0.000001", "completion": "0.000002"}}]),
                encoding="utf-8",
            )
            rc_err = ap.main(
                [
                    "--cost-rs",
                    str(REPO_ROOT / "src/cost.rs"),
                    "--fixture",
                    str(empty_fixture),
                ]
            )
            self.assertEqual(rc_err, 1)

    def test_security_guards_url_redirects_nan_size_and_markdown_injection(self) -> None:
        # Non-HTTPS, credentials, and non-allowlisted hosts blocked.
        for bad_url in [
            "http://openrouter.ai/api/v1/models",
            "file:///etc/passwd",
            "https://user:pass@openrouter.ai/api/v1/models",
            "https://evil.example/api/v1/models",
            "https://openrouter.ai:8443/api/v1/models",
        ]:
            with self.assertRaises(ap.AuditError):
                ap.validate_catalog_url(bad_url)

        # Redirect handler always raises AuditError.
        handler = ap._NoRedirectHandler()
        with self.assertRaises(ap.AuditError):
            handler.redirect_request(None, None, 302, "Found", {}, "http://169.254.169.254/")

        # Non-standard JSON constants rejected.
        with self.assertRaises(ap.AuditError):
            ap.parse_openrouter_catalog('{"data": [{"id": "openai/gpt-5", "pricing": {"prompt": NaN}}]}')

        # Oversized fixture rejected cleanly.
        with tempfile.TemporaryDirectory() as tmp:
            big = Path(tmp) / "big.json"
            big.write_bytes(b" " * (ap.MAX_RESPONSE_BYTES + 1))
            with self.assertRaises(ap.AuditError):
                ap.read_regular_file_bounded(big, ap.MAX_RESPONSE_BYTES, "catalog fixture")

        # Markdown/BiDi/HTML injection neutralized and body length capped <= 60,000 chars.
        hostile_drifts = [
            {
                "builtin_key": f"openai/m-{i}`|[phish](https://evil.test)\x1b\u202e<<!--!--",
                "catalog_id": f"openai/m-{i}``|@admin\n--->->",
                "field": "input",
                "builtin_usd": 1.0,
                "catalog_usd": 2.0,
                "delta_pct": 100.0,
            }
            for i in range(250)
        ]
        md = ap.render_markdown(
            {
                "pricing_as_of": "2026-11-20",
                "today": "2026-12-19",
                "age_days": 29,
                "max_age_days": 30,
                "stale": False,
                "threshold_pct": 5.0,
                "builtin_rows": 50,
                "matched_rows": 10,
                "host_specific_skipped": 10,
                "unmatched_comparable": [],
                "drifts": hostile_drifts,
                "status": "drift",
            }
        )
        self.assertLessEqual(len(md), ap.MAX_ISSUE_BODY_CHARS)
        self.assertNotIn("\x1b", md)
        self.assertNotIn("\u202e", md)
        self.assertEqual(md.count("<!--"), 1)  # Only our own AUDIT_MARKER
        self.assertIn("Truncated 50 additional drift row(s)", md)
        # Pipes inside table cells are escaped so columns stay aligned.
        for line in md.splitlines():
            if line.startswith("| `"):
                self.assertEqual(line.replace("\\|", "").count("|"), 7, line)


if __name__ == "__main__":
    unittest.main()
