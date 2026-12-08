//! One program that is being debugged: from starting it, through every pause, to its end.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::{Client, Event};

/// How long the adapter has to get going, and then the program.
const START_TIME: Duration = Duration::from_secs(30);
/// What showed at the last pause stays this long, so a step doesn't flicker.
const LINGER: Duration = Duration::from_millis(200);
const MAX_FRAMES: usize = 200;

/// A program that the adapter wants started in a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub args: Vec<String>,
    /// Variables to set. The ones without a value have to go.
    pub env: Vec<(String, Option<String>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Resume,
    Over,
    Into,
    Out,
}

/// A call that hasn't returned yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    id: u64,
    pub name: String,
    /// `None` for code without a file.
    pub path: Option<PathBuf>,
    /// From 0.
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub kind: String,
}

/// Where the program is paused.
#[derive(Clone, Debug, Default)]
pub struct Pause {
    thread: u64,
    /// The innermost call first.
    pub frames: Vec<Frame>,
    /// The one that shows.
    pub picked: usize,
    pub variables: Vec<Variable>,
    /// Why there are none.
    pub error: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum News {
    /// The program is paused, and where is known.
    Paused,
    /// The debugger can't go on.
    Failed(String),
}

/// What an answer is for. The numbers say at which pause it was asked, as later answers are of no use.
enum Ask {
    Initialize,
    Launch,
    Stack(u32, u64),
    Scopes(u32, u64),
    Variables(u32, u64),
    Other,
}

pub struct Session {
    client: Client,
    events: mpsc::Receiver<Event>,
    asked: HashMap<u64, Ask>,
    launch: Value,
    /// Lines from 0.
    breakpoints: BTreeMap<PathBuf, Vec<usize>>,
    /// It takes breakpoints.
    ready: bool,
    since: Instant,
    thread: u64,
    /// Goes up whenever the program pauses or goes on.
    turn: u32,
    pause: Option<Pause>,
    /// The program went on from that pause.
    left: Option<Instant>,
    over: bool,
}

impl Session {
    /// Start an adapter and tell it what to debug. This waits until it wants the program started. `wake` is
    /// called from another thread when there is news.
    pub fn start(
        command: &mut Command,
        launch: Value,
        breakpoints: BTreeMap<PathBuf, Vec<usize>>,
        wake: impl Fn() + Send + 'static,
    ) -> Result<(Session, Start), String> {
        let (tx, rx) = mpsc::channel();
        let events = move |event| {
            let _ = tx.send(event);
            wake();
        };
        let client = Client::start(command, events).map_err(|e| format!("The debugger couldn't start: {e}"))?;
        Session::with(client, rx, launch, breakpoints)
    }

    fn with(client: Client, events: mpsc::Receiver<Event>, launch: Value, breakpoints: BTreeMap<PathBuf, Vec<usize>>) -> Result<(Session, Start), String> {
        let mut session = Session {
            client,
            events,
            asked: HashMap::new(),
            launch,
            breakpoints,
            ready: false,
            since: Instant::now(),
            thread: 1,
            turn: 0,
            pause: None,
            left: None,
            over: false,
        };
        let about = json!({
            "clientID": "codecraft",
            "clientName": "CodeCraft",
            "adapterID": session.launch["type"],
            "pathFormat": "path",
            "linesStartAt1": true,
            "columnsStartAt1": true,
            "supportsVariableType": true,
            "supportsRunInTerminalRequest": true,
        });
        session.ask(Ask::Initialize, "initialize", about);
        loop {
            let left = START_TIME.saturating_sub(session.since.elapsed());
            let Ok(event) = session.events.recv_timeout(left) else {
                return Err("The debugger didn't answer.".to_owned());
            };
            if let Event::Asked(number, command, arguments) = &event
                && command == "runInTerminal"
            {
                session.client.answer(*number, command, Ok(json!({})));
                session.since = Instant::now();
                return Ok((session, start(arguments)));
            }
            if let Some(News::Failed(why)) = session.take(event) {
                return Err(why);
            }
        }
    }

    fn ask(&mut self, what: Ask, command: &str, arguments: Value) {
        self.asked.insert(self.client.ask(command, arguments), what);
    }

    /// Take in what happened.
    pub fn tick(&mut self) -> Vec<News> {
        let events: Vec<Event> = self.events.try_iter().collect();
        let mut news: Vec<News> = events.into_iter().filter_map(|e| self.take(e)).collect();
        if !self.ready && !self.over && self.since.elapsed() > START_TIME {
            self.over = true;
            news.push(News::Failed("The program didn't connect to the debugger.".to_owned()));
        }
        news
    }

