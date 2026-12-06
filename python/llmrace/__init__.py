"""llmrace — race LLM providers head-to-head from your terminal or Python tests.

The wheel ships the compiled static `llmrace` binary for your platform. Use it
from the shell (`llmrace ...`, `uvx llmrace ...`, `python -m llmrace ...`) or
directly from Python (`llmrace.race(...)`, `llmrace.gate(...)`,
`llmrace.assert_gate_passes(...)`).
"""

from ._bin import find_binary
from .api import (
    DoctorCheck,
    LaneResult,
    LlmRaceError,
    RaceResult,
    SloBreach,
    assert_gate_passes,
    doctor,
    gate,
    presets,
    providers,
    race,
)

__version__ = "0.0.0"  # replaced at wheel-build time

__all__ = [
    "DoctorCheck",
    "LaneResult",
    "LlmRaceError",
    "RaceResult",
    "SloBreach",
    "__version__",
    "assert_gate_passes",
    "doctor",
    "find_binary",
    "gate",
    "presets",
    "providers",
    "race",
]
