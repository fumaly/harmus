# harmus-core

The Harmus agent engine: the agent loop, built-in tools, sessions, context
loading, ignore rules, model providers, and the update engine.

## Build

```sh
cargo build -p harmus-core   # from crates/ or the repository root
cargo test -p harmus-core    # no network needed
```

Only the Rust toolchain is required. The OpenTUI native library is needed
by `harmus-tui` alone.

## Run without a model

```sh
harmus-core ask "hello" --model mock/echo   # streams a reply
harmus-core ask "hello" --model mock/tools  # full tool round-trip
harmus-core doctor                          # self-test report
```

## Protocol

Run `harmus-core rpc` and speak JSON-RPC 2.0, one JSON object per line,
over stdio. The TypeScript CLI in `packages/harmus` drives it this way and
calls back into it for plugin tools. See
[docs/architecture.md](../../docs/architecture.md) for the method table.
