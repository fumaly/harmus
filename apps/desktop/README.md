# Harmus desktop

The desktop app, built with [Rune](https://github.com/anomalyco/rune). It
starts `harmus connect` for the folder you open, pairs with it over a
loopback WebSocket, and shows the sessions, transcript, composer, and approval
prompts as a native window. It needs Harmus 1.1.2 or newer installed; nothing
else is bundled.

## Build

Rune is pre-release: the dependency pins a revision of its `dev` branch in
`Cargo.toml`. Bump it to a newer `rev` when you want, and keep every Rune
dependency on the same revision.

```sh
rustup show stable          # needs Rust 1.99.1 (rust-toolchain.toml pins it)
cargo run                   # debug build, opens the window
cargo build --release
```

Format and lint the crate with the same gates as CI (`rustfmt.toml` keeps the
crate's tab indentation):

```sh
cargo fmt -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Linux also needs `libxkbcommon0` and `libwayland-client0`; the folder picker
uses the XDG desktop portal.

## Headless

Debug builds accept the headless flags, which render with the real layout
engine and no display:

```sh
cargo run -- --snap out.png --settle       # one PNG of the current scene
cargo run -- --tree tree.json --settle      # the element tree
```

CI renders one frame this way on Linux, so a change that breaks the view fails
there without a GPU.

## Layout

- `src/main.rs`: state, the connect-server lifecycle, the socket thread, the
  transcript model, and the view. The protocol is the one defined in
  `packages/harmus/src/connect/server.ts`.
- `Open folder…` restarts the connect server for another directory. The
  sessions are the same `.harmus/sessions/` the CLI and TUI use.
