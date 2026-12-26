"""Typed Python API and pytest helpers wrapping the bundled `llmrace` binary."""

from __future__ import annotations

from dataclasses import dataclass, field
import json
import os
import subprocess
import tempfile
from typing import Any, Mapping, Sequence

from ._bin import find_binary


@dataclass(frozen=True)
class LaneResult:
    """Aggregated performance, quality, and cost metrics for one raced lane."""

    provider: str
    model: str
    mean_total_ms: float
    p95_total_ms: float
    mean_ttfb_ms: float
    mean_tokens_per_sec: float
    goodput_tokens_per_sec: float
    cost_per_run_usd: float | None = None
    cost_per_pass_usd: float | None = None
    task_pass_rate: float | None = None
    error: str | None = None
    raw: dict[str, Any] = field(default_factory=dict, repr=False)

    @property
    def successful(self) -> bool:
        """Whether this lane completed at least one successful round."""
        return self.error is None and self.mean_tokens_per_sec >= 0.0

    @classmethod
    def from_json(cls, data: Mapping[str, Any]) -> LaneResult:
        """Construct a `LaneResult` from one `providers[]` entry in `race.json`."""
        return cls(
            provider=str(data.get("provider", "")),
            model=str(data.get("model", "")),
            mean_total_ms=float(data.get("mean_total_ms", 0.0)),
            p95_total_ms=float(data.get("p95_total_ms", 0.0)),
            mean_ttfb_ms=float(data.get("mean_ttfb_ms", 0.0)),
            mean_tokens_per_sec=float(data.get("mean_tokens_per_sec", 0.0)),
            goodput_tokens_per_sec=float(
                data.get("goodput_tokens_per_sec", data.get("mean_tokens_per_sec", 0.0))
            ),
            cost_per_run_usd=_opt_float(data.get("cost_per_run_usd")),
            cost_per_pass_usd=_opt_float(data.get("cost_per_pass_usd")),
            task_pass_rate=_opt_float(data.get("task_pass_rate")),
            error=data.get("error"),
            raw=dict(data),
        )


@dataclass(frozen=True)
class SloBreach:
    """One declarative SLO threshold failure from `race.json`."""

    name: str
    model: str
    metric: str
    observed: float | None
    threshold: float
    detail: str

    @classmethod
    def from_json(cls, data: Mapping[str, Any]) -> SloBreach:
        """Construct an `SloBreach` from one `slo_breaches[]` entry."""
        return cls(
            name=str(data.get("name", "")),
            model=str(data.get("model", "")),
            metric=str(data.get("metric", "")),
            observed=_opt_float(data.get("observed")),
            threshold=float(data.get("threshold", 0.0)),
            detail=str(data.get("detail", "")),
        )


@dataclass(frozen=True)
class DoctorCheck:
    """One diagnostic check entry returned by `llmrace --doctor --json`."""

    name: str
    status: str
    detail: str


@dataclass(frozen=True)
class RaceResult:
    """Structured outcome of an `llmrace` race or CI gate run."""

    lanes: list[LaneResult]
    exit_code: int
    markdown: str
    request_sha256: str | None = None
    experiment_sha256: str | None = None
    slo_breaches: list[SloBreach] = field(default_factory=list)
    regression: dict[str, Any] | None = None
    stderr: str = ""
    raw: dict[str, Any] = field(default_factory=dict, repr=False)

    @property
    def ok(self) -> bool:
        """Whether the race and any configured gates succeeded (`exit_code == 0`)."""
        return self.exit_code == 0

    @property
    def gate_failed(self) -> bool:
        """Whether a baseline regression, SLO, or outage gate failed."""
        return not self.ok

    @property
    def winner(self) -> LaneResult | None:
        """Highest-goodput successful lane, or `None` if all lanes failed."""
        healthy = [lane for lane in self.lanes if lane.successful]
        if not healthy:
            return None
        return max(healthy, key=lambda lane: lane.goodput_tokens_per_sec)


