//! Talks to a language server: a program that is told what is in the open files and says what is wrong
//! with them. One thread writes to it and one reads from it, so nothing here makes the caller wait.

mod about;
mod edits;
mod items;
mod text;
mod uri;

pub use about::{Call, Calls, Location};
pub use edits::{Edits, Fix, TextEdits};
pub use items::{Item, ItemKind, Items, Span};
pub use uri::{from_uri, to_uri};

use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use codecraft_text::Rope;
use serde_json::{Value, json};

/// What the ids of our requests start with.
const ITEMS: &str = "items";
const ITEM: &str = "item";
const HOVER: &str = "hover";
const CALLS: &str = "calls";
const PLACES: &str = "places";
const FIXES: &str = "fixes";
const FIX: &str = "fix";
const RUN: &str = "run";
const FORMAT: &str = "format";
const NAME: &str = "name";
const RENAME: &str = "rename";
/// Larger messages than this can only be a mistake.
const MAX_MESSAGE: usize = 256 * 1024 * 1024;
/// How long a server gets to stop by itself.
const STOP_TIME: Duration = Duration::from_secs(3);
/// How much of what a server writes to its error output is kept, to say why it stopped.
const MAX_ERROR: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
    /// Too small to list, such as code that isn't used.
    Hint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Lines, and columns in UTF-16 units, both from 0.
    pub start: (u32, u32),
    pub end: (u32, u32),
    pub severity: Severity,
    pub message: String,
    /// Who found it and what they call it, such as `ts 2304`.
    pub source: String,
    /// The code there isn't used.
    pub unused: bool,
    /// As the server wrote it, to ask for fixes with.
    pub raw: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// What it can do.
    Ready(Can),
    /// The answer to [`Client::complete`], or `None` when it couldn't be answered.
    Items(u64, Option<Items>),
    /// The answer to [`Client::resolve`].
    Item(u64, Box<Item>),
    /// The answer to [`Client::hover`], as Markdown.
    Hover(u64, Option<String>),
    /// The answer to [`Client::calls`].
    Calls(u64, Option<Calls>),
    /// The answer to [`Client::definition`] or [`Client::usages`], or `None` when it couldn't be answered.
    Places(u64, Option<Vec<Location>>),
    /// The answer to [`Client::fixes`].
    Fixes(u64, Vec<Fix>),
    /// The answer to [`Client::resolve_fix`], or why there is none.
    Fix(u64, Result<Box<Fix>, String>),
    /// What [`Client::run`] asked for is done, or why not.
    Ran(u64, Result<(), String>),
    /// The answer to [`Client::format`]. `Ok(None)` when the server doesn't format this file.
    Formatted(u64, Result<Option<TextEdits>, String>),
    /// The answer to [`Client::can_rename`]: where the name is, or `Ok(None)` to find it ourselves.
    Named(u64, Result<Option<Span>, String>),
    /// The answer to [`Client::rename`].
    Renamed(u64, Result<Edits, String>),
    /// The server wants this changed. It waits for [`Client::applied`] with the same value.
    Apply(Value, Edits),
    /// Everything wrong with a file, in place of what was known before.
    Problems(PathBuf, Vec<Problem>),
    /// What the server is busy with.
    Busy(Option<String>),
    /// Something the user should know.
    Message(String),
    /// It is gone without being asked to, and why.
    Stopped(String),
}

/// What a server can do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Can {
    pub completes: Completes,
    pub hover: bool,
    /// Tell the parameters of a call, and the characters to ask after.
    pub calls: Option<String>,
    pub definition: bool,
    pub usages: bool,
    pub fixes: bool,
    /// It works a fix out once it is picked.
    pub fixes_later: bool,
    /// What it can run for a fix.
    pub commands: Vec<String>,
    pub format: bool,
    /// Format only a part of a file.
    pub format_part: bool,
    pub rename: bool,
    /// Say whether something can get another name.
    pub can_rename: bool,
}

/// What a server can do to complete names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Completes {
    pub names: bool,
    /// It tells more about one when asked.
    pub more: bool,
    /// Characters to ask after, apart from names.
    pub after: String,
}

type Events = Arc<dyn Fn(Event) + Send + Sync>;

pub struct Setup {
    pub command: Command,
    pub root: PathBuf,
    /// For the first message.
    pub options: Value,
    /// What the server gets when it asks for its settings.
    pub settings: Value,
}

