// CodeCraft's own language server for HTML, CSS, SCSS, Less and JSON. The checking is done by the
// libraries VS Code uses for CSS and JSON, and by html-validate. Nothing in the project is run.
'use strict';

const fs = require('node:fs/promises');
const path = require('node:path');
const { fileURLToPath } = require('node:url');
const vm = require('node:vm');
const { createConnection, TextDocuments, TextDocumentSyncKind } = require('vscode-languageserver/node');
const { TextDocument } = require('vscode-languageserver-textdocument');
const css = require('vscode-css-languageservice');
const html = require('vscode-html-languageservice');
const json = require('vscode-json-languageservice');
const { HtmlValidate, StaticConfigLoader } = require('html-validate');

const WAIT = 250;
const MAX_TEXT = 2 * 1024 * 1024;
const MAX_PROBLEMS = 500;
const ERROR = 1;
const WARNING = 2;
// "Couldn't load the schema", which says nothing about the file.
const SCHEMA_FAILED = 0x300;
// Rules about pages that work, but not for everyone.
const ADVICE = /^(aria|area|wcag|input-missing|hidden|text-content|deprecated|no-deprecated|prefer|svg-focusable)/;
const JS_TYPES = ['', 'text/javascript', 'application/javascript'];

const connection = createConnection();
const documents = new TextDocuments(TextDocument);

const styles = {
  css: css.getCSSLanguageService(),
  scss: css.getSCSSLanguageService(),
  less: css.getLESSLanguageService(),
};
const pages = html.getLanguageService();
const data = json.getLanguageService({
  schemaRequestService: loadSchema,
  workspaceContext: { resolveRelativePath: (relative, from) => new URL(relative, from).toString() },
});
data.configure({
  validate: true,
  schemas: [
    { uri: 'https://www.schemastore.org/package.json', fileMatch: ['package.json'] },
    { uri: 'https://www.schemastore.org/tsconfig.json', fileMatch: ['tsconfig.json', 'tsconfig.*.json'] },
    { uri: 'https://www.schemastore.org/jsconfig.json', fileMatch: ['jsconfig.json', 'jsconfig.*.json'] },
  ],
});
const validator = new HtmlValidate(
  new StaticConfigLoader({
    root: true,
    extends: ['html-validate:standard'],
    rules: {
      // Matters of taste, and things browsers are fine with.
      'attr-quotes': 'off',
      'doctype-style': 'off',
      'no-implicit-button-type': 'off',
      'no-inline-style': 'off',
      'no-raw-characters': 'off',
      'no-trailing-whitespace': 'off',
      'void-style': 'off',
    },
  }),
);

async function loadSchema(uri) {
  if (uri.startsWith('file:')) {
    return fs.readFile(fileURLToPath(uri), 'utf8');
  }
  if (!uri.startsWith('https:')) {
    throw new Error('Only https is allowed.');
  }
  const answer = await fetch(uri, { signal: AbortSignal.timeout(5000) });
  if (!answer.ok) {
    throw new Error(`The server answered ${answer.status}.`);
  }
  return answer.text();
}

/** The document with everything outside `parts` blank, so places stay the same. */
function only(document, parts, language) {
  const text = document.getText();
  const blank = (from, to) => text.slice(from, to).replace(/[^\r\n]/g, ' ');
  let out = '';
  let at = 0;
  for (const part of parts) {
    out += blank(at, part.start) + text.slice(part.start, part.end);
    at = part.end;
  }
  return TextDocument.create(document.uri, language, document.version, out + blank(at));
}

function checkStyles(document, language) {
  const service = styles[language];
  const tailwind = /@(tailwind|apply|theme|utility|custom-variant|source|plugin|config)\b/.test(document.getText());
  const settings = { validate: true, lint: { unknownAtRules: tailwind ? 'ignore' : 'warning' } };
  return service.doValidation(document, service.parseStylesheet(document), settings);
}

async function checkJson(document, loose) {
  if (document.getText().trim() === '') {
    return [];
  }
  const how = loose ? 'ignore' : 'error';
  const found = await data.doValidation(document, data.parseJSONDocument(document), { comments: how, trailingCommas: how });
  const real = found.filter((problem) => problem.code !== SCHEMA_FAILED);
  return real.map((problem) => ({ ...problem, source: problem.source ?? 'json' }));
}

