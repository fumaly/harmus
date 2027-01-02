/**
 * Connect server: lets the Harmus web app (app.harmus.sh) drive this
 * machine's agent core.
 *
 * One `Bun.serve` does two jobs on the same port:
 *   - serves the web app (the static files from apps/web/dist) so a browser
 *     can load it from loopback, and
 *   - upgrades `/ws` to a WebSocket that relays JSON-RPC to a `CoreBridge`.
 *
 * A client proves it was invited by sending the pairing token in its first
 * message. The token travels in the URL fragment, which the browser never
 * sends, so it stays out of request logs.
 */

import { existsSync, statSync } from "node:fs";
import { homedir, networkInterfaces } from "node:os";
import { join, resolve } from "node:path";
import type { ServerWebSocket } from "bun";
import { CoreBridge, type ApprovalRequest } from "../core-bridge.ts";
import { PRODUCT, VERSION, findCore } from "../binaries.ts";
import { discoverPluginReport } from "../plugins/loader.ts";
import { activate, type PluginRuntime } from "../plugins/runtime.ts";
import { projectRoot } from "../settings.ts";

export const APP_URL = "https://app.harmus.sh";
/** A client must pair within this window after connecting. */
const PAIR_WINDOW_MS = 10_000;
/** The core denies an approval itself after 120s; answer a little sooner. */
const APPROVAL_ANSWER_MS = 110_000;

export interface ConnectOptions {
	/** Project directory the core works in. */
	cwd: string;
	/** Bind all interfaces instead of loopback. Plaintext HTTP; trusted networks only. */
	lan?: boolean;
	/** 0 picks a free port. */
	port?: number;
	/** Fixed token (tests). Random otherwise. */
	token?: string;
	/** Static web app directory. `null` serves without one; `undefined` locates it. */
	webDir?: string | null;
	/** Hosted web app base URL. */
	appUrl?: string;
}

export interface ConnectHandle {
	port: number;
	token: string;
	/** Same-origin copy of the web app on this machine. */
	localUrl: string;
	/** Hosted web app, paired to this server. */
	appUrl: string;
	/** LAN URLs when bound to all interfaces. */
	lanUrls: string[];
	/** The directory the core works in. */
	cwd: string;
	plugins: string[];
	stop(): Promise<void>;
}

interface PendingApproval {
	answer: (approved: boolean) => void;
	timer: ReturnType<typeof setTimeout>;
}

interface Client {
	paired: boolean;
	pairTimer: ReturnType<typeof setTimeout> | null;
}

type Ws = ServerWebSocket<Client>;

interface ClientMessage {
	type?: string;
	token?: string;
	id?: number | string;
	method?: string;
	params?: Record<string, unknown>;
	approved?: boolean;
}

