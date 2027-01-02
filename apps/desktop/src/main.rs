//! The Harmus desktop app: the same protocol the web app speaks, drawn with
//! Rune. It starts `harmus connect` for a folder, pairs with it over a
//! loopback WebSocket, and relays JSON-RPC to the agent core. Harmus 1.1.2 or
//! newer must be installed; nothing else is bundled.
//!
//! Rune has no async runtime, so the socket runs on one thread in
//! non-blocking mode and hands frames to the UI through `AppHandle::update`.

#![forbid(unsafe_code)]

use std::io::{self, BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rune::rune_json::{self, Value, json};
use rune::tok::{accent, radius, type_};
use rune::{
	App, AppHandle, AppSpec, Color, Cursor, Cx, El, FileDialogOptions, ScrollSpec, TextEdit, Tx,
	col, el, row, text, text_input, tok,
};
use tungstenite::{Error as WsError, Message, connect, stream::MaybeTlsStream};

const CLI: &str = "harmus";
const INSTALL: &str = "curl -fsSL https://harmus.sh/install.sh | sh";

fn main() {
	let spec = AppSpec::<State>::new("Harmus", (1240.0, 820.0), || unreachable!(), view);
	let app = App::new(spec);
	let handle = app.handle();
	let init_handle = handle.clone();
	app.init(move || State::new(init_handle))
		.on_close(close)
		.on_ready(move |_| {
			handle.update(|s, tx| {
				tx.instant();
				s.start_server();
			});
		})
		.run();
}

fn close(s: &mut State, _tx: &mut Tx) {
	s.stop_server();
}

// ---------------------------------------------------------------------------
// State

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
	Starting,
	Online,
	Offline,
}

#[derive(Clone, Debug)]
struct Session {
	id: String,
	path: String,
	cwd: String,
	name: Option<String>,
	preview: String,
	model: String,
	messages: u64,
}

#[derive(Clone, Debug)]
struct Approval {
	id: String,
	command: String,
	reason: String,
	detail: String,
}

#[derive(Clone, Debug)]
enum Row {
	/// Text from the user or the assistant; `streaming` while deltas arrive.
	Text {
		user: bool,
		text: String,
		streaming: bool,
	},
	/// A tool call: its name, its input, and its output once it finished.
	Tool {
		name: String,
		input: String,
		output: Option<String>,
		error: bool,
	},
	/// A notice, verification result, or error.
	Info { text: String, error: bool },
}

#[derive(Clone, Debug)]
struct Active {
	session: Option<Session>,
	rows: Vec<Row>,
	/// The id the live core knows this session by; None until it is resumed
	/// or created.
	live_id: Option<String>,
}

/// What to do when the reply with this request id arrives.
#[derive(Clone, Debug)]
enum Pending {
	List,
	Open(Session),
	/// `session.resume` or `session.create`; the queued message goes out next.
	Start,
	Send,
}

struct State {
	handle: AppHandle<Self>,
	cwd: PathBuf,
	/// Incremented on every (re)start; threads from an older run become no-ops.
	generation: u64,
	status: Status,
	info: String,
	error: Option<String>,
	/// The `harmus connect` child, kept so it can be killed on close.
	server: Option<Child>,
	/// Outbound frames for the socket thread; None while there is no socket.
	outbound: Option<mpsc::Sender<String>>,
	seq: u64,
	pending: Vec<(u64, Pending)>,
	sessions: Vec<Session>,
	active: Option<Active>,
	draft: TextEdit,
	approvals: Vec<Approval>,
	/// A message waiting for the session to be resumed or created.
	queued: Option<String>,
	running: bool,
}

impl State {
	fn new(handle: AppHandle<Self>) -> Self {
		Self {
			handle,
			cwd: std::env::var_os("HOME")
				.or_else(|| std::env::var_os("USERPROFILE"))
				.map(PathBuf::from)
				.unwrap_or_else(|| PathBuf::from(".")),
			generation: 0,
			status: Status::Starting,
			info: String::new(),
			error: None,
			server: None,
			outbound: None,
			seq: 0,
			pending: Vec::new(),
			sessions: Vec::new(),
			active: None,
			draft: TextEdit::new(""),
			approvals: Vec::new(),
			queued: None,
			running: false,
		}
	}

	fn cwd_string(&self) -> String {
		self.cwd.to_string_lossy().into_owned()
	}

	// -- the connect server ------------------------------------------------