/** The scripts and styles in a page. */
function embedded(document) {
  const { TokenType } = html;
  const text = document.getText();
  const scanner = pages.createScanner(text);
  const found = [];
  let attribute = '';
  let attributes = {};
  for (let token = scanner.scan(); token !== TokenType.EOS; token = scanner.scan()) {
    const part = { start: scanner.getTokenOffset(), end: scanner.getTokenEnd() };
    const read = scanner.getTokenText();
    if (token === TokenType.StartTag) {
      attributes = {};
    } else if (token === TokenType.AttributeName) {
      attribute = read.toLowerCase();
      attributes[attribute] = '';
    } else if (token === TokenType.AttributeValue) {
      attributes[attribute] = read.replace(/^["']|["']$/g, '').toLowerCase();
    } else if (token === TokenType.Styles) {
      found.push({ ...part, kind: 'css' });
    } else if (token === TokenType.Script && !attributes.lang) {
      const type = attributes.type ?? '';
      if (JS_TYPES.includes(type)) {
        found.push({ ...part, kind: 'js' });
      } else if (type === 'importmap' || type === 'speculationrules' || type.endsWith('json')) {
        found.push({ ...part, kind: 'json' });
      }
    }
  }
  return found;
}

/** A mistake that keeps a script from starting. The script is only compiled, never run. */
function checkScript(document, part) {
  const start = document.positionAt(part.start);
  try {
    new vm.Script(document.getText().slice(part.start, part.end), { filename: 'script', importModuleDynamically: undefined });
    return [];
  } catch (error) {
    const place = /^script:(\d+)\r?\n.*\r?\n( *)(\^+)/.exec(String(error.stack));
    const line = place ? Number(place[1]) - 1 : 0;
    const from = (place ? place[2].length : 0) + (line === 0 ? start.character : 0);
    const range = {
      start: { line: start.line + line, character: from },
      end: { line: start.line + line, character: from + (place ? place[3].length : 1) },
    };
    return [{ range, severity: ERROR, source: 'javascript', message: String(error.message) }];
  }
}

async function checkPage(document) {
  const text = document.getText();
  // Files with template code in them only become HTML later.
  if (/\{\{|\{%|<%|<\?php/.test(text)) {
    return [];
  }
  const found = [];
  const report = await validator.validateString(text, 'page.html');
  for (const message of report.results.flatMap((result) => result.messages)) {
    const start = { line: message.line - 1, character: message.column - 1 };
    const at = document.offsetAt(start);
    found.push({
      range: { start, end: document.positionAt(at + Math.max(1, message.size)) },
      severity: message.severity === 2 && !ADVICE.test(message.ruleId) ? ERROR : WARNING,
      source: 'html',
      code: message.ruleId,
      message: message.message,
    });
  }
  const parts = embedded(document);
  const sheets = parts.filter((part) => part.kind === 'css');
  if (sheets.length > 0) {
    found.push(...checkStyles(only(document, sheets, 'css'), 'css'));
  }
  for (const part of parts) {
    if (part.kind === 'js') {
      found.push(...checkScript(document, part));
    } else if (part.kind === 'json') {
      const inner = only(document, [part], 'json');
      found.push(...(await checkJson(inner, false)));
    }
  }
  return found;
}

function check(document) {
  if (document.getText().length > MAX_TEXT) {
    return [];
  }
  switch (document.languageId) {
    case 'html':
      return checkPage(document);
    case 'json':
    case 'jsonc':
      return checkJson(document, document.languageId === 'jsonc');
    default:
      return checkStyles(document, document.languageId);
  }
}

function completeStyles(document, language, position) {
  const service = styles[language];
  return service.doComplete(document, position, service.parseStylesheet(document));
}

function completePage(document, position) {
  const at = document.offsetAt(position);
  const part = embedded(document).find((one) => one.start <= at && at <= one.end);
  if (part?.kind === 'css') {
    return completeStyles(only(document, [part], 'css'), 'css', position);
  }
  return part ? null : pages.doComplete(document, position, pages.parseHTMLDocument(document));
}

/** What can stand at a place. */
function complete(document, position) {
  if (document.getText().length > MAX_TEXT) {
    return null;
  }
  switch (document.languageId) {
    case 'html':
      return completePage(document, position);
    case 'json':
    case 'jsonc':
      return data.doComplete(document, position, data.parseJSONDocument(document));
    default:
      return completeStyles(document, document.languageId, position);
  }
}

function explainStyles(document, language, position) {
  const service = styles[language];
  return service.doHover(document, position, service.parseStylesheet(document));
}

/** What is known about the name at a place. */
function explain(document, position) {
  if (document.getText().length > MAX_TEXT) {
    return null;
  }
  switch (document.languageId) {
    case 'html': {
      const at = document.offsetAt(position);
      const part = embedded(document).find((one) => one.start <= at && at <= one.end);
      if (part?.kind === 'css') {
        return explainStyles(only(document, [part], 'css'), 'css', position);
      }
      return part ? null : pages.doHover(document, position, pages.parseHTMLDocument(document));
    }
    case 'json':
    case 'jsonc':
      return data.doHover(document, position, data.parseJSONDocument(document));
    default:
      return explainStyles(document, document.languageId, position);
  }
}

const styleFixes = (document, language, range, context) =>
  styles[language].doCodeActions2(document, range, context, styles[language].parseStylesheet(document));

/** What can be done about problems in a range. Only the CSS checker knows. */
function fixes(document, range, context) {
  if (document.getText().length > MAX_TEXT || document.languageId.startsWith('json')) {
    return [];
  }
  if (document.languageId !== 'html') {
    return styleFixes(document, document.languageId, range, context);
  }
  const at = document.offsetAt(range.start);
  const part = embedded(document).find((one) => one.kind === 'css' && one.start <= at && at <= one.end);
  return part ? styleFixes(only(document, [part], 'css'), 'css', range, context) : [];
}

/** The changes that format a file, or a part of it. */
function format(document, range, options) {
  const text = document.getText();
  if (text.length > MAX_TEXT) {
    return null;
  }
  const newline = { insertFinalNewline: text.endsWith('\n'), endWithNewline: text.endsWith('\n') };
  const all = range ?? { start: { line: 0, character: 0 }, end: document.positionAt(text.length) };
  switch (document.languageId) {
    case 'html':
      return pages.format(document, all, { ...options, ...newline, wrapLineLength: 120, templating: true });
    case 'json':
    case 'jsonc':
      return data.format(document, all, { ...options, ...newline });
    default:
      return styles[document.languageId].format(document, all, { ...options, ...newline });
  }
}

const waiting = new Map();

function checkSoon(document) {
  clearTimeout(waiting.get(document.uri));
  const run = async () => {
    const version = document.version;
    let diagnostics = [];
    try {
      diagnostics = await check(document);
    } catch (error) {
      console.error(`${path.basename(document.uri)}: ${error}`);
    }
    if (documents.get(document.uri) === document && document.version === version) {
      connection.sendDiagnostics({ uri: document.uri, version, diagnostics: diagnostics.slice(0, MAX_PROBLEMS) });
    }
  };
  waiting.set(document.uri, setTimeout(run, WAIT));
}

connection.onInitialize(() => ({
  capabilities: {
    textDocumentSync: TextDocumentSyncKind.Incremental,
    hoverProvider: true,
    codeActionProvider: true,
    documentFormattingProvider: true,
    documentRangeFormattingProvider: true,
    completionProvider: { triggerCharacters: ['<', '/', '"', '=', ':', '-', '@', '#', '.'] },
  },
}));
connection.onCompletion(({ textDocument, position }) => {
  const document = documents.get(textDocument.uri);
  return document ? complete(document, position) : null;
});
connection.onHover(({ textDocument, position }) => {
  const document = documents.get(textDocument.uri);
  return document ? explain(document, position) : null;
});
connection.onCodeAction(({ textDocument, range, context }) => {
  const document = documents.get(textDocument.uri);
  return document ? fixes(document, range, context) : [];
});
connection.onDocumentFormatting(({ textDocument, options }) => {
  const document = documents.get(textDocument.uri);
  return document ? format(document, undefined, options) : null;
});
connection.onDocumentRangeFormatting(({ textDocument, range, options }) => {
  const document = documents.get(textDocument.uri);
  return document ? format(document, range, options) : null;
});
// A schema in the project may have changed.
connection.onDidChangeWatchedFiles(({ changes }) => {
  const known = changes.filter((change) => data.resetSchema(change.uri));
  if (known.length > 0) {
    documents.all().forEach(checkSoon);
  }
});
documents.onDidChangeContent(({ document }) => checkSoon(document));
documents.onDidClose(({ document }) => {
  clearTimeout(waiting.get(document.uri));
  waiting.delete(document.uri);
  connection.sendDiagnostics({ uri: document.uri, diagnostics: [] });
});
documents.listen(connection);
connection.listen();
