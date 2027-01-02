/**
 * `harmus connect` — pair this machine's Harmus with the web app.
 *
 * Starts the connect server (see connect/server.ts), prints the pairing
 * link, and opens the browser. The server runs until Ctrl+C, SIGTERM, or
 * — when stdin is a pipe — until stdin closes, which is how the TUI and
 * the desktop app stop it.
 */

import { spawn } from "node:child_process";
import { fstatSync } from "node:fs";
import { resolve } from "node:path";
import { bold, dim, accent } from "../ansi.ts";
import { PRODUCT, VERSION } from "../binaries.ts";
import { startConnectServer } from "../connect/server.ts";

const USAGE = `harmus connect [--port <n>] [--lan] [--local] [--no-open] [--json] [--cwd <dir>]
  serves the Harmus web app on this machine and prints a pairing link for
  https://app.harmus.sh
  --port <n>    listen on this port (default: a free port)
  --lan         listen on all interfaces so another device can connect;
                plaintext HTTP, trusted networks only
  --local       open the copy served from this machine instead of the hosted app
  --no-open     print the link without opening a browser
  --json        print one JSON object (port, token, localUrl, appUrl) and nothing
                else on stdout
  --cwd <dir>   project directory the agent works in (default: current)`;

export function openBrowser(url: string): void {
	const [program, argv]: [string, string[]] =
		process.platform === "darwin" ? ["open", [url]]
		: process.platform === "win32" ? ["cmd", ["/c", "start", "", url]]
		: ["xdg-open", [url]];
	const child = spawn(program, argv, { stdio: "ignore", detached: true });
	child.on("error", () => undefined);
	child.unref();
}

/**
 * Resolve when the pipe a parent holds on stdin closes (the TUI and the
 * desktop app stop the server that way). With a terminal, `/dev/null`, or no
 * stdin at all, the server runs until a signal: a background launch must not
 * exit just because it has no input.
 */
export function stdinClosed(): Promise<void> {
	return new Promise((resolvePromise) => {
		let pipe = false;
		try {
			pipe = fstatSync(0).isFIFO();
		} catch {
			/* no stdin: run until a signal */
		}
		if (process.stdin.isTTY || !pipe) return;
		process.stdin.once("end", resolvePromise);
		process.stdin.once("error", resolvePromise);
		process.stdin.resume();
	});
}

export async function cmdConnect(args: string[]): Promise<number> {
	if (args.includes("--help") || args.includes("-h")) {
		console.log(USAGE);
		return 0;
	}
	let port = 0;
	let lan = false;
	let local = false;
	let open = true;
	let json = false;
	let cwd = process.cwd();
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (a === "--port" || a === "-p") port = Number(args[++i]) || 0;
		else if (a === "--lan") lan = true;
		else if (a === "--local") local = true;
		else if (a === "--no-open") open = false;
		else if (a === "--json") json = true;
		else if (a === "--cwd") cwd = resolve(args[++i]);
		else if (a === "--quiet" || a === "-q") open = false;
		else {
			console.error(`harmus connect: unknown argument ${a}\n\n${USAGE}`);
			return 2;
		}
	}

	const handle = await startConnectServer({ cwd, port, lan });
	if (json) {
		console.log(
			JSON.stringify({
				port: handle.port,
				token: handle.token,
				localUrl: handle.localUrl,
				appUrl: handle.appUrl,
				lanUrls: handle.lanUrls,
				cwd: handle.cwd,
			}),
		);
	} else {
		const err = console.error;
		err(`\n${bold(`${PRODUCT} v${VERSION}`)} ${dim("·")} ${accent("paired with app.harmus.sh")}\n`);
		err(`  ${bold("Open")}    ${handle.appUrl}`);
		err(`  ${bold("Local")}   ${handle.localUrl}   ${dim("if the hosted app cannot reach this machine")}`);
		for (const url of handle.lanUrls) err(`  ${bold("LAN")}     ${url}`);
		err(`  ${bold("Folder")} ${handle.cwd}${handle.plugins.length ? dim(` · plugins: ${handle.plugins.join(", ")}`) : ""}`);
		if (lan) err(`  ${dim("LAN mode is plain HTTP: use it only on a network you trust.")}`);
		err(`  ${dim("Anyone with the link can use this Harmus until it stops. Ctrl+C to stop.")}\n`);
	}
	if (open) openBrowser(local ? handle.localUrl : handle.appUrl);

	let stopping = false;
	const stop = async (signal?: NodeJS.Signals) => {
		if (stopping) return;
		stopping = true;
		await handle.stop();
		if (signal) process.exit(128 + (signal === "SIGINT" ? 2 : 15));
	};
	process.once("SIGINT", (s) => void stop(s));
	process.once("SIGTERM", (s) => void stop(s));
	await stdinClosed();
	await stop();
	return 0;
}