	/// Start `harmus connect` for `cwd`; the socket follows once it reports.
	fn start_server(&mut self) {
		self.stop_server();
		self.generation += 1;
		self.status = Status::Starting;
		self.error = None;
		self.info.clear();
		self.sessions.clear();
		self.active = None;
		self.approvals.clear();
		self.running = false;
		self.queued = None;

		// `rune::process::command` is `Command::new` with CREATE_NO_WINDOW on
		// Windows, so no console window flashes.
		let mut command = rune::process::command(CLI);
		command
			.args(["connect", "--json", "--no-open", "--cwd"])
			.arg(self.cwd.as_os_str())
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped());
		let mut child = match command.spawn() {
			Ok(child) => child,
			Err(error) => {
				self.status = Status::Offline;
				self.error = Some(format!("cannot start `{CLI} connect`: {error}"));
				return;
			}
		};
		let Some(stdout) = child.stdout.take() else {
			self.error = Some("cannot read from the connect server".into());
			self.server = Some(child);
			self.status = Status::Offline;
			return;
		};
		if let Some(stderr) = child.stderr.take() {
			// Drain stderr so the child never blocks on a full pipe.
			thread::spawn(move || {
				let mut buffer = String::new();
				let _ = BufReader::new(stderr).read_to_string(&mut buffer);
			});
		}
		self.server = Some(child);

