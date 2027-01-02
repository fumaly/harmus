/**
 * The app's state and actions. Everything reactive lives at module level, so
 * it survives re-renders and is reachable from WebSocket callbacks and
 * handlers. Nothing here touches the browser at import time: the page is
 * prerendered in Node at build time, where `start()` never runs.
 */
import { batch, state } from 'jango-web';
import {
	Harmus,
	defaultWs,
	parseFragment,
	parsePairingInput,
	type ApprovalRequest,
	type Event,
	type Info,
	type Pairing,
	type SessionSummary,
} from './client';

export interface Row {
	kind: 'user' | 'assistant' | 'tool' | 'info';
	text: string;
	name?: string;
	output?: string;
	error?: boolean;
	streaming?: boolean;
}

export interface Active {
	summary: SessionSummary | null;
	rows: Row[];
	/** The id the live core knows this session by; null until it is resumed or created. */
	liveId: string | null;
}

export type Status = 'idle' | 'connecting' | 'online' | 'offline';

export const status = state<Status>('idle');
export const info = state<Info | null>(null);
export const error = state<string | null>(null);
export const sessions = state<SessionSummary[]>([]);
export const query = state('');
export const active = state<Active | null>(null);
export const draft = state('');
export const running = state(false);
export const approvals = state<ApprovalRequest[]>([]);
export const pairingInput = state('');
export const serverInput = state(defaultWs());

let client: Harmus | null = null;

function fail(cause: unknown): void {
	error.value = cause instanceof Error ? cause.message : String(cause);
}

/** Pair from the URL fragment, or wait for a pasted link. Browser only. */
export function start(): void {
	if (typeof WebSocket === 'undefined' || client !== null) return;
	const pairing = parseFragment(location.hash);
	if (pairing !== null) void connect(pairing);
}

export async function connect(pairing: Pairing): Promise<void> {
	status.value = 'connecting';
	error.value = null;
	try {
		const harmus = await Harmus.connect(pairing.ws, pairing.token);
		client = harmus;
		harmus.onEvent((sessionId, event) => {
			const current = active.value;
			if (current !== null && current.liveId !== null && sessionId === current.liveId) {
				active.value = { ...current, rows: applyEvent(current.rows, event) };
			}
		});
		harmus.onApprovals((pending) => {
			approvals.value = pending;
		});
		harmus.onClose(() => {
			if (client === harmus) client = null;
			batch(() => {
				status.value = 'offline';
				info.value = null;
				running.value = false;
				approvals.value = [];
				error.value = 'the connect server stopped; run harmus connect again';
			});
		});
		batch(() => {
			info.value = harmus.info;
			status.value = 'online';
		});
		// The token has done its job; keep it out of the address bar.
		history.replaceState(null, '', location.pathname + location.search);
		await loadSessions();
	} catch (cause) {
		status.value = 'idle';
		fail(cause);
	}
}

export function pairFromInput(): void {
	const parsed = parsePairingInput(pairingInput.value);
	if (parsed === null) {
		error.value = 'that is not a pairing link or token';
		return;
	}
	const server = serverInput.value.trim();
	if (server !== '' && server !== defaultWs()) parsed.ws = server;
	void connect(parsed);
}

async function loadSessions(): Promise<void> {
	if (client === null) return;
	const result = (await client.request('session.list')) as { sessions?: SessionSummary[] };
	sessions.value = result.sessions ?? [];
}

export function filterSessions(): SessionSummary[] {
	const needle = query.value.trim().toLowerCase();
	if (needle === '') return sessions.value;
	return sessions.value.filter((session) =>
		`${session.preview} ${session.name ?? ''} ${session.id}`.toLowerCase().includes(needle),
	);
}

function rowsFromMessages(messages: unknown[]): Row[] {
	const rows: Row[] = [];
	for (const message of messages as { role: string; content: unknown }[]) {
		const blocks = Array.isArray(message.content) ? message.content : [message.content];
		for (const block of blocks as unknown[]) {
			if (typeof block === 'string') rows.push({ kind: message.role, text: block } as Row);
			else if (typeof block === 'object' && block !== null) {
				const record = block as Record<string, unknown>;
				if (typeof record.text === 'string') {
					rows.push({ kind: message.role === 'user' ? 'user' : 'assistant', text: record.text });
				} else if (typeof record.name === 'string') {
					rows.push({ kind: 'tool', name: record.name, text: JSON.stringify(record.input ?? {}, null, 2) });
				} else {
					rows.push({ kind: 'tool', name: 'result', text: '', output: JSON.stringify(record.content, null, 2) });
				}
			}
		}
	}
	return rows;
}

