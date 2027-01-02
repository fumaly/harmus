import { onUpdate, state } from 'jango-web';
import {
	approvals,
	branch,
	draft,
	error,
	filterSessions,
	info,
	newSession,
	openSession,
	pairFromInput,
	pairingInput,
	query,
	remove,
	rename,
	running,
	send,
	serverInput,
	status,
	approve,
	active,
} from '../lib/store';

export const metadata = {
	title: 'Harmus',
	description: 'Harmus sessions, tasks and approvals, from your browser.',
};

export default function Home() {
	// Local to the pairing form; everything else lives in the store.
	const manual = state(false);

	onUpdate(() => {
		const transcript = document.getElementById('transcript');
		if (transcript !== null) transcript.scrollTop = transcript.scrollHeight;
	});

	const online = status.value === 'online' && info.value !== null;
	const current = active.value;
	const approval = approvals.value[0];

	if (!online) {
		return (
			<div class="gate">
				<img class="logo" src="./logo.svg" alt="" width="72" height="72" />
				<h1>Harmus</h1>
				{status.value === 'connecting' && <p class="dim">pairing…</p>}
				{error.value !== null && <p class="error">{error.value}</p>}
				{status.value !== 'connecting' && (
					<>
						<p>
							Run this in a terminal on the machine with your code, then open the link it
							prints:
						</p>
						<pre class="code">harmus connect</pre>
						{manual.value === false ? (
							<button type="button" onClick={() => (manual.value = true)}>
								Paste a pairing link instead
							</button>
						) : (
							<form
								class="manual"
								onSubmit={(event) => {
									event.preventDefault();
									pairFromInput();
								}}
							>
								<input
									id="pairing"
									type="text"
									value={pairingInput.value}
									placeholder="https://app.harmus.sh/#pair=…  or the 32-character token"
									onInput={(event) => {
										pairingInput.value = (event.target as HTMLInputElement).value;
									}}
								/>
								<input
									type="text"
									value={serverInput.value}
									placeholder="ws://127.0.0.1:PORT/ws"
									onInput={(event) => {
										serverInput.value = (event.target as HTMLInputElement).value;
									}}
								/>
								<button type="submit" class="primary">
									Pair
								</button>
							</form>
						)}
					</>
				)}
			</div>
		);
	}

	const inf = info.value;
	if (inf === null) return null;
	const visible = filterSessions();

	return (
		<div class="shell">
			<aside>
				<header>
					<img src="./logo.svg" alt="" width="28" height="28" />
					<strong>Harmus</strong>
					<span class="dim">v{inf.version}</span>
				</header>
				<div class="dim path" title={inf.cwd}>
					{inf.cwd.split(/[/\\]/).pop()} · {inf.model}
				</div>
				<input
					class="search"
					type="search"
					value={query.value}
					placeholder="Search sessions"
					onInput={(event) => {
						query.value = (event.target as HTMLInputElement).value;
					}}
				/>
				<ul>
					<li>
						<button type="button" class="new" onClick={() => newSession()}>
							＋ New session
						</button>
					</li>
					{visible.map((session) => (
						<li key={session.id}>
							<button
								type="button"
								class={current?.summary?.id === session.id ? 'session active' : 'session'}
								title={session.cwd}
								onClick={() => void openSession(session)}
							>
								{session.name ?? (session.preview === '' ? '(untitled)' : session.preview)}
								<span class="dim">
									{session.message_count} messages · {session.model}
								</span>
							</button>
							<span class="actions">
								<button type="button" title="Rename" onClick={() => rename(session)}>
									✎
								</button>
								<button type="button" title="Branch" onClick={() => branch(session)}>
									⑂
								</button>
								<button type="button" title="Delete" onClick={() => remove(session)}>
									✕
								</button>
							</span>
						</li>
					))}
				</ul>
			</aside>
			<main>
				{error.value !== null && (
					<div class="banner error" onClick={() => (error.value = null)}>
						{error.value}
					</div>
				)}
				{approval !== undefined && (
					<div class="banner approval">
						<div>
							<strong>Run this command?</strong> ({approval.detail}){' '}
							<span class="dim">{approval.reason}</span>
							<pre class="code">{approval.command}</pre>
						</div>
						<button type="button" class="primary" onClick={() => approve(approval.id, true)}>
							Allow
						</button>
						<button type="button" onClick={() => approve(approval.id, false)}>
							Deny
						</button>
					</div>
				)}
				{current === null ? (
					<div class="dim center">Open a session on the left, or start a new one.</div>
				) : (
					<>
						<div class="transcript" id="transcript">
							{current.rows.length === 0 && <div class="dim">Nothing here yet. Describe a task below.</div>}
							{current.rows.map((row, index) =>
								row.kind === 'tool' ? (
									<div key={index} class="tool">
										<div>
											<span class="mark">{row.error === true ? '✗' : '●'}</span> {row.name}
											{row.streaming === true && <span class="dim"> …</span>}
										</div>
										<pre class="code">{row.text}</pre>
										{row.output !== undefined && <pre class="code output">{row.output.slice(0, 4000)}</pre>}
									</div>
								) : (
									<div key={index} class={`row ${row.kind}`}>
										<pre class={row.kind === 'user' ? 'prompt' : 'text'}>
											{row.text === '' && row.streaming === true ? '…' : row.text}
										</pre>
									</div>
								),
							)}
						</div>
						<div class="composer">
							<textarea
								id="draft"
								value={draft.value}
								placeholder={current.summary === null ? 'Describe a task' : 'Continue this session'}
								onInput={(event) => {
									draft.value = (event.target as HTMLTextAreaElement).value;
								}}
								onKeyDown={(event) => {
									if (event.key === 'Enter' && event.shiftKey === false) {
										event.preventDefault();
										void send();
									}
								}}
							/>
							<button
								type="button"
								class="primary"
								disabled={running.value || draft.value.trim() === ''}
								onClick={() => void send()}
							>
								{running.value ? 'Working…' : 'Send'}
							</button>
						</div>
					</>
				)}
			</main>
		</div>
	);
}