		let handle = self.handle.clone();
		let generation = self.generation;
		let _ = rune::task::spawn("connect", move || {
			let mut lines = BufReader::new(stdout).lines();
			let first = match lines.next() {
				Some(Ok(line)) => line,
				_ => String::new(),
			};
			// Keep draining stdout for the life of the child.
			thread::spawn(move || {
				for line in lines {
					let _ = line;
				}
			});
			let report = rune_json::parse_owned(&first).ok();
			let port = report
				.as_ref()
				.and_then(|r| r.get("port"))
				.and_then(Value::as_u64);
			let token = report
				.as_ref()
				.and_then(|r| r.get("token"))
				.and_then(Value::as_str);
			match (port, token) {
				(Some(port), Some(token)) => {
					serve_socket(handle, generation, port, token.to_string())
				}
				_ => handle.update_if(move |s: &mut State, _| {
					if s.generation != generation {
						return false;
					}
					s.status = Status::Offline;
					s.error = Some("the connect server did not report a port and token".into());
					true
				}),
			}
		});
	}

	fn stop_server(&mut self) {
		if let Some(mut child) = self.server.take() {
			let _ = child.kill();
			let _ = child.wait();
		}
		self.outbound = None;
		self.pending.clear();
	}

	fn restart_in(&mut self, cwd: PathBuf) {
		self.cwd = cwd;
		self.start_server();
	}

	// -- the wire ----------------------------------------------------------

	/// Queue a request; the reply is matched by id in `on_frame`.
	fn request(&mut self, method: &str, params: Value, pending: Pending) {
		self.seq += 1;
		self.send_frame(json!({ "id": self.seq, "method": method, "params": params }));
		self.pending.push((self.seq, pending));
	}

	fn send_frame(&mut self, value: Value) {
		let Some(outbound) = &self.outbound else {
			return;
		};
		if let Ok(text) = rune_json::to_string(&value) {
			let _ = outbound.send(text);
		}
	}

	/// One text frame from the connect server.
	fn on_frame(&mut self, text: &str) {
		let Ok(message) = rune_json::parse_owned(text) else {
			return;
		};
		match message.get("type").and_then(Value::as_str) {
			Some("paired") => {
				self.status = Status::Online;
				let info = message.get("info");
				let version = info.and_then(|i| i.get("version")).and_then(Value::as_str);
				let model = info.and_then(|i| i.get("model")).and_then(Value::as_str);
				self.info = match (version, model) {
					(Some(version), Some(model)) => format!("v{version} · {model}"),
					(Some(version), None) => format!("v{version}"),
					_ => String::new(),
				};
				if let Some(cwd) = info.and_then(|i| i.get("cwd")).and_then(Value::as_str) {
					self.cwd = PathBuf::from(cwd);
				}
				self.request("session.list", json!({}), Pending::List);
			}
			Some("event") => {
				let Some(active) = &mut self.active else {
					return;
				};
				let session_id = message
					.get("sessionId")
					.and_then(Value::as_str)
					.unwrap_or("");
				if active.live_id.as_deref() == Some(session_id)
					&& let Some(event) = message.get("event")
				{
					apply_event(active, event);
				}
			}
			Some("approval") => {
				let Some(id) = message.get("id").and_then(Value::as_str) else {
					return;
				};
				if message.get("settled").and_then(Value::as_bool) == Some(true) {
					self.approvals.retain(|approval| approval.id != id);
					return;
				}
				let field = |key: &str| {
					message
						.get("request")
						.and_then(|r| r.get(key))
						.and_then(Value::as_str)
						.unwrap_or("")
						.to_string()
				};
				self.approvals.push(Approval {
					id: id.to_string(),
					command: field("command"),
					reason: field("reason"),
					detail: field("detail"),
				});
			}
			_ => self.on_reply(message),
		}
	}

	/// A response to a queued request.
	fn on_reply(&mut self, message: Value) {
		let Some(id) = message.get("id").and_then(Value::as_u64) else {
			return;
		};
		let Some(position) = self.pending.iter().position(|(pending, _)| *pending == id) else {
			return;
		};
		let (_, pending) = self.pending.remove(position);
		if let Some(error) = message
			.get("error")
			.and_then(|e| e.get("message"))
			.and_then(Value::as_str)
		{
			self.error = Some(error.to_string());
			return;
		}
		let result = message.get("result");
		match pending {
			Pending::List => self.sessions = parse_sessions(result),
			Pending::Open(session) => {
				let messages = result.and_then(|r| r.get("messages"));
				self.active = Some(Active {
					rows: parse_transcript(messages),
					session: Some(session),
					live_id: None,
				});
				self.error = None;
			}
			Pending::Start => {
				let live_id = result
					.and_then(|r| r.get("sessionId"))
					.and_then(Value::as_str)
					.map(str::to_string);
				match (live_id, self.queued.take()) {
					(Some(live_id), Some(text)) => {
						if let Some(active) = &mut self.active {
							active.live_id = Some(live_id.clone());
						}
						self.send(&live_id, &text);
					}
					_ => self.error = Some("the core did not start the session".into()),
				}
			}
			Pending::Send => {
				self.running = false;
				if let Some(active) = &mut self.active {
					let text = result
						.and_then(|r| r.get("text"))
						.and_then(Value::as_str)
						.unwrap_or("")
						.to_string();
					finish_streaming(active, &text);
				}
				self.request("session.list", json!({}), Pending::List);
			}
		}
	}

	// -- actions ------------------------------------------------------------

	fn open(&mut self, index: usize) {
		let Some(session) = self.sessions.get(index).cloned() else {
			return;
		};
		self.request(
			"session.load",
			json!({ "path": &session.path }),
			Pending::Open(session),
		);
	}

	fn new_session(&mut self) {
		self.active = Some(Active {
			session: None,
			rows: Vec::new(),
			live_id: None,
		});
		self.error = None;
	}

	/// The queued `session.send` for a live session.
	fn send(&mut self, live_id: &str, text: &str) {
		self.request(
			"session.send",
			json!({ "sessionId": live_id, "text": text, "cwd": &self.cwd_string() }),
			Pending::Send,
		);
	}

	/// Send the draft as the next user message.
	fn submit(&mut self) {
		let text = self.draft.text.trim().to_string();
		if text.is_empty() || self.running || self.status != Status::Online {
			return;
		}
		self.draft = TextEdit::new("");
		let Some(active) = &mut self.active else {
			return;
		};
		active.rows.push(Row::Text {
			user: true,
			text: text.clone(),
			streaming: false,
		});
		active.rows.push(Row::Text {
			user: false,
			text: String::new(),
			streaming: true,
		});
		self.running = true;
		self.error = None;
		// Decide the route while `active` is borrowed, then act on `self`.
		enum Route {
			Live(String),
			Resume(String, String),
			Create,
		}
		let route = match (&active.live_id, &active.session) {
			(Some(live_id), _) => Route::Live(live_id.clone()),
			(None, Some(session)) => Route::Resume(session.id.clone(), session.cwd.clone()),
			(None, None) => Route::Create,
		};
		match route {
			Route::Live(live_id) => self.send(&live_id, &text),
			Route::Resume(id, cwd) => {
				self.queued = Some(text);
				self.request(
					"session.resume",
					json!({ "id": &id, "cwd": &cwd }),
					Pending::Start,
				);
			}
			Route::Create => {
				self.queued = Some(text);
				self.request(
					"session.create",
					json!({ "cwd": &self.cwd_string() }),
					Pending::Start,
				);
			}
		}
	}

	fn answer(&mut self, approved: bool) {
		if let Some(approval) = self.approvals.first() {
			self.send_frame(
				json!({ "type": "approval", "id": &approval.id, "approved": approved }),
			);
		}
	}

	fn pick_folder(&mut self, tx: &mut Tx) {
		let options = FileDialogOptions {
			title: "Open a folder".into(),
			..Default::default()
		};
		tx.open_folder(options, |s: &mut State, result, _| match result {
			Ok(Some(path)) => s.restart_in(path),
			Ok(None) => {}
			Err(error) => s.error = Some(error.to_string()),
		});
	}
}

