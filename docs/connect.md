# Web app and desktop app

The web app at [app.harmus.sh](https://app.harmus.sh) drives Harmus on your
machine: it lists your sessions, shows a transcript, sends tasks, and asks you
to approve commands, from a browser or from the desktop app. The sessions are
the same `.harmus/sessions/` the CLI and the TUI use.

## Connect

On the machine with your code:

```sh
harmus connect
```

This starts a local server, prints a pairing link, and opens it. The link
carries a random token in the URL fragment, which the browser never sends, so
the token stays out of request logs. The server runs until you press Ctrl+C.

| Flag | What it does |
| --- | --- |
| `--port <n>` | Listen on this port instead of a free one |
| `--lan` | Listen on all interfaces so a phone or another device can connect; plain HTTP, trusted networks only |
| `--local` | Open the copy served from this machine instead of app.harmus.sh |
| `--no-open` | Print the link without opening a browser |
| `--json` | Print one JSON object (`port`, `token`, `localUrl`, `appUrl`, `lanUrls`, `cwd`) and nothing else on stdout |
| `--cwd <dir>` | Project directory the agent works in (default: current) |

Two links are printed:

- **Open**: `https://app.harmus.sh/#pair=<token>&ws=ws://127.0.0.1:<port>/ws`.
  The hosted app, talking to your machine over loopback.
- **Local**: `http://127.0.0.1:<port>/#pair=<token>`. The same app served by
  `harmus connect` itself. Use it when a browser refuses the loopback
  WebSocket from an HTTPS page, or when you are offline.

In the TUI, `/connect` starts the same server for the session's directory and
shows the link; `/connect stop` stops it. The server also stops when the TUI
exits.

## What you can do

- Browse and search sessions; open one to read its transcript.
- Send a task to a new or saved session. The turn streams into the
  transcript: text, tool calls and their output, verification results.
- Approve or deny destructive commands when the agent asks.
- Rename, branch, and delete sessions.
- Pick the model per session with `harmus models --set`; the app uses the
  project's default.

## How it works

`harmus connect` spawns `harmus-core` the same way `harmus ask` does, and
relays its JSON-RPC over a WebSocket. A client pairs with the token, then
calls `session.list`, `session.load`, `session.resume`, `session.create`,
`session.send`, and the session commands, and receives `harmus/event`
notifications and approval requests. The protocol is defined in
`packages/harmus/src/connect/server.ts`; the web app speaks it in
`apps/web/src/lib/client.ts`, the desktop app in `apps/desktop/src/main.rs`.

The web app is built with Jango into `share/web/` in the Harmus archive, and
`harmus connect` serves it from there. If it is missing (a source build
without `cd apps/web && bun run build`), the local URL shows a page with the
hosted link instead. app.harmus.sh is the same `apps/web` directory deployed
on Vercel: `apps/web/vercel.json` builds it with `jango build --target
vercel`, which writes the Build Output API directory Vercel serves.

## Desktop app

[apps/desktop](../apps/desktop) is a native window built with Rune. It starts
`harmus connect` for the folder you open and shows the same sessions,
transcript, composer, and approval prompts as the web app. It needs Harmus
1.1.2 or newer installed; nothing else is bundled. Build and run it from its
README.

## Security

- The server binds to 127.0.0.1 unless you pass `--lan`. In LAN mode it also
  answers on this machine's own addresses, and nothing else: a request with any
  other `Host` header is refused.
- WebSocket upgrades are accepted only from app.harmus.sh, from the server's
  own origin, and (in LAN mode) from the same host. Every client still has to
  pair within 10 seconds.
- The token is 128 random bits. Anyone with the link can use that Harmus until
  the server stops; treat it like a password. Stop the server when you are
  done, and do not use `--lan` on a network you do not trust.
- Approvals still apply: a destructive command needs an Allow from a paired
  client, and is denied if nobody answers.

## Limits

- A turn that is running in the TUI is not streamed to the web app live; the
  app reads the transcript from disk when you open the session. Do not run a
  turn in the same session from two places at once.
- The desktop app does not bundle Harmus. Install Harmus first.
