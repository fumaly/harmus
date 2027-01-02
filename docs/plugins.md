# Plugins

How to write, install, and manage Harmus plugins. A plugin is a TypeScript
module that adds tools the model calls, commands you run, and hooks that
observe events. The SDK is `@fumaly/harmus-plugin-sdk`
(`packages/harmus-plugin-sdk` in this repository).

## A plugin

```ts
import { definePlugin, defineTool, defineCommand, textOutput } from "@fumaly/harmus-plugin-sdk";

const wordCount = defineTool({
	name: "word_count",
	description: "Count words, lines, and characters in text.",
	inputSchema: {
		type: "object",
		properties: { text: { type: "string", description: "Text to analyze" } },
		required: ["text"],
	},
	async execute(input) {
		const text = String(input.text ?? "");
		return textOutput(JSON.stringify({
			words: text.trim().split(/\s+/).length,
			characters: text.length,
		}));
	},
});

export default definePlugin({
	name: "word-count",
	tools: [wordCount],
	commands: [
		defineCommand({
			name: "word-count",
			async run(argv, ctx) {
				ctx.stdout(`${argv.join(" ").trim().split(/\s+/).length} words`);
				return 0;
			},
		}),
	],
});
```

This is `examples/plugins/word-count` in the repository.

## Discovery

A plugin is a directory with a `package.json` (`main: index.ts`) or a plain
`index.ts` whose default export (or `plugin` export) is the plugin
object. Harmus looks in `.harmus/plugins/*`, `~/.harmus/plugins/*`, and
`node_modules` for packages with the `harmus-plugin` keyword.

## CLI

```sh
harmus plugins                          # list, with issues
harmus plugins create my-plugin         # scaffold .harmus/plugins/my-plugin
harmus plugins validate word-count      # validate without loading
harmus plugins disable word-count       # hide from discovery (enable: reverse)
harmus plugins config word-count '{"max": 10}'
harmus plugins run word-count -- "…"   # run a plugin command
```

Validation checks names, the semver version, `apiVersion`, permissions,
and collisions with built-in tools; invalid plugins are never loaded. State
lives in `.harmus/plugins.json`:

```json
{ "disabled": ["word-count"], "config": { "word-count": { "max": 10 } } }
```

`harmus plugins create` links the SDK into the plugin's `node_modules`.

## Permissions

Defaults are `filesystem: "workspace"`, `shell: false`, `network: false`.
The runtime enforces them:

- `ctx.resolvePath()` throws when the path leaves the workspace or the
  plugin declared `filesystem: "none"`.
- `ctx.exec()` throws unless `shell: true`. It runs without a shell,
  caps output at 1 MB, and kills the process after `timeoutMs`
  (default 30 s, at most 5 min).
- `ctx.fetch()` throws unless `network: true`, and accepts only `http://`
  and `https://` URLs.
- At load time the entry module is scanned. Importing
  `node:child_process`, calling `fetch`, or writing files without the
  matching permission is rejected.

This is a guard rail, not a sandbox. Plugins run in the host process, so
review one before installing it.

```ts
const run = await ctx.exec("git", ["status", "--short"], { timeoutMs: 10_000 });
if (run.code !== 0) return errorOutput(run.stderr);
const response = await ctx.fetch("https://example.com", { headers: { accept: "text/plain" } });
return textOutput(`${response.status}\n${await response.text()}`);
```

## Hooks and events

```ts
export interface HarmusPlugin {
	name: string; version?: string; apiVersion?: "1"; description?: string;
	permissions?: PluginPermissions;
	tools?: ToolDefinition[];
	commands?: CommandDefinition[];
	setup?(ctx: PluginContext): Promise<void> | void;
	onSessionStart?(ctx: PluginContext & { session: { id: string; model: string } }): Promise<void> | void;
	onEvent?(event: CoreEvent, ctx: PluginContext): Promise<void> | void;
}

type CoreEvent =
	| { type: "turn_start"; turn: number }
	| { type: "text_delta"; text: string }
	| { type: "tool_start"; name: string; input: Record<string, unknown> }
	| { type: "tool_end"; name: string; output: string; error: boolean; durationMs?: number }
	| { type: "turn_end"; turn: number }
	| { type: "usage"; usage: { input_tokens: number; output_tokens: number } }
	| { type: "plan"; plan: unknown }
	| { type: "compaction"; removed: number; kept: number; beforeTokens: number; afterTokens: number }
	| { type: "verification"; ok: boolean; skipped: boolean; summary: string }
	| { type: "subagent"; role: string; status: string; summary: string }
	| { type: "task"; id: string; title: string; agent: string; status: string; summary: string }
	| { type: "workflow"; name: string; status: string; summary: string }
	| { type: "notice"; text: string };
```

A failing hook is logged as a notice; it never stops the agent loop.

## Rules

- Tool names are global and must not collide with the built-ins: `read`,
  `write`, `edit`, `apply_patch`, `bash`, `glob`, `grep`, `ls`, `git`,
  `diagnostics`, `find_symbol`, `project`, `test`, `verify`,
  `update_plan`, `skill`, `memory`. Collisions are rejected at load.
- `execute` must finish within 60 s; the agent loop waits on it.
- Return compact, model-facing text. A thrown error becomes an error
  result the model can recover from.
