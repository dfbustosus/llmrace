"""Offline consumer contracts: reports, terminal runtime, monitoring and wheels.

Run after cargo build/test with: python tests/contracts.py
Requires jsonschema==4.25.1. Provider credentials are excluded from subprocesses.
"""

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import signal
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import unittest
import venv
import zipfile

from jsonschema import Draft202012Validator

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target" / "debug" / ("llmrace.exe" if os.name == "nt" else "llmrace")


class ConsumerContracts(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="llmrace-contract-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.env = {key: value for key, value in os.environ.items()
                    if key.upper() in {"PATH", "SYSTEMROOT", "COMSPEC", "PATHEXT", "TEMP", "TMP"}}
        self.env.update(HOME=str(self.root), USERPROFILE=str(self.root),
                        XDG_DATA_HOME=str(self.root / "data"), NO_PROXY="127.0.0.1,localhost",
                        PYTHONUTF8="1", PYTHONIOENCODING="utf-8")

    def cli(self, *args, expected=0, timeout=15, extra_env=None):
        env = self.env if extra_env is None else {**self.env, **extra_env}
        result = subprocess.run([str(BINARY), *map(str, args)], cwd=self.root, env=env,
                                text=True, encoding="utf-8", capture_output=True, timeout=timeout)
        self.assertEqual(result.returncode, expected, result.stderr + result.stdout)
        return result

    def test_generated_reports_validate_and_schema_has_no_drift(self):
        generated = self.cli("--schema").stdout
        self.assertEqual(generated.rstrip(), (ROOT / "docs" / "schema.json").read_text(encoding="utf-8").rstrip())
        schema = json.loads(generated)
        Draft202012Validator.check_schema(schema)
        validator = Draft202012Validator(schema)
        for name, providers, expected in [("one", ["mock"], 0), ("outage", ["openai"], 1),
                                           ("mixed", ["openai", "mock"], 0)]:
            output = self.root / f"{name}.json"
            self.cli(*providers, "--no-tui", "-n", "1", "--warmup", "0",
                     "-p", "Résumé — café 🏁", "--out", output, expected=expected)
            document = json.loads(output.read_text(encoding="utf-8"))
            validator.validate(document)
            canonical = json.dumps(document["experiment"], sort_keys=True, separators=(",", ":"), ensure_ascii=False)
            self.assertEqual(document["experiment_sha256"], hashlib.sha256(canonical.encode()).hexdigest())

        reasoning_out = self.root / "race.json"
        self.cli("mock", "--no-tui", "-n", "1", "--warmup", "0",
                 "--reasoning-effort", "low", "--thinking-budget", "2048",
                 "--json", "--out", reasoning_out)
        reasoning_doc = json.loads(reasoning_out.read_text(encoding="utf-8"))
        validator.validate(reasoning_doc)
        self.assertEqual(reasoning_doc["sampling"]["reasoning_effort"], "low")
        self.assertEqual(reasoning_doc["sampling"]["thinking_budget"], 2048)

        cache_out = self.root / "cache.json"
        self.cli("mock", "--no-tui", "-n", "1", "--warmup", "0",
                 "--prompt-cache", "5m", "--json", "--out", cache_out)
        cache_doc = json.loads(cache_out.read_text(encoding="utf-8"))
        validator.validate(cache_doc)
        self.assertEqual(cache_doc["sampling"]["prompt_cache"], "5m")
        provider = cache_doc["providers"][0]
        for key in ("cache_hit_rate", "cold_ttfb_ms", "warm_ttfb_ms", "cache_savings_usd"):
            self.assertIn(key, provider)

        open_loop_out = self.root / "open_loop.json"
        self.cli("mock", "--no-tui", "--warmup", "0",
                 "--rps", "50", "--arrival", "poisson", "--max-in-flight", "4",
                 "--runs", "4", "--json", "--out", open_loop_out)
        open_loop_doc = json.loads(open_loop_out.read_text(encoding="utf-8"))
        validator.validate(open_loop_doc)
        canonical = json.dumps(open_loop_doc["experiment"], sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        self.assertEqual(open_loop_doc["experiment_sha256"], hashlib.sha256(canonical.encode()).hexdigest())
        self.assertEqual(open_loop_doc["experiment"]["arrival_mode"], "poisson")
        self.assertEqual(open_loop_doc["experiment"]["target_rps"], 50.0)
        self.assertEqual(open_loop_doc["experiment"]["max_in_flight"], 4)
        open_provider = open_loop_doc["providers"][0]
        for key in ("achieved_rps", "request_total_p50_ms", "request_total_p95_ms",
                    "request_total_p99_ms", "request_ttfb_p99_ms", "itl_p99_ms"):
            self.assertIsInstance(open_provider[key], (int, float), f"{key}: {open_provider}")

        ramp_rps_out = self.root / "ramp_rps.json"
        self.cli("mock", "--no-tui", "--warmup", "0",
                 "--ramp-rps", "50,100", "--runs", "4", "--json", "--out", ramp_rps_out)
        ramp_rps_doc = json.loads(ramp_rps_out.read_text(encoding="utf-8"))
        self.assertEqual(ramp_rps_doc["mode"], "ramp_rps")
        self.assertEqual(ramp_rps_doc["rps_levels"], [50.0, 100.0])
        ramp_provider = ramp_rps_doc["providers"][0]
        self.assertEqual(ramp_provider["provider"], "mock")
        for key in ("achieved_rps_by_target_rps", "wall_tokens_per_sec_by_target_rps",
                    "request_ttfb_p95_ms_by_target_rps", "request_total_p95_ms_by_target_rps"):
            self.assertIn(key, ramp_provider)
            for level in ("50", "100"):
                self.assertIsInstance(ramp_provider[key][level], (int, float))

        judge_out = self.root / "judge.json"
        self.cli("mock=mock-fast", "--no-tui", "--warmup", "0",
                 "--judge", "mock", "--rubric", "Must contain text",
                 "--price", "mock/mock-fast=10:20", "--runs", "2",
                 "--json", "--out", judge_out)
        judge_doc = json.loads(judge_out.read_text(encoding="utf-8"))
        validator.validate(judge_doc)
        canonical = json.dumps(judge_doc["experiment"], sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        self.assertEqual(judge_doc["experiment_sha256"], hashlib.sha256(canonical.encode()).hexdigest())
        self.assertEqual(judge_doc["experiment"]["judge_provider"], "mock")
        self.assertEqual(judge_doc["experiment"]["judge_model"], "mock-1")
        self.assertEqual(len(judge_doc["experiment"]["rubric_sha256"]), 64)
        judge_provider = judge_doc["providers"][0]
        self.assertIsInstance(judge_provider["cost_per_pass_usd"], (int, float))
        self.assertGreater(judge_provider["cost_per_pass_usd"], 0.0)
        self.assertEqual(judge_provider["judge_score"], 1.0)
        self.assertEqual(judge_provider["judge_pass_rate"], 1.0)
        self.assertEqual(judge_provider["judge_errors"], 0)

    def test_strict_gate_agrees_with_json_junit_and_sarif(self):
        baseline = self.root / "baseline.json"
        # Deliberately impossible tail baseline, with other metrics permissive.
        baseline.write_text(json.dumps({"providers": [{"provider": "mock", "model": "mock-1",
            "mean_total_ms": 10000, "p95_total_ms": 1, "mean_ttfb_ms": 10000,
            "mean_tokens_per_sec": 0.001}]}), encoding="utf-8")
        output = self.root / "strict.json"
        self.cli("mock", "--no-tui", "-n", "1", "--warmup", "0", "--baseline", baseline,
                 "--require-significance", "--fail-on-inconclusive", "--junit", "--sarif", "--out", output, expected=1)
        doc = json.loads(output.read_text(encoding="utf-8"))
        self.assertFalse(doc["regression"]["ok"])
        self.assertEqual(doc["regression"]["status"], "inconclusive")
        self.assertIn("<failure", output.with_suffix(".xml").read_text(encoding="utf-8"))
        sarif = json.loads(output.with_suffix(".sarif").read_text(encoding="utf-8"))
        self.assertTrue(any(r["ruleId"] == "llmrace/inconclusive" for r in sarif["runs"][0]["results"]))
        Draft202012Validator(json.loads(self.cli("--schema").stdout)).validate(doc)

    def test_slo_and_split_compare_gate_contracts(self):
        schema = json.loads((ROOT / "docs" / "schema.json").read_text(encoding="utf-8"))
        validator = Draft202012Validator(schema)

        # 1. Passing --slo validates against Draft 2020-12 schema with JSON/JUnit/SARIF parity.
        slo_pass_out = self.root / "slo_pass.json"
        self.cli("mock", "--no-tui", "-n", "2", "--warmup", "0",
                 "--slo", "max_ttfb_p95_ms=5000,max_error_rate=0.05",
                 "--json", "--junit", "--sarif", "--out", slo_pass_out, expected=0)
        slo_pass_doc = json.loads(slo_pass_out.read_text(encoding="utf-8"))
        validator.validate(slo_pass_doc)
        self.assertEqual(slo_pass_doc["slo_breaches"], [])
        self.assertNotIn('<testsuite name="slo"', slo_pass_out.with_suffix(".xml").read_text(encoding="utf-8"))
        slo_pass_sarif = json.loads(slo_pass_out.with_suffix(".sarif").read_text(encoding="utf-8"))
        self.assertFalse(any(r["ruleId"] == "llmrace/slo-breach" for r in slo_pass_sarif["runs"][0]["results"]))

        # 2. Failing --slo exits 1, validates against Draft 2020-12 schema, and matches JUnit + SARIF.
        slo_fail_out = self.root / "slo_fail.json"
        self.cli("mock", "--no-tui", "-n", "2", "--warmup", "0",
                 "--slo", "min_goodput_tps=999999",
                 "--json", "--junit", "--sarif", "--out", slo_fail_out, expected=1)
        slo_fail_doc = json.loads(slo_fail_out.read_text(encoding="utf-8"))
        validator.validate(slo_fail_doc)
        self.assertTrue(len(slo_fail_doc["slo_breaches"]) >= 1)
        self.assertEqual(slo_fail_doc["slo_breaches"][0]["metric"], "min_goodput_tps")
        slo_fail_xml = slo_fail_out.with_suffix(".xml").read_text(encoding="utf-8")
        self.assertIn('<testsuite name="slo"', slo_fail_xml)
        self.assertIn("<failure ", slo_fail_xml)
        slo_fail_sarif = json.loads(slo_fail_out.with_suffix(".sarif").read_text(encoding="utf-8"))
        self.assertTrue(any(r["id"] == "llmrace/slo-breach"
                            for r in slo_fail_sarif["runs"][0]["tool"]["driver"]["rules"]))
        self.assertTrue(any(r["ruleId"] == "llmrace/slo-breach"
                            for r in slo_fail_sarif["runs"][0]["results"]))

        # 3. Split-job --compare a.json,b.json --gate --junit --sarif pass (0) and fail (1).
        a_json = self.root / "compare_a.json"
        b_ok_json = self.root / "compare_b_ok.json"
        b_reg_json = self.root / "compare_b_reg.json"
        self.cli("mock", "--no-tui", "-n", "2", "--warmup", "0", "--json", "--out", a_json)
        a_doc = json.loads(a_json.read_text(encoding="utf-8"))
        b_ok_json.write_text(json.dumps(a_doc), encoding="utf-8")

        reg_doc = json.loads(json.dumps(a_doc))
        prov = reg_doc["providers"][0]
        prov["mean_total_ms"] = max(prov.get("mean_total_ms", 50.0), 10.0) * 5.0
        prov["p95_total_ms"] = max(prov.get("p95_total_ms", 50.0), 10.0) * 5.0
        prov["mean_ttfb_ms"] = max(prov.get("mean_ttfb_ms", 10.0), 5.0) * 5.0
        prov["mean_tokens_per_sec"] = 1.0
        for r in prov.get("runs", []):
            r["total_ms"] = prov["mean_total_ms"]
            r["ttfb_ms"] = prov["mean_ttfb_ms"]
        b_reg_json.write_text(json.dumps(reg_doc), encoding="utf-8")

        cmp_pass_out = self.root / "cmp_pass.json"
        self.cli("--compare", f"{a_json},{b_ok_json}", "--gate", "--json", "--junit", "--sarif",
                 "--out", cmp_pass_out, expected=0)
        self.assertFalse(json.loads(cmp_pass_out.read_text(encoding="utf-8"))["gate_failed"])
        cmp_pass_xml = cmp_pass_out.with_suffix(".xml").read_text(encoding="utf-8")
        self.assertIn('tests="1" failures="0"', cmp_pass_xml)
        self.assertIn("regression gate", cmp_pass_xml)
        cmp_pass_sarif = json.loads(cmp_pass_out.with_suffix(".sarif").read_text(encoding="utf-8"))
        self.assertEqual(len(cmp_pass_sarif["runs"][0]["results"]), 0)

        cmp_fail_out = self.root / "cmp_fail.json"
        self.cli("--compare", f"{a_json},{b_reg_json}", "--gate", "--json", "--junit", "--sarif",
                 "--out", cmp_fail_out, expected=1)
        self.assertTrue(json.loads(cmp_fail_out.read_text(encoding="utf-8"))["gate_failed"])
        self.assertIn("<failure ", cmp_fail_out.with_suffix(".xml").read_text(encoding="utf-8"))
        cmp_fail_sarif = json.loads(cmp_fail_out.with_suffix(".sarif").read_text(encoding="utf-8"))
        self.assertTrue(any(r["ruleId"] == "llmrace/regression"
                            for r in cmp_fail_sarif["runs"][0]["results"]))

    def test_profile_banner_keeps_stdout_clean(self):
        (self.root / "llmrace.toml").write_text(
            '[profiles.demo]\nproviders = ["mock"]\nruns = 1\nwarmup = 0\n',
            encoding="utf-8",
        )
        noisy = self.cli("--profile", "demo", "--no-tui", "--out", "-")
        self.assertIn("llmrace report", noisy.stdout)
        self.assertNotIn("profile 'demo' loaded", noisy.stdout)
        self.assertIn("profile 'demo' loaded", noisy.stderr)

        quiet = self.cli("--profile", "demo", "--quiet", "--no-tui", "--out", "-")
        self.assertIn("llmrace report", quiet.stdout)
        self.assertNotIn("profile 'demo' loaded", quiet.stdout)
        self.assertNotIn("profile 'demo' loaded", quiet.stderr)

    @unittest.skipIf(os.name == "nt", "POSIX pseudo-terminal regression")
    def test_single_worker_tui_can_finish_and_quit(self):
        import pty
        import termios
        master, slave = pty.openpty()
        termios.tcsetwinsize(master, (40, 120))
        child = subprocess.Popen([str(BINARY), "mock=a", "mock=b", "-n", "1", "--warmup", "0"],
                                 cwd=self.root, env={**self.env, "TERM": "xterm-256color", "TOKIO_WORKER_THREADS": "1"},
                                 stdin=slave, stdout=slave, stderr=slave)
        os.close(slave)
        captured = bytearray()

        def drain():
            try:
                while chunk := os.read(master, 4096):
                    captured.extend(chunk)
            except OSError:
                pass

        reader = threading.Thread(target=drain, daemon=True)
        reader.start()
        try:
            time.sleep(1)
            os.write(master, b"q")
            self.assertEqual(child.wait(timeout=5), 0, captured.decode(errors="replace"))
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
            reader.join(timeout=1)
            os.close(master)

    @unittest.skipIf(os.name == "nt", "POSIX interrupt regression")
    def test_watch_persists_before_shutdown_and_interrupts_sleep(self):
        history = self.root / "data" / "llmrace" / "history.jsonl"
        output = self.root / "watch.json"
        child = subprocess.Popen([str(BINARY), "mock", "--watch", "--every", "900", "--record",
                                  "-n", "1", "--warmup", "0", "--out", str(output)],
                                 cwd=self.root, env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        try:
            deadline = time.monotonic() + 8
            while not history.exists() and child.poll() is None and time.monotonic() < deadline:
                time.sleep(0.05)
            self.assertTrue(history.exists(), "history must exist while watch is still running")
            self.assertIsNone(child.poll())
            child.send_signal(signal.SIGINT)
            _, error = child.communicate(timeout=3)
            self.assertEqual(child.returncode, 0, error)
            self.assertEqual(len(history.read_text(encoding="utf-8").splitlines()), 1, "shutdown must not duplicate records")
            self.assertEqual(json.loads(output.read_text(encoding="utf-8"))["runs"], 1)
        finally:
            if child.poll() is None:
                child.kill()
                child.communicate()

    def test_mcp_stdio_contract_and_schema_parity(self):
        baseline_json = self.root / "baseline.json"
        self.cli("mock", "--no-tui", "-n", "1", "--warmup", "0", "--out", baseline_json)
        strict_baseline = self.root / "strict_baseline.json"
        strict_baseline.write_text(json.dumps({"providers": [{"provider": "mock", "model": "mock-1",
            "mean_total_ms": 10000, "p95_total_ms": 1, "mean_ttfb_ms": 10000,
            "mean_tokens_per_sec": 0.001}]}), encoding="utf-8")

        frames = [
            json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                        "params": {"protocolVersion": "2024-11-05", "capabilities": {},
                                   "clientInfo": {"name": "contracts", "version": "1.0"}}}),
            json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json.dumps({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                        "params": {"name": "llmrace_list", "arguments": {}}}),
            json.dumps({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 1, "warmup": 0,
                            "reproducible": True, "warmup_mode": "probe",
                            "response_schema": {"type": "object", "required": ["city"]},
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
                        "params": {"name": "llmrace_gate", "arguments": {
                            "providers": ["mock"], "baseline": str(baseline_json),
                            "runs": 1, "warmup": 0, "max_regression": 5000,
                            "require_significance": True, "fail_on_inconclusive": False,
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 6, "method": "tools/call",
                        "params": {"name": "llmrace_gate", "arguments": {
                            "providers": ["mock"], "baseline": str(strict_baseline),
                            "runs": 1, "warmup": 0,
                            "require_significance": True, "fail_on_inconclusive": True,
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "response_schema": "/etc/passwd",
                        }}}),
            "{not json",
            json.dumps({"jsonrpc": "2.0", "id": 8, "method": "no_such/method"}),
            "x" * (1024 * 1024 + 64),
            json.dumps({"jsonrpc": "2.0", "id": 9, "method": "tools/list"}),
            json.dumps({"jsonrpc": "2.0", "id": 10, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 1, "warmup": 0,
                            "reasoning_effort": "low", "thinking_budget": 2048,
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 11, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 1, "warmup": 0,
                            "reasoning_effort": "off", "thinking_budget": 1024,
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 12, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 1, "warmup": 0,
                            "prompt_cache": "5m",
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 13, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 1, "warmup": 0,
                            "prompt_cache": "24h",
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 14, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 4, "warmup": 0,
                            "rps": 50, "arrival": "poisson", "max_in_flight": 4,
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 15, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 100, "warmup": 0,
                            "rps": 0.01,
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 16, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 2, "warmup": 0,
                            "judge": "mock", "rubric": "Must be non-empty",
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 17, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 1, "warmup": 0,
                            "judge": "http://127.0.0.1:8080", "rubric": "ok",
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 18, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 100, "concurrency": 4, "warmup": 0,
                            "judge": "mock", "rubric": "ok",
                        }}}),
        ]
        proc = subprocess.run([str(BINARY), "--mcp"], input="\n".join(frames) + "\n",
                              cwd=self.root, env=self.env, text=True, encoding="utf-8",
                              capture_output=True, timeout=15)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        responses = [json.loads(line) for line in proc.stdout.splitlines() if line.strip()]
        self.assertEqual(len(responses), 20, proc.stdout)

        # 1. initialize
        self.assertEqual(responses[0]["id"], 1)
        self.assertIn("protocolVersion", responses[0]["result"])
        self.assertEqual(responses[0]["result"]["serverInfo"]["name"], "llmrace")

        # 2. notifications/initialized produced no response; 3. tools/list
        self.assertEqual(responses[1]["id"], 2)
        tools = responses[1]["result"]["tools"]
        self.assertEqual({tool["name"] for tool in tools},
                         {"llmrace_race", "llmrace_gate", "llmrace_doctor", "llmrace_list"})
        for tool in tools:
            Draft202012Validator.check_schema(tool["inputSchema"])

        # 4. llmrace_list
        self.assertEqual(responses[2]["id"], 3)
        self.assertFalse(responses[2]["result"]["isError"])
        listed = json.loads(responses[2]["result"]["content"][0]["text"])
        self.assertTrue(any(entry["id"] == "mock" for entry in listed))

        # 5. llmrace_race with reproducible, warmup_mode=probe, inline response_schema
        self.assertEqual(responses[3]["id"], 4)
        self.assertFalse(responses[3]["result"]["isError"])
        report_md = responses[3]["result"]["content"][0]["text"]
        self.assertIn("- **Sampling**:", report_md)
        self.assertIn("json schema", report_md)

        # 6a. llmrace_gate passing against baseline.json
        self.assertEqual(responses[4]["id"], 5)
        self.assertFalse(responses[4]["result"]["isError"])
        pass_body, _ = json.JSONDecoder().raw_decode(responses[4]["result"]["content"][0]["text"])
        self.assertTrue(pass_body["ok"])
        self.assertEqual(pass_body["verdict"]["status"], "pass")

        # 6b. llmrace_gate failing strictly against strict_baseline.json
        self.assertEqual(responses[5]["id"], 6)
        self.assertTrue(responses[5]["result"]["isError"])
        fail_body, _ = json.JSONDecoder().raw_decode(responses[5]["result"]["content"][0]["text"])
        self.assertFalse(fail_body["ok"])
        self.assertEqual(fail_body["verdict"]["status"], "inconclusive")

        # 7. Invalid param rejection (non-object response_schema)
        self.assertEqual(responses[6]["id"], 7)
        self.assertTrue(responses[6]["result"]["isError"])

        # 8. Malformed JSON (-32700), unknown method (-32601), oversized >1 MiB (-32600), recovery
        self.assertEqual(responses[7]["error"]["code"], -32700)
        self.assertEqual(responses[8]["id"], 8)
        self.assertEqual(responses[8]["error"]["code"], -32601)
        self.assertEqual(responses[9]["error"]["code"], -32600)
        self.assertEqual(responses[10]["id"], 9)
        self.assertEqual(len(responses[10]["result"]["tools"]), 4)

        # 9. Reasoning effort + thinking budget accepted; contradictory pair rejected cleanly
        self.assertEqual(responses[11]["id"], 10)
        self.assertFalse(responses[11]["result"]["isError"])
        reasoning_md = responses[11]["result"]["content"][0]["text"]
        self.assertIn("reasoning low", reasoning_md)
        self.assertIn("thinking_budget 2048", reasoning_md)
        self.assertEqual(responses[12]["id"], 11)
        self.assertTrue(responses[12]["result"]["isError"])
        self.assertIn("conflicts with thinking_budget", responses[12]["result"]["content"][0]["text"])

        # 10. prompt_cache accepted ("5m") and rejected ("24h")
        self.assertEqual(responses[13]["id"], 12)
        self.assertFalse(responses[13]["result"]["isError"])
        self.assertIn("cache 5m", responses[13]["result"]["content"][0]["text"])
        self.assertEqual(responses[14]["id"], 13)
        self.assertTrue(responses[14]["result"]["isError"])

        # 11. Open-loop arrival-rate race succeeds with tail latency & achieved RPS;
        # schedule-budget overflow (100 runs at 0.01 RPS > 600s) is rejected cleanly.
        self.assertEqual(responses[15]["id"], 14)
        self.assertFalse(responses[15]["result"]["isError"], responses[15])
        open_md = responses[15]["result"]["content"][0]["text"]
        self.assertIn("Request tail latency & throughput:", open_md)
        self.assertIn("total p95", open_md)
        self.assertIn("req/s", open_md)
        self.assertEqual(responses[16]["id"], 15)
        self.assertTrue(responses[16]["result"]["isError"], responses[16])
        self.assertIn("600s MCP budget", responses[16]["result"]["content"][0]["text"])

        # 12. LLM-as-judge over MCP: valid mock judge succeeds; arbitrary URL (SSRF)
        # and amplification (> 256 judged calls) are rejected cleanly.
        self.assertEqual(responses[17]["id"], 16)
        self.assertFalse(responses[17]["result"]["isError"], responses[17])
        judge_md = responses[17]["result"]["content"][0]["text"]
        self.assertIn("Judge:", judge_md)
        self.assertIn("100% pass", judge_md)
        self.assertEqual(responses[18]["id"], 17)
        self.assertTrue(responses[18]["result"]["isError"], responses[18])
        self.assertIn("unknown judge provider", responses[18]["result"]["content"][0]["text"])
        self.assertEqual(responses[19]["id"], 18)
        self.assertTrue(responses[19]["result"]["isError"], responses[19])
        self.assertIn("256 MCP cap", responses[19]["result"]["content"][0]["text"])

        # Secret hygiene: llmrace_doctor reports availability without echoing key values
        sentinel = "llmrace-sentinel-value"
        doctor_frames = "\n".join([
            json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                        "params": {"name": "llmrace_doctor", "arguments": {}}}),
        ]) + "\n"
        doc_proc = subprocess.run([str(BINARY), "--mcp"], input=doctor_frames, cwd=self.root,
                                  env={**self.env, "OPENAI_API_KEY": sentinel},
                                  text=True, encoding="utf-8", capture_output=True, timeout=15)
        self.assertEqual(doc_proc.returncode, 0, doc_proc.stderr)
        self.assertNotIn(sentinel, doc_proc.stdout)
        self.assertNotIn(sentinel, doc_proc.stderr)
        doc_resps = [json.loads(line) for line in doc_proc.stdout.splitlines() if line.strip()]
        self.assertEqual(len(doc_resps), 2)
        self.assertFalse(doc_resps[1]["result"]["isError"])
        providers = json.loads(doc_resps[1]["result"]["content"][0]["text"])
        openai_entry = next(entry for entry in providers if entry["id"] == "openai")
        self.assertTrue(openai_entry["available"])

    def test_mcp_json_format_and_slo_contract(self):
        schema = json.loads((ROOT / "docs" / "schema.json").read_text(encoding="utf-8"))
        validator = Draft202012Validator(schema)

        baseline_json = self.root / "mcp_baseline.json"
        self.cli("mock", "--no-tui", "-n", "1", "--warmup", "0", "--out", baseline_json)

        frames = [
            json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                        "params": {"protocolVersion": "2024-11-05", "capabilities": {},
                                   "clientInfo": {"name": "contracts", "version": "1.0"}}}),
            json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 1, "warmup": 0,
                            "format": "json",
                            "slo": {"max_ttfb_p95_ms": 5000, "max_error_rate": 0.05},
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                        "params": {"name": "llmrace_race", "arguments": {
                            "providers": ["mock"], "runs": 1, "warmup": 0,
                            "format": "json",
                            "slo": {"min_goodput_tps": 999999},
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 4, "method": "tools/call",
                        "params": {"name": "llmrace_gate", "arguments": {
                            "providers": ["mock"], "baseline": str(baseline_json),
                            "runs": 1, "warmup": 0, "max_regression": 5000,
                            "format": "json",
                            "slo": {"max_ttfb_p95_ms": 5000},
                        }}}),
            json.dumps({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
                        "params": {"name": "llmrace_gate", "arguments": {
                            "providers": ["mock"], "baseline": str(baseline_json),
                            "runs": 1, "warmup": 0, "max_regression": 5000,
                            "format": "json",
                            "slo": {"min_goodput_tps": 999999},
                        }}}),
        ]
        proc = subprocess.run([str(BINARY), "--mcp"], input="\n".join(frames) + "\n",
                              cwd=self.root, env=self.env, text=True, encoding="utf-8",
                              capture_output=True, timeout=15)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        resps = [json.loads(line) for line in proc.stdout.splitlines() if line.strip()]
        self.assertEqual(len(resps), 5, proc.stdout)

        # id=2: llmrace_race format=json pass
        r2 = resps[1]["result"]
        self.assertFalse(r2["isError"], r2)
        text2 = json.loads(r2["content"][0]["text"])
        self.assertEqual(text2, r2["structuredContent"])
        validator.validate(text2)
        self.assertEqual(text2["slo_breaches"], [])

        # id=3: llmrace_race format=json slo breach -> isError: true
        r3 = resps[2]["result"]
        self.assertTrue(r3["isError"], r3)
        text3 = json.loads(r3["content"][0]["text"])
        self.assertEqual(text3, r3["structuredContent"])
        validator.validate(text3)
        self.assertTrue(len(text3["slo_breaches"]) >= 1)
        self.assertEqual(text3["slo_breaches"][0]["metric"], "min_goodput_tps")

        # id=4: llmrace_gate format=json pass
        r4 = resps[3]["result"]
        self.assertFalse(r4["isError"], r4)
        text4 = json.loads(r4["content"][0]["text"])
        self.assertEqual(text4, r4["structuredContent"])
        self.assertTrue(text4["gate"]["ok"])
        self.assertEqual(text4["slo_breaches"], [])
        validator.validate(text4["report"])

        # id=5: llmrace_gate format=json slo breach -> isError: true
        r5 = resps[4]["result"]
        self.assertTrue(r5["isError"], r5)
        text5 = json.loads(r5["content"][0]["text"])
        self.assertEqual(text5, r5["structuredContent"])
        self.assertFalse(text5["gate"]["ok"])
        self.assertTrue(len(text5["slo_breaches"]) >= 1)
        validator.validate(text5["report"])

    def test_storage_sqlite_and_doctor_contract(self):
        version_info = json.loads(self.cli("--version-json").stdout)
        sqlite_enabled = version_info["sqlite_enabled"]
        self.assertIsInstance(sqlite_enabled, bool)
        expect_sqlite = os.environ.get("LLMRACE_EXPECT_SQLITE")
        if expect_sqlite is not None:
            self.assertIn(expect_sqlite, {"0", "1"})
            self.assertEqual(sqlite_enabled, expect_sqlite == "1")

        doctor_env = {"HTTP_PROXY": "http://127.0.0.1:1", "HTTPS_PROXY": "http://127.0.0.1:1"}
        sqlite_path = self.root / "data" / "llmrace" / "history.sqlite3"
        jsonl_path = self.root / "data" / "llmrace" / "history.jsonl"

        if sqlite_enabled:
            for _ in range(2):
                self.cli("mock", "--no-tui", "-n", "1", "--warmup", "0",
                         "--storage", "sqlite", "--record", "--out", "report.md")
            self.assertTrue(sqlite_path.exists())
            self.assertFalse(jsonl_path.exists())

            checks = json.loads(self.cli("--doctor", "--json", timeout=25, extra_env=doctor_env).stdout)
            history_check = next(check for check in checks if check["name"] == "history")
            self.assertEqual(history_check["status"], "pass")
            self.assertIn("2 record(s)", history_check["detail"])

            recommend = json.loads(self.cli("--recommend", "--storage", "sqlite", "--json").stdout)
            self.assertTrue(any(p["provider"] == "mock" for p in recommend["providers"]), recommend)
            self.cli("--trend", "--storage", "sqlite")
        else:
            failed = self.cli("mock", "--no-tui", "-n", "1", "--warmup", "0",
                              "--record", "--storage", "sqlite", "--out", "report.md", expected=1)
            self.assertIn("--features sqlite", failed.stderr)

            sqlite_path.parent.mkdir(parents=True, exist_ok=True)
            sqlite_path.write_bytes(b"placeholder")
            checks = json.loads(self.cli("--doctor", "--json", timeout=25, extra_env=doctor_env).stdout)
            history_check = next(check for check in checks if check["name"] == "history")
            self.assertEqual(history_check["status"], "warn")
            self.assertIn("--features sqlite", history_check["detail"])

    def test_wheel_installs_runs_and_verifies_integrity(self):
        spec = importlib.util.spec_from_file_location("make_wheel", ROOT / "python" / "make_wheel.py")
        wheel_module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(wheel_module)
        version = json.loads(self.cli("--version-json").stdout)["version"]
        arch = "aarch64" if platform.machine().lower() in {"arm64", "aarch64"} else "x86_64"
        # Release PyPI wheels package musl archives; verify the archive-naming/tag-mapping contract.
        target = ("x86_64-pc-windows-msvc" if os.name == "nt" else
                  f"{arch}-apple-darwin" if sys.platform == "darwin" else
                  f"{arch}-unknown-linux-musl" if sys.platform.startswith("linux") else
                  f"{arch}-unknown-linux-gnu")
        archive = self.root / f"llmrace-v{version}-{target}.{'zip' if os.name == 'nt' else 'tar.gz'}"
        member = f"llmrace-v{version}-{target}/bin/{BINARY.name}"
        if os.name == "nt":
            with zipfile.ZipFile(archive, "w") as zipped:
                zipped.write(BINARY, member)
        else:
            with tarfile.open(archive, "w:gz") as tar:
                tar.add(BINARY, arcname=member)
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        Path(str(archive) + ".sha256").write_text(f"{digest}  {archive.name}\n", encoding="ascii")
        wheel = wheel_module.build(version, str(archive), str(self.root / "dist"))
        with zipfile.ZipFile(wheel) as zipped:
            for license_name in ["LICENSE-MIT", "LICENSE-APACHE"]:
                self.assertEqual(zipped.read(f"llmrace-{version}.dist-info/licenses/{license_name}"),
                                 (ROOT / license_name).read_bytes())
            # The MCP Registry verifies PyPI ownership via this exact marker, and
            # PyPI metadata is immutable per version, so guard it before release.
            server_name = json.loads((ROOT / "server.json").read_text(encoding="utf-8"))["name"]
            self.assertIn(f"mcp-name: {server_name}",
                          zipped.read(f"llmrace-{version}.dist-info/METADATA").decode("utf-8"))
        for dockerfile in ("Dockerfile", "Dockerfile.scratch"):
            self.assertIn(f'LABEL io.modelcontextprotocol.server.name="{server_name}"',
                          (ROOT / "docker" / dockerfile).read_text(encoding="utf-8"))
        environment = self.root / "installed"
        venv.EnvBuilder(with_pip=True).create(environment)
        scripts = environment / ("Scripts" if os.name == "nt" else "bin")
        python = scripts / ("python.exe" if os.name == "nt" else "python")
        installed = subprocess.run([str(python), "-m", "pip", "install", "--no-index", "--no-deps", wheel],
                                   env=self.env, capture_output=True, text=True, encoding="utf-8", timeout=60)
        self.assertEqual(installed.returncode, 0, installed.stderr)
        for command in [[str(python), "-m", "llmrace"], [str(scripts / BINARY.name)]]:
            result = subprocess.run([*command, "--version"], env=self.env, capture_output=True, text=True, encoding="utf-8", timeout=10)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.strip(), f"llmrace {version}")

        # Verify typed Python wrapper API and pytest gate helper inside the installed wheel.
        py_api_check = (
            "import llmrace\n"
            "presets = llmrace.presets()\n"
            "assert any(p['id'] == 'coding' for p in presets), presets\n"
            "res = llmrace.race(['mock', 'mock'], preset='coding', runs=2, warmup=0, winner=True)\n"
            "assert res.ok and res.winner is not None and len(res.lanes) == 2\n"
            "llmrace.assert_gate_passes(res)\n"
            "bad = llmrace.gate(['mock'], slo={'min_goodput_tps': 9999999}, runs=1, warmup=0)\n"
            "assert bad.gate_failed and len(bad.slo_breaches) == 1\n"
            "try:\n"
            "    llmrace.assert_gate_passes(bad)\n"
            "    raise SystemExit('expected AssertionError')\n"
            "except AssertionError as exc:\n"
            "    assert 'SLO breaches' in str(exc), str(exc)\n"
        )
        api_run = subprocess.run([str(python), "-c", py_api_check],
                                 env=self.env, capture_output=True, text=True, encoding="utf-8", timeout=30)
        self.assertEqual(api_run.returncode, 0, api_run.stderr)

        # Verify npm package assembly, SHA-256 verification, and manifests.
        npm_spec = importlib.util.spec_from_file_location("make_packages", ROOT / "npm" / "make_packages.py")
        npm_module = importlib.util.module_from_spec(npm_spec)
        npm_spec.loader.exec_module(npm_module)
        npm_out = self.root / "npm-dist"
        built_npm = npm_module.build_all(version, str(self.root), str(npm_out))
        self.assertGreaterEqual(len(built_npm), 2)
        root_pkg = json.loads((npm_out / "llmrace" / "package.json").read_text(encoding="utf-8"))
        self.assertEqual(root_pkg["name"], "@dfbustosus/llmrace")
        self.assertEqual(root_pkg["version"], version)
        self.assertTrue(root_pkg["optionalDependencies"])
        for dep_name in root_pkg["optionalDependencies"]:
            self.assertTrue(dep_name.startswith("@dfbustosus/llmrace-"), dep_name)

        with archive.open("ab") as fh:
            fh.write(b"corruption")
        with self.assertRaises(SystemExit):
            wheel_module.build(version, str(archive), str(self.root / "bad-dist"))
        with self.assertRaises(SystemExit):
            npm_module.build_all(version, str(self.root), str(self.root / "bad-npm"))

        musl_dir = self.root / "musl-archives"
        musl_dir.mkdir()
        for musl_arch in ("x86_64", "aarch64"):
            musl_target = f"{musl_arch}-unknown-linux-musl"
            musl_archive = musl_dir / f"llmrace-v{version}-{musl_target}.tar.gz"
            with tarfile.open(musl_archive, "w:gz") as tar:
                tar.add(BINARY, arcname=f"llmrace-v{version}-{musl_target}/bin/llmrace")
            musl_digest = hashlib.sha256(musl_archive.read_bytes()).hexdigest()
            Path(str(musl_archive) + ".sha256").write_text(f"{musl_digest}  {musl_archive.name}\n", encoding="ascii")
            musl_wheel = wheel_module.build(version, str(musl_archive), str(self.root / "musl-dist"))
            with zipfile.ZipFile(musl_wheel) as zipped:
                wheel_meta = zipped.read(f"llmrace-{version}.dist-info/WHEEL").decode("utf-8")
                self.assertIn(f"Tag: py3-none-manylinux_2_17_{musl_arch}.manylinux2014_{musl_arch}", wheel_meta)
                self.assertTrue(zipped.read(f"llmrace-{version}.dist-info/RECORD").strip())
                for license_name in ("LICENSE-MIT", "LICENSE-APACHE"):
                    self.assertEqual(zipped.read(f"llmrace-{version}.dist-info/licenses/{license_name}"),
                                     (ROOT / license_name).read_bytes())
                bin_info = zipped.getinfo("llmrace/bin/llmrace")
                self.assertEqual((bin_info.external_attr >> 16) & 0o777, 0o755)


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stderr.reconfigure(encoding="utf-8")
    unittest.main(verbosity=2)