    fn take(&mut self, event: Event) -> Option<News> {
        match event {
            Event::Answer(number, answer) => {
                let what = self.asked.remove(&number)?;
                self.answered(what, answer)
            }
            Event::Told(name, body) => {
                self.told(&name, &body);
                None
            }
            Event::Asked(number, command, _) => {
                self.client.answer(number, &command, Err("not supported"));
                None
            }
            Event::Gone(_) if std::mem::replace(&mut self.over, true) => None,
            Event::Gone(why) if why.is_empty() => Some(News::Failed("The debugger stopped.".to_owned())),
            Event::Gone(why) => Some(News::Failed(format!("The debugger stopped: {why}"))),
        }
    }

    fn told(&mut self, name: &str, body: &Value) {
        match name {
            "initialized" => {
                self.ready = true;
                for (path, lines) in self.breakpoints.clone() {
                    self.send_breakpoints(&path, &lines);
                }
                self.ask(Ask::Other, "configurationDone", json!({}));
            }
            "thread" if body["reason"] == "started" && self.turn == 0 => self.thread = body["threadId"].as_u64().unwrap_or(1),
            "stopped" => {
                self.turn += 1;
                let thread = body["threadId"].as_u64().unwrap_or(self.thread);
                let arguments = json!({ "threadId": thread, "startFrame": 0, "levels": MAX_FRAMES });
                self.ask(Ask::Stack(self.turn, thread), "stackTrace", arguments);
            }
            "continued" => self.went_on(),
            "terminated" => {
                self.went_on();
                self.pause = None;
                self.over = true;
                // The program may wait for this.
                self.ask(Ask::Other, "disconnect", json!({}));
            }
            _ => {}
        }
    }

    fn answered(&mut self, what: Ask, answer: Result<Value, String>) -> Option<News> {
        let now = self.turn;
        match (what, answer) {
            (Ask::Initialize, Ok(_)) => {
                let launch = self.launch.take();
                self.ask(Ask::Launch, "launch", launch);
            }
            (Ask::Initialize | Ask::Launch, Err(why)) => {
                // It goes away next, which is no news then.
                return (!std::mem::replace(&mut self.over, true)).then_some(News::Failed(why));
            }
            (Ask::Stack(turn, thread), answer) if turn == now => {
                let body = answer.unwrap_or_default();
                let frames = body["stackFrames"].as_array().map(|f| f.iter().map(frame).collect());
                let old = self.pause.take().map(|p| p.variables).unwrap_or_default();
                self.pause = Some(Pause {
                    thread,
                    frames: frames.unwrap_or_default(),
                    variables: old,
                    ..Pause::default()
                });
                self.left = None;
                self.look();
                return Some(News::Paused);
            }
            (Ask::Scopes(turn, frame), answer) if turn == now => match answer {
                Ok(body) => {
                    let scope = body["scopes"].as_array().and_then(|s| s.first()).and_then(|s| s["variablesReference"].as_u64());
                    let arguments = json!({ "variablesReference": scope.unwrap_or_default() });
                    self.ask(Ask::Variables(turn, frame), "variables", arguments);
                }
                Err(why) => self.found(frame, Err(why)),
            },
            (Ask::Variables(turn, frame), answer) if turn == now => {
                self.found(frame, answer.map(|body| variables(&body)));
            }
            _ => {}
        }
        None
    }

    /// Keep the variables of a frame, if that is still the one that shows.
    fn found(&mut self, frame: u64, variables: Result<Vec<Variable>, String>) {
        if let Some(pause) = self.pause.as_mut().filter(|p| p.frames.get(p.picked).is_some_and(|f| f.id == frame)) {
            pause.error = variables.as_ref().err().cloned();
            pause.variables = variables.unwrap_or_default();
        }
    }

    /// Ask for the variables of the picked frame.
    fn look(&mut self) {
        if let Some(frame) = self.pause.as_ref().and_then(|p| p.frames.get(p.picked)).map(|f| f.id) {
            self.ask(Ask::Scopes(self.turn, frame), "scopes", json!({ "frameId": frame }));
        }
    }

    fn went_on(&mut self) {
        if self.left.is_none() {
            self.turn += 1;
            self.left = Some(Instant::now());
        }
    }

    /// Where the program is paused, or was until just now.
    pub fn pause(&self) -> Option<&Pause> {
        self.pause.as_ref().filter(|_| self.left.is_none_or(|l| l.elapsed() < LINGER))
    }

