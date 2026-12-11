//! Formatting a file or a part of it, by key and when it is saved: with Prettier or Ruff where the project
//! uses them, and otherwise with what comes with the language.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use codecraft_lsp::{Edits, Event, Span, TextEdits};
use codecraft_syntax::Lang;

use crate::App;
use crate::fixes::fix_all;
use crate::setup::Kind;

const WAIT: Duration = Duration::from_secs(10);
/// Saving waits no longer than this.
const SAVE_WAIT: Duration = Duration::from_secs(3);

/// A file being formatted.
struct Job {
    path: PathBuf,
    /// What its text was, so nothing typed since gets lost.
    revision: u64,
    part: Option<Span>,
    /// Save it afterwards.
    save: bool,
    /// Who can still do it, and whether that is for fixes or the format. The first one is asked.
    left: Vec<(Kind, bool)>,
    waiting: Option<u64>,
    until: Instant,
    /// ESLint or Ruff changed something, which formatting is part of.
    fixed: bool,
    formatted: bool,
}

enum Answer {
    Edits(TextEdits),
    /// It needs to be asked for the rest.
    Waiting(u64),
    /// It doesn't do this file.
    No,
    Failed(String),
}

#[derive(Default)]
pub struct Format {
    jobs: Vec<Job>,
}

impl App {
    /// Format the selection, or the file without one.
    pub fn format(&mut self, ctx: &egui::Context) {
        let Some(doc) = self.active.and_then(|i| self.tabs.get(i)) else { return };
        let range = doc.sel.range();
        let part = (!range.is_empty()).then(|| (doc.server_place(range.start), doc.server_place(range.end)));
        if part.is_some() && doc.lang == Lang::Rust {
            return self.say("Rust can only be formatted a file at a time. Press Escape first to let go of the selection.");
        }
        self.start_format(part, false, true, false, self.active, WAIT, ctx);
    }

