# Providers, Gateways & Pricing

Every non-opt-in provider with a matching environment variable races automatically when you run bare `llmrace` — no config file required.

## Built-in Providers

| Provider | Env var | Default model |
|----------|---------|---------------|
| `openai` | `OPENAI_API_KEY` | `gpt-4o-mini` |
| `openai-responses` | `OPENAI_API_KEY` | `gpt-4o-mini` on `/v1/responses` (opt-in) |
| `anthropic` | `ANTHROPIC_API_KEY` | `claude-3-5-haiku-latest` |
| `gemini` | `GEMINI_API_KEY` | `gemini-3.5-flash-lite` |
| `groq` | `GROQ_API_KEY` | `llama-3.3-70b-versatile` |
| `deepseek` | `DEEPSEEK_API_KEY` | `deepseek-chat` |
| `mistral` | `MISTRAL_API_KEY` | `mistral-small-latest` |
| `together` | `TOGETHER_API_KEY` | `Llama-3.3-70B-Instruct-Turbo` |
| `fireworks` | `FIREWORKS_API_KEY` | `llama-v3p3-70b-instruct` |
| `cerebras` | `CEREBRAS_API_KEY` | `llama-3.3-70b` |
| `sambanova` | `SAMBANOVA_API_KEY` | `Meta-Llama-3.3-70B-Instruct` |
| `deepinfra` | `DEEPINFRA_API_KEY` | `meta-llama/Meta-Llama-3.1-8B-Instruct` |
| `hyperbolic` | `HYPERBOLIC_API_KEY` | `meta-llama/Meta-Llama-3.1-70B-Instruct` |
| `xai` | `XAI_API_KEY` | `grok-3-mini` |
| `perplexity` | `PERPLEXITY_API_KEY` | `sonar` |
| `cohere` | `CO_API_KEY` | `command-a-03-2025` |
| `openrouter` | `OPENROUTER_API_KEY` | `openai/gpt-4o-mini` |
| `ollama` | — (local) | `llama3.2` |
| `ollama-native` | — (opt-in local, native `/api/chat` NDJSON) | `llama3.2` |
| `lmstudio` | — (opt-in local, port 1234) | loaded model |
| `llamacpp` | — (opt-in local, port 8080) | loaded model |
| `vllm` | — (opt-in local, port 8000) | `default` |
| `sglang` | — (opt-in local, port 30000) | `default` |
| `mlx` | — (opt-in local Apple Silicon `mlx_lm.server`, port 8080) | `default_model` |
| `bedrock` | `AWS_ACCESS_KEY_ID` + `AWS_SECRET_ACCESS_KEY` + `AWS_REGION` | `anthropic.claude-3-5-haiku-20241022-v1:0` — **experimental**¹ |
| `vertex` | `GOOGLE_APPLICATION_CREDENTIALS` + `GOOGLE_CLOUD_PROJECT` + `GOOGLE_CLOUD_REGION` | `gemini-3.5-flash-lite` — **experimental**¹ |

Opt-in local daemons (`ollama-native`, `lmstudio`, `llamacpp`, `vllm`, `sglang`, `mlx`) and `[providers.<name>]` gateways only race when named explicitly, so they never pollute auto-detected runs with error lanes.

Use `ollama-native` (or `--wire ollama` with `--endpoint`) for Ollama's native `/api/chat` NDJSON wire with `message.thinking`, `prompt_eval_count`/`eval_count`, and `total_duration` reporting.

> ¹ **Bedrock & Vertex status:** Bedrock speaks the Converse Stream API (SigV4 + binary event-stream) and Vertex speaks Gemini `streamGenerateContent` (RS256 service-account JWT OAuth2). Cryptographic signing and frame decoding are verified against published test vectors, but live cloud end-to-end verification is still tracked in [#126](https://github.com/dfbustosus/llmrace/issues/126) and [#127](https://github.com/dfbustosus/llmrace/issues/127).

---

## Custom Endpoints, Azure OpenAI & Enterprise Gateways

Race any OpenAI-compatible, Responses, Anthropic, Gemini, Cohere, or Ollama endpoint from the CLI:

```bash
# OpenAI-compatible server (vLLM, LiteLLM, SGLang, Together…)
llmrace --endpoint http://localhost:8000/v1/chat/completions \
        --provider-name vllm --api-key-env VLLM_API_KEY \
        openai groq

# OpenAI Responses API or native Ollama NDJSON
llmrace --endpoint http://localhost:8000/v1/responses \
        --provider-name vllm --wire responses --api-key-env VLLM_API_KEY
llmrace --endpoint http://localhost:11434/api/chat \
        --provider-name remote-ollama --wire ollama

# Azure OpenAI / Enterprise gateways with api-key auth and custom headers
llmrace --endpoint "https://YOUR-RESOURCE.openai.azure.com/openai/deployments/gpt-4o-mini/chat/completions?api-version=2024-10-21" \
        --provider-name azure --api-key-env AZURE_OPENAI_API_KEY \
        --auth-header api-key --header "X-Gateway-Route: canary"
```

Or declare multiple gateways in `llmrace.toml` and race them head-to-head (`llmrace azure gateway --winner`):

```toml
[providers.gateway]
endpoint = "https://gateway.internal.example/v1/chat/completions"
model = "gpt-4o-mini"
api_key_env = "GATEWAY_API_KEY"
wire = "chat"           # chat | openai | responses | anthropic | gemini | cohere | ollama
auth = "bearer"         # bearer | api-key

[providers.gateway.headers]
X-Gateway-Route = "canary"

# Prefer header_envs for secret values so credentials never live in llmrace.toml
[providers.gateway.header_envs]
X-Org-Token = "GATEWAY_ORG_TOKEN"
```

---

## Pricing & Rate Overrides

Cost columns use a built-in table (`pricing_as_of` stamped in `race.json`). OpenAI, Anthropic, and Gemini rows were read on 2026-11-20/21 from official pricing pages (including `gpt-5.4` family, `claude-sonnet-4-6`, `claude-haiku-4-5`, `gemini-2.5-flash`, `gemini-3.5-flash-lite`); OpenRouter rows were read on 2026-11-24.

- Input tokens use provider-reported usage (system prompt and tool schemas included), normalized to full input (uncached + cache reads + cache writes).
- Cache reads and cache writes apply the published discount when present in the built-in table; otherwise they bill at the uncached input rate and the report notes it.
- When a provider omits usage, prompt tokens are estimated and the Markdown table marks cost with `~`.

Override per model on the CLI (repeatable, USD per 1M tokens). A two-part override replaces the whole row without keeping built-in cache discounts; append `:cached`, `:write`, and `:write_1h` when needed:

```bash
llmrace openai --price openai/gpt-4o-mini=1.25:5
llmrace openai --price openai/gpt-4o-mini=0.15:0.60:0.075
```
