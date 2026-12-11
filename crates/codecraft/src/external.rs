//! The formatters and linters of language packs: programs that look at one file and end.
//!
//! A formatter gets the text and gives it back formatted. A linter gets the text too, and writes a line such as
//! `file:3:5: warning: …` for each mistake.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use codecraft_lsp::{Event, Problem, Severity, Span};
use codecraft_text::{Rope, background};

use crate::packs::Tool;

/// A program that takes longer is stopped.
const TIME: Duration = Duration::from_secs(10);
/// A linter that is given the text runs once typing has paused for this long.
const PAUSE: Duration = Duration::from_millis(500);
const MAX_OUTPUT: u64 = 8 * 1024 * 1024;
const MAX_PROBLEMS: usize = 500;

/// A linter at work on a file: of which revision, and what comes of it.
type Linting = (u64, mpsc::Receiver<Result<Vec<Problem>, String>>);

struct Checked {
    revision: u64,
    since: Instant,
    /// The linter has seen this revision, or is looking at it.
    done: bool,
    running: Option<Linting>,
}

/// A format not answered yet: its number, and where the text ended.
type Formatting = (u64, (u32, u32), mpsc::Receiver<Result<String, String>>);

/// What one formatter or linter is doing.
#[derive(Default)]
pub struct Programs {
    /// The number of the last question.
    asked: u64,
    formats: Vec<Formatting>,
    /// What the linter knows about each open file.
    files: HashMap<PathBuf, Checked>,
}

impl Programs {
    /// Format `text`, which ends at `end`. The answer comes from `hear`, with the same number.
    pub fn format(&mut self, command: Command, text: String, end: (u32, u32), ctx: &egui::Context) -> u64 {
        self.asked += 1;
        self.formats.push((self.asked, end, later(ctx, move || format(command, text))));
        self.asked
    }

    /// The formats that are done.
    pub fn hear(&mut self) -> Vec<Event> {
        let mut heard = Vec::new();
        self.formats.retain(|(id, end, rx)| {
            let found = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return true,
                Ok(found) => found,
                Err(mpsc::TryRecvError::Disconnected) => Err("The formatter stopped.".to_owned()),
            };
            let all: Span = ((0, 0), *end);
            heard.push(Event::Formatted(*id, found.map(|text| Some(vec![(all, text)]))));
            false
        });
        heard
    }

    /// Look at the files that changed, and keep what was found in `problems`. A linter that reads the saved file
    /// only looks at what is new or was saved. Returns why the linter doesn't work.
    pub fn lint(
        &mut self,
        files: &[(&Path, u64, &Rope)],
        command: impl Fn(&Path) -> Command,
        tool: &Tool,
        problems: &mut BTreeMap<PathBuf, Vec<Problem>>,
        changed: &mut BTreeSet<PathBuf>,
        ctx: &egui::Context,
    ) -> Option<String> {
        let mut failed = None;
        for &(path, revision, text) in files {
            let new = || Checked {
                revision,
                // Nothing to wait for when it was just opened.
                since: Instant::now() - PAUSE,
                done: false,
                running: None,
            };
            let file = self.files.entry(path.to_path_buf()).or_insert_with(new);
            if file.revision != revision {
                file.revision = revision;
                file.since = Instant::now();
                file.done = tool.on_save;
            }
            if let Some((of, rx)) = &file.running {
                match rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => continue,
                    // What was typed since has moved the places.
                    Ok(Ok(found)) if *of == revision => {
                        if found.is_empty() {
                            problems.remove(path);
                        } else {
                            problems.insert(path.to_path_buf(), found);
                        }
                        changed.insert(path.to_path_buf());
                    }
                    Ok(Err(why)) => failed = Some(why),
                    _ => {}
                }
                file.running = None;
            }
            if file.done {
                continue;
            }
            let waited = file.since.elapsed();
            if waited < PAUSE {
                ctx.request_repaint_after(PAUSE.saturating_sub(waited));
                continue;
            }
            let (command, text, source) = (command(path), text.to_string(), tool.program);
            file.done = true;
            file.running = Some((revision, later(ctx, move || lint(command, text, source))));
        }
        failed
    }

    /// A file was written, so a linter that reads it from disk looks again.
    pub fn saved(&mut self, path: &Path) {
        if let Some(file) = self.files.get_mut(path) {
            file.done = false;
            file.since = Instant::now() - PAUSE;
        }
    }

    pub fn clear(&mut self) {
        self.formats.clear();
        self.files.clear();
    }
}