    /// When to call `tick` at the latest, also without news.
    pub fn waits(&self) -> Option<Duration> {
        if !self.ready && !self.over {
            return Some(Duration::from_secs(1));
        }
        let left = self.left.filter(|_| self.pause.is_some())?;
        Some(LINGER.saturating_sub(left.elapsed())).filter(|l| !l.is_zero())
    }

    pub fn is_paused(&self) -> bool {
        self.pause.is_some() && self.left.is_none()
    }

    /// Show another frame.
    pub fn pick(&mut self, frame: usize) {
        if self.is_paused()
            && let Some(pause) = self.pause.as_mut().filter(|p| frame < p.frames.len())
        {
            pause.picked = frame;
            self.look();
        }
    }

    /// Go on from a pause.
    pub fn step(&mut self, step: Step) {
        let Some(pause) = self.pause.as_ref().filter(|_| self.is_paused()) else {
            return;
        };
        let command = match step {
            Step::Resume => "continue",
            Step::Over => "next",
            Step::Into => "stepIn",
            Step::Out => "stepOut",
        };
        let arguments = json!({ "threadId": pause.thread });
        self.went_on();
        self.ask(Ask::Other, command, arguments);
    }

    /// Pause wherever the program is now.
    pub fn hold(&mut self) {
        if self.ready && !self.is_paused() {
            self.ask(Ask::Other, "pause", json!({ "threadId": self.thread }));
        }
    }

    /// Set the breakpoints of a file, with lines from 0.
    pub fn set_breakpoints(&mut self, path: &Path, lines: Vec<usize>) {
        if self.ready {
            self.send_breakpoints(path, &lines);
        }
        self.breakpoints.insert(path.to_path_buf(), lines);
    }

    fn send_breakpoints(&mut self, path: &Path, lines: &[usize]) {
        let lines: Vec<Value> = lines.iter().map(|l| json!({ "line": l + 1 })).collect();
        let arguments = json!({ "source": { "path": path.to_string_lossy() }, "breakpoints": lines });
        self.ask(Ask::Other, "setBreakpoints", arguments);
    }