enum Out {
    /// Goes out at once.
    Message(Value),
    /// The server is ready for everything else. Says whether it takes only whole texts.
    Ready(bool),
    Open(PathBuf, &'static str, u64, Rope),
    Change(PathBuf, u64, Rope),
    Save(PathBuf),
    Close(PathBuf),
    Files(BTreeSet<PathBuf>),
    /// A request, by its id.
    Ask(String, &'static str, Value),
    Cancel(String),
    Stop,
}

/// A running server. It is asked to stop when this is dropped.
pub struct Client {
    out: mpsc::Sender<Out>,
    stopping: Arc<AtomicBool>,
    asked: AtomicU64,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        self.send(Out::Stop);
    }
}

impl Client {
    pub fn start(mut setup: Setup, events: impl Fn(Event) + Send + Sync + 'static) -> std::io::Result<Client> {
        let command = setup.command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn()?;
        let missing = || std::io::Error::other("no connection to the server");
        let stdin = child.stdin.take().ok_or_else(missing)?;
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let stderr = child.stderr.take().ok_or_else(missing)?;
        let child = Arc::new(Mutex::new(child));
        let (out, queue) = mpsc::channel();
        let stopping = Arc::new(AtomicBool::new(false));
        let errors = Arc::new(Mutex::new(String::new()));

        let uri = to_uri(&setup.root);
        let name = setup.root.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let folders = json!([{ "uri": uri, "name": name }]);
        let first = json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "initialize",
            "params": {
                // It stops by itself when the app is gone.
                "processId": std::process::id(),
                "clientInfo": { "name": "CodeCraft" },
                "rootUri": uri,
                "workspaceFolders": folders,
                "initializationOptions": setup.options,
                "capabilities": {
                    "general": { "positionEncodings": ["utf-16"] },
                    "workspace": {
                        "applyEdit": true,
                        "workspaceEdit": { "documentChanges": true },
                        "executeCommand": {},
                        "configuration": true,
                        "workspaceFolders": true,
                        "didChangeConfiguration": { "dynamicRegistration": true },
                        "didChangeWatchedFiles": { "dynamicRegistration": true }
                    },
                    "textDocument": {
                        "completion": {
                            "contextSupport": true,
                            "completionItem": {
                                "snippetSupport": true,
                                "insertReplaceSupport": true,
                                "labelDetailsSupport": true,
                                "deprecatedSupport": true,
                                "tagSupport": { "valueSet": [1] },
                                "documentationFormat": ["markdown", "plaintext"],
                                "resolveSupport": { "properties": ["documentation", "detail", "additionalTextEdits"] }
                            },
                            "completionItemKind": { "valueSet": (1..=25).collect::<Vec<u8>>() },
                            "completionList": { "itemDefaults": ["editRange", "insertTextFormat", "data"] }
                        },
                        "hover": { "contentFormat": ["markdown", "plaintext"] },
                        "signatureHelp": {
                            "contextSupport": true,
                            "signatureInformation": {
                                "documentationFormat": ["markdown", "plaintext"],
                                "parameterInformation": { "labelOffsetSupport": true },
                                "activeParameterSupport": true
                            }
                        },
                        "definition": { "linkSupport": true },
                        "references": {},
                        "codeAction": {
                            "isPreferredSupport": true,
                            "disabledSupport": true,
                            "dataSupport": true,
                            "resolveSupport": { "properties": ["edit", "command"] },
                            "codeActionLiteralSupport": { "codeActionKind": { "valueSet": ["quickfix", "refactor", "refactor.rewrite", "source", "source.fixAll"] } }
                        },
                        "formatting": {},
                        "rangeFormatting": {},
                        "rename": { "prepareSupport": true, "prepareSupportDefaultBehavior": 1 },
                        "synchronization": { "didSave": true },
                        "publishDiagnostics": { "relatedInformation": true, "versionSupport": true, "tagSupport": { "valueSet": [1, 2] }, "dataSupport": true }
                    },
                    "window": { "workDoneProgress": true }
                }
            }
        });
        let _ = out.send(Out::Message(first));
        let killer = child.clone();
        std::thread::spawn(move || {
            Writer::new(stdin).run(&queue);
            stop(&killer);
        });
        let kept = errors.clone();
        std::thread::spawn(move || keep_errors(stderr, &kept));
        let reader = Reader {
            out: out.clone(),
            events: Arc::new(events),
            settings: setup.settings,
            folders,
            progress: Vec::new(),
        };
        let stopped = stopping.clone();
        std::thread::spawn(move || {
            let events = reader.events.clone();
            let why = reader.run(BufReader::new(stdout));
            stop(&child);
            if !stopped.load(Ordering::Relaxed) {
                let errors = errors.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let last = errors.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
                events(Event::Stopped(why.unwrap_or_else(|| last.trim().chars().take(300).collect())));
            }
        });
        Ok(Client {
            out,
            stopping,
            asked: AtomicU64::new(0),
        })
    }

    fn send(&self, out: Out) {
        // The other end is only gone once the server is.
        let _ = self.out.send(out);
    }

    /// `language` is the server's name for it. `revision` goes up with every change.
    pub fn open(&self, path: &Path, language: &'static str, revision: u64, text: Rope) {
        self.send(Out::Open(path.to_path_buf(), language, revision, text));
    }

    pub fn change(&self, path: &Path, revision: u64, text: Rope) {
        self.send(Out::Change(path.to_path_buf(), revision, text));
    }

    pub fn saved(&self, path: &Path) {
        self.send(Out::Save(path.to_path_buf()));
    }

    pub fn close(&self, path: &Path) {
        self.send(Out::Close(path.to_path_buf()));
    }

    fn ask(&self, what: &str, method: &'static str, params: Value) -> u64 {
        let id = self.asked.fetch_add(1, Ordering::Relaxed) + 1;
        self.send(Out::Ask(format!("{what} {id}"), method, params));
        id
    }

    /// Ask what can stand at a place (a line, and a column in UTF-16 units), after `typed` if that is what
    /// the question is about. Returns the number the answer comes with.
    pub fn complete(&self, path: &Path, at: (u32, u32), typed: Option<char>) -> u64 {
        let context = match typed {
            Some(c) => json!({ "triggerKind": 2, "triggerCharacter": c }),
            None => json!({ "triggerKind": 1 }),
        };
        let mut params = place(path, at);
        params["context"] = context;
        self.ask(ITEMS, "textDocument/completion", params)
    }

    /// The answer to an earlier [`Client::complete`] is no longer needed.
    pub fn forget(&self, id: u64) {
        self.send(Out::Cancel(format!("{ITEMS} {id}")));
    }

    /// Ask for everything about an item: its documentation and the import it needs.
    pub fn resolve(&self, item: &Item) -> u64 {
        self.ask(ITEM, "completionItem/resolve", item.raw.clone())
    }

    /// Ask what is known about the name at a place.
    pub fn hover(&self, path: &Path, at: (u32, u32)) -> u64 {
        self.ask(HOVER, "textDocument/hover", place(path, at))
    }

    /// Ask for the parameters of the call around a place. `again` when they are on screen already.
    pub fn calls(&self, path: &Path, at: (u32, u32), typed: Option<char>, again: bool) -> u64 {
        let mut params = place(path, at);
        params["context"] = match typed {
            Some(c) => json!({ "triggerKind": 2, "triggerCharacter": c, "isRetrigger": again }),
            None => json!({ "triggerKind": if again { 3 } else { 1 }, "isRetrigger": again }),
        };
        self.ask(CALLS, "textDocument/signatureHelp", params)
    }

    /// Ask where the name at a place is defined.
    pub fn definition(&self, path: &Path, at: (u32, u32)) -> u64 {
        self.ask(PLACES, "textDocument/definition", place(path, at))
    }

    /// Ask where the name at a place is used.
    pub fn usages(&self, path: &Path, at: (u32, u32)) -> u64 {
        let mut params = place(path, at);
        params["context"] = json!({ "includeDeclaration": false });
        self.ask(PLACES, "textDocument/references", params)
    }

    /// Ask what can be done to the code in a range about some problems there, as the server wrote them.
    /// `only` one kind of fix if that is all that's wanted.
    pub fn fixes(&self, path: &Path, at: Span, problems: &[Value], only: Option<&str>) -> u64 {
        let mut context = json!({ "diagnostics": problems, "triggerKind": 1 });
        if let Some(only) = only {
            context["only"] = json!([only]);
        }
        let params = json!({ "textDocument": { "uri": to_uri(path) }, "range": range(at), "context": context });
        self.ask(FIXES, "textDocument/codeAction", params)
    }

    /// Ask for the changes a fix makes.
    pub fn resolve_fix(&self, fix: &Fix) -> u64 {
        self.ask(FIX, "codeAction/resolve", fix.raw.clone())
    }

    /// Let the server do something. What it changes comes as [`Event::Apply`].
    pub fn run(&self, name: &str, arguments: &Value) -> u64 {
        self.ask(RUN, "workspace/executeCommand", json!({ "command": name, "arguments": arguments }))
    }

    /// Whether what came with [`Event::Apply`] was changed.
    pub fn applied(&self, id: Value, applied: bool) {
        self.send(Out::Message(json!({ "jsonrpc": "2.0", "id": id, "result": { "applied": applied } })));
    }

    /// Ask for the changes that format a file, or only `part` of it. `tab` is how wide an indent is, and
    /// `spaces` whether it is made of them.
    pub fn format(&self, path: &Path, part: Option<Span>, tab: usize, spaces: bool) -> u64 {
        let mut params = json!({ "textDocument": { "uri": to_uri(path) }, "options": { "tabSize": tab, "insertSpaces": spaces } });
        match part {
            Some(part) => {
                params["range"] = range(part);
                self.ask(FORMAT, "textDocument/rangeFormatting", params)
            }
            None => self.ask(FORMAT, "textDocument/formatting", params),
        }
    }

    /// Ask whether the name at a place can be changed.
    pub fn can_rename(&self, path: &Path, at: (u32, u32)) -> u64 {
        self.ask(NAME, "textDocument/prepareRename", place(path, at))
    }

    /// Ask for the changes that give the name at a place another one, everywhere.
    pub fn rename(&self, path: &Path, at: (u32, u32), name: &str) -> u64 {
        let mut params = place(path, at);
        params["newName"] = json!(name);
        self.ask(RENAME, "textDocument/rename", params)
    }

    /// Files that were made, written or deleted.
    pub fn files_changed(&self, paths: &BTreeSet<PathBuf>) {
        if !paths.is_empty() {
            self.send(Out::Files(paths.clone()));
        }
    }
}