/// Run something on another thread.
fn later<T: Send + 'static>(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> mpsc::Receiver<T> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    background::run(move || {
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    rx
}

/// What a program wrote, and whether it said it went well.
struct Output {
    worked: bool,
    text: String,
    errors: String,
}

impl Output {
    /// The first line it complained with.
    fn complaint(&self) -> String {
        let line = self.errors.lines().chain(self.text.lines()).map(str::trim).find(|l| !l.is_empty());
        line.unwrap_or("It said nothing about why.").chars().take(200).collect()
    }
}

fn run(mut command: Command, input: String) -> Result<Output, String> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("It couldn't be started: {e}."))?;
    let stdin = child.stdin.take();
    // On its own thread, as the program may write before it has read everything.
    background::run(move || {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(input.as_bytes());
        }
    });
    let text = read(child.stdout.take());
    let errors = read(child.stderr.take());
    let until = Instant::now() + TIME;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("It took too long.".to_owned());
            }
        }
    };
    // A program it started may still hold the pipe, so this doesn't wait for long either.
    let all = |rx: mpsc::Receiver<Vec<u8>>| {
        let left = until.saturating_duration_since(Instant::now()).max(Duration::from_millis(500));
        rx.recv_timeout(left).map_err(|_| "It took too long.".to_owned())
    };
    Ok(Output {
        worked: status.success(),
        text: String::from_utf8(all(text)?).map_err(|_| "What it wrote isn't UTF-8 text.".to_owned())?,
        errors: String::from_utf8_lossy(&all(errors)?).into_owned(),
    })
}

/// Read a pipe to its end on another thread.
fn read(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    background::run(move || {
        let mut all = Vec::new();
        if let Some(pipe) = pipe {
            let _ = pipe.take(MAX_OUTPUT).read_to_end(&mut all);
        }
        let _ = tx.send(all);
    });
    rx
}

fn format(command: Command, text: String) -> Result<String, String> {
    let empty = text.trim().is_empty();
    let output = run(command, text)?;
    if !output.worked {
        return Err(format!("It couldn't be formatted. {}", output.complaint()));
    }
    // Better to do nothing than to take the file away.
    if output.text.trim().is_empty() && !empty {
        return Err("The formatter gave back nothing, so the file was left as it is.".to_owned());
    }
    Ok(output.text.replace("\r\n", "\n"))
}

fn lint(command: Command, text: String, source: &str) -> Result<Vec<Problem>, String> {
    let output = run(command, text.clone())?;
    let mut found = parse(&output.text, &text, source);
    found.extend(parse(&output.errors, &text, source));
    // Most linters say it didn't go well when they found something. With nothing found it is the linter.
    if found.is_empty() && !output.worked {
        return Err(output.complaint());
    }
    found.truncate(MAX_PROBLEMS);
    found.sort_by_key(|p| (p.start, p.severity));
    Ok(found)
}

/// The mistakes in what a linter wrote about `text`.
fn parse(output: &str, text: &str, source: &str) -> Vec<Problem> {
    let lines: Vec<&str> = text.split('\n').collect();
    output.lines().filter_map(|line| problem(line, &lines, source)).collect()
}

/// Such as `x.sh:3:5: warning: Double quote it.` Lines and columns count from 1, and the column may be missing.
fn problem(line: &str, lines: &[&str], source: &str) -> Option<Problem> {
    // The first `:` with a number and another `:` behind it, which skips the one in `C:\`.
    let (row, mut rest) = line.match_indices(':').find_map(|(at, _)| number(&line[at + 1..]))?;
    let mut column = 1;
    if let Some((n, after)) = number(rest) {
        (column, rest) = (n, after);
    }
    let row = row.checked_sub(1)?;
    let code = lines.get(row)?;
    let (severity, message) = severity(rest.trim());
    if message.is_empty() {
        return None;
    }
    // To the end of the word there, or one letter.
    let skip = column.saturating_sub(1).min(code.chars().count());
    let before: usize = code.chars().take(skip).map(char::len_utf16).sum();
    let word = |c: &char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let long: usize = code.chars().skip(skip).take_while(word).map(char::len_utf16).sum();
    let place = |units: usize| (u32::try_from(row).unwrap_or(u32::MAX), u32::try_from(units).unwrap_or(u32::MAX));
    Some(Problem {
        start: place(before),
        end: place(before + long.max(1)),
        severity,
        message: message.to_owned(),
        source: source.to_owned(),
        unused: false,
        raw: serde_json::Value::Null,
    })
}

