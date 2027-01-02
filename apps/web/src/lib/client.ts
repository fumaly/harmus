/**
 * The connect protocol (see packages/harmus/src/connect/server.ts): a
 * WebSocket to the local `harmus connect` server, paired with a token, then
 * JSON-RPC requests relayed to the agent core.
 */

export interface Pairing {
	token: string;
	ws: string;
}

export interface Info {
	product: string;
	version: string;
	model: string;
	cwd: string;
	root: string;
	plugins: string[];
}

export interface SessionSummary {
	id: string;
	path: string;
	model: string;
	created_at: string;
	updated_at: string;
	cwd: string;
	name: string | null;
	message_count: number;
	preview: string;
	plan: string | null;
}

export interface ApprovalRequest {
	id: string;
	sessionId: string;
	command: string;
	reason: string;
	detail: string;
}

export interface Event {
	type: string;
	[key: string]: unknown;
}

type Pending = { resolve: (value: unknown) => void; reject: (error: Error) => void };
type EventListener = (sessionId: string, event: Event) => void;

/** `#pair=<token>&ws=<url>`; `ws` falls back to this page's own origin. */
export function parseFragment(hash: string): Pairing | null {
	const params = new URLSearchParams(hash.replace(/^#/, ''));
	const token = params.get('pair') ?? params.get('token');
	if (token === null) return null;
	return { token, ws: params.get('ws') ?? defaultWs() };
}

export function defaultWs(): string {
	if (typeof location === 'undefined') return '';
	const secure = location.protocol === 'https:';
	return `${secure ? 'wss:' : 'ws:'}//${location.host}/ws`;
}

/** Accepts a token or a pairing URL (with or without its `ws` parameter). */
export function parsePairingInput(input: string): Pairing | null {
	const text = input.trim();
	if (text === '') return null;
	if (/^[0-9a-f]{32}$/.test(text)) return { token: text, ws: defaultWs() };
	const hash = text.indexOf('#');
	if (hash < 0) return null;
	const pairing = parseFragment(text.slice(hash));
	if (pairing === null) return null;
	const params = new URLSearchParams(text.slice(hash + 1));
	if (params.get('ws') === null) {
		const host = text.slice(0, hash).replace(/\/$/, '');
		pairing.ws = `${host.replace(/^http/, 'ws')}/ws`;
	}
	return pairing;
}

export class Harmus {
	readonly info: Info;
	private readonly ws: WebSocket;
	private seq = 1;
	private readonly pending = new Map<number, Pending>();
	private readonly eventListeners = new Set<EventListener>();
	private readonly approvalListeners = new Set<(pending: ApprovalRequest[]) => void>();
	private readonly closeListeners = new Set<() => void>();

	private constructor(ws: WebSocket, info: Info) {
		this.ws = ws;
		this.info = info;
		ws.onmessage = (message) => this.receive(JSON.parse(String(message.data)) as Record<string, unknown>);
	}

	/** Open the socket, send the token, and resolve once the server accepted it. */
	static connect(url: string, token: string): Promise<Harmus> {
		return new Promise((resolve, reject) => {
			const ws = new WebSocket(url);
			const fail = (message: string): void => {
				clearTimeout(timer);
				reject(new Error(message));
			};
			const timer = setTimeout(() => {
				ws.close();
				reject(new Error('no reply from the connect server'));
			}, 8000);
			ws.onopen = () => ws.send(JSON.stringify({ type: 'pair', token }));
			ws.onerror = () => fail(`cannot reach ${url}`);
			ws.onclose = (event) => {
				if (event.code === 4403) fail('wrong pairing token');
				else if (event.code === 4401) fail('pairing timed out');
				else fail(`the connect server closed the socket (${event.code})`);
			};
			ws.onmessage = (message) => {
				const first = JSON.parse(String(message.data)) as Record<string, unknown>;
				if (first.type !== 'paired') {
					fail('unexpected reply from the connect server');
					return;
				}
				clearTimeout(timer);
				const harmus = new Harmus(ws, first.info as Info);
				ws.onclose = () => harmus.closeListeners.forEach((listener) => listener());
				resolve(harmus);
			};
		});
	}

	private receive(message: Record<string, unknown>): void {
		if (message.type === 'event') {
			const event = message.event as Event;
			const sessionId = (message.sessionId as string | undefined) ?? '';
			this.eventListeners.forEach((listener) => listener(sessionId, event));
			return;
		}
		if (message.type === 'approval') {
			const id = message.id as string;
			if (message.settled === true) this.approvals.delete(id);
			else this.approvals.set(id, { ...(message.request as Omit<ApprovalRequest, 'id'>), id });
			this.approvalListeners.forEach((listener) => listener([...this.approvals.values()]));
			return;
		}
		if (typeof message.id === 'number') {
			const entry = this.pending.get(message.id);
			if (entry === undefined) return;
			this.pending.delete(message.id);
			if (message.error !== undefined) {
				entry.reject(new Error(String((message.error as { message: string }).message)));
			} else entry.resolve(message.result);
		}
	}

	private readonly approvals = new Map<string, ApprovalRequest>();

	/** A JSON-RPC request. `timeoutMs` 0 waits for as long as the core takes. */
	request(method: string, params: Record<string, unknown> = {}, timeoutMs = 60_000): Promise<unknown> {
		if (this.ws.readyState !== WebSocket.OPEN) return Promise.reject(new Error('not connected'));
		const id = this.seq++;
		return new Promise((resolve, reject) => {
			this.pending.set(id, { resolve, reject });
			this.ws.send(JSON.stringify({ id, method, params }));
			if (timeoutMs > 0) {
				setTimeout(() => {
					if (this.pending.delete(id)) reject(new Error(`${method} timed out`));
				}, timeoutMs);
			}
		});
	}

	approve(id: string, approved: boolean): void {
		this.ws.send(JSON.stringify({ type: 'approval', id, approved }));
	}

	onEvent(listener: EventListener): void {
		this.eventListeners.add(listener);
	}

	onApprovals(listener: (pending: ApprovalRequest[]) => void): void {
		this.approvalListeners.add(listener);
	}

	onClose(listener: () => void): void {
		this.closeListeners.add(listener);
	}

	close(): void {
		this.ws.close();
	}
}