/// A line and a column in UTF-16 units, the way servers are told.
fn place(path: &Path, (line, character): (u32, u32)) -> Value {
    json!({ "textDocument": { "uri": to_uri(path) }, "position": { "line": line, "character": character } })
}

fn range((start, end): Span) -> Value {
    let at = |(line, character): (u32, u32)| json!({ "line": line, "character": character });
    json!({ "start": at(start), "end": at(end) })
}

/// Give the server a moment to stop, then make it.
fn stop(child: &Mutex<Child>) {
    let gone = || child.lock().unwrap_or_else(PoisonError::into_inner).try_wait().is_ok_and(|s| s.is_some());
    for _ in 0..STOP_TIME.as_millis() / 50 {
        if gone() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = child.kill();
    let _ = child.wait();
}

/// Read the error output, which would block the server when it is full, and keep the end of it.
fn keep_errors(mut from: impl Read, kept: &Mutex<String>) {
    let mut buffer = [0; 4096];
    while let Ok(len @ 1..) = from.read(&mut buffer) {
        let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.push_str(&String::from_utf8_lossy(&buffer[..len]));
        let extra = kept.len().saturating_sub(MAX_ERROR);
        let extra = (extra..=kept.len()).find(|i| kept.is_char_boundary(*i)).unwrap_or(0);
        kept.drain(..extra);
    }
}

struct Writer<W> {
    to: W,
    /// What the server was told is in each open file.
    open: HashMap<PathBuf, String>,
    whole: bool,
}

impl Writer<ChildStdin> {
    fn new(to: ChildStdin) -> Writer<ChildStdin> {
        Writer {
            to,
            open: HashMap::new(),
            whole: false,
        }
    }
}

impl<W: Write> Writer<W> {
    fn run(mut self, queue: &mpsc::Receiver<Out>) {
        let mut waiting = Some(Vec::new());
        while let Ok(out) = queue.recv() {
            let sent = match (out, &mut waiting) {
                (Out::Message(message), _) => self.write(&message),
                (Out::Stop, _) => {
                    let _ = self.write(&json!({ "jsonrpc": "2.0", "id": "stop", "method": "shutdown" }));
                    let _ = self.write(&json!({ "jsonrpc": "2.0", "method": "exit" }));
                    return;
                }
                (Out::Ready(whole), _) => {
                    self.whole = whole;
                    waiting.take().unwrap_or_default().into_iter().try_for_each(|out| self.tell(out))
                }
                (out, Some(waiting)) => {
                    waiting.push(out);
                    Ok(())
                }
                (out, None) => self.tell(out),
            };
            if sent.is_err() {
                return;
            }
        }
    }

    fn write(&mut self, message: &Value) -> std::io::Result<()> {
        let text = message.to_string();
        write!(self.to, "Content-Length: {}\r\n\r\n{text}", text.len())?;
        self.to.flush()
    }

    fn notify(&mut self, method: &str, params: Value) -> std::io::Result<()> {
        self.write(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    fn tell(&mut self, out: Out) -> std::io::Result<()> {
        match out {
            Out::Open(path, language, version, text) => {
                let text = text.to_string();
                let document = json!({ "uri": to_uri(&path), "languageId": language, "version": version, "text": text });
                self.open.insert(path, text);
                self.notify("textDocument/didOpen", json!({ "textDocument": document }))
            }
            Out::Change(path, version, text) => {
                let Some(old) = self.open.get_mut(&path) else { return Ok(()) };
                let text = text.to_string();
                let change = if self.whole { json!({ "text": text }) } else { text::change(old, &text) };
                *old = text;
                let document = json!({ "uri": to_uri(&path), "version": version });
                self.notify("textDocument/didChange", json!({ "textDocument": document, "contentChanges": [change] }))
            }
            Out::Save(path) => self.notify("textDocument/didSave", json!({ "textDocument": { "uri": to_uri(&path) } })),
            Out::Close(path) => {
                self.open.remove(&path);
                self.notify("textDocument/didClose", json!({ "textDocument": { "uri": to_uri(&path) } }))
            }
            Out::Files(paths) => {
                // A file that is there may be new or not, so it is reported as both.
                let kinds = |path: &PathBuf| if path.exists() { vec![1, 2] } else { vec![3] };
                let change = |path: &PathBuf| {
                    let uri = to_uri(path);
                    kinds(path).into_iter().map(move |kind| json!({ "uri": uri, "type": kind }))
                };
                let changes: Vec<Value> = paths.iter().flat_map(change).collect();
                self.notify("workspace/didChangeWatchedFiles", json!({ "changes": changes }))
            }
            Out::Ask(id, method, params) => self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })),
            Out::Cancel(id) => self.notify("$/cancelRequest", json!({ "id": id })),
            Out::Message(_) | Out::Ready(_) | Out::Stop => Ok(()),
        }
    }
}