class LlmRaceError(RuntimeError):
    """Raised when `llmrace` exits non-zero and `check=True`."""

    def __init__(
        self,
        message: str,
        *,
        exit_code: int,
        stderr: str = "",
        result: RaceResult | None = None,
    ) -> None:
        super().__init__(message)
        self.exit_code = exit_code
        self.stderr = stderr
        self.result = result


def _opt_float(value: Any) -> float | None:
    return None if value is None else float(value)


def _format_slo_spec(slo: str | Mapping[str, float]) -> str:
    if isinstance(slo, str):
        return slo
    return ",".join(f"{k}={v}" for k, v in slo.items())


def _build_race_args(
    providers: Sequence[str],
    *,
    out_md: str,
    prompt: str | None = None,
    images: Sequence[str | os.PathLike[str]] | None = None,
    workload: str | os.PathLike[str] | None = None,
    preset: str | None = None,
    runs: int | None = None,
    warmup: int | None = None,
    warmup_mode: str | None = None,
    concurrency: int | None = None,
    rps: float | None = None,
    arrival: str | None = None,
    max_in_flight: int | None = None,
    max_tokens: int | None = None,
    reproducible: bool = False,
    winner: bool = False,
    weights: str | None = None,
    baseline: str | os.PathLike[str] | None = None,
    max_regression: float | None = None,
    require_significance: bool = False,
    fail_on_inconclusive: bool = False,
    slo: str | Mapping[str, float] | None = None,
    judge: str | None = None,
    rubric: str | None = None,
    reasoning_effort: str | None = None,
    thinking_budget: int | None = None,
    prompt_cache: str | None = None,
    extra_args: Sequence[str] | None = None,
) -> list[str]:
    if not providers:
        raise ValueError("providers must contain at least one provider spec")
    args = [*providers, "--no-tui", "--json", "--out", out_md]
    if prompt is not None:
        args.extend(["--prompt", prompt])
    if images is not None:
        if isinstance(images, (str, bytes, os.PathLike)):
            raise TypeError(
                "images must be a sequence of file paths or data: URIs, not a single string or path"
            )
        for img in images:
            if isinstance(img, bytes):
                raise TypeError("each image entry must be a str or os.PathLike, not bytes")
            args.extend(["--image", os.fspath(img)])
    if workload is not None:
        args.extend(["--workload", os.fspath(workload)])
    if preset is not None:
        args.extend(["--preset", preset])
    if runs is not None:
        args.extend(["--runs", str(runs)])
    if warmup is not None:
        args.extend(["--warmup", str(warmup)])
    if warmup_mode is not None:
        args.extend(["--warmup-mode", warmup_mode])
    if concurrency is not None:
        args.extend(["--concurrency", str(concurrency)])
    if rps is not None:
        args.extend(["--rps", str(rps)])
    if arrival is not None:
        args.extend(["--arrival", arrival])
    if max_in_flight is not None:
        args.extend(["--max-in-flight", str(max_in_flight)])
    if max_tokens is not None:
        args.extend(["--max-tokens", str(max_tokens)])
    if reproducible:
        args.append("--reproducible")
    if winner:
        args.append("--winner")
    if weights is not None:
        args.extend(["--weights", weights])
    if baseline is not None:
        args.extend(["--baseline", os.fspath(baseline)])
    if max_regression is not None:
        args.extend(["--max-regression", str(max_regression)])
    if require_significance:
        args.append("--require-significance")
    if fail_on_inconclusive:
        args.append("--fail-on-inconclusive")
    if slo is not None:
        args.extend(["--slo", _format_slo_spec(slo)])
    if judge is not None:
        args.extend(["--judge", judge])
    if rubric is not None:
        args.extend(["--rubric", rubric])
    if reasoning_effort is not None:
        args.extend(["--reasoning-effort", reasoning_effort])
    if thinking_budget is not None:
        args.extend(["--thinking-budget", str(thinking_budget)])
    if prompt_cache is not None:
        args.extend(["--prompt-cache", prompt_cache])
    if extra_args:
        args.extend(extra_args)
    return args


