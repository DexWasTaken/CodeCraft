// Tells CodeCraft how tests go: one line of JSON for everything that happens. It comes with CodeCraft, and is
// only loaded for tests that were started from there. It changes nothing about the tests.
//
// Older versions of Vitest call other functions than newer ones, but their tasks look the same.

import { appendFileSync } from "node:fs";
import { relative, resolve } from "node:path";

// Longer text loses its middle.
const MOST = 150_000;

export default class Reporter {
  // The tasks with each id. There are more with the same name twice, or with several projects.
  tasks = new Map();
  sent = new Map();
  logs = new Map();

  onInit(vitest) {
    this.vitest = vitest;
    this.root = vitest.config.root;
    this.only = vitest.config.testNamePattern;
    this.send({ kind: "begin", root: resolve(this.root) });
  }

  send(event) {
    const to = process.env.CODECRAFT_RESULTS;
    if (to) appendFileSync(to, JSON.stringify(event) + "\n");
  }

  // From 3 on.
  onTestModuleCollected(module) {
    this.found([module.task]);
  }
  onTestCaseReady(test) {
    this.started(test.task);
  }
  onTestCaseResult(test) {
    this.ended(test.task);
  }
  onTestModuleEnd(module) {
    this.all([module.task]);
  }
  onTestRunEnd(modules, errors = [], reason = "") {
    const files = modules.map((m) => m.task);
    this.all(files);
    if (!errors.length || reason === "interrupted") return;
    // A test can take down the process it runs in. Then the rest of its file never ran.
    for (const file of files) {
      const left = inside(file).some((t) => !isSuite(t) && this.wanted(t) && !outcome(t));
      if (left) this.done(this.id(file), "failed", 0, errors.map((e) => this.error(e)), [], file.filepath);
    }
  }

  // Before that.
  onCollected(files = []) {
    this.found(files);
  }
  onTaskUpdate(packs) {
    for (const [id] of packs) {
      const task = this.vitest.state.idMap.get(id);
      if (!task || isSuite(task)) continue;
      if (task.result?.state === "run") this.started(task);
      else if (task.result) this.ended(task);
    }
  }
  onFinished(files = []) {
    this.all(files);
  }

  onUserConsoleLog(log) {
    const logs = this.logs.get(log.taskId) ?? [];
    this.logs.set(log.taskId, logs);
    logs.push(log.content);
  }

  id(task) {
    const names = [];
    for (let at = task; at && at !== at.file; at = at.suite) names.unshift(at.name);
    return JSON.stringify([relative(this.root, task.file.filepath).replaceAll("\\", "/"), ...names]);
  }

  // With a name to look for, all other tests count as skipped. Those aren't worth showing.
  wanted(task) {
    if (!this.only) return true;
    const names = JSON.parse(this.id(task)).slice(1);
    return [" ", " > "].some((between) => names.join(between).match(this.only));
  }

  found(files) {
    const tests = [];
    for (const task of files.flatMap(inside)) {
      if (isSuite(task) || !this.wanted(task)) continue;
      const id = this.id(task);
      const same = this.tasks.get(id) ?? new Map();
      this.tasks.set(id, same);
      same.set(`${task.file.projectName ?? ""} ${task.id}`, task);
      tests.push([id, Math.max((task.location?.line ?? 1) - 1, 0)]);
    }
    if (tests.length) this.send({ kind: "found", tests });
  }

  started(task) {
    const id = this.id(task);
    if (!this.wanted(task) || task.mode === "skip" || task.mode === "todo" || this.sent.has(id)) return;
    this.sent.set(id, "");
    this.send({ kind: "start", id });
  }

  // How a test went. One that failed counts more than others with the same name.
  ended(task) {
    if (!this.wanted(task)) return;
    const id = this.id(task);
    const tasks = [...(this.tasks.get(id)?.values() ?? [task])].filter((t) => outcome(t));
    const how = ["failed", "passed", "skipped"].find((h) => tasks.some((t) => outcome(t) === h));
    if (!how) return;
    const errors = tasks.filter((t) => outcome(t) === "failed").flatMap((t) => t.result.errors ?? []);
    const parts = errors.map((e) => this.error(e));
    if (how === "skipped") parts.push(tasks[0].mode === "todo" ? "Still to be written." : (tasks[0].result?.note ?? ""));
    parts.push(...tasks.map((t) => this.log(t)));
    const time = tasks.reduce((sum, t) => sum + (t.result?.duration ?? 0), 0) / 1000;
    this.done(id, how, time, parts, errors, task.file.filepath);
  }