struct Reader {
    out: mpsc::Sender<Out>,
    events: Events,
    settings: Value,
    folders: Value,
    /// What the server is busy with: its id for it, a title and a detail.
    progress: Vec<(Value, String, String)>,
}

impl Reader {
    /// Returns why, when the server can't be used.
    fn run(mut self, mut from: impl BufRead) -> Option<String> {
        while let Some(mut message) = read(&mut from) {
            let id = message.get("id").cloned();
            let params = &message["params"];
            match (message["method"].as_str(), id) {
                (Some("workspace/applyEdit"), Some(id)) => (self.events)(Event::Apply(id, edits::edits(&params["edit"]))),
                (Some(method), Some(id)) => {
                    let answer = match self.answer(method, params) {
                        Some(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                        None => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "not supported" } }),
                    };
                    let _ = self.out.send(Out::Message(answer));
                }
                (Some(method), None) => self.hear(method, params),
                (None, Some(id)) if id == 0 => {
                    if let Some(error) = message.get("error") {
                        return Some(text_of(&error["message"]));
                    }
                    self.ready(&message["result"]["capabilities"]);
                }
                (None, Some(Value::String(id))) => self.answered(&id, &mut message),
                (None, _) => {}
            }
        }
        None
    }

    /// Something we asked was answered.
    fn answered(&self, id: &str, message: &mut Value) {
        let Some((what, id)) = id.split_once(' ').and_then(|(what, id)| Some((what, id.parse().ok()?))) else {
            return;
        };
        // Either a result or why there is none.
        let known = || message.get("result").map_or_else(|| Err(why(&message["error"]["message"])), Ok);
        match what {
            FIXES => {
                let list = message["result"].take();
                let list = if let Value::Array(list) = list { list } else { Vec::new() };
                return (self.events)(Event::Fixes(id, list.into_iter().filter_map(edits::fix).collect()));
            }
            FIX => {
                let fix = known().and_then(|r| edits::fix(r.clone()).ok_or_else(String::new));
                return (self.events)(Event::Fix(id, fix.map(Box::new)));
            }
            RUN => return (self.events)(Event::Ran(id, known().map(|_| ()))),
            FORMAT => {
                let edits = known().map(|r| r.is_array().then(|| edits::text_edits(r)));
                return (self.events)(Event::Formatted(id, edits));
            }
            NAME => return (self.events)(Event::Named(id, known().and_then(edits::renamed))),
            RENAME => return (self.events)(Event::Renamed(id, known().map(edits::edits))),
            _ => {}
        }
        let result = message.get_mut("result").map(Value::take);
        match (what, result) {
            (ITEMS, result) => (self.events)(Event::Items(id, result.map(items::items))),
            (ITEM, Some(result)) if result.is_object() => (self.events)(Event::Item(id, Box::new(items::item(result, None)))),
            (HOVER, result) => (self.events)(Event::Hover(id, result.as_ref().and_then(about::hover))),
            (CALLS, result) => (self.events)(Event::Calls(id, result.as_ref().and_then(about::calls))),
            (PLACES, result) => (self.events)(Event::Places(id, result.as_ref().map(about::locations))),
            _ => {}
        }
    }

    fn ready(&self, capabilities: &Value) {
        let notify = |method: &str, params: Value| {
            let _ = self.out.send(Out::Message(json!({ "jsonrpc": "2.0", "method": method, "params": params })));
        };
        notify("initialized", json!({}));
        notify("workspace/didChangeConfiguration", json!({ "settings": self.settings }));
        let sync = &capabilities["textDocumentSync"];
        let kind = sync.as_u64().or_else(|| sync["change"].as_u64());
        let _ = self.out.send(Out::Ready(kind == Some(1)));
        let completes = &capabilities["completionProvider"];
        let characters = |from: &Value, key: &str| -> String {
            let all = from[key].as_array().into_iter().flatten();
            all.filter_map(Value::as_str).collect()
        };
        let calls = &capabilities["signatureHelpProvider"];
        let can = |name: &str| capabilities[name] == true || capabilities[name].is_object();
        (self.events)(Event::Ready(Can {
            completes: Completes {
                names: completes.is_object(),
                more: completes["resolveProvider"] == true,
                after: characters(completes, "triggerCharacters"),
            },
            hover: can("hoverProvider"),
            calls: calls
                .is_object()
                .then(|| characters(calls, "triggerCharacters") + &characters(calls, "retriggerCharacters")),
            definition: can("definitionProvider"),
            usages: can("referencesProvider"),
            fixes: can("codeActionProvider"),
            fixes_later: capabilities["codeActionProvider"]["resolveProvider"] == true,
            commands: {
                let all = capabilities["executeCommandProvider"]["commands"].as_array().into_iter().flatten();
                all.map(text_of).collect()
            },
            format: can("documentFormattingProvider"),
            format_part: can("documentRangeFormattingProvider"),
            rename: can("renameProvider"),
            can_rename: capabilities["renameProvider"]["prepareProvider"] == true,
        }));
    }

    /// Answer a request. `None` when it isn't a known one.
    fn answer(&self, method: &str, params: &Value) -> Option<Value> {
        match method {
            "workspace/configuration" => {
                let items = params["items"].as_array().into_iter().flatten();
                Some(items.map(|i| setting(&self.settings, i["section"].as_str().unwrap_or_default())).collect())
            }
            "workspace/workspaceFolders" => Some(self.folders.clone()),
            "client/registerCapability" | "client/unregisterCapability" | "window/workDoneProgress/create" | "window/showMessageRequest" => Some(Value::Null),
            _ => None,
        }
    }

    fn hear(&mut self, method: &str, params: &Value) {
        match method {
            "textDocument/publishDiagnostics" => {
                if let Some(path) = params["uri"].as_str().and_then(from_uri) {
                    let list = params["diagnostics"].as_array().into_iter().flatten();
                    (self.events)(Event::Problems(path, list.filter_map(problem).collect()));
                }
            }
            "window/showMessage" if params["type"] == 1 => (self.events)(Event::Message(text_of(&params["message"]))),
            "$/progress" => {
                let (token, value) = (&params["token"], &params["value"]);
                let known = self.progress.iter().position(|p| p.0 == *token);
                let detail = text_of(&value["message"]);
                match (value["kind"].as_str(), known) {
                    (Some("begin"), None) => self.progress.push((token.clone(), text_of(&value["title"]), detail)),
                    (Some("report"), Some(i)) => self.progress[i].2 = detail,
                    (Some("end"), Some(i)) => {
                        self.progress.remove(i);
                    }
                    _ => return,
                }
                let text = self.progress.last().map(|(_, title, detail)| format!("{title} {detail}").trim().to_owned());
                (self.events)(Event::Busy(text));
            }
            _ => {}
        }
    }
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// The part of an error that is about the user's question, on one line.
fn why(message: &Value) -> String {
    let text = text_of(message);
    let text = text.split_once("failed with message: ").map_or(text.as_str(), |t| t.1);
    text.lines().next().unwrap_or_default().trim().chars().take(200).collect()
}