def race(
    providers: Sequence[str],
    *,
    prompt: str | None = None,
    images: Sequence[str | os.PathLike[str]] | None = None,
    workload: str | os.PathLike[str] | None = None,
    preset: str | None = None,
    runs: int | None = None,
    warmup: int | None = None,
    warmup_mode: str | None = None,
    concurrency: int | None = None,
    rps: float | None = None,
    arrival: str | None = None,
    max_in_flight: int | None = None,
    max_tokens: int | None = None,
    reproducible: bool = False,
    winner: bool = False,
    weights: str | None = None,
    baseline: str | os.PathLike[str] | None = None,
    max_regression: float | None = None,
    require_significance: bool = False,
    fail_on_inconclusive: bool = False,
    slo: str | Mapping[str, float] | None = None,
    judge: str | None = None,
    rubric: str | None = None,
    reasoning_effort: str | None = None,
    thinking_budget: int | None = None,
    prompt_cache: str | None = None,
    extra_args: Sequence[str] | None = None,
    env: Mapping[str, str] | None = None,
    timeout: float = 300.0,
    check: bool = True,
) -> RaceResult:
    """Run an `llmrace` benchmark and return a structured `RaceResult`.

    Executes the bundled native binary into an isolated temporary directory so
    no stray report files are written to the working directory.
    """
    binary = find_binary()
    proc_env = None if env is None else {**os.environ, **env}
    with tempfile.TemporaryDirectory(prefix="llmrace-py-") as tmpdir:
        out_md = os.path.join(tmpdir, "race.md")
        out_json = os.path.join(tmpdir, "race.json")
        args = _build_race_args(
            providers,
            out_md=out_md,
            prompt=prompt,
            images=images,
            workload=workload,
            preset=preset,
            runs=runs,
            warmup=warmup,
            warmup_mode=warmup_mode,
            concurrency=concurrency,
            rps=rps,
            arrival=arrival,
            max_in_flight=max_in_flight,
            max_tokens=max_tokens,
            reproducible=reproducible,
            winner=winner,
            weights=weights,
            baseline=baseline,
            max_regression=max_regression,
            require_significance=require_significance,
            fail_on_inconclusive=fail_on_inconclusive,
            slo=slo,
            judge=judge,
            rubric=rubric,
            reasoning_effort=reasoning_effort,
            thinking_budget=thinking_budget,
            prompt_cache=prompt_cache,
            extra_args=extra_args,
        )
        proc = subprocess.run(
            [binary, *args],
            env=proc_env,
            capture_output=True,
            text=True,
            encoding="utf-8",
            timeout=timeout,
            check=False,
        )

        markdown = ""
        if os.path.isfile(out_md):
            with open(out_md, encoding="utf-8") as fh:
                markdown = fh.read()

        raw: dict[str, Any] = {}
        if os.path.isfile(out_json):
            with open(out_json, encoding="utf-8") as fh:
                raw = json.load(fh)

        if not raw and proc.returncode != 0:
            raise LlmRaceError(
                proc.stderr.strip() or f"llmrace exited with status {proc.returncode}",
                exit_code=proc.returncode,
                stderr=proc.stderr,
            )

        lanes = [LaneResult.from_json(entry) for entry in raw.get("providers", [])]
        breaches = [SloBreach.from_json(entry) for entry in raw.get("slo_breaches", [])]
        result = RaceResult(
            lanes=lanes,
            exit_code=proc.returncode,
            markdown=markdown,
            request_sha256=raw.get("request_sha256"),
            experiment_sha256=raw.get("experiment_sha256"),
            slo_breaches=breaches,
            regression=raw.get("regression"),
            stderr=proc.stderr,
            raw=raw,
        )
        if check and not result.ok:
            raise LlmRaceError(
                _format_failure_summary(result),
                exit_code=proc.returncode,
                stderr=proc.stderr,
                result=result,
            )
        return result


