//! A client for debug adapters: programs that do the debugging and talk the Debug Adapter Protocol. One
//! thread writes to the adapter and one reads from it, so nothing here makes the window wait.

mod session;

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use codecraft_text::background;
use serde_json::{Value, json};

pub use session::{Frame, News, Pause, Session, Start, Step, Variable};

/// Longer messages are a mistake.
const MAX_MESSAGE: usize = 256 << 20;
/// How long an adapter has to stop by itself.
const STOP_TIME: Duration = Duration::from_secs(1);

/// What comes from an adapter.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// The answer to a question, by its number.
    Answer(u64, Result<Value, String>),
    /// Something happened.
    Told(String, Value),
    /// The adapter asks for something, and waits for `Client::answer`.
    Asked(u64, String, Value),
    /// It is gone. This is the last thing it said.
    Gone(String),
}

/// A connection to an adapter. The adapter stops when this is dropped.
pub struct Client {
    /// `None` is the end.
    out: mpsc::Sender<Option<Value>>,
    count: AtomicU64,
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.out.send(None);
    }
}

impl Client {
    /// Start an adapter that talks over its input and output. `events` is called from another thread.
    pub fn start(command: &mut Command, events: impl Fn(Event) + Send + 'static) -> std::io::Result<Client> {
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return Err(std::io::Error::other("no connection to the debug adapter"));
        };
        // Reading it keeps the adapter from waiting for room.
        let (tell, errors) = mpsc::channel();
        background::run(move || {
            let mut last = String::new();
            let mut lines = BufReader::new(stderr);
            let mut line = Vec::new();
            while let Ok(1..) = lines.read_until(b'\n', &mut line) {
                let text = String::from_utf8_lossy(&line).trim().to_owned();
                if !text.is_empty() {
                    last = text.chars().take(300).collect();
                }
                line.clear();
            }
            let _ = tell.send(last);
        });
        let end = move || {
            let since = Instant::now();
            while matches!(child.try_wait(), Ok(None)) {
                if since.elapsed() > STOP_TIME {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        Ok(Client::over(stdout, stdin, move || errors.recv().unwrap_or_default(), end, events))
    }

    /// Talk to an adapter over any connection. `why` says what went wrong once it is gone, and `end` stops it.
    pub fn over(
        from: impl Read + Send + 'static,
        mut to: impl Write + Send + 'static,
        why: impl FnOnce() -> String + Send + 'static,
        end: impl FnOnce() + Send + 'static,
        events: impl Fn(Event) + Send + 'static,
    ) -> Client {
        let (out, queue) = mpsc::channel::<Option<Value>>();
        background::run(move || {
            while let Ok(Some(message)) = queue.recv() {
                let body = message.to_string();
                let sent = write!(to, "Content-Length: {}\r\n\r\n{body}", body.len()).and_then(|()| to.flush());
                if sent.is_err() {
                    break;
                }
            }
            drop(to);
            end();
        });
        let done = out.clone();
        background::run(move || {
            let mut from = BufReader::new(from);
            while let Some(message) = read(&mut from) {
                events(event(message));
            }
            let _ = done.send(None);
            events(Event::Gone(why()));
        });
        Client { out, count: AtomicU64::new(1) }
    }

    fn send(&self, mut message: Value) -> u64 {
        let number = self.count.fetch_add(1, Ordering::Relaxed);
        message["seq"] = number.into();
        // The other end is only gone once the adapter is.
        let _ = self.out.send(Some(message));
        number
    }

    /// Ask for something. The result is the number of the question.
    pub fn ask(&self, command: &str, arguments: Value) -> u64 {
        self.send(json!({ "type": "request", "command": command, "arguments": arguments }))
    }

    /// Answer something the adapter asked for.
    pub fn answer(&self, question: u64, command: &str, answer: Result<Value, &str>) {
        let (body, message) = match answer {
            Ok(body) => (body, Value::Null),
            Err(why) => (Value::Null, why.into()),
        };
        let success = message.is_null();
        self.send(json!({
            "type": "response", "request_seq": question, "command": command, "success": success, "body": body, "message": message,
        }));
    }
}

fn event(mut message: Value) -> Event {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    match message["type"].as_str() {
        Some("response") => {
            let number = message["request_seq"].as_u64().unwrap_or_default();
            if message["success"] == true {
                return Event::Answer(number, Ok(message["body"].take()));
            }
            // The short text can be a code for programs.
            let why = [&message["body"]["error"]["format"], &message["message"]].map(text);
            let why = why.into_iter().find(|w| !w.is_empty());
            Event::Answer(number, Err(why.unwrap_or_else(|| "The debugger said no.".to_owned())))
        }
        Some("request") => {
            let number = message["seq"].as_u64().unwrap_or_default();
            Event::Asked(number, text(&message["command"]), message["arguments"].take())
        }
        _ => Event::Told(text(&message["event"]), message["body"].take()),
    }
}

/// The next message. `None` at the end, or when it makes no sense.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_read_one_by_one() {
        let mut text = &b"stray\r\nContent-Length: 2\r\n\r\n{}Content-Length: 4\r\n\r\ntrueContent-Length: 9\r\n\r\n{}"[..];
        assert_eq!(read(&mut text), Some(json!({})));
        assert_eq!(read(&mut text), Some(json!(true)));
        assert_eq!(read(&mut text), None, "the last one isn't whole");
    }

    #[test]
    fn refusals_say_why() {
        let no = |body: Value, message: &str| event(json!({ "type": "response", "request_seq": 4, "success": false, "message": message, "body": body }));
        assert_eq!(no(Value::Null, "too late"), Event::Answer(4, Err("too late".to_owned())));
        let long = json!({ "error": { "format": "The file is gone." } });
        assert_eq!(no(long, "gone"), Event::Answer(4, Err("The file is gone.".to_owned())));
    }
}
