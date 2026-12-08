// Tells CodeCraft how tests go: one line of JSON for everything that happens. It comes with CodeCraft, and is
// only loaded for tests that were started from there. It changes nothing about the tests.

const { appendFileSync } = require("node:fs");
const { relative, resolve, sep } = require("node:path");

// Longer text loses its middle.
const MOST = 150_000;
const COLOURS = /\x1b\[[\d;]*m/g;

module.exports = class Reporter {
  constructor(config) {
    this.root = config.rootDir;
    this.only = config.testNamePattern ? new RegExp(config.testNamePattern, "i") : null;
    // How each file went, for every project that has it.
    this.files = new Map();
    this.known = new Set();
    this.send({ kind: "begin", root: resolve(this.root) });
  }

  send(event) {
    const to = process.env.CODECRAFT_RESULTS;
    if (to) appendFileSync(to, JSON.stringify(event) + "\n");
  }

  id(path, names) {
    return JSON.stringify([relative(this.root, path).replaceAll("\\", "/"), ...names]);
  }

  // With paths that start at the project.
  short(text) {
    return text.replaceAll(resolve(this.root) + sep, "");
  }

  // With a name to look for, all other tests count as skipped. Those aren't worth showing.
  wanted(names) {
    return !this.only || this.only.test(names.join(" "));
  }

  onTestCaseStart(test, info) {
    const names = [...info.ancestorTitles, info.title];
    if (this.wanted(names) && info.mode !== "skip" && info.mode !== "todo") this.send({ kind: "start", id: this.id(test.path, names) });
  }

  onTestCaseResult(test, result) {
    this.done(test.path, [result]);
  }

  // Everything in a file, which is what counts: a test may have run more than once.
  onTestFileResult(test, result) {
    const all = [...(this.files.get(test.path) ?? []), ...result.testResults];
    this.files.set(test.path, all);
    const file = this.id(test.path, []);
    const text = (result.console ?? []).map((c) => `${c.message}\n\x1b[2m${this.short(where(c.origin))}\x1b[0m`).join("\n\n");
    if (text) this.send({ kind: "text", id: file, text: cut(`\x1b[2mConsole\x1b[0m\n${text}`) });
    const same = new Map();
    for (const one of all) {
      const id = this.id(test.path, [...one.ancestorTitles, one.title]);
      same.set(id, [...(same.get(id) ?? []), one]);
    }
    for (const tests of same.values()) this.done(test.path, tests);
    // It couldn't even start.
    if (result.testExecError || (result.failureMessage && !result.testResults.length)) {
      const error = result.failureMessage || result.testExecError.stack || result.testExecError.message || "";
      this.send({ kind: "done", id: file, how: "failed", time: 0, text: cut(error.trim()), place: place([error], test.path, this.root) });
    }
  }

  // How a test went. One that failed counts more than others with the same name.
  done(path, tests) {
    const names = [...tests[0].ancestorTitles, tests[0].title];
    if (!this.wanted(names)) return;
    const id = this.id(path, names);
    // Skipped tests never start.
    if (!this.known.has(id)) this.send({ kind: "found", tests: [[id, 0]] });
    this.known.add(id);
    const how = ["failed", "passed", "skipped"].find((h) => tests.some((t) => outcome(t) === h));
    const errors = tests.flatMap((t) => t.failureMessages ?? []);
    const parts = how === "failed" ? errors.map((e) => this.short(tidy(e))) : [];
    if (tests.every((t) => t.status === "todo")) parts.push("Still to be written.");
    const time = tests.reduce((sum, t) => sum + (t.duration ?? 0), 0) / 1000;
    const at = how === "failed" ? place(errors, path, this.root) : null;
    this.send({ kind: "done", id, how, time, text: cut(parts.join("\n\n")), place: at });
  }
};

function outcome(test) {
  return { passed: "passed", failed: "failed" }[test.status] ?? "skipped";
}

// Without the steps through packages and Node itself.
function tidy(error) {
  const lines = error.split("\n");
  return lines.filter((l) => !/^\s*at .*([\\/]node_modules[\\/]|\(?node:|\(<anonymous>\)$)/.test(l.replace(COLOURS, ""))).join("\n").trim();
}

function where(origin = "") {
  return tidy(origin).split("\n")[0].trim();
}

// The line of the test file where it went wrong.
function place(errors, path, root) {
  const key = (p) => resolve(root, p).toLowerCase();
  for (const error of errors) {
    for (const line of error.replace(COLOURS, "").split("\n")) {
      const at = /^\s*at (?:.*? \()?(.+?):(\d+):\d+\)?$/.exec(line);
      if (at && key(at[1]) === key(path)) return [path, Number(at[2])];
    }
  }
  return null;
}

function cut(text) {
  if (text.length <= MOST) return text;
  const half = MOST / 2;
  return `${text.slice(0, half)}\n\n… ${text.length - MOST} characters left out …\n\n${text.slice(-half)}`;
}