    /// Save a tab, after what the settings want done first.
    pub fn save_nicely(&mut self, index: usize, ctx: &egui::Context) {
        let (format, fix) = (self.look.format_on_save, self.look.fix_on_save);
        if (format || fix) && self.tabs.get(index).is_some_and(|t| t.buffer.is_modified()) {
            self.start_format(None, true, format, fix, Some(index), SAVE_WAIT, ctx);
        } else {
            self.save(index, ctx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn start_format(&mut self, part: Option<Span>, save: bool, format: bool, fix: bool, index: Option<usize>, wait: Duration, ctx: &egui::Context) {
        let Some(doc) = index.and_then(|i| self.tabs.get(i)) else { return };
        let Some(path) = doc.path().map(std::path::Path::to_path_buf) else { return };
        let kinds = self.servers.kinds(doc);
        let fixes = kinds.iter().filter(|k| fix && k.is_tool()).map(|k| (*k, false));
        let job = Job {
            revision: doc.buffer.revision(),
            part,
            save,
            left: fixes.chain(kinds.iter().filter(|_| format).map(|k| (*k, true))).collect(),
            waiting: None,
            until: Instant::now() + wait,
            fixed: false,
            formatted: false,
            path,
        };
        self.format.jobs.retain(|j| j.path != job.path);
        self.format.jobs.push(job);
        ctx.request_repaint();
    }

    /// Carry on with the files being formatted. Runs right after the servers heard about the latest text.
    pub fn tick_format(&mut self, answers: &[(Kind, Event)], ctx: &egui::Context) {
        for mut job in std::mem::take(&mut self.format.jobs) {
            if self.format_step(&mut job, answers, ctx) {
                self.format.jobs.push(job);
            }
        }
    }

    /// Returns false when it is done.
    fn format_step(&mut self, job: &mut Job, answers: &[(Kind, Event)], ctx: &egui::Context) -> bool {
        let Some(index) = self.tabs.iter().position(|t| t.path() == Some(&job.path)) else {
            return false;
        };
        if self.tabs[index].buffer.revision() != job.revision {
            self.say("The code changed while it was being formatted, so it was left as it is.");
            return self.end_format(job, index, ctx);
        }
        if Instant::now() > job.until {
            self.say(if job.save {
                "Saved without formatting, which took too long."
            } else {
                "Formatting took too long, so it was dropped."
            });
            return self.end_format(job, index, ctx);
        }
        ctx.request_repaint_after(job.until.saturating_duration_since(Instant::now()) + Duration::from_millis(20));
        let Some(&(kind, format)) = job.left.first() else {
            if !job.formatted && !job.save {
                self.say(self.no_format(index));
            }
            return self.end_format(job, index, ctx);
        };
        let answer = match job.waiting {
            None => {
                let doc = &self.tabs[index];
                if self.servers.can_in(kind, doc).is_none() && self.servers.is_starting(kind, doc) {
                    return true;
                }
                let all = 0..doc.buffer.len_chars();
                job.waiting = if format {
                    self.servers.format(kind, doc, job.part, ctx)
                } else {
                    self.servers.fixes(kind, doc, &all, None, Some("source.fixAll"))
                };
                match job.waiting {
                    Some(_) => return true,
                    None => Answer::No,
                }
            }
            Some(id) => match answers
                .iter()
                .find_map(|(k, event)| if *k == kind { self.format_answer(kind, id, event) } else { None })
            {
                Some(answer) => answer,
                None => return true,
            },
        };
        match answer {
            Answer::Waiting(id) => {
                job.waiting = Some(id);
                return true;
            }
            Answer::Edits(edits) => {
                let edits = Edits {
                    files: vec![(job.path.clone(), edits)],
                    partial: false,
                };
                if let Err(why) = self.changed(&edits, &self.seen()).and_then(|files| self.put_format(job, files, index)) {
                    self.say(why);
                    return self.end_format(job, index, ctx);
                }
                if format {
                    job.formatted = true;
                    job.left.clear();
                }
            }
            Answer::No => {}
            Answer::Failed(why) => {
                self.say(if job.save { format!("Saved without formatting. {why}") } else { why });
                return self.end_format(job, index, ctx);
            }
        }
        // The next one hears about the change first, on the next frame.
        if !job.left.is_empty() {
            job.left.remove(0);
        }
        job.waiting = None;
        ctx.request_repaint();
        true
    }

    fn put_format(&mut self, job: &mut Job, files: Vec<crate::changes::Changed>, index: usize) -> Result<(), String> {
        let tab = &mut self.tabs[index];
        for file in files {
            tab.change_text(&file.after).map_err(|e| format!("Couldn't format {}: {e}", tab.name))?;
            if job.fixed {
                tab.buffer.join();
            }
            job.fixed = true;
        }
        job.revision = tab.buffer.revision();
        Ok(())
    }

    /// What an event means for the question `id`.
    fn format_answer(&self, kind: Kind, id: u64, event: &Event) -> Option<Answer> {
        let edits = |edits: &Option<Edits>| edits.as_ref().and_then(|e| e.files.first()).map(|f| Answer::Edits(f.1.clone()));
        match event {
            Event::Formatted(n, result) if *n == id => Some(match result {
                Ok(Some(edits)) => Answer::Edits(edits.clone()),
                Ok(None) => Answer::No,
                Err(why) => Answer::Failed(why.clone()),
            }),
            Event::Fixes(n, found) if *n == id => {
                let Some(fix) = fix_all(found.clone()) else { return Some(Answer::No) };
                let more = || self.servers.resolve_fix(kind, &fix).map(Answer::Waiting);
                Some(edits(&fix.edits).or_else(more).unwrap_or(Answer::No))
            }
            Event::Fix(n, result) if *n == id => Some(match result {
                Ok(fix) => edits(&fix.edits).unwrap_or(Answer::No),
                Err(why) => Answer::Failed(why.clone()),
            }),
            _ => None,
        }
    }

    fn end_format(&mut self, job: &Job, index: usize, ctx: &egui::Context) -> bool {
        if job.save {
            self.save(index, ctx);
        }
        false
    }

    /// Why nothing formatted a file.
    fn no_format(&self, index: usize) -> String {
        let lang = self.tabs[index].lang;
        if let Some(program) = self.servers.missing_formatter(lang).filter(|_| self.servers.is_trusted()) {
            return format!("It needs {program}, which wasn't found. Restart CodeCraft after installing it.");
        }
        let why = match lang {
            Lang::Python => "Python is formatted with Ruff, which this project doesn't use. Add it with: pip install ruff",
            Lang::Markdown => "Markdown is formatted with Prettier, which this project doesn't use.",
            lang if Kind::of(lang).is_none() => "This kind of file can't be formatted.",
            _ if !self.servers.is_trusted() => "Trust this folder first to format its code.",
            _ => "Nothing here can format this file. Languages in the settings shows what is installed.",
        };
        why.to_owned()
    }
}