export function applyEvent(rows: Row[], event: Event): Row[] {
	const last = rows[rows.length - 1];
	switch (event.type) {
		case 'text_delta': {
			const delta = String(event.text);
			if (last !== undefined && last.kind === 'assistant') {
				return [...rows.slice(0, -1), { ...last, text: last.text + delta, streaming: true }];
			}
			return [...rows, { kind: 'assistant', text: delta, streaming: true }];
		}
		case 'tool_start':
			return [
				...rows,
				{ kind: 'tool', name: String(event.name), text: JSON.stringify(event.input ?? {}, null, 2), streaming: true },
			];
		case 'tool_end': {
			const index = rows.findIndex((row) => row.kind === 'tool' && row.streaming === true);
			if (index < 0) return rows;
			const copy = [...rows];
			copy[index] = { ...rows[index]!, output: String(event.output ?? ''), error: event.error === true, streaming: false };
			return copy;
		}
		case 'notice':
			return [...rows, { kind: 'info', text: String(event.text) }];
		case 'verification':
			return [
				...rows,
				{
					kind: 'info',
					text: `${event.ok === true ? '✓ ' : event.skipped === true ? '· ' : '✗ '}${String(event.summary)}`,
					error: event.ok === false,
				},
			];
		case 'compaction':
			return [...rows, { kind: 'info', text: `compacted ${String(event.removed)} message(s)` }];
		default:
			return rows;
	}
}

function finishStreaming(rows: Row[], text: string | undefined): Row[] {
	const copy = rows.map((row) => (row.streaming === true ? { ...row, streaming: false } : row));
	const last = copy[copy.length - 1];
	if (text !== undefined && text !== '' && last !== undefined && last.kind === 'assistant' && last.text === '') {
		copy[copy.length - 1] = { ...last, text };
	}
	return copy;
}

export async function openSession(summary: SessionSummary): Promise<void> {
	if (client === null) return;
	try {
		const transcript = (await client.request('session.load', { path: summary.path })) as { messages?: unknown[] };
		active.value = { summary, rows: rowsFromMessages(transcript.messages ?? []), liveId: null };
		error.value = null;
	} catch (cause) {
		fail(cause);
	}
}

export function newSession(): void {
	if (info.value === null) return;
	active.value = { summary: null, rows: [], liveId: null };
}

async function ensureLive(): Promise<string> {
	const current = active.value;
	if (client === null || current === null) throw new Error('not connected');
	if (current.liveId !== null) return current.liveId;
	const result = (await client.request(
		current.summary !== null ? 'session.resume' : 'session.create',
		current.summary !== null
			? { id: current.summary.id, cwd: current.summary.cwd }
			: { cwd: client.info.cwd },
	)) as { sessionId?: string };
	if (typeof result.sessionId !== 'string') throw new Error('the core did not start the session');
	active.value = { ...current, liveId: result.sessionId };
	return result.sessionId;
}

export async function send(): Promise<void> {
	const text = draft.value.trim();
	const current = active.value;
	if (text === '' || client === null || current === null || running.value) return;
	batch(() => {
		draft.value = '';
		running.value = true;
		active.value = {
			...current,
			rows: [...current.rows, { kind: 'user', text }, { kind: 'assistant', text: '', streaming: true }],
		};
	});
	try {
		const liveId = await ensureLive();
		const result = (await client.request(
			'session.send',
			{ sessionId: liveId, text, cwd: client.info.cwd },
			0,
		)) as { text?: string };
		const after = active.value;
		if (after !== null) active.value = { ...after, rows: finishStreaming(after.rows, result.text) };
		await loadSessions();
	} catch (cause) {
		const after = active.value;
		if (after !== null) {
			active.value = {
				...after,
				rows: [...finishStreaming(after.rows, undefined), { kind: 'info', text: String(cause), error: true }],
			};
		}
	} finally {
		running.value = false;
	}
}

export function approve(id: string, approved: boolean): void {
	client?.approve(id, approved);
}

async function act(label: string, run: () => Promise<unknown>): Promise<void> {
	if (client === null) return;
	try {
		await run();
		await loadSessions();
	} catch (cause) {
		error.value = `${label}: ${String(cause)}`;
	}
}

export function rename(summary: SessionSummary): void {
	const name = prompt('Session name', summary.name ?? '');
	if (name !== null && name.trim() !== '') {
		void act('rename', () => client!.request('session.rename', { id: summary.id, name: name.trim() }));
	}
}

export function branch(summary: SessionSummary): void {
	const name = prompt('Branch name (optional)');
	void act('branch', () =>
		client!.request('session.branch', { id: summary.id, name: name === null || name === '' ? undefined : name }),
	);
}

export function remove(summary: SessionSummary): void {
	if (confirm(`Delete session ${summary.name ?? summary.id}?`)) {
		void act('delete', () => client!.request('session.delete', { id: summary.id }));
	}
}
