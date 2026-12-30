# harmus-core

The Harmus agent engine. It contains the coding-agent behaviour: the agent
loop, tools, sessions, context loading, ignore rules, and model providers.

## What it contains

| Area | Module |
| --- | --- |
| Agent loop | `src/agent.rs` |
| Read, bash, edit, and write tools | `src/tools/{read,bash,edit,write}.rs` |
| Find, grep, and ls tools | `src/tools/{glob,grep,ls}.rs` |
| Context loading: `harmus.md` first, then `AGENTS.md`, `CLAUDE.md`, and the other well-known Markdown files, with the same root-to-cwd walk and deduplication | `src/context.rs` |
| Ignore semantics, using the Rust `ignore` crate with `.harmusignore` as a custom ignore file | `src/ignore.rs` |
| JSONL sessions under `.harmus/sessions/` | `src/session.rs` |
| Providers: Anthropic native, OpenAI-compatible (including Ollama `/v1`, LM Studio, and custom endpoints), Google Gemini native, and an offline mock | `src/providers/` |
| System prompt assembly | `src/system.rs` |
| JSON-RPC 2.0 over stdio with bidirectional tool calls | `src/rpc.rs` |

The crate shares no code with any other agent vendor.

## Layout

```
src/
├── main.rs            CLI: ask / models / tools / context / sessions / doctor / rpc
├── agent.rs           the agent loop (stream, tool calls, results, repeat)
├── rpc.rs             JSON-RPC 2.0 server on stdio (the TS host drives this)
├── config.rs          settings merge, provider registry, model resolution
├── context.rs         harmus.md and other Markdown loading
├── ignore.rs          .harmusignore (gitignore semantics, ripgrep engine)
├── session.rs         JSONL sessions under .harmus/sessions/
├── system.rs          system prompt assembly
├── types.rs           chat and tool types
├── util.rs            ids, timestamps, environment helpers
├── providers/         anthropic / openai_compat / google / mock
└── tools/             read, write, edit, bash, glob, grep, ls
```

## Build

```sh
cargo build -p harmus-core        # from crates/ or the repo root
cargo test -p harmus-core         # unit tests, no network needed
```

No build prerequisites beyond the Rust toolchain. The OpenTUI native library
is only needed for `harmus-tui`.

## Try it without a model

```sh
harmus-core ask "hello" --model mock/echo          # streams a reply
harmus-core ask "hello" --model mock/tools         # full tool round-trip
harmus-core doctor                                 # self-test report
```

## Protocol

Run `harmus-core rpc` and speak JSON-RPC 2.0, one JSON object per line. See
`docs/architecture.md` in the repository root for the method table and the
external-tool callback.
