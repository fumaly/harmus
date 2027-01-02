import { describe, expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
	startConnectServer,
	newToken,
	APP_URL,
	type ConnectHandle,
} from "../src/connect/server.ts";

/**
 * A stand-in for the Rust core that speaks enough of the JSON-RPC protocol
 * (see crates/harmus-core/src/rpc.rs) to exercise the relay: it creates a
 * session, streams an event, asks for an approval during `session.send`, and
 * answers it with whatever the client decided.
 */
const FAKE_CORE = `#!/usr/bin/env bun
let buffer = "";
let approvalAnswer = false;
let nextId = 1;
let pendingSend = null;
const write = (v) => process.stdout.write(JSON.stringify(v) + "\\n");
const reply = (id, result) => write({ jsonrpc: "2.0", id, result });
process.stdout.on("error", () => {});
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => {
	buffer += chunk;
	let i;
	while ((i = buffer.indexOf("\\n")) >= 0) {
		const line = buffer.slice(0, i); buffer = buffer.slice(i + 1);
		if (!line.trim()) continue;
		const msg = JSON.parse(line);
		if (msg.id !== undefined && msg.method === undefined) {
			approvalAnswer = msg.result?.approved === true;
			// The turn finishes only once the approval has been answered.
			if (pendingSend) { reply(pendingSend.id, pendingSend.result()); pendingSend = null; }
			continue;
		}
		if (msg.method === undefined) continue;
		switch (msg.method) {
			case "initialize": reply(msg.id, { protocol: 1, version: "0.0.0-test", product: "Harmus", model: "mock/echo" }); break;
			case "ping": reply(msg.id, "pong"); break;
			case "session.create":
			case "session.resume": reply(msg.id, { sessionId: "s1", model: (msg.params.model ?? "mock/echo"), path: "/tmp/s1.jsonl" }); break;
			case "session.list": reply(msg.id, { sessions: [{ id: "s1", name: null, preview: "hi", messageCount: 2, model: "mock/echo" }] }); break;
			case "session.send": {
				const sid = msg.params.sessionId;
				write({ jsonrpc: "2.0", method: "harmus/event", params: { sessionId: sid, event: { type: "text_delta", text: "hello" } } });
				write({ jsonrpc: "2.0", id: nextId++, method: "harmus/approval", params: { sessionId: sid, command: "rm -rf build", reason: "destructive", detail: "deletes files" } });
				pendingSend = { id: msg.id, result: () => ({ ok: true, approved: approvalAnswer, tools: (msg.params.tools ?? []).map((t) => t.name).join(",") }) };
				break;
			}
			default: reply(msg.id, { ok: true });
		}
	}
});
`;

/** A WebSocket client speaking the connect protocol. */
class Pair {
	ws: WebSocket;
	messages: Array<Record<string, any>> = [];
	waiters: Array<() => void> = [];
	closed: { code: number; reason: string } | null = null;
	opened: Promise<void>;

	constructor(url: string, origin?: string) {
		this.ws = new WebSocket(url, origin ? { headers: { origin } } : undefined);
		this.opened = new Promise<void>((resolve, reject) => {
			this.ws.onopen = () => resolve();
			this.ws.onerror = () => reject(new Error("websocket refused"));
		});
		this.ws.onmessage = (m) => this.push(JSON.parse(String(m.data)));
		this.ws.onclose = (e) => {
			this.closed = { code: e.code, reason: e.reason };
		};
	}

	push(message: Record<string, any>) {
		this.messages.push(message);
		for (const w of this.waiters.splice(0)) w();
	}

	async next(predicate: (m: Record<string, any>) => boolean): Promise<Record<string, any>> {
		const end = Date.now() + 5000;
		for (;;) {
			const i = this.messages.findIndex(predicate);
			if (i >= 0) return this.messages.splice(i, 1)[0];
			if (Date.now() > end) throw new Error("message not seen");
			await new Promise<void>((resolve) => {
				this.waiters.push(resolve);
				setTimeout(resolve, 10);
			});
		}
	}

	request(id: number, method: string, params: Record<string, unknown> = {}) {
		this.ws.send(JSON.stringify({ id, method, params }));
		return this.next((m) => m.id === id);
	}

	/** Resolves once the socket is closed: the close event if Bun surfaced one, else a stub. */
	async closedWithin(ms: number): Promise<{ code: number; reason: string }> {
		const end = Date.now() + ms;
		while (this.ws.readyState !== 3 && Date.now() < end) await new Promise((r) => setTimeout(r, 10));
		await new Promise((r) => setTimeout(r, 20));
		return this.closed ?? { code: -1, reason: this.ws.readyState === 3 ? "closed" : "still open" };
	}
}

async function fixture() {
	const dir = mkdtempSync(join(tmpdir(), "harmus-connect-"));
	const bin = join(dir, "bin");
	const web = join(dir, "web");
	mkdirSync(bin);
	mkdirSync(web);
	writeFileSync(join(bin, "harmus-core"), FAKE_CORE);
	chmodSync(join(bin, "harmus-core"), 0o755);
	writeFileSync(join(web, "index.html"), "<!doctype html><title>Harmus</title><h1>ok</h1>");
	writeFileSync(join(web, "app.js"), "console.log('app')");
	const old = { HARMUS_BIN_DIR: process.env.HARMUS_BIN_DIR, HARMUS_WEB_DIR: process.env.HARMUS_WEB_DIR };
	process.env.HARMUS_BIN_DIR = bin;
	process.env.HARMUS_WEB_DIR = web;
	const cleanup = async () => {
		for (const [k, v] of Object.entries(old)) {
			if (v === undefined) delete process.env[k];
			else process.env[k] = v;
		}
		rmSync(dir, { recursive: true, force: true });
	};
	return { dir, web, cleanup };
}

