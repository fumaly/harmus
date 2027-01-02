# @fumaly/harmus-plugin-sdk

The SDK for writing Harmus plugins in TypeScript. A plugin module's
default export (or `plugin` export) is a `HarmusPlugin` object with tools
the model calls, commands you run, and hooks that observe events.

## Quick start

```sh
harmus plugins create my-plugin     # scaffold .harmus/plugins/my-plugin
bun add @fumaly/harmus-plugin-sdk     # outside the Harmus repository
```

```ts
import { definePlugin, defineTool, textOutput } from "@fumaly/harmus-plugin-sdk";

const summarize = defineTool({
	name: "summarize_file",
	inputSchema: { type: "object", properties: { path: { type: "string" } }, required: ["path"] },
	async execute(input, ctx) {
		const text = await Bun.file(`${ctx.cwd}/${input.path}`).text();
		const headings = text.split("\n").filter((l) => l.startsWith("#"));
		return textOutput(headings.join("\n") || "(no headings)");
	},
});

export default definePlugin({ name: "my-plugin", tools: [summarize] });
```

In the Harmus repository the SDK is `packages/harmus-plugin-sdk`, linked
into local plugins automatically. See [docs/plugins.md](../../docs/plugins.md).

MIT, copyright 2026 Harmus.
