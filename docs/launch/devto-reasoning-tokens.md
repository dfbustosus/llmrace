# My LLM benchmark said 237,650 tokens per second

*Draft for dev.to. Suggested tags: ai, rust, benchmarking, opensource.*

I maintain [llmrace](https://github.com/dfbustosus/llmrace), an open source tool that sends the same request to several LLMs at once and compares them. I raced six cloud models through OpenRouter, and it told me gpt-oss-120b had answered one prompt at 237,650 tokens per second.

It hadn't. Here is what went wrong, because other benchmarks can make the same mistake.

## Thinking tokens in the wrong place

Tokens per second is usually output tokens divided by the time from the first visible token to the last one. That works when every token is visible.

Reasoning models think first. The provider counts those hidden tokens as output, but they are produced *before* the first visible word. The prompt was "What HTTP status code indicates Too Many Requests?" The model thought for a while, then sent `429` in one burst. My tool divided all of the tokens, hidden ones included, by almost no time.

When a provider reports how long its server worked, llmrace already used that instead. OpenRouter doesn't report it, so the bug stayed hidden until I raced through it.

The fix: if there is no server time, leave hidden tokens out of the speed figure. If a model streams its thinking without a count, estimate from the visible text instead. Hidden tokens still count toward cost.

| Model | Before | After |
|---|---|---|
| gpt-oss-120b | 2,532 tok/s | 536 tok/s |
| MiniMax M3.1 Flash | 1,453 tok/s | 515 tok/s |
| DeepSeek V4.1 Flash | 733 tok/s | 191 tok/s |
| Claude Haiku 5.5 | 530 tok/s | 530 tok/s |
| Grok 4.20 | 164 tok/s | 164 tok/s |

Same race, same data. Haiku and Grok reported no hidden tokens, so they didn't move.

## A correct answer marked wrong

gpt-oss also failed one prompt 7 times out of 7. The expected answer was `O(log n)`, and it answered `O(log n)`, but with a narrow no-break space (U+202F) between `log` and `n`. My exact text check rejected it. Typographic spaces now count as spaces.

## The race after both fixes

18 rounds each, short coding prompts, all through OpenRouter on 2026-12-31:

| Model | Mean time to full answer | Passed |
|---|---|---|
| MiniMax M3.1 Flash | 412 ms | 18/18 |
| DeepSeek V4.1 Flash | 532 ms | 18/18 |
| Claude Haiku 5.5 | 748 ms | 18/18 |
| Grok 4.20 | 750 ms | 18/18 |
| gpt-oss-120b | 939 ms | 18/18 |
| GPT-6 Luna | 1,689 ms | 18/18 |

Please don't read this as a general ranking. The answers were a few words long, it was one location on one day, and OpenRouter chooses the host. The 191 ms gap between gpt-oss and Haiku has p = 0.34, so it could easily be noise.

## Check your own benchmark

- Do hidden tokens count toward speed? Over what time?
- Do short answers get a tokens-per-second figure at all? Total time says more.
- When a model fails a check every time, have you read what it wrote?

To try llmrace without an API key:

```bash
uvx llmrace --demo
```

That runs a simulated race. The [measured results](https://dfbustosus.github.io/llmrace/leaderboard/) and [code](https://github.com/dfbustosus/llmrace) are open.
