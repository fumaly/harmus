# harmus-tui

The Harmus interactive interface, built with
[OpenTUI](https://github.com/anomalyco/opentui) through the `opentui` Rust
crate (v0.9.18), which links OpenTUI's native renderer.

The layout is a split footer: the transcript lives in the OpenTUI `Scrollback`
and the prompt in the `SplitFooter`. Agent turns run on worker threads, with
`harmus-core` embedded as a library, and stream events into the transcript
through a throttled replay.

## Build

The `opentui` crate links OpenTUI's native library, which is downloaded per
platform. The repository does not vendor it.

```sh
# from the repo root: fetches into crates/opentui-native/lib and prints the dir
sh scripts/fetch-opentui-native.sh

# then build with the environment variable set
cd crates && OPENTUI_LIB_DIR=../opentui-native/lib cargo build -p harmus-tui
```

Linking is static by default, so the resulting binary is self-contained. The
native library includes FFmpeg under LGPL-2.1-or-later. Ship the license notices
from the archive alongside the binary.

## Run

```sh
harmus-tui                                    # interactive
harmus-tui --model ollama/llama3.3            # pick a provider live
harmus-tui "explain this repository"          # with an initial prompt
```

| Key or command | Action |
| --- | --- |
| `Esc`, `Ctrl+C` | cancel a running turn; quit when idle |
| `Ctrl+L` | repaint |
| `/model <id>` | switch model mid-session |
| `/context` | list loaded Markdown files |
| `/status` | session, model, and token totals |
| `/clear`, `/help`, `/quit` | the obvious |

Harmus is a Fumaly project.