// ---------------------------------------------------------------------------
// The socket thread

/// Pair with the connect server, then pump frames until it closes. Runs on
/// the thread that `rune::task::spawn` started for `connect`.
fn serve_socket(handle: AppHandle<State>, generation: u64, port: u64, token: String) {
	let (mut socket, _) = match connect(format!("ws://127.0.0.1:{port}/ws")) {
		Ok(connected) => connected,
		Err(error) => {
			handle.update_if(move |s: &mut State, _| {
				if s.generation != generation {
					return false;
				}
				s.status = Status::Offline;
				s.error = Some(format!("cannot reach the connect server: {error}"));
				true
			});
			return;
		}
	};
	// Loopback only, so the stream is plain TCP. Non-blocking mode lets one
	// thread serve both directions; tungstenite finishes partial reads and
	// writes across calls, so WouldBlock is the normal "nothing yet".
	if let MaybeTlsStream::Plain(tcp) = socket.get_ref() {
		let _ = tcp.set_nonblocking(true);
	}
	let pair = rune_json::to_string(&json!({ "type": "pair", "token": token })).unwrap_or_default();
	if socket.send(Message::Text(pair.into())).is_err() {
		return;
	}
	let (outbound, inbound) = mpsc::channel::<String>();
	handle.update_if(move |s: &mut State, _| {
		if s.generation != generation {
			return false;
		}
		s.outbound = Some(outbound);
		true
	});

	let mut inbound_open = true;
	while inbound_open {
		while let Ok(text) = inbound.try_recv() {
			if socket.send(Message::Text(text.into())).is_err() {
				break;
			}
		}
		let _ = socket.flush();
		match socket.read() {
			Ok(Message::Text(text)) => {
				handle.update_if(move |s: &mut State, _| {
					if s.generation != generation {
						return false;
					}
					s.on_frame(text.as_str());
					true
				});
			}
			Ok(Message::Close(_)) | Err(WsError::ConnectionClosed) => break,
			Ok(_) => {}
			Err(WsError::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {}
			Err(_) => break,
		}
		inbound_open = !matches!(inbound.try_recv(), Err(mpsc::TryRecvError::Disconnected));
		thread::sleep(Duration::from_millis(10));
	}
	handle.update_if(move |s: &mut State, _| {
		if s.generation != generation {
			return false;
		}
		s.status = Status::Offline;
		s.outbound = None;
		s.running = false;
		s.approvals.clear();
		s.error = Some("the connect server stopped; reopen the folder to restart it".into());
		true
	});
}

// ---------------------------------------------------------------------------
// Transcripts

fn text_field(value: &Value, key: &str) -> Option<String> {
	value.get(key).and_then(Value::as_str).map(str::to_string)
}

fn parse_sessions(result: Option<&Value>) -> Vec<Session> {
	let Some(Value::Array(items)) = result.and_then(|r| r.get("sessions")) else {
		return Vec::new();
	};
	items
		.iter()
		.filter_map(|item| {
			Some(Session {
				id: text_field(item, "id")?,
				path: text_field(item, "path").unwrap_or_default(),
				cwd: text_field(item, "cwd").unwrap_or_default(),
				name: text_field(item, "name"),
				preview: text_field(item, "preview").unwrap_or_default(),
				model: text_field(item, "model").unwrap_or_default(),
				messages: item
					.get("message_count")
					.and_then(Value::as_u64)
					.unwrap_or(0),
			})
		})
		.collect()
}

fn parse_transcript(result: Option<&Value>) -> Vec<Row> {
	let mut rows = Vec::new();
	let Some(Value::Array(messages)) = result.and_then(|r| r.get("messages")) else {
		return rows;
	};
	for message in messages {
		let user = text_field(message, "role").as_deref() == Some("user");
		let blocks: Vec<Value> = match message.get("content") {
			Some(Value::Array(blocks)) => blocks.clone(),
			Some(value) => vec![value.clone()],
			None => Vec::new(),
		};
		for block in blocks {
			match &block {
				Value::String(text) => rows.push(Row::Text {
					user,
					text: text.clone(),
					streaming: false,
				}),
				Value::Object(_) => {
					if let Some(text) = block.get("text").and_then(Value::as_str) {
						rows.push(Row::Text {
							user,
							text: text.to_string(),
							streaming: false,
						});
					} else if let Some(name) = block.get("name").and_then(Value::as_str) {
						rows.push(Row::Tool {
							name: name.to_string(),
							input: pretty(block.get("input").unwrap_or(&Value::Null)),
							output: None,
							error: false,
						});
					} else if let Some(content) = block.get("content") {
						rows.push(Row::Tool {
							name: "result".into(),
							input: String::new(),
							output: Some(pretty(content)),
							error: false,
						});
					}
				}
				_ => {}
			}
		}
	}
	rows
}

fn pretty(value: &Value) -> String {
	rune_json::to_string_pretty(value).unwrap_or_default()
}

fn apply_event(active: &mut Active, event: &Value) {
	let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
	match kind {
		"text_delta" => {
			let delta = event.get("text").and_then(Value::as_str).unwrap_or("");
			match active.rows.last_mut() {
				Some(Row::Text {
					user: false,
					text: buffer,
					..
				}) => buffer.push_str(delta),
				_ => active.rows.push(Row::Text {
					user: false,
					text: delta.to_string(),
					streaming: true,
				}),
			}
		}
		"tool_start" => active.rows.push(Row::Tool {
			name: text_field(event, "name").unwrap_or_else(|| "tool".into()),
			input: event.get("input").map(pretty).unwrap_or_default(),
			output: None,
			error: false,
		}),
		"tool_end" => {
			let open = active
				.rows
				.iter()
				.rposition(|row| matches!(row, Row::Tool { output: None, .. }));
			if let Some(Row::Tool { output, error, .. }) = open.map(|index| &mut active.rows[index])
			{
				*output = Some(text_field(event, "output").unwrap_or_default());
				*error = event.get("error").and_then(Value::as_bool) == Some(true);
			}
		}
		"notice" => active.rows.push(Row::Info {
			text: text_field(event, "text").unwrap_or_default(),
			error: false,
		}),
		"verification" => {
			let ok = event.get("ok").and_then(Value::as_bool) == Some(true);
			let skipped = event.get("skipped").and_then(Value::as_bool) == Some(true);
			let mark = if ok {
				"✓ "
			} else if skipped {
				"· "
			} else {
				"✗ "
			};
			active.rows.push(Row::Info {
				text: format!("{mark}{}", text_field(event, "summary").unwrap_or_default()),
				error: !ok && !skipped,
			});
		}
		"compaction" => {
			let removed = event.get("removed").and_then(Value::as_u64).unwrap_or(0);
			active.rows.push(Row::Info {
				text: format!("compacted {removed} message(s)"),
				error: false,
			});
		}
		_ => {}
	}
}

fn finish_streaming(active: &mut Active, text: &str) {
	for row in &mut active.rows {
		if let Row::Text { streaming, .. } = row {
			*streaming = false;
		}
	}
	if !text.is_empty()
		&& let Some(Row::Text {
			user: false,
			text: buffer,
			..
		}) = active.rows.last_mut()
		&& buffer.is_empty()
	{
		*buffer = text.to_string();
	}
}

// ---------------------------------------------------------------------------
// View

fn button(key: &'static str, label: &'static str, primary: bool, t: &tok::Theme) -> El {
	let accent = accent(0, true);
	let (fill, hover, press, ink) = if primary {
		(
			accent,
			accent.brightness(1.08),
			accent.brightness(0.92),
			t.bg,
		)
	} else {
		(t.bg, t.hover, t.press, t.text)
	};
	el().key(key)
		.role("button")
		.label(label)
		.focusable(true)
		.focus_on_press()
		.press_on_return()
		.cursor(Cursor::Pointer)
		.h(32.0)
		.px(12.0)
		.center()
		.radius(radius::SM)
		.fill(fill)
		.hover_fill(hover)
		.press_fill(press)
		.child(text(label).font(type_::LABEL).color(ink))
}

fn view(s: &State, _cx: &mut Cx<State>) -> El {
	let t = tok::theme(true);
	if s.status != Status::Online {
		return status_view(s, &t);
	}

	// Left: the sessions.
	let mut list = col().key("sessions").w_full().gap(4.0).px(8.0);
	list = list.child(
		el().key("new-session")
			.role("button")
			.label("New session")
			.focusable(true)
			.cursor(Cursor::Pointer)
			.w_full()
			.px(10.0)
			.py(9.0)
			.radius(radius::SM)
			.hover_fill(t.hover)
			.press_fill(t.press)
			.on_press(|s: &mut State| s.new_session())
			.child(
				text("＋ New session")
					.font(type_::BODY)
					.color(t.text_secondary),
			),
	);
	for (index, session) in s.sessions.iter().enumerate() {
		let selected = s
			.active
			.as_ref()
			.and_then(|active| active.session.as_ref())
			.is_some_and(|open| open.id == session.id);
		let title = session.name.clone().unwrap_or_else(|| {
			if session.preview.is_empty() {
				"(untitled)".to_string()
			} else {
				session.preview.clone()
			}
		});
		list = list.child(
			col()
				.key(format!("session-{index}"))
				.role("option")
				.focusable(true)
				.focus_selected(selected)
				.cursor(Cursor::Pointer)
				.w_full()
				.px(10.0)
				.py(8.0)
				.radius(radius::SM)
				.fill(if selected { t.hover } else { t.bg })
				.hover_fill(t.hover)
				.press_fill(t.press)
				.on_press(move |s: &mut State| s.open(index))
				.child(text(title).font(type_::BODY).color(t.text))
				.child(
					text(format!("{} messages · {}", session.messages, session.model))
						.font(type_::LABEL)
						.color(t.text_secondary),
				),
		);
	}
	let sidebar = col()
		.key("sidebar")
		.w(280.0)
		.h_full()
		.min_h(0.0)
		.border(1.0, t.separator)
		.child(
			row()
				.w_full()
				.gap(10.0)
				.center_y()
				.px(14.0)
				.py(14.0)
				.child(text("Harmus").font(type_::TITLE).color(t.text)),
		)
		.child(
			row().w_full().px(14.0).py(8.0).child(
				text(format!("{} · {}", folder_name(&s.cwd), s.info))
					.font(type_::LABEL)
					.color(t.text_secondary)
					.wrap(),
			),
		)
		.child(
			row().w_full().px(14.0).py(8.0).child(
				button("open-folder", "Open folder…", false, &t)
					.on_press(|s: &mut State, tx: &mut Tx| s.pick_folder(tx)),
			),
		)
		.child(
			col()
				.key("session-list")
				.w_full()
				.grow(1.0)
				.min_h(0.0)
				.scroll(ScrollSpec::default())
				.child(list),
		);

	// Right: error, approval, transcript, composer.
	let mut main = col().key("main").w_full().h_full().min_h(0.0);
	if let Some(error) = &s.error {
		main = main.child(
			row()
				.key("error")
				.role("button")
				.label("Dismiss error")
				.cursor(Cursor::Pointer)
				.w_full()
				.px(16.0)
				.py(10.0)
				.fill(Color {
					r: 0.16,
					g: 0.0,
					b: 0.0,
					a: 1.0,
				})
				.on_press(|s: &mut State| s.error = None)
				.child(text(error.clone()).font(type_::BODY).color(Color {
					r: 1.0,
					g: 0.7,
					b: 0.7,
					a: 1.0,
				})),
		);
	}
	if let Some(approval) = s.approvals.first() {
		main = main.child(
			row()
				.key("approval")
				.w_full()
				.gap(12.0)
				.center_y()
				.px(16.0)
				.py(10.0)
				.fill(Color {
					r: 0.11,
					g: 0.11,
					b: 0.0,
					a: 1.0,
				})
				.child(
					col()
						.grow(1.0)
						.min_w(0.0)
						.child(
							text(format!(
								"Run this command? ({}) {}",
								approval.detail, approval.reason
							))
							.font(type_::BODY)
							.color(t.text),
						)
						.child(
							text(approval.command.clone())
								.font(type_::MONO_CAPTION)
								.color(t.text_secondary)
								.wrap(),
						),
				)
				.child(button("allow", "Allow", true, &t).on_press(|s: &mut State| s.answer(true)))
				.child(button("deny", "Deny", false, &t).on_press(|s: &mut State| s.answer(false))),
		);
	}

	let mut transcript = col()
		.key("transcript-rows")
		.w_full()
		.gap(12.0)
		.px(24.0)
		.py(20.0);
	match &s.active {
		None => {
			transcript = transcript.child(
				text("Open a session on the left, or start a new one.")
					.font(type_::BODY)
					.color(t.text_secondary),
			)
		}
		Some(active) if active.rows.is_empty() => {
			transcript = transcript.child(
				text("Nothing here yet. Describe a task below.")
					.font(type_::BODY)
					.color(t.text_secondary),
			)
		}
		Some(active) => {
			for (index, row) in active.rows.iter().enumerate() {
				transcript = transcript.child(match row {
					Row::Text {
						user,
						text: body,
						streaming,
					} => {
						let label = if body.is_empty() && *streaming {
							"…".to_string()
						} else {
							body.clone()
						};
						el().key(format!("row-{index}"))
							.padding(8.0)
							.radius(radius::MD)
							.fill(if *user { t.hover } else { t.bg })
							.child(text(label).font(type_::BODY).color(t.text).wrap())
					}
					Row::Tool {
						name,
						input,
						output,
						error,
					} => {
						let mut tool = col()
							.key(format!("row-{index}"))
							.w_full()
							.px(12.0)
							.border(1.0, t.separator)
							.child(
								text(format!("{} {name}", if *error { "✗" } else { "●" }))
									.font(type_::LABEL)
									.color(if *error { t.text } else { t.text_secondary }),
							);
						if !input.is_empty() {
							tool = tool.child(
								text(input.clone())
									.font(type_::MONO_CAPTION)
									.color(t.text_secondary)
									.wrap(),
							);
						}
						if let Some(output) = output {
							tool = tool.child(
								text(output.clone())
									.font(type_::MONO_CAPTION)
									.color(t.text_secondary)
									.wrap(),
							);
						}
						tool
					}
					Row::Info { text: line, error } => {
						text(format!("{}{line}", if *error { "✗ " } else { "· " }))
							.key(format!("row-{index}"))
							.font(type_::LABEL)
							.color(t.text_secondary)
							.wrap()
					}
				});
			}
		}
	}
	main = main.child(
		col()
			.key("transcript")
			.w_full()
			.grow(1.0)
			.min_h(0.0)
			.scroll(ScrollSpec::stick_bottom())
			.child(transcript),
	);

	let placeholder = if s
		.active
		.as_ref()
		.is_some_and(|active| active.session.is_some())
	{
		"Continue this session"
	} else {
		"Describe a task"
	};
	let mut composer = row()
		.key("composer")
		.w_full()
		.gap(10.0)
		.center_y()
		.px(16.0)
		.py(12.0)
		.border(1.0, t.separator);
	composer = composer.child(
		text_input(&s.draft, type_::BODY)
			.key("draft")
			.label("Task")
			.placeholder(placeholder, t.text_secondary)
			.color(t.text)
			.min_h(44.0)
			.grow(1.0)
			.min_w(0.0)
			.px(10.0)
			.radius(radius::SM)
			.fill(t.card)
			.border(1.0, t.card_border)
			.on_edit(|s: &mut State| &mut s.draft)
			// Plain Return sends; Shift+Return inserts a newline.
			.on_submit(|s: &mut State, _| s.submit()),
	);
	composer = composer.child(
		button(
			"send",
			if s.running { "Working…" } else { "Send" },
			true,
			&t,
		)
		.on_press(|s: &mut State| s.submit()),
	);
	main = main.child(composer);

	row()
		.key("root")
		.w_full()
		.h_full()
		.fill(t.bg)
		.child(sidebar)
		.child(col().w_full().grow(1.0).min_w(0.0).h_full().child(main))
}

fn status_view(s: &State, t: &tok::Theme) -> El {
	let (title, detail) = match (&s.status, &s.error) {
		(Status::Offline, Some(error)) => ("Cannot start", error.clone()),
		(_, Some(error)) => ("Starting…", error.clone()),
		_ => (
			"Starting…",
			format!("Waiting for `{CLI} connect` in {}", s.cwd.display()),
		),
	};
	col()
		.key("status")
		.w_full()
		.h_full()
		.center()
		.gap(12.0)
		.fill(t.bg)
		.child(text("Harmus").font(type_::TITLE).color(t.text))
		.child(text(title).font(type_::BODY).color(t.text_secondary))
		.child(
			text(detail)
				.font(type_::MONO_CAPTION)
				.color(t.text_secondary)
				.wrap(),
		)
		.child(
			row()
				.w_full()
				.center()
				.gap(8.0)
				.child(button("retry", "Retry", true, t).on_press(|s: &mut State| s.start_server()))
				.child(
					button("open-folder", "Open folder…", false, t)
						.on_press(|s: &mut State, tx: &mut Tx| s.pick_folder(tx)),
				),
		)
		.child(
			text(format!(
				"The desktop app needs Harmus 1.1.2 or newer: {INSTALL}"
			))
			.font(type_::LABEL)
			.color(t.text_secondary),
		)
}

fn folder_name(path: &std::path::Path) -> String {
	path.file_name()
		.map(|name| name.to_string_lossy().into_owned())
		.unwrap_or_else(|| path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn empty_active() -> Active {
		Active {
			session: None,
			rows: Vec::new(),
			live_id: None,
		}
	}

	#[test]
	fn parse_sessions_keeps_items_that_have_an_id() {
		let value = json!({ "sessions": [
{ "id": "s1", "path": "/p", "name": "First", "message_count": 3 },
{ "path": "/p" }
] });
		let sessions = parse_sessions(Some(&value));
		assert_eq!(sessions.len(), 1);
		assert_eq!(sessions[0].id, "s1");
		assert_eq!(sessions[0].messages, 3);
		assert!(parse_sessions(None).is_empty());
	}

	#[test]
	fn parse_transcript_turns_blocks_into_rows() {
		let value = json!({ "messages": [
{ "role": "user", "content": "do it" },
{ "role": "assistant", "content": [
{ "text": "on it" },
{ "name": "bash", "input": { "command": "ls" } },
{ "content": "output" }
] }
] });
		let rows = parse_transcript(Some(&value));
		assert_eq!(rows.len(), 4);
		match &rows[0] {
			Row::Text {
				user: true,
				text,
				streaming,
			} => {
				assert_eq!(text, "do it");
				assert!(!streaming);
			}
			other => panic!("expected a user row, got {other:?}"),
		}
		match &rows[1] {
			Row::Text {
				user: false, text, ..
			} => assert_eq!(text, "on it"),
			other => panic!("expected an assistant row, got {other:?}"),
		}
		match &rows[2] {
			Row::Tool {
				name,
				input,
				output,
				..
			} => {
				assert_eq!(name, "bash");
				assert!(input.contains("ls"));
				assert!(output.is_none());
			}
			other => panic!("expected a tool row, got {other:?}"),
		}
		match &rows[3] {
			Row::Tool { name, output, .. } => {
				assert_eq!(name, "result");
				assert!(
					output
						.as_deref()
						.is_some_and(|text| text.contains("output"))
				);
			}
			other => panic!("expected a result row, got {other:?}"),
		}
	}

	#[test]
	fn text_deltas_append_to_the_streaming_row_only() {
		let mut active = empty_active();
		active.rows.push(Row::Text {
			user: true,
			text: "hi".into(),
			streaming: false,
		});
		apply_event(&mut active, &json!({ "type": "text_delta", "text": "he" }));
		apply_event(&mut active, &json!({ "type": "text_delta", "text": "llo" }));
		assert_eq!(active.rows.len(), 2);
		match &active.rows[0] {
			Row::Text {
				user: true, text, ..
			} => assert_eq!(text, "hi"),
			other => panic!("the user row changed: {other:?}"),
		}
		match &active.rows[1] {
			Row::Text {
				user: false,
				text,
				streaming,
			} => {
				assert_eq!(text, "hello");
				assert!(streaming);
			}
			other => panic!("expected the reply row, got {other:?}"),
		}
	}

	#[test]
	fn tool_end_fills_the_last_open_call() {
		let mut active = empty_active();
		apply_event(
			&mut active,
			&json!({ "type": "tool_start", "name": "bash", "input": { "command": "ls" } }),
		);
		apply_event(
			&mut active,
			&json!({ "type": "tool_end", "output": "done", "error": true }),
		);
		match &active.rows[0] {
			Row::Tool { output, error, .. } => {
				assert_eq!(output.as_deref(), Some("done"));
				assert!(error);
			}
			other => panic!("expected a tool row, got {other:?}"),
		}
	}

	#[test]
	fn finish_streaming_keeps_the_reply_it_is_given() {
		let mut active = empty_active();
		active.rows.push(Row::Text {
			user: false,
			text: "partial".into(),
			streaming: false,
		});
		finish_streaming(&mut active, "final");
		match &active.rows[0] {
			Row::Text { text, .. } => assert_eq!(text, "partial"),
			other => panic!("expected a reply row, got {other:?}"),
		}

		let mut empty = empty_active();
		empty.rows.push(Row::Text {
			user: false,
			text: "partial".into(),
			streaming: true,
		});
		finish_streaming(&mut empty, "final");
		match &empty.rows[0] {
			Row::Text {
				text, streaming, ..
			} => {
				assert_eq!(text, "partial");
				assert!(!streaming);
			}
			other => panic!("expected a reply row, got {other:?}"),
		}

		let mut blank = empty_active();
		blank.rows.push(Row::Text {
			user: false,
			text: String::new(),
			streaming: true,
		});
		finish_streaming(&mut blank, "final");
		match &blank.rows[0] {
			Row::Text { text, .. } => assert_eq!(text, "final"),
			other => panic!("expected a reply row, got {other:?}"),
		}
	}
}
