# MCP Server & Rust Library API

## MCP Server (`llmrace --mcp`)

Any MCP-capable agent (Claude Code, Cursor, Windsurf, VS Code, or your own framework) can race providers, run baseline/SLO gates, and inspect configured providers as native tool calls:

```json
{
  "mcpServers": {
    "llmrace": {
      "command": "llmrace",
      "args": ["--mcp"]
    }
  }
}
```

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

## Embeddable Rust Library API (`llmrace::race`)

Run the exact same engine inside `cargo test` or your own Rust service — no subprocesses, no global state:

```toml
# Disable default `cli` feature to skip clap/clap_complete/clap_mangen:
llmrace = { version = "1.51", default-features = false }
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