def gate(
    providers: Sequence[str],
    *,
    baseline: str | os.PathLike[str] | None = None,
    slo: str | Mapping[str, float] | None = None,
    prompt: str | None = None,
    images: Sequence[str | os.PathLike[str]] | None = None,
    workload: str | os.PathLike[str] | None = None,
    preset: str | None = None,
    runs: int | None = None,
    warmup: int | None = None,
    max_regression: float = 15.0,
    require_significance: bool = False,
    fail_on_inconclusive: bool = False,
    reproducible: bool = True,
    extra_args: Sequence[str] | None = None,
    env: Mapping[str, str] | None = None,
    timeout: float = 300.0,
    check: bool = False,
) -> RaceResult:
    """Run an `llmrace` baseline and/or declarative SLO CI gate.

    Returns a `RaceResult` without raising by default (`check=False`) so pytest
    suites can inspect `.ok`, `.slo_breaches`, and `.regression`, or pass the
    result directly to `assert_gate_passes(result)`.
    """
    return race(
        providers,
        prompt=prompt,
        images=images,
        workload=workload,
        preset=preset,
        runs=runs,
        warmup=warmup,
        reproducible=reproducible,
        baseline=baseline,
        max_regression=max_regression if baseline is not None else None,
        require_significance=require_significance,
        fail_on_inconclusive=fail_on_inconclusive,
        slo=slo,
        extra_args=extra_args,
        env=env,
        timeout=timeout,
        check=check,
    )


def assert_gate_passes(result: RaceResult) -> None:
    """Assert inside pytest (or any test suite) that an `llmrace` gate passed."""
    if not result.ok:
        raise AssertionError(_format_failure_summary(result))


def doctor(*, env: Mapping[str, str] | None = None, timeout: float = 30.0) -> list[DoctorCheck]:
    """Run `llmrace --doctor --json` and return typed diagnostic checks."""
    data = _run_json_mode(["--doctor", "--json"], env=env, timeout=timeout)
    return [
        DoctorCheck(
            name=str(item.get("name", "")),
            status=str(item.get("status", "")),
            detail=str(item.get("detail", "")),
        )
        for item in data
    ]


def presets(*, timeout: float = 15.0) -> list[dict[str, Any]]:
    """Return metadata for all curated built-in benchmark presets."""
    return list(_run_json_mode(["--list-presets", "--json"], timeout=timeout))


def providers(*, timeout: float = 15.0) -> list[dict[str, Any]]:
    """Return the built-in provider registry from `llmrace --list --json`."""
    return list(_run_json_mode(["--list", "--json"], timeout=timeout))


def _run_json_mode(
    args: Sequence[str],
    *,
    env: Mapping[str, str] | None = None,
    timeout: float = 30.0,
) -> Any:
    binary = find_binary()
    proc_env = None if env is None else {**os.environ, **env}
    proc = subprocess.run(
        [binary, *args],
        env=proc_env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=timeout,
        check=False,
    )
    if proc.returncode != 0:
        raise LlmRaceError(
            proc.stderr.strip() or f"llmrace {' '.join(args)} exited with {proc.returncode}",
            exit_code=proc.returncode,
            stderr=proc.stderr,
        )
    return json.loads(proc.stdout)


def _format_failure_summary(result: RaceResult) -> str:
    parts: list[str] = [f"llmrace gate failed (exit_code={result.exit_code})"]
    if result.slo_breaches:
        breach_lines = [f"  - {b.name}/{b.model} [{b.metric}]: {b.detail}" for b in result.slo_breaches]
        parts.append("SLO breaches:\n" + "\n".join(breach_lines))
    if result.regression and not result.regression.get("ok", True):
        if result.regression.get("request_mismatch"):
            parts.append("Regression: request_sha256 mismatch against baseline")
        failures = result.regression.get("failures") or []
        if failures:
            fail_lines = [
                f"  - {f.get('provider')} [{f.get('metric')}] prompt={f.get('prompt_id')}"
                for f in failures
            ]
            parts.append("Regression failures:\n" + "\n".join(fail_lines))
    dead = [lane for lane in result.lanes if not lane.successful]
    if dead:
        dead_lines = [f"  - {lane.provider}/{lane.model}: {lane.error}" for lane in dead]
        parts.append("Failed lanes:\n" + "\n".join(dead_lines))
    if len(parts) == 1 and result.stderr.strip():
        parts.append(result.stderr.strip())
    return "\n".join(parts)
