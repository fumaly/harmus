# harmus-tui

The Harmus interactive interface, built on
[OpenTUI](https://github.com/anomalyco/opentui) through the `opentui` Rust
crate and its native renderer. It embeds `harmus-core` as a library; agent
turns run on worker threads and stream into the transcript.

## Build

```sh
sh scripts/fetch-opentui-native.sh     # from the repository root
cd crates && OPENTUI_LIB_DIR=../opentui-native/lib cargo build -p harmus-tui
```

## Run

```sh
harmus-tui                            # interactive
harmus-tui --model ollama/llama3.3    # pick a provider
harmus-tui "explain this repository"   # with an initial prompt
```

| Key or command | Action |
| --- | --- |
| `Esc`, `Ctrl+C` | cancel a running turn; `Esc` quits when idle |
| `Ctrl+L` | repaint |
| `/model <id>` | switch model mid-session |
| `/context` | list loaded Markdown files |
| `/status` | session, model, and token totals |
| `/update` | check for a release; `/update yes` installs |
