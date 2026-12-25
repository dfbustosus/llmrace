# MCP Server, Python SDK & Rust Library API

## MCP Server (`llmrace --mcp`)

Any MCP-capable agent (Claude Code, Cursor, Windsurf, VS Code, or your own framework) can race providers, run baseline/SLO gates, and inspect configured providers as native tool calls. Official MCP Registry package: `io.github.dfbustosus/llmrace` ([`server.json`](https://github.com/dfbustosus/llmrace/blob/main/server.json)).

### Quick Editor Setup

[![Install in Cursor](https://img.shields.io/badge/Cursor-Install_MCP-111827?style=flat-square&logo=cursor&logoColor=white)](https://cursor.com/install-mcp?name=llmrace&config=eyJjb21tYW5kIjoidXZ4IiwiYXJncyI6WyJsbG1yYWNlIiwiLS1tY3AiXX0%3D)
[![Install in VS Code](https://img.shields.io/badge/VS_Code-Install_MCP-0098FF?style=flat-square&logo=visualstudiocode&logoColor=white)](https://vscode.dev/redirect/mcp/install?name=llmrace&config=%7B%22type%22%3A%22stdio%22%2C%22command%22%3A%22uvx%22%2C%22args%22%3A%5B%22llmrace%22%2C%22--mcp%22%5D%7D)
[![Install in VS Code Insiders](https://img.shields.io/badge/VS_Code_Insiders-Install_MCP-24bfa5?style=flat-square&logo=visualstudiocode&logoColor=white)](https://insiders.vscode.dev/redirect/mcp/install?name=llmrace&config=%7B%22type%22%3A%22stdio%22%2C%22command%22%3A%22uvx%22%2C%22args%22%3A%5B%22llmrace%22%2C%22--mcp%22%5D%7D)

**Claude Code (zero-install via `uvx`, or installed binary):**

```bash
claude mcp add llmrace -- uvx llmrace --mcp
# or, if installed via brew / cargo / pip:
claude mcp add llmrace -- llmrace --mcp
```

**Cursor / Windsurf / Claude Desktop (`mcpServers`):**

```json
{
  "mcpServers": {
    "llmrace": {
      "command": "uvx",
      "args": ["llmrace", "--mcp"]
    }
  }
}
```

**VS Code (`.vscode/mcp.json`):**

```json
{
  "servers": {
    "llmrace": {
      "type": "stdio",
      "command": "uvx",
      "args": ["llmrace", "--mcp"]
    }
  }
}
```

**Example prompt inside your editor:**

> *"Use `llmrace_race` to compare `ollama=llama3.2:3b` and `ollama=qwen2.5:3b` on the `coding` preset (`runs: 5`, `slo: "min_task_pass_rate=0.9"`), then summarize TTFT, goodput, pass rate, and the Welch t-test verdict."*

### Exposed Tools

| Tool | Purpose |
|------|---------|
| `llmrace_race` | Race providers (`providers`, prompt/`workload`/`preset`, `runs`, `winner`, optional `slo`, `judge`/`rubric`, `reasoning_effort`, `prompt_cache`, `rps`/`arrival`, `format: "markdown" \| "json"` returning standalone JSON + `structuredContent`) |
| `llmrace_gate` | Run a race against a committed baseline path and/or declarative `slo` (`preset`/`workload`, `require_significance`, `fail_on_inconclusive`, `format: "markdown" \| "json"`; sets `isError: true` when the gate or SLO fails) |
| `llmrace_doctor` | Report which providers are configured and reachable — never exposes secret values |
| `llmrace_list` | Inspect the built-in provider registry |

- **Cancel-safe:** In-flight races honor JSON-RPC `notifications/cancelled` via a dedicated stdin reader task and abort promptly without losing queued frames.
- **Offline testing:** Pass `"providers": ["mock", "mock"]` to run end-to-end agent tool calls with zero API keys.

---

## Python SDK & `pytest` Helper (`pip install llmrace`)

Every PyPI wheel includes a zero-dependency typed Python wrapper (`py.typed`) calling the bundled static binary cleanly in a temporary directory:

```python
import llmrace

def test_llm_slo_gate():
    result = llmrace.gate(
        ["openai", "groq"],
        preset="coding",
        runs=5,
        slo={"max_ttfb_p95_ms": 1500, "max_error_rate": 0.01},
    )
    llmrace.assert_gate_passes(result)
```

Available exports: `race()`, `gate()`, `assert_gate_passes()`, `doctor()`, `presets()`, `providers()`, `RaceResult`, `LaneResult`, `SloBreach`, `DoctorCheck`, and `LlmRaceError`.

---

## Embeddable Rust Library API (`llmrace::race`)

Run the exact same engine inside `cargo test` or your own Rust service — no subprocesses, no global state:

```toml
# Disable default `cli` feature to skip clap/clap_complete/clap_mangen:
llmrace = { version = "1.54", default-features = false }
```

```rust
use llmrace::provider::ProviderSpec;
use llmrace::race::{GatePolicy, Race};

#[tokio::test]
async fn the_gate_stays_green() {
    let outcome = Race::new([ProviderSpec::mock(), ProviderSpec::mock()])
        .runs(4)
        .warmup(0)
        .reproducible()
        .run()
        .await
        .unwrap();

    let baseline = llmrace::regression::BaselineReport::from_json_str(&outcome.json()).unwrap();
    let gate = outcome.gate(&baseline, GatePolicy::ci_default());
    assert!(!gate.gate_failed(true));
}
```

### Progress Streaming & Cooperative Cancellation

```rust
let mut handle = Race::new([ProviderSpec::mock()]).runs(10).spawn()?;
let progress = handle.progress().unwrap();
std::thread::spawn(move || {
    while let Ok(update) = progress.recv() {
        println!("{}: {} tok", update.provider, update.tokens);
    }
});
// handle.stop(); // stop cleanly after the in-flight round
let outcome = handle.finish().await?;
```

- Pass `.client(reqwest_client)` on `Race` for shared connection pools, corporate proxies, or custom TLS roots.
- Pass a scoped `llmrace::cost::PriceBook` so parallel tests never share process-global pricing overrides.
- See [`examples/cargo_test_gate.rs`](https://github.com/dfbustosus/llmrace/blob/main/examples/cargo_test_gate.rs) for a complete runnable test.
