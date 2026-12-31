# Benchmarking Local Models on Apple Silicon (MLX vs Ollama vs llama.cpp)

`llmrace --local` auto-discovers every local OpenAI-compatible engine listening on loopback (`Ollama` `:11434`, `MLX` `mlx_lm.server` `:8080`, `llama.cpp` `llama-server` `:8080`, `LM Studio` `:1234`, `vLLM` `:8000`, `SGLang` `:30000`) and automatically stamps your Apple Silicon chip + unified RAM onto shareable SVG/PNG cards (`--tag`).

This guide walks through a clean, reproducible shootout on macOS, why single-run benchmarks lie on Apple Silicon, and how to submit your Mac's numbers to the [Open LLM Leaderboard](https://dfbustosus.github.io/llmrace/leaderboard/) via a 2-minute fork & pull request.

---

## 1. Start Your Local Engines

Install `llmrace`:

```bash
brew install dfbustosus/tap/llmrace
```

### Option A: Compare multiple models on Ollama (`:11434`)

```bash
ollama pull llama3.2:3b
ollama pull qwen2.5:3b
```

### Option B: Compare MLX vs `llama.cpp` vs Ollama head-to-head

Because `mlx_lm.server` and `llama-server` both default to `:8080`, bind `llama-server` to `:8081` when racing all three simultaneously:

```bash
# Terminal 1 — Ollama (:11434)
ollama serve

# Terminal 2 — Apple MLX (:8080)
pip install mlx-lm
mlx_lm.server --model mlx-community/Qwen2.5-Coder-7B-Instruct-4bit --port 8080

# Terminal 3 — llama.cpp (:8081)
brew install llama.cpp
llama-server -hf Qwen/Qwen2.5-Coder-7B-Instruct-GGUF:Q4_K_M --port 8081
```

---

## 2. Run the Race (and Avoid the Cold-Start Trap)

```bash
# Zero-config discovery across listening loopback engines:
llmrace --local --preset coding -n 8 --warmup 1 --winner --card --html --json --out race.md

# Or compare specific models/ports explicitly with an accuracy SLO:
llmrace ollama=llama3.2:3b ollama=qwen2.5:3b \
  --preset coding -n 8 --warmup 1 \
  --slo min_task_pass_rate=0.9 \
  --winner --card --json --out race.md
```

### Why `--warmup` and `--repeat` matter on Unified Memory

1. **First-run cold start vs steady state:** Right after pulling or swapping weights on macOS, Unified Memory paging, Metal shader compilation, and KV-cache allocation can skew the first round—or even an entire first short run. Always keep `--warmup 1` (or `--warmup-mode probe` when you want to keep weights cold while pre-warming TCP/HTTP connections).
2. **Check run-to-run spread with `--repeat N`:** On an **Apple M5 Pro (48 GB Unified Memory, Ollama)**, an initial 5-round run right after pulling models reported `llama3.2:3b` at `64.5 tok/s` vs `qwen2.5:3b` at `34.9 tok/s` (~2× faster). Repeating the test 12 times (`--repeat`) showed `llama3.2:3b` was only ~10–17% faster in steady state—and failed over half of the deterministic `coding` checks!

### Real Measured Run (`Apple M5 Pro · 48GB Unified · Ollama`, `v1.57.0`)

Command:

```bash
llmrace ollama=llama3.2:3b ollama=qwen2.5:3b --preset coding -n 8 --warmup 1 --winner --json --out m5-pro.md
```

Measured summary (`8` rounds after `1` warmup across the 4-prompt `coding` check set):

| Podium | Lane | Goodput | Mean Latency (±CI95) | TTFT | p95 | Pass | Podium Score |
|---:|---|---:|---:|---:|---:|---:|---:|
| 🥇 | `ollama` (`qwen2.5:3b`) | 41.5 tok/s | 411 ± 242 ms | 221 ms | 868 ms | **8/8 (100%)** | **87.8** |
| 🥈 | `ollama` (`llama3.2:3b`) | **47.0 tok/s** | 346 ± 251 ms | **152 ms** | 856 ms | 4/8 (50.0%) | 77.8 |

- **How to read TTFT vs Goodput vs Podium:** `llama3.2:3b` starts streaming 69 ms earlier (`152 ms` vs `221 ms` TTFT) and decodes ~13% faster (`47.0` vs `41.5 tok/s`), though the mean-latency delta across the 4 heterogeneous coding prompts is not statistically significant (`Welch p = 0.66`). More importantly, `qwen2.5:3b` passes **8/8** checks while `llama3.2:3b` passes **4/8**, so the quality-honest composite Podium ranks `qwen2.5:3b` `#1` (`87.8` vs `77.8`)—and adding `--slo min_task_pass_rate=0.9` immediately flags `llama3.2:3b`'s SLO breach in both the live Studio TUI and `--card` SVG.

---

### Real engine-vs-engine run (`Apple M5 Pro · 48GB · Ollama vs llama.cpp`, `v1.59.0`)

Same `llama3.2:3b` weights, two engines, canonical `coding` preset, 5 rounds after 1 warmup:

```bash
llmrace ollama=llama3.2:3b llamacpp=llama3.2:3b --preset coding -n 5 --warmup 1 --winner --json --out race.md
```

| Podium | Lane | Goodput | Mean Latency | TTFT | p95 | Pass | Podium Score |
|---:|---|---:|---:|---:|---:|---:|---:|
| 🥇 | `llamacpp` (`llama3.2:3b`) | **27.2 tok/s** | 555 ms | **77 ms** | **1145 ms** | 3/5 | **91.3** |
| 🥈 | `ollama` (`llama3.2:3b`) | 25.2 tok/s | 725 ms | 187 ms | 1813 ms | **4/5** | 68.8 |

`llama.cpp` started streaming 110 ms earlier and posted a tighter p95, so the default podium ranks it first even though Ollama passed one more coding check (`4/5` vs `3/5`). The mean-latency gap is **not** significant (`Welch p = 0.70`) — more rounds would tell. That is the point of racing engines on the same weights instead of comparing hand-copied tok/s numbers.

## 3. Fork & Submit Your Mac's Benchmark to the Open Leaderboard (2 min)

Every Apple Silicon chip (`M1` through `M5`, Air / Pro / Max / Ultra) and quantization tier makes the [Open LLM Leaderboard](https://dfbustosus.github.io/llmrace/leaderboard/) more useful—and credits your GitHub `@handle` on the card:

1. **[Fork `dfbustosus/llmrace`](https://github.com/dfbustosus/llmrace/fork)** and clone your fork.
2. Run a canonical preset shootout (`-n 5` or more, `--json --out race.md`):
   ```bash
   llmrace --local --preset coding -n 8 --warmup 1 --winner --json --out race.md
   ```
3. Verify `request_sha256` + podium math and write a zero-PII submission file:
   ```bash
   python3 scripts/verify_leaderboard_submission.py \
     --json-file race.json \
     --hardware-tag "Apple M4 Max · 64GB Unified" \
     --category local \
     --contributor YOUR_GITHUB_HANDLE \
     --write-submission benchmarks/submissions/apple-m4-max-64gb.json \
     --sync-leaderboard
   ```
4. Commit `benchmarks/submissions/apple-m4-max-64gb.json` and `docs/site/data/leaderboard.json`, push to your fork, and open a Pull Request! CI automatically verifies the canonical preset digest, podium scores, and `#share=v1.` Studio snapshot.
