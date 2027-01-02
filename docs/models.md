# Models

How Harmus resolves a model, where API keys come from, and how to point it
at a local or custom endpoint.

## Model ids

A model id is `provider/model`. A bare name resolves through the default
provider.

```
anthropic/claude-sonnet-4-5-20250929
openai/gpt-5.1
google/gemini-2.5-pro
ollama/llama3.3                            # local
```

## Resolution order

1. `--model` flag, on any command
2. `HARMUS_MODEL` environment variable
3. `"model"` in the project `.harmus/settings.json`
4. `"model"` in `~/.harmus/config.json`
5. auto-detect: the first API key present (`ANTHROPIC_API_KEY`,
   `OPENAI_API_KEY`, ...) picks a provider; with no key, a reachable local
   runtime is used (Ollama on 11434, LM Studio on 1234)

```sh
harmus models                        # list every reachable model
harmus models --set ollama/llama3.3  # write "model" to .harmus/settings.json
```

## API keys

Each provider reads its standard environment variable; an `HARMUS_`-prefixed
copy (`HARMUS_OPENAI_API_KEY`) works too.

| Provider | Key |
| --- | --- |
| anthropic | `ANTHROPIC_API_KEY` |
| openai | `OPENAI_API_KEY` |
| google | `GEMINI_API_KEY` (or `GOOGLE_API_KEY`) |
| openrouter | `OPENROUTER_API_KEY` |
| groq | `GROQ_API_KEY` |
| deepseek | `DEEPSEEK_API_KEY` |
| mistral | `MISTRAL_API_KEY` |
| xai | `XAI_API_KEY` |
| together | `TOGETHER_API_KEY` |
| fireworks | `FIREWORKS_API_KEY` |

Local runtimes need no key: Ollama at `http://localhost:11434/v1`
(`OLLAMA_HOST` moves it); LM Studio, llama.cpp, vLLM, and LiteLLM through
the `local` provider at `http://localhost:1234/v1` (`HARMUS_LOCAL_BASE_URL`).

## Custom providers

Declare any OpenAI-compatible endpoint in `.harmus/settings.json` or
`~/.harmus/config.json` (this also moves a built-in provider's base URL),
then use `--model my-host/some-model`:

```json
{
  "providers": {
    "my-host": {
      "baseUrl": "https://my-gateway.example.internal/v1",
      "apiKey": "...",
      "kind": "openai"
    },
    "ollama": { "baseUrl": "http://gpu-box.lan:11434/v1" }
  }
}
```

## Per-role routing

One model stays the default; a role without an entry falls back to it.

```json
{
  "model": "anthropic/claude-sonnet-4-5-20250929",
  "routing": {
    "planning": "openai/gpt-5.1",
    "implementation": "anthropic/claude-sonnet-4-5-20250929",
    "review": "google/gemini-2.5-pro",
    "summarization": "ollama/llama3.3"
  }
}
```

Environment equivalents: `HARMUS_PLANNING_MODEL`,
`HARMUS_IMPLEMENTATION_MODEL`, `HARMUS_REVIEW_MODEL`,
`HARMUS_SUMMARIZATION_MODEL`.

## Truncated responses

A stream that ends at the output token limit is marked truncated. The
agent says so, asks the model to continue, and gives up after two retries.
Raise `maxOutputTokens` in config or narrow the task.

## Offline testing

The `mock` provider never touches the network:

```sh
harmus-core ask "hi" --model mock/echo   # streams text back
harmus-core ask "hi" --model mock/tools  # runs a real bash tool round-trip
harmus doctor                            # self-test through the mock
```
