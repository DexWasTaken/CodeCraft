// A small language server around the ESLint and Prettier of the project itself, so both stay loaded and
// answer fast. It needs nothing but Node.js and is started with `node -e`. ESLint's settings are code
// from the project, so it only runs in folders the user trusts.
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { createRequire } = require('node:module');
const { fileURLToPath, pathToFileURL } = require('node:url');

const WAIT = 400;
const MAX_TEXT = 1024 * 1024;
const MAX_PROBLEMS = 500;
const CODE = /\.(js|mjs|cjs|jsx|ts|mts|cts|tsx)$/i;
const FLAT = ['js', 'mjs', 'cjs', 'ts', 'mts', 'cts'].map((end) => `eslint.config.${end}`);
const OLD = ['.eslintrc', ...['js', 'cjs', 'yaml', 'yml', 'json'].map((end) => `.eslintrc.${end}`)];
// A change to one of these can change what the tools say.
const SETTINGS = /^(eslint\.config\.|\.eslint|\.prettier|prettier\.config\.|\.editorconfig$|package\.json$|tsconfig)/;

// What the project's code prints must not end up between our messages.
const write = process.stdout.write.bind(process.stdout);
process.stdout.write = process.stderr.write.bind(process.stderr);

/** Open files: text, version, what ESLint found and when that was. */
const open = new Map();
/** ESLint by folder and whether it fixes. */
let linters = new Map();
const told = new Set();
let root = process.cwd();

function send(message) {
  const text = JSON.stringify({ jsonrpc: '2.0', ...message });
  write(`Content-Length: ${Buffer.byteLength(text)}\r\n\r\n${text}`);
}

/** Tell the user something, once. */
function tell(message) {
  if (!told.has(message)) {
    told.add(message);
    send({ method: 'window/showMessage', params: { type: 1, message } });
  }
}

const firstLine = (error) => String(error?.message ?? error).split('\n')[0].trim();

/** The folders around a file, from the inside out, up to the project's. */
function* folders(file) {
  for (let at = path.dirname(file); ; at = path.dirname(at)) {
    yield at;
    if (at === root || at === path.dirname(at)) {
      return;
    }
  }
}

const has = (folder, names) => names.some((name) => fs.existsSync(path.join(folder, name)));

function packageIn(folder) {
  try {
    return JSON.parse(fs.readFileSync(path.join(folder, 'package.json'), 'utf8'));
  } catch {
    return {};
  }
}

/** Load a package the way the code in `file` would get it. */
function load(file, name) {
  try {
    return createRequire(file)(name);
  } catch (error) {
    if (error.code !== 'MODULE_NOT_FOUND' || !String(error.message).includes(`'${name}'`)) {
      tell(`${name}: ${firstLine(error)}`);
    }
    return null;
  }
}

/** The folder ESLint is set up in for a file, or nothing when the project doesn't use it. */
function lintFolder(file) {
  const all = [...folders(file)];
  const flat = all.find((folder) => has(folder, FLAT));
  // The old kind adds up the settings of every folder, so any of them will do.
  return flat ?? all.findLast((folder) => has(folder, OLD) || packageIn(folder).eslintConfig);
}

async function linter(file, fix) {
  const cwd = CODE.test(file) ? lintFolder(file) : undefined;
  if (!cwd) {
    return null;
  }
  const key = `${fix} ${cwd}`;
  if (!linters.has(key)) {
    const eslint = load(file, 'eslint');
    if (!eslint) {
      return null;
    }
    const Linter = eslint.loadESLint ? await eslint.loadESLint({ cwd }) : eslint.ESLint;
    linters.set(key, new Linter({ cwd, fix }));
  }
  return linters.get(key);
}

async function lint(file, text, fix) {
  const eslint = text.length > MAX_TEXT ? null : await linter(file, fix);
  return eslint ? (await eslint.lintText(text, { filePath: file, warnIgnored: false }))[0] : undefined;
}

/** A place as a line and a column, both from 0. */
function place(text, at) {
  const before = text.slice(0, at);
  return { line: before.split('\n').length - 1, character: at - (before.lastIndexOf('\n') + 1) };
}

const range = (text, [from, to]) => ({ start: place(text, from), end: place(text, to) });

function diagnostic(message) {
  const start = { line: Math.max(0, (message.line ?? 1) - 1), character: Math.max(0, (message.column ?? 1) - 1) };
  const end = message.endLine ? { line: message.endLine - 1, character: message.endColumn - 1 } : { ...start, character: start.character + 1 };
  return {
    range: { start, end },
    severity: message.severity === 2 ? 1 : 2,
    source: 'eslint',
    code: message.ruleId ?? undefined,
    message: message.message,
  };
}

/** Half-typed code can't be read, which the language's own server says better. Wrong settings do count. */
const counts = (message) => !message.fatal || !message.line || /parserOptions|project ?service/i.test(message.message);