    /// End the program, also when it is paused.
    pub fn stop(&mut self) {
        self.over = true;
        self.ask(Ask::Other, "disconnect", json!({ "terminateDebuggee": true }));
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn start(arguments: &Value) -> Start {
    Start {
        args: arguments["args"].as_array().map(|a| a.iter().map(text).collect()).unwrap_or_default(),
        env: arguments["env"]
            .as_object()
            .map(|e| e.iter().map(|(name, value)| (name.clone(), value.as_str().map(str::to_owned))).collect())
            .unwrap_or_default(),
    }
}

fn frame(value: &Value) -> Frame {
    let source = &value["source"];
    let path = source["path"].as_str().filter(|_| source["sourceReference"].as_u64().unwrap_or_default() == 0);
    Frame {
        id: value["id"].as_u64().unwrap_or_default(),
        name: text(&value["name"]),
        path: path.map(PathBuf::from),
        line: (value["line"].as_u64().unwrap_or_default() as usize).saturating_sub(1),
    }
}

/// The variables in an answer, without the groups debugpy adds for what Python itself has.
fn variables(body: &Value) -> Vec<Variable> {
    let all = body["variables"].as_array().into_iter().flatten().map(|v| Variable {
        name: text(&v["name"]),
        value: text(&v["value"]),
        kind: text(&v["type"]),
    });
    all.filter(|v| !(v.kind.is_empty() && v.value.is_empty())).collect()
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, Write, pipe};

    use super::*;

    /// An adapter that answers as `reply` says. It gets a command with what was asked, and gives messages.
    fn session(reply: impl Fn(&str, &Value) -> Vec<Value> + Send + 'static) -> Result<(Session, Start), String> {
        let (from_us, to_it) = pipe().unwrap();
        let (from_it, mut to_us) = pipe().unwrap();
        std::thread::spawn(move || {
            let mut from = BufReader::new(from_us);
            while let Some(message) = crate::read(&mut from) {
                for mut answer in reply(message["command"].as_str().unwrap_or_default(), &message["arguments"]) {
                    if answer["type"] == "response" {
                        answer["request_seq"] = message["seq"].clone();
                    }
                    let body = answer.to_string();
                    if write!(to_us, "Content-Length: {}\r\n\r\n{body}", body.len()).is_err() {
                        return;
                    }
                }
            }
        });
        let (tx, rx) = mpsc::channel();
        let client = Client::over(from_it, to_it, || "bye".to_owned(), || {}, move |event| drop(tx.send(event)));
        let breakpoints = BTreeMap::from([(PathBuf::from("a.py"), vec![2])]);
        Session::with(client, rx, json!({ "type": "fake" }), breakpoints)
    }

    fn yes(body: Value) -> Value {
        json!({ "type": "response", "success": true, "body": body })
    }

    fn event(name: &str, body: Value) -> Value {
        json!({ "type": "event", "event": name, "body": body })
    }

    /// One that pauses in `a.py` at once, and again after every step. Resuming ends the program.
    fn usual(command: &str, arguments: &Value) -> Vec<Value> {
        let stopped = || event("stopped", json!({ "threadId": 7 }));
        match command {
            "launch" => vec![
                json!({ "type": "request", "seq": 1, "command": "runInTerminal", "arguments": { "args": ["python", "a b.py"], "env": { "A": "1", "B": null } } }),
            ],
            "runInTerminal" => Vec::new(),
            "" => vec![],
            "configurationDone" => vec![yes(Value::Null), stopped()],
            "setBreakpoints" => {
                assert_eq!(arguments["breakpoints"], json!([{ "line": 3 }]));
                vec![yes(json!({}))]
            }
            "stackTrace" => vec![yes(json!({ "stackFrames": [
                { "id": 5, "name": "inner", "line": 3, "source": { "path": "a.py" } },
                { "id": 6, "name": "outer", "line": 9, "source": { "path": "b.py", "sourceReference": 4 } },
            ] }))],
            "scopes" => vec![yes(json!({ "scopes": [{ "variablesReference": arguments["frameId"] }] }))],
            "variables" => vec![yes(json!({ "variables": [
                { "name": "special variables", "value": "", "type": "" },
                { "name": "x", "value": arguments["variablesReference"].to_string(), "type": "int" },
            ] }))],
            "next" => vec![event("continued", json!({})), yes(Value::Null), stopped()],
            "continue" => vec![yes(Value::Null), event("terminated", Value::Null)],
            _ => vec![yes(Value::Null)],
        }
    }

    fn until(session: &mut Session, done: impl Fn(&Session) -> bool) -> Vec<News> {
        let since = Instant::now();
        let mut news = Vec::new();
        while !done(session) {
            assert!(since.elapsed() < Duration::from_secs(10), "it took too long");
            std::thread::sleep(Duration::from_millis(1));
            news.extend(session.tick());
        }
        news
    }

    fn x(session: &Session) -> Option<&str> {
        session.pause().and_then(|p| p.variables.first()).map(|v| v.value.as_str())
    }

    #[test]
    fn a_program_pauses_steps_and_ends() {
        // Once it runs in the terminal, the adapter is ready for breakpoints.
        let (mut session, start) = session(|command, arguments| {
            let mut all = usual(command, arguments);
            if command == "launch" {
                all.push(event("initialized", Value::Null));
            }
            all
        })
        .unwrap();
        assert_eq!(start.args, ["python", "a b.py"]);
        assert_eq!(start.env, [("A".to_owned(), Some("1".to_owned())), ("B".to_owned(), None)]);
        assert_eq!(until(&mut session, |s| x(s) == Some("5")), [News::Paused]);
        let pause = session.pause().unwrap();
        assert_eq!((pause.frames[0].line, pause.frames[0].path.as_deref()), (2, Some(Path::new("a.py"))));
        assert_eq!(pause.frames[1].path, None, "its code isn't in a file");

        session.pick(1);
        until(&mut session, |s| x(s) == Some("6"));
        session.step(Step::Over);
        assert!(!session.is_paused() && session.pause().is_some(), "the old place shows a bit longer");
        assert_eq!(until(&mut session, |s| s.is_paused() && x(s) == Some("5")), [News::Paused]);
        session.step(Step::Resume);
        assert_eq!(until(&mut session, |s| s.over), []);
        assert!(session.pause().is_none());
    }

    #[test]
    fn what_goes_wrong_is_told_once() {
        let no = |command: &'static str| {
            session(move |asked, arguments| match asked {
                asked if asked == command => vec![json!({ "type": "response", "success": false, "message": "no such file" })],
                asked => usual(asked, arguments),
            })
        };
        assert_eq!(no("initialize").err().as_deref(), Some("no such file"));
        assert_eq!(no("launch").err().as_deref(), Some("no such file"));
    }
}
