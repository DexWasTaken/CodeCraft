# Language packs plan (M11)

**Parts 1, 2 and 3 are built.** Part 4 isn't there yet. The servers of YAML, Shell (npm) and Go (`go install`, at a fixed version) install in one click, and so do clangd, shfmt, shellcheck, clang-format and Go with gofmt, downloaded with a pinned size and SHA-256 (`download.rs`, Windows only). Installing gopls downloads Go first when there is none. The Languages page shows one row for each language, and one Install or Remove for its server, formatter and linter together; so does the Install button in the bar above a file.

Goal: anyone can add a language to CodeCraft with a small folder, without changing CodeCraft.

## What a pack is

A folder with a `pack.json` and, if it likes, an `icon.svg`. It lives in `%APPDATA%\CodeCraft\languages\<name>`. Some packs also come inside CodeCraft, in the same format.

```json
{
  "format": 1,
  "name": "YAML",
  "extensions": ["yaml", "yml"],
  "files": [],
  "comment": "#",
  "block_comment": null,
  "keys": ":",
  "keywords": [],
  "constants": ["true", "false", "null"],
  "server": {
    "program": "yaml-language-server",
    "args": ["--stdio"],
    "language": "yaml",
    "get": "https://github.com/redhat-developer/yaml-language-server",
    "settings": {}
  }
}
```

JSON, because CodeCraft already reads it, so packs need no new dependency.

## How it fits the code

- **Languages.** `Lang` (`codecraft-syntax/src/lexer.rs`) gets one more kind, a language from a pack. Packs are read as CodeCraft starts, and again with "Reload language packs".
- **Colours.** The line lexer, which already does TOML and SCSS, takes the comment marks and words from the pack.
- **Servers.** `Kind` (`setup.rs`) gets a server from a pack, and the fixed list of six in `servers.rs` becomes a list that can grow. Errors, completion, hover, rename and formatting then work as far as the server does them. The Problems window and the Languages page show it like the others.
- **Definitions and usages.** Today they only work for the languages CodeCraft indexes (`is_code`, checked in `main.rs` and `editor.rs`). For a pack they have to ask its server alone.
- **Icons.** A pack's `icon.svg`, or else the icon CodeCraft already has for that file name.

## Rules it keeps

- **A pack never comes from a project.** Only from CodeCraft itself and your own settings folder, so opening someone's code can't add a program to run.
- **Same trust as now.** A pack's server only starts in a trusted folder.
- **A pack can't take over.** It can't claim a file type CodeCraft already knows.
- **A broken pack is skipped.** The Languages page says which one and why.
- **A pack runs a program it names, found on `PATH`.** No paths and no shell.
- **Only packs inside CodeCraft are installed for you,** from a lock file with checksums, like the servers now. For your own packs, the bar says what to get and where.

## Build order

### Part 1: YAML as the first pack (done)

YAML shows as plain text today, and its server needs only Node.js.

- Read `pack.json` from CodeCraft and from the settings folder.
- Colours, comment toggling and the pack's icon.
- Its server, with the install bar, a row on the Languages page, and go to definition.
- YAML inside CodeCraft, installed in one click like the others.
- A short section in the README on making a pack.

Done when: a `.yaml` file has colours, errors and completion, and a second pack dropped into the settings folder works without a new build. Tests cover reading packs, bad packs, the colours and the server list.

### Part 2: more than colours and a server (done)

- A formatter and a linter as their own programs, run on one file at a time (`external.rs`).
- More than one server per pack. The first answers questions; all of them report mistakes and offer fixes.
- "Reload language packs".
- Packs for Go, C and C++, and Shell inside CodeCraft.

Tried with stand-in programs. The real gopls, gofmt, clangd, clang-format, bash-language-server, shfmt and shellcheck still need trying.

### Part 3: grammars (done)

Better colours, the outline and definitions without a server. Two things are needed:

- Colours and outlines driven by query files. Today they are written by hand in Rust for each language (`tree.rs`).
- A safe way to load a grammar. A native library would need `unsafe`, which the project forbids, and could run anything. A WebAssembly grammar is boxed in, but brings a runtime into the app.

**Measured on 11 December 2026** (tree-sitter 0.27 with its `wasm` feature, which brings Wasmtime 48; a release build on the desktop that PLAN.md uses, a throwaway copy of the project, and the Go grammar from tree-sitter's release):

| | Without | With the runtime |
|---|---|---|
| Size of `codecraft.exe` | 25.6 MB | 36.6 MB (+11 MB) |
| Launch to the window | 259 ms | 268 ms, which is within the noise |
| Memory with the 100k-line project | 165 MB private | 165 MB. With the runtime and the Go grammar loaded: 167 MB, 7 MB more in use |
| Loading the runtime and a grammar | | 0.2 ms engine, 9 ms store, 12 ms grammar |
| Parsing 40,000 lines of Go (674 KB) | | 150 ms the first time |
| Parsing again after one typed letter | | 2.4 ms, 5 ms the first time |
| For comparison: 50,000 lines of TypeScript, built in | | 180 to 210 ms, and 6 to 10 ms after a letter. A different grammar, so only a rough guide |

- **Speed and memory aren't the problem.** Per byte, a grammar in WebAssembly parsed about as fast as the built-in ones, and the app's budgets held.
- **The cost is the build.** The runtime's build script needs CMake, which this PC doesn't have, so everyone who builds CodeCraft and the automatic checks would need it. A clean build also took about two minutes longer (a rough figure, as it was built in steps). The measurement got around CMake with a patched copy of the crate in the scratchpad, which is not something to ship.
- **No `unsafe` in our code.** `WasmStore::new` and `load_language` are safe functions.
- **A grammar is still code a pack brings.** It can't touch memory or files outside its box, but a bad one can loop. Parsing would need a time limit.
- **Colours need more than a parser.** Query files for highlighting, the outline and folds still have to be built, and are most of the work.

What was built, on that result:

- A pack names a `grammar` (`.wasm`), and optionally `highlights.scm` and `outline.scm`. Go comes with CodeCraft in this form.
- Each file gets its own parser and box. The parse that takes long goes on for 6 ms in each frame (`Parsed::poll`), because the box belongs to the thread of the parser. Trees and queries can go to other threads, as they do for the built-in grammars.
- Colours are the captures of the query, with the later pattern winning. The outline comes from `@name` and `@definition.*`. Folds come from the brackets and the multi-line comments and strings, as for the built-in grammars.
- A grammar or query that is wrong is reported on the Languages page, and the file keeps the line lexer.
- The runtime's build needs CMake, which the README says. Cargo builds it with `--locked` in the release workflow, whose Windows image has CMake.
- Memory: about 4 MB for the runtime, and about 1 MB for each open file with a grammar.
- Not done: a time limit for a grammar that never ends, and a Rust grammar loaded once for all files.

### Part 4: yours to share

Your own snippets, importing VS Code themes, a guide for making packs and contributing, automatic checks for every change, and a list of small first tasks.

Debug adapters in packs wait for the debugger.

## What can go wrong

- **Colours are rough.** The line lexer knows no structure: in YAML, a `#` inside a web address would look like a comment. Part 1 should only treat `#` as one after a space.
- **Servers differ.** Some need settings or first messages that `pack.json` can't say yet.
- **The format changes.** `format` is there so an old pack still reads, or says clearly why not.
- **Online lookups.** The YAML server fetches schemas from the web by default. That is left on, and the Languages page says so.

## Not in this plan

VS Code extensions, a plugin API (2.x), and a place to download packs from.