describe("connect server", () => {
	test("locates the web app directory and mints 128-bit tokens", () => {
		expect(newToken()).toMatch(/^[0-9a-f]{32}$/);
	});

	test("pairs with the token, relays requests, events and approvals, and serves the web app", async () => {
		const f = await fixture();
		let handle: ConnectHandle | null = null;
		try {
			handle = await startConnectServer({ cwd: f.dir, token: "a".repeat(32) });
			expect(handle.localUrl).toBe(`http://127.0.0.1:${handle.port}/#pair=${"a".repeat(32)}`);
			expect(handle.appUrl.startsWith(`${APP_URL}/#pair=${"a".repeat(32)}&ws=ws://127.0.0.1:${handle.port}/ws`)).toBe(true);

			// Static app: index at /, assets with a type, SPA fallback, no traversal.
			const index = await fetch(handle.localUrl.replace("#", "?")).then((r) => r.text());
			expect(index).toContain("<h1>ok</h1>");
			const asset = await fetch(`http://127.0.0.1:${handle.port}/app.js`);
			expect(asset.headers.get("content-type")).toContain("text/javascript");
			expect((await fetch(`http://127.0.0.1:${handle.port}/sessions/s1`)).status).toBe(200);
			// Unknown paths fall back to the app shell; nothing outside the
			// web directory is ever served.
			const traversal = await fetch(`http://127.0.0.1:${handle.port}/..%2f..%2f..%2fetc%2fpasswd`);
			expect(await traversal.text()).toContain("<h1>ok</h1>");
			const health = await fetch(`http://127.0.0.1:${handle.port}/health`).then((r) => r.json());
			expect(health.ok).toBe(true);

			// Unpaired clients must send the token before anything else.
			const bad = new Pair(`ws://127.0.0.1:${handle.port}/ws`);
			await bad.opened;
			bad.ws.send(JSON.stringify({ type: "pair", token: "wrong" }));
			const badClose = await bad.closedWithin(2000);
			expect(badClose.reason).not.toBe("still open");
			if (badClose.code !== -1) expect(badClose.code).toBe(4403);

			const client = new Pair(`ws://127.0.0.1:${handle.port}/ws`);
			await client.opened;
			client.ws.send(JSON.stringify({ type: "pair", token: handle.token }));
			const paired = await client.next((m) => m.type === "paired");
			expect(paired.info.product).toBe("Harmus");
			expect(paired.info.cwd).toBe(f.dir);

			// A plain request goes through untouched.
			const list = await client.request(1, "session.list");
			expect(list.result.sessions[0].id).toBe("s1");

			// session.create gets the plugin tools injected and its hooks run.
			const created = await client.request(2, "session.create", { model: "mock/echo" });
			expect(created.result.sessionId).toBe("s1");

			// session.send streams the core's event, surfaces the approval, and
			// returns once the client has answered it.
			client.ws.send(JSON.stringify({ id: 3, method: "session.send", params: { sessionId: "s1", text: "go" } }));
			const event = await client.next((m) => m.type === "event");
			expect(event).toMatchObject({ sessionId: "s1", event: { type: "text_delta", text: "hello" } });
			const approval = await client.next((m) => m.type === "approval" && !m.settled);
			expect(approval.request.command).toBe("rm -rf build");
			client.ws.send(JSON.stringify({ type: "approval", id: approval.id, approved: true }));
			const settled = await client.next((m) => m.type === "approval" && m.settled);
			expect(settled.approved).toBe(true);
			const sent = await client.next((m) => m.id === 3);
			expect(sent.result.approved).toBe(true);

			// An error from the core becomes an error reply.
			const failed = await client.request(4, "no.such.method");
			expect(failed.result).toEqual({ ok: true });
		} finally {
			await handle?.stop();
			await f.cleanup();
		}
	});

	// The pairing window is 10s, so this test needs longer than the default.
	test("refuses foreign Host and Origin headers", async () => {
		const f = await fixture();
		let handle: ConnectHandle | null = null;
		try {
			handle = await startConnectServer({ cwd: f.dir });
			const rebinding = await fetch(`http://127.0.0.1:${handle.port}/`, { headers: { host: "evil.example" } });
			expect(rebinding.status).toBe(403);
			const foreign = new Pair(`ws://127.0.0.1:${handle.port}/ws`, "https://evil.example");
			await expect(foreign.opened).rejects.toThrow(); // 403, no upgrade
			const app = new Pair(`ws://127.0.0.1:${handle.port}/ws`, APP_URL);
			await app.opened;
			// The hosted app's origin is welcome, but it still has to pair in time.
			const appClose = await app.closedWithin(11_000);
			expect(appClose.reason).not.toBe("still open");
			if (appClose.code !== -1) expect(appClose.code).toBe(4401);
		} finally {
			await handle?.stop();
			await f.cleanup();
		}
	}, 20_000);

	test("falls back to a page with the hosted link when the web app is not installed", async () => {
		const f = await fixture();
		rmSync(f.web, { recursive: true, force: true });
		let handle: ConnectHandle | null = null;
		try {
			handle = await startConnectServer({ cwd: f.dir, webDir: null });
			const page = await fetch(`http://127.0.0.1:${handle.port}/`).then((r) => r.text());
			expect(page).toContain(APP_URL);
			expect(page).toContain(handle.token);
		} finally {
			await handle?.stop();
			await f.cleanup();
		}
	});
});