async function check(uri) {
  const file = open.get(uri);
  if (!file) {
    return;
  }
  const version = file.version;
  let messages = [];
  try {
    messages = (await lint(file.path, file.text, false))?.messages ?? [];
  } catch (error) {
    tell(`ESLint: ${firstLine(error)}`);
  }
  if (open.get(uri) !== file || file.version !== version) {
    return;
  }
  const found = messages.filter(counts).slice(0, MAX_PROBLEMS);
  file.found = found.map((message) => ({ message, diagnostic: diagnostic(message) }));
  send({ method: 'textDocument/publishDiagnostics', params: { uri, version, diagnostics: file.found.map((one) => one.diagnostic) } });
}

function checkSoon(uri) {
  const file = open.get(uri);
  if (file && CODE.test(file.path)) {
    clearTimeout(file.timer);
    file.timer = setTimeout(check, WAIT, uri);
  }
}

const changes = (uri, edits) => ({ changes: { [uri]: edits } });
const change = (text, fix) => ({ range: range(text, fix.range), newText: fix.text });

/** A comment above a line that lets a rule be broken there. */
function allowLine(file, line, rule) {
  const lines = file.text.split('\n');
  const above = lines[line - 1] ?? '';
  const known = /eslint-disable-next-line [^*]*?(?=\s*(\*\/|--|\r?$))/.exec(above);
  if (known) {
    const at = { line: line - 1, character: known.index + known[0].length };
    return { range: { start: at, end: at }, newText: `, ${rule}` };
  }
  const indent = /^\s*/.exec(lines[line] ?? '')[0].replace('\r', '');
  // Between tags, only a comment in brackets is one.
  const tags = /\.[jt]sx$/i.test(file.path) && /^\s*[<{]/.test(lines[line]) && /[>}]\s*$/.test(above) && !/=>\s*$/.test(above);
  const comment = `eslint-disable-next-line ${rule}`;
  const at = { line, character: 0 };
  const end = above.endsWith('\r') || lines[line]?.endsWith('\r') ? '\r\n' : '\n';
  return { range: { start: at, end: at }, newText: `${indent}${tags ? `{/* ${comment} */}` : `// ${comment}`}${end}` };
}

function allowFile(file, rule) {
  const line = file.text.startsWith('#!') ? 1 : 0;
  const at = { line, character: 0 };
  return { range: { start: at, end: at }, newText: `/* eslint-disable ${rule} */${file.text.includes('\r\n') ? '\r\n' : '\n'}` };
}

/** Everything ESLint can put right by itself, as one change. */
async function fixAll(uri, file) {
  const fixed = (await lint(file.path, file.text, true))?.output;
  return fixed === undefined ? [] : [{ range: range(file.text, [0, file.text.length]), newText: fixed }];
}

const before = (a, b) => a.line < b.line || (a.line === b.line && a.character <= b.character);

async function fixes({ textDocument: { uri }, range: at, context }) {
  const file = open.get(uri);
  if (!file) {
    return [];
  }
  if (context.only?.some((kind) => kind.startsWith('source'))) {
    const edits = await fixAll(uri, file);
    return edits.length > 0 ? [{ title: 'ESLint: fix everything in this file', kind: 'source.fixAll.eslint', edit: changes(uri, edits) }] : [];
  }
  const here = (file.found ?? []).filter((one) => before(one.diagnostic.range.start, at.end) && before(at.start, one.diagnostic.range.end));
  const list = [];
  const quiet = [];
  for (const { message } of here) {
    const rule = message.ruleId;
    if (message.fix) {
      list.push({ title: `ESLint: fix ${rule}`, kind: 'quickfix', isPreferred: true, edit: changes(uri, [change(file.text, message.fix)]) });
    }
    for (const one of message.suggestions ?? []) {
      list.push({ title: `ESLint: ${one.desc}`, kind: 'quickfix', edit: changes(uri, [change(file.text, one.fix)]) });
    }
    if (rule) {
      const line = message.line - 1;
      quiet.push({ title: `ESLint: allow ${rule} on this line`, kind: 'quickfix', edit: changes(uri, [allowLine(file, line, rule)]) });
      quiet.push({ title: `ESLint: allow ${rule} in this file`, kind: 'quickfix', edit: changes(uri, [allowFile(file, rule)]) });
    }
  }
  if (here.length > 0 && file.found.filter((one) => one.message.fix).length > 1) {
    // Worked out once it is picked.
    list.push({ title: 'ESLint: fix everything in this file', kind: 'quickfix', data: { uri } });
  }
  return [...list, ...quiet];
}

/** Whether the project formats a file with Prettier: it has settings for it, or it is in a package.json. */
async function usesPrettier(prettier, file) {
  const settings = await prettier.resolveConfigFile(file);
  const inside = settings && !path.relative(root, settings).startsWith('..');
  const listed = (all) => all.dependencies?.prettier || all.devDependencies?.prettier;
  return inside || [...folders(file)].some((folder) => listed(packageIn(folder)));
}

/** The changes Prettier makes, or nothing when it isn't up to Prettier. */
async function format({ textDocument: { uri }, range: part }) {
  const file = open.get(uri);
  const prettier = file && load(file.path, 'prettier');
  if (!prettier || !(await usesPrettier(prettier, file.path))) {
    return null;
  }
  try {
    prettier.clearConfigCache();
    const ignorePath = path.join([...folders(file.path)].find((folder) => has(folder, ['.prettierignore'])) ?? root, '.prettierignore');
    const settings = await prettier.resolveConfig(file.path, { editorconfig: true });
    const about = await prettier.getFileInfo(file.path, { ignorePath, plugins: settings?.plugins ?? [], resolveConfig: true });
    if (about.ignored) {
      return [];
    }
    if (!about.inferredParser && !settings?.parser) {
      return null;
    }
    const text = file.text;
    const lines = text.split('\n');
    const offset = (at) => lines.slice(0, at.line).reduce((sum, line) => sum + line.length + 1, 0) + at.character;
    const only = part ? { rangeStart: offset(part.start), rangeEnd: offset(part.end) } : {};
    // Line endings stay what they are, unless the project wants others.
    const endOfLine = settings?.endOfLine ?? 'auto';
    const made = await prettier.format(text, { ...settings, ...only, endOfLine, filepath: file.path });
    return made === text ? [] : [{ range: range(text, [0, text.length]), newText: made }];
  } catch (error) {
    throw new Error(`Prettier: ${firstLine(error).replace('SyntaxError: ', '')}`);
  }
}

const answers = {
  initialize({ rootUri }) {
    root = rootUri ? fileURLToPath(rootUri) : root;
    // Plugins are looked for from here.
    process.chdir(root);
    return {
      capabilities: {
        textDocumentSync: 1,
        codeActionProvider: { resolveProvider: true },
        documentFormattingProvider: true,
        documentRangeFormattingProvider: true,
      },
    };
  },
  shutdown: () => null,
  'textDocument/codeAction': fixes,
  async 'codeAction/resolve'(fix) {
    const file = open.get(fix.data?.uri);
    return file ? { ...fix, edit: changes(fix.data.uri, await fixAll(fix.data.uri, file)) } : fix;
  },
  'textDocument/formatting': format,
  'textDocument/rangeFormatting': format,
};

const hears = {
  exit: () => process.exit(),
  'textDocument/didOpen'({ textDocument: { uri, version, text } }) {
    open.set(uri, { path: fileURLToPath(uri), version, text });
    checkSoon(uri);
  },
  'textDocument/didChange'({ textDocument: { uri, version }, contentChanges }) {
    const file = open.get(uri);
    if (file) {
      Object.assign(file, { version, text: contentChanges.at(-1).text, found: undefined });
      checkSoon(uri);
    }
  },
  'textDocument/didClose'({ textDocument: { uri } }) {
    clearTimeout(open.get(uri)?.timer);
    open.delete(uri);
    send({ method: 'textDocument/publishDiagnostics', params: { uri, diagnostics: [] } });
  },
  'workspace/didChangeWatchedFiles'({ changes: all }) {
    const names = all.map((one) => path.basename(fileURLToPath(one.uri)));
    if (names.some((name) => SETTINGS.test(name))) {
      linters = new Map();
      told.clear();
    }
    // Rules that know types also look at other files.
    if (names.some((name) => SETTINGS.test(name) || CODE.test(name))) {
      [...open.keys()].forEach(checkSoon);
    }
  },
};

async function take({ id, method, params }) {
  if (id === undefined) {
    return hears[method]?.(params);
  }
  if (!method) {
    return undefined;
  }
  try {
    if (!answers[method]) {
      throw new Error('not supported');
    }
    return send({ id, result: (await answers[method](params)) ?? null });
  } catch (error) {
    return send({ id, error: { code: -32603, message: firstLine(error) } });
  }
}

let read = Buffer.alloc(0);
process.stdin.on('data', (data) => {
  read = Buffer.concat([read, data]);
  for (;;) {
    const head = read.indexOf('\r\n\r\n');
    const length = head < 0 ? null : /content-length: *(\d+)/i.exec(read.subarray(0, head).toString());
    const end = length ? head + 4 + Number(length[1]) : Infinity;
    if (read.length < end) {
      return;
    }
    const message = JSON.parse(read.subarray(head + 4, end).toString());
    read = read.subarray(end);
    take(message);
  }
});
process.stdin.on('end', () => process.exit());
// A mistake in one rule or plugin shouldn't end all of it.
process.on('unhandledRejection', (error) => console.error(error));