  // Everything in files that are done, also what went wrong outside of the tests.
  all(files) {
    this.found(files.filter((f) => !this.seen(f)));
    for (const file of files) {
      const text = this.log(file);
      const id = this.id(file);
      if (text && this.sent.get(`text ${id}`) !== text) {
        this.sent.set(`text ${id}`, text);
        this.send({ kind: "text", id, text: cut(text) });
      }
      for (const task of inside(file)) {
        const errors = task.result?.errors ?? [];
        if (!isSuite(task)) this.ended(task);
        else if (errors.length) {
          const parts = [...errors.map((e) => this.error(e)), this.log(task)];
          this.done(this.id(task), "failed", 0, parts, errors, file.filepath);
        }
      }
    }
  }

  seen(file) {
    return inside(file).some((t) => !isSuite(t) && this.tasks.has(this.id(t)));
  }

  done(id, how, time, parts, errors, file) {
    const text = cut(parts.filter(Boolean).join("\n\n"));
    const event = { kind: "done", id, how, time, text, place: place(errors, file) };
    const line = JSON.stringify(event);
    if (this.sent.get(id) === line) return;
    this.sent.set(id, line);
    this.send(event);
  }

  log(task) {
    const text = (this.logs.get(task.id) ?? []).join("").trimEnd();
    return text && `\x1b[2mConsole\x1b[0m\n${text}`;
  }

  error(error) {
    const name = error.name ?? "Error";
    const parts = [`\x1b[31m\x1b[1m${name}\x1b[22m: ${error.message}\x1b[39m`];
    if (error.diff) parts.push(coloured(error.diff));
    const frames = frames_of(error).filter((f) => !f.file.includes("/node_modules/"));
    const lines = frames.map((f) => {
      const short = relative(this.root, f.file);
      const path = short.startsWith("..") ? f.file : short;
      return `    at ${f.method || "<anonymous>"} (${path}:${f.line}:${f.column})`;
    });
    // A mistake in the code of a file has no place but in its message.
    if (lines.length) parts.push(lines.join("\n"));
    else if (error.frame) parts.push(error.frame);
    return parts.join("\n\n");
  }
}

function isSuite(task) {
  return Array.isArray(task.tasks);
}

function inside(task) {
  return [task, ...(task.tasks ?? []).flatMap(inside)];
}

function outcome(task) {
  if (task.mode === "skip" || task.mode === "todo") return "skipped";
  return { pass: "passed", fail: "failed", skip: "skipped", todo: "skipped" }[task.result?.state];
}

// What should be there in green, and what is there in red. Two short values go right below each other.
function coloured(diff) {
  const plain = diff.replace(/\x1b\[[\d;]*m/g, "").trim();
  const two = /^- Expected *\n\+ Received *\n\s*\n- (.*)\n\+ (.*)$/.exec(plain);
  if (two) return `Expected: \x1b[1;32m${two[1]}\x1b[0m\nReceived: \x1b[1;31m${two[2]}\x1b[0m`;
  return plain.replace(/^-.*$/gm, "\x1b[32m$&\x1b[39m").replace(/^\+.*$/gm, "\x1b[31m$&\x1b[39m");
}

// Old versions call it something else.
function frames_of(error) {
  return (error.stacks ?? error.parsedStack ?? []).filter((f) => f?.file);
}

// The line of the test file where it went wrong, or else of another file.
function place(errors, file) {
  for (const error of errors) {
    const frames = frames_of(error).filter((f) => !f.file.includes("/node_modules/"));
    const at = frames.find((f) => f.file.toLowerCase() === file.toLowerCase()) ?? frames[0];
    if (at) return [at.file, at.line];
    if (error.loc?.file) return [error.loc.file, error.loc.line];
  }
  return null;
}

function cut(text) {
  if (text.length <= MOST) return text;
  const half = MOST / 2;
  return `${text.slice(0, half)}\n\n… ${text.length - MOST} characters left out …\n\n${text.slice(-half)}`;
}