/// `a.b` in the settings, or all of them for an empty name.
fn setting(settings: &Value, section: &str) -> Value {
    let mut parts = section.split('.').filter(|p| !p.is_empty());
    parts.try_fold(settings, |at, part| at.get(part)).cloned().unwrap_or(Value::Null)
}

/// The next message, or `None` at the end or when it makes no sense.
fn read(from: &mut impl BufRead) -> Option<Value> {
    let mut len = None;
    loop {
        let mut line = String::new();
        if from.read_line(&mut line).ok()? == 0 {
            return None;
        }
        match line.trim_end() {
            "" if len.is_some() => break,
            line => {
                // Anything else is another header, or a stray line of output.
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    len = value.trim().parse::<usize>().ok().filter(|l| *l <= MAX_MESSAGE);
                }
            }
        }
    }
    let mut body = vec![0; len?];
    from.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn problem(value: &Value) -> Option<Problem> {
    let place = |at: &Value| Some((at["line"].as_u64()? as u32, at["character"].as_u64()? as u32));
    let code = match &value["code"] {
        Value::String(code) => code.clone(),
        Value::Number(code) => code.to_string(),
        _ => String::new(),
    };
    Some(Problem {
        start: place(&value["range"]["start"])?,
        end: place(&value["range"]["end"])?,
        severity: match value["severity"].as_u64() {
            Some(2) => Severity::Warning,
            Some(3) => Severity::Info,
            Some(4) => Severity::Hint,
            _ => Severity::Error,
        },
        message: text_of(&value["message"]).trim().to_owned(),
        source: format!("{} {code}", text_of(&value["source"])).trim().to_owned(),
        unused: value["tags"].as_array().is_some_and(|t| t.contains(&json!(1))),
        raw: value.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn framed(messages: &[Value]) -> Vec<u8> {
        let frame = |m: &Value| format!("Content-Length: {}\r\nX: y\r\n\r\n{m}", m.to_string().len());
        messages.iter().map(frame).collect::<String>().into_bytes()
    }

    /// What a reader does with some messages: what it answers, and the events.
    fn hear(messages: &[Value]) -> (Vec<Value>, Vec<Event>, Option<String>) {
        let (out, answers) = mpsc::channel();
        let (tx, events) = mpsc::channel();
        let reader = Reader {
            out,
            events: Arc::new(move |e| {
                let _ = tx.send(e);
            }),
            settings: json!({ "a": { "b": 1 } }),
            folders: json!([]),
            progress: Vec::new(),
        };
        let why = reader.run(framed(messages).as_slice());
        let answers = answers.iter().filter_map(|o| if let Out::Message(m) = o { Some(m) } else { None });
        (answers.collect(), events.iter().collect(), why)
    }

    #[test]
    fn reads_problems_and_answers_questions() {
        let range = json!({ "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 5 } });
        let (answers, events, why) = hear(&[
            json!({ "id": 7, "method": "workspace/configuration", "params": { "items": [{ "section": "a.b" }, { "section": "x" }] } }),
            json!({ "id": "q", "method": "odd/request" }),
            json!({ "method": "textDocument/publishDiagnostics", "params": { "uri": "file:///C:/a%20b.ts", "diagnostics": [
                { "range": range, "severity": 2, "code": 6133, "source": "ts", "message": "Not used.", "tags": [1] },
                { "message": "no place" }
            ] } }),
        ]);
        assert_eq!(answers[0]["result"], json!([1, null]));
        assert_eq!((&answers[1]["id"], &answers[1]["error"]["code"]), (&json!("q"), &json!(-32601)));
        let Event::Problems(path, list) = &events[0] else {
            unreachable!("{events:?}")
        };
        assert!(path.ends_with("a b.ts"));
        assert_eq!(
            (list.len(), list[0].start, list[0].end, list[0].severity),
            (1, (1, 2), (1, 5), Severity::Warning)
        );
        assert_eq!((list[0].source.as_str(), list[0].unused), ("ts 6133", true));
        assert_eq!(why, None);
    }

    #[test]
    fn says_what_the_server_is_busy_with() {
        let progress = |value: Value| json!({ "method": "$/progress", "params": { "token": "t", "value": value } });
        let (_, events, _) = hear(&[
            progress(json!({ "kind": "begin", "title": "Indexing" })),
            progress(json!({ "kind": "report", "message": "3/9" })),
            progress(json!({ "kind": "end" })),
        ]);
        let busy = |text: &str| Event::Busy(Some(text.into()));
        assert_eq!(events, [busy("Indexing"), busy("Indexing 3/9"), Event::Busy(None)]);
    }

    #[test]
    fn answers_come_with_their_number() {
        let (_, events, _) = hear(&[
            json!({ "id": 0, "result": { "capabilities": {
                "completionProvider": { "resolveProvider": true, "triggerCharacters": [".", "<"] },
                "signatureHelpProvider": { "triggerCharacters": ["("] }, "hoverProvider": {}, "definitionProvider": true, "referencesProvider": false
            } } }),
            json!({ "id": "items 3", "result": [{ "label": "a" }] }),
            json!({ "id": "items 4", "error": { "code": -32800, "message": "cancelled" } }),
            json!({ "id": "item 5", "result": { "label": "a", "detail": "b" } }),
            json!({ "id": "hover 6", "result": null }),
            json!({ "id": "places 7", "result": [] }),
            json!({ "id": "places 8", "error": { "code": 1, "message": "no" } }),
            json!({ "id": "stop", "result": null }),
        ]);
        let [
            Event::Ready(can),
            Event::Items(3, Some(items)),
            Event::Items(4, None),
            Event::Item(5, item),
            Event::Hover(6, None),
            Event::Places(7, Some(_)),
            Event::Places(8, None),
        ] = events.as_slice()
        else {
            unreachable!("{events:?}")
        };
        assert_eq!((can.hover, can.definition, can.usages, can.calls.as_deref()), (true, true, false, Some("(")));
        let completes = &can.completes;
        assert_eq!((completes.names, completes.more, completes.after.as_str()), (true, true, ".<"));
        assert_eq!((items.list[0].label.as_str(), item.detail.as_str()), ("a", "b"));
    }

    #[test]
    fn says_why_something_did_not_work() {
        let failed = |id: &str, text: &str| json!({ "id": id, "error": { "code": 1, "message": text } });
        let (answers, events, _) = hear(&[
            failed(
                "name 1",
                "Request textDocument/prepareRename failed with message: You cannot rename this.\nat x",
            ),
            failed("rename 2", "no"),
            json!({ "id": "format 3", "result": null }),
            json!({ "id": "format 4", "result": [] }),
            json!({ "id": "fixes 5", "result": null }),
            json!({ "id": 9, "method": "workspace/applyEdit", "params": { "edit": {} } }),
        ]);
        let expected = [
            Event::Named(1, Err("You cannot rename this.".into())),
            Event::Renamed(2, Err("no".into())),
            Event::Formatted(3, Ok(None)),
            Event::Formatted(4, Ok(Some(Vec::new()))),
            Event::Fixes(5, Vec::new()),
            Event::Apply(json!(9), Edits::default()),
        ];
        assert_eq!(events, expected);
        assert!(answers.is_empty(), "the app answers once the changes are in");
    }

    #[test]
    fn a_server_that_cannot_start_says_why() {
        assert_eq!(hear(&[json!({ "id": 0, "error": { "code": 1, "message": "no" } })]).2, Some("no".into()));
    }

    #[test]
    fn files_wait_until_the_server_is_ready() {
        let (tx, rx) = mpsc::channel();
        let path = PathBuf::from(if cfg!(windows) { r"C:\a.py" } else { "/a.py" });
        tx.send(Out::Open(path.clone(), "python", 0, Rope::from_str("a\n"))).unwrap();
        tx.send(Out::Message(json!({ "method": "initialized" }))).unwrap();
        tx.send(Out::Ready(false)).unwrap();
        tx.send(Out::Change(path, 1, Rope::from_str("a\nb"))).unwrap();
        tx.send(Out::Stop).unwrap();
        let mut sent = Vec::new();
        let writer = Writer {
            to: &mut sent,
            open: HashMap::new(),
            whole: false,
        };
        writer.run(&rx);
        let mut from = sent.as_slice();
        let messages: Vec<Value> = std::iter::from_fn(|| read(&mut from)).collect();
        let methods: Vec<&str> = messages.iter().filter_map(|m| m["method"].as_str()).collect();
        assert_eq!(methods, ["initialized", "textDocument/didOpen", "textDocument/didChange", "shutdown", "exit"]);
        assert_eq!(messages[2]["params"]["contentChanges"][0]["text"], "b");
    }
}
