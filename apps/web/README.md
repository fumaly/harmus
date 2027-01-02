# Harmus web app

The app at https://app.harmus.sh, also served by `harmus connect`. Built with
[Jango](https://jango.js.org) (no React, no Vite) and prerendered to static
files, so the same build runs on any static host and from loopback.

```sh
bun install
bun run dev        # http://localhost:3000, pairing screen included
bun run build      # dist/deploy/static, copied into the Harmus archive as share/web
bun run typecheck
```

`src/lib/client.ts` speaks the connect protocol: a WebSocket to the local
connect server, paired with the token from `#pair=…&ws=…`, then JSON-RPC
relayed to `harmus-core` (`session.list`, `session.load`, `session.resume`,
`session.create`, `session.send`, approvals). `src/lib/store.ts` holds the
reactive state and actions; `src/pages/index.tsx` is the session list,
transcript, composer, and approval banner.

Two jango-web 0.4.2 quirks are handled in code and commented where they are
worked around: `onMount()` does not fire after hydration (`src/app.tsx` starts
the app itself), and asset URLs are root-absolute (`scripts/static.mjs`
rewrites them after the build).
