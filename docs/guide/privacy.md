# Privacy

`llmrace` runs on your computer. It has no accounts, analytics or telemetry, and the project does not receive your prompts, answers, keys or results.

## What it sends, and where

| When | What | To |
| :--- | :--- | :--- |
| You run a race | Your prompts, system prompt, tool schemas and images, with the API key for that provider | The providers and endpoints you chose |
| You list a provider's models (`--models`) | The API key for that provider | That provider |
| You use `--judge` | The prompts, the answers and your rubric | The judge provider you chose |
| You use Vertex | A sign-in request made with your service account | Google |
| You run `--doctor` | A connection test without your key to each provider whose key is set, and a version check with the `llmrace` version number | Those providers, and crates.io |
| You set `--alert-webhook` or `--push-gateway` | Alert text or metrics, including provider and model names | The URL you gave |

Like any web request, these show your IP address to the service that receives them. Each provider handles your data under its own privacy policy, so check it before you send anything sensitive.

A race against `mock`, `--demo`, or a server on your own machine sends nothing over the internet.

## What it keeps on your computer

- **Reports** are written where you ask, by default `llmrace-report.md` in the current folder. They can contain prompts and answers.
- **History** is saved only with `--record`. It holds measurements and model names, not prompts or answers.
- **API keys** are read from environment variables. They are not written to reports or history.

Delete these files at any time. `llmrace --doctor` shows where the history file is.

## Sharing and the website

Nothing is uploaded when you create a report, card or share link. A Studio share link carries model names and measurements inside the link, without prompts or answers. Anyone who has the link can read it.

The website and the browser Studio are static pages on GitHub Pages and have no analytics. GitHub may log visits under its [privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

## Questions

Open an issue at [github.com/dfbustosus/llmrace](https://github.com/dfbustosus/llmrace/issues). Report security problems privately, as described in the [security policy](https://github.com/dfbustosus/llmrace/blob/main/SECURITY.md).