/// A number with a `:` behind it at the start of `text`, and what follows.
fn number(text: &str) -> Option<(usize, &str)> {
    let end = text.find(|c: char| !c.is_ascii_digit())?;
    let after = text[end..].strip_prefix(':')?;
    Some((text[..end].parse().ok()?, after))
}

fn severity(message: &str) -> (Severity, &str) {
    let words = [
        ("fatal error:", Severity::Error),
        ("error:", Severity::Error),
        ("warning:", Severity::Warning),
        ("note:", Severity::Info),
        ("info:", Severity::Info),
        ("style:", Severity::Info),
    ];
    let starts = |word: &str| message.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word));
    match words.iter().find(|w| starts(w.0)) {
        Some(&(word, severity)) => (severity, message[word.len()..].trim()),
        None => (Severity::Warning, message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "echo $name\n  héllo=1\n";

    /// Where it is, how bad, and what it says.
    type Short = ((u32, u32), (u32, u32), Severity, String);

    fn only(output: &str) -> Option<Short> {
        parse(output, CODE, "x").pop().map(|p| (p.start, p.end, p.severity, p.message))
    }

    #[test]
    fn a_line_of_a_linter_says_where_what_and_how_bad() {
        let found = only("-:1:6: note: Double quote it. [SC2086]");
        assert_eq!(found, Some(((0, 5), (0, 10), Severity::Info, "Double quote it. [SC2086]".to_owned())));
        let found = only(r"C:\a b\run.sh:2:3: Error: no");
        assert_eq!(found, Some(((1, 2), (1, 7), Severity::Error, "no".to_owned())));
        assert_eq!(only("run.sh:2: odd"), Some(((1, 0), (1, 1), Severity::Warning, "odd".to_owned())));
    }

    #[test]
    fn other_lines_and_places_past_the_end_are_left_out() {
        for line in [
            "",
            "2 problems",
            "run.sh: warning: no line",
            "run.sh:99:1: warning: too far",
            "run.sh:0:1: x",
            "a:1:1:   ",
        ] {
            assert_eq!(only(line), None, "{line}");
        }
        assert_eq!(only("a:1:99: x").unwrap().0, (0, 10));
    }

    /// A program that is there on every computer, running `script`.
    fn shell(script: &str) -> Command {
        let (program, flag) = if cfg!(windows) { ("cmd", "/C") } else { ("sh", "-c") };
        let mut command = Command::new(program);
        command.args([flag, script]);
        command
    }

    #[test]
    fn a_formatter_that_fails_or_says_nothing_changes_nothing() {
        let repeated = format(shell("sort"), "b\na\n".to_owned()).unwrap();
        assert_eq!(repeated, "a\nb\n");
        assert!(format(shell("exit 3"), "a".to_owned()).unwrap_err().starts_with("It couldn't be formatted."));
        assert!(format(shell("exit 0"), "a".to_owned()).unwrap_err().contains("nothing"));
        assert_eq!(format(shell("exit 0"), String::new()), Ok(String::new()));
    }

    #[test]
    fn a_linter_that_fails_without_findings_is_not_a_clean_file() {
        let found = lint(shell("echo f:1:1: error: bad& exit 1"), "a\n".to_owned(), "x").unwrap();
        assert_eq!(found.len(), 1);
        assert!(lint(shell("exit 2"), "a\n".to_owned(), "x").is_err());
        assert_eq!(lint(shell("exit 0"), "a\n".to_owned(), "x"), Ok(Vec::new()));
    }
}