export function newToken(): string {
	const bytes = new Uint8Array(16);
	crypto.getRandomValues(bytes);
	return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

/**
 * Where the built web app lives, in the layouts Harmus ships in: next to
 * the bundled CLI (`share/web`), in a checkout (`apps/web/dist`), or set
 * with HARMUS_WEB_DIR.
 */
export function findWebDir(): string | null {
	const candidates = [
		process.env.HARMUS_WEB_DIR,
		join(import.meta.dir, "..", "share", "web"),
		join(import.meta.dir, "..", "..", "..", "..", "apps", "web", "dist", "deploy", "static"),
		join(homedir(), ".harmus", "share", "web"),
	];
	for (const dir of candidates) {
		if (dir && existsSync(join(dir, "index.html"))) return resolve(dir);
	}
	return null;
}

const MIME: Record<string, string> = {
	".html": "text/html; charset=utf-8",
	".js": "text/javascript; charset=utf-8",
	".mjs": "text/javascript; charset=utf-8",
	".css": "text/css; charset=utf-8",
	".json": "application/json",
	".svg": "image/svg+xml",
	".png": "image/png",
	".ico": "image/x-icon",
	".woff2": "font/woff2",
	".map": "application/json",
	".webmanifest": "application/manifest+json",
	".txt": "text/plain; charset=utf-8",
};

function lanAddresses(): string[] {
	const out: string[] = [];
	for (const addresses of Object.values(networkInterfaces())) {
		for (const address of addresses ?? []) {
			if (address.family === "IPv4" && !address.internal) out.push(address.address);
		}
	}
	return out;
}

function hostnameOf(host: string | null): string {
	return (host ?? "").replace(/:\d+$/, "").replace(/^\[|\]$/g, "");
}

function isLoopbackHost(host: string | null): boolean {
	const name = hostnameOf(host);
	return name === "127.0.0.1" || name === "localhost" || name === "::1";
}

/** Page shown when the web app files are not installed: a link to the hosted app. */
function fallbackPage(appUrl: string, token: string): string {
	return `<!doctype html><meta charset="utf-8"><title>${PRODUCT}</title>
<body style="background:#000;color:#fff;font:16px/1.5 system-ui,sans-serif;padding:12vh 10vw">
<h1 style="font-size:28px">${PRODUCT}</h1>
<p>The web app files are not installed on this machine. Open the hosted app and pair it with this token:</p>
<p><a style="color:#fff" href="${appUrl}">${appUrl}</a></p>
<p>Pairing token: <code>${token}</code></p>
<p>Harmus v${VERSION} is serving this folder until you press Ctrl+C.</p>`;
}

export async function startConnectServer(options: ConnectOptions): Promise<ConnectHandle> {
	const cwd = resolve(options.cwd);
	const lan = !!options.lan;
	const token = options.token ?? newToken();
	const appBase = (options.appUrl ?? APP_URL).replace(/\/$/, "");
	const webDir = options.webDir === undefined ? findWebDir() : options.webDir;
	if (webDir !== null && !existsSync(join(webDir, "index.html"))) {
		throw new Error(`web app not found in ${webDir} (missing index.html)`);
	}

	const bridge = new CoreBridge(findCore(), cwd);
	await bridge.start();
	const info = await bridge.request("initialize", { cwd });

	// Plugins behave as in `harmus ask`: their tools are offered to the
	// model and their hooks see every event.
	const report = await discoverPluginReport(cwd);
	const runtime: PluginRuntime = await activate(report.loaded, cwd, projectRoot(cwd), true);
	for (const spec of runtime.toolSpecs) {
		const executor = runtime.executors.get(spec.name);
		if (executor) bridge.registerExternalTool(spec, executor);
	}
	bridge.onEvent((event) => void runtime.handleEvent(event));

	const clients = new Set<Ws>();
	const approvals = new Map<string, PendingApproval>();
	let approvalSeq = 0;

	const send = (ws: Ws, message: unknown) => {
		if (ws.readyState === 1) ws.send(JSON.stringify(message));
	};
	const broadcast = (message: unknown) => {
		for (const ws of clients) if (ws.data.paired) send(ws, message);
	};

	bridge.onEvent((event, sessionId) => broadcast({ type: "event", sessionId, event }));

	const settleApproval = (id: string, approved: boolean): boolean => {
		const pending = approvals.get(id);
		if (!pending) return false;
		approvals.delete(id);
		clearTimeout(pending.timer);
		broadcast({ type: "approval", id, settled: true, approved });
		pending.answer(approved);
		return true;
	};

	bridge.setApprovalHandler((request: ApprovalRequest) => {
		return new Promise<boolean>((answer) => {
			const id = `a${++approvalSeq}`;
			const timer = setTimeout(() => settleApproval(id, false), APPROVAL_ANSWER_MS);
			approvals.set(id, { answer, timer });
			broadcast({ type: "approval", id, settled: false, request });
		});
	});

	/** Requests that need host-side setup before or after they reach the core. */
	const routed = async (method: string, params: Record<string, unknown>) => {
		if (method !== "session.create" && method !== "session.resume") return null;
		const result: { sessionId: string; model: string } = await bridge.request(method, {
			...params,
			cwd: params.cwd ?? cwd,
			tools: params.tools ?? runtime.toolSpecs,
		});
		await runtime.startSession({ id: result.sessionId, model: result.model });
		return result;
	};

	const lanHosts = new Set(lanAddresses());
	const server = Bun.serve<Client>({
		hostname: lan ? "0.0.0.0" : "127.0.0.1",
		port: options.port ?? 0,
		async fetch(request, server) {
			const url = new URL(request.url);
			const host = (request.headers.get("host") ?? "").toLowerCase();
			// Reject anything that is not loopback (or, in LAN mode, this
			// machine's own address): that is a DNS-rebinding attempt.
			if (!isLoopbackHost(host) && !(lan && lanHosts.has(hostnameOf(host)))) {
				return new Response("forbidden", { status: 403 });
			}
			if (url.pathname === "/ws") {
				const origin = request.headers.get("origin");
				const allowed =
					origin === null
						? isLoopbackHost(host)
						: origin === new URL(appBase).origin ||
							origin === `http://${host}` ||
							origin === `https://${host}`;
				if (!allowed) return new Response("forbidden", { status: 403 });
				const fresh: Client = { paired: false, pairTimer: null };
				if (server.upgrade(request, { data: fresh })) return;
				return new Response("websocket expected", { status: 426 });
			}
			if (url.pathname === "/health") {
				return Response.json({ ok: true, product: PRODUCT, version: VERSION });
			}
			if (!webDir) {
				return new Response(fallbackPage(`${appBase}/#pair=${token}`, token), {
					headers: { "content-type": "text/html; charset=utf-8" },
				});
			}
			// Static files, with the SPA fallback to index.html.
			let path = url.pathname === "/" ? "/index.html" : url.pathname;
			let file = resolve(webDir, "." + path);
			if (!file.startsWith(webDir + "/")) {
				return new Response("forbidden", { status: 403 });
			}
			if (!existsSync(file) || !statSync(file).isFile()) {
				path = "/index.html";
				file = join(webDir, "index.html");
			}
			const type = MIME[path.slice(path.lastIndexOf("."))] ?? "application/octet-stream";
			return new Response(Bun.file(file), { headers: { "content-type": type } });
		},
		websocket: {
			open(ws) {
				ws.data.pairTimer = setTimeout(() => ws.close(4401, "pairing required"), PAIR_WINDOW_MS);
				clients.add(ws);
			},
			async message(ws, raw) {
				const text = typeof raw === "string" ? raw : raw.toString();
				let message: ClientMessage;
				try {
					message = JSON.parse(text) as ClientMessage;
				} catch {
					ws.close(4400, "bad json");
					return;
				}
				if (!ws.data.paired) {
					if (message?.type === "pair" && message.token === token) {
						ws.data.paired = true;
						if (ws.data.pairTimer) clearTimeout(ws.data.pairTimer);
						ws.data.pairTimer = null;
						send(ws, {
							type: "paired",
							info: { ...info, cwd, root: projectRoot(cwd), plugins: runtime.pluginNames },
						});
					} else {
						ws.close(4403, "bad token");
					}
					return;
				}
				if (message?.type === "approval") {
					settleApproval(String(message.id), message.approved === true);
					return;
				}
				if (message?.type === "ping" || typeof message.method !== "string" || message.id == null) {
					if (message?.type === "ping") send(ws, { type: "pong" });
					return;
				}
				const { id, method } = message;
				const params = (message.params ?? {}) as Record<string, unknown>;
				try {
					const result = (await routed(method, params)) ?? (await bridge.request(method, params));
					send(ws, { id, result });
				} catch (error) {
					send(ws, { id, error: { message: String(error) } });
				}
			},
			close(ws) {
				if (ws.data.pairTimer) clearTimeout(ws.data.pairTimer);
				clients.delete(ws);
			},
		},
	});

	const port: number = server.port ?? 0;
	const fragment = `#pair=${token}`;
	const addresses = lanAddresses();
	return {
		port,
		token,
		localUrl: `http://127.0.0.1:${port}/${fragment}`,
		appUrl: `${appBase}/${fragment}&ws=${lan && addresses[0] ? `ws://${addresses[0]}` : `ws://127.0.0.1`}:${port}/ws`,
		lanUrls: lan ? addresses.map((ip) => `http://${ip}:${port}/${fragment}`) : [],
		cwd,
		plugins: runtime.pluginNames,
		stop: async () => {
			for (const ws of clients) ws.close(1001, "server stopping");
			clients.clear();
			for (const id of [...approvals.keys()]) settleApproval(id, false);
			server.stop();
			await bridge.shutdown();
		},
	};
}
