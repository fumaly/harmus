# @fumaly/harmus-plugin-sdk

The Plugin Development SDK for [Harmus](https://github.com/fumaly/harmus).

Write Harmus plugins in TypeScript and run them on Bun. A plugin is a module
whose default export (or `plugin` export) is a `HarmusPlugin` object. It can
contribute tools the model calls, commands you run, and hooks that observe
events.

## Quick start

```sh
harmus plugins create my-plugin     # scaffolds .harmus/plugins/my-plugin
```

```ts
import { definePlugin, defineTool, textOutput } from "@fumaly/harmus-plugin-sdk";

const summarize = defineTool({
        name: "summarize_file",
        description: "Read a file and return its outline.",
        inputSchema: {
                type: "object",
                properties: { path: { type: "string", description: "File to summarize" } },
                required: ["path"],
        },
        async execute(input, ctx) {
                const text = await Bun.file(`${ctx.cwd}/${input.path}`).text();
                const headings = text.split("\n").filter((l) => l.startsWith("#"));
                return textOutput(headings.join("\n") || "(no headings)");
        },
});

export default definePlugin({
        name: "my-plugin",
        tools: [summarize],
});
```

The model can then call `summarize_file` in the next `harmus ask "..."`. Plugin
tools execute in Bun and their results flow back into the Rust agent loop.

## What a plugin can do

| Capability | Where it surfaces |
| --- | --- |
| `tools` | callable by the model mid-task |
| `commands` | `harmus plugins run <name> -- [args]` |
| `setup` | once, at load |
| `onSessionStart` | every session creation |
| `onEvent` | every streaming event of every turn |

## Install

```sh
bun add @fumaly/harmus-plugin-sdk
```

In the Harmus repository the SDK lives at `packages/harmus-plugin-sdk`, and
local plugins get an automatic `node_modules` link to it.

See `docs/plugins.md` in the Harmus repository.

MIT, copyright 2026 Harmus.
