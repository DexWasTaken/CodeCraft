# CodeCraft plan

CodeCraft (working title) is a native IDE in Rust + egui, built for one developer's daily work in TypeScript/JavaScript and Python. It follows the JetBrains-style layout and workflow: tool windows docked around a central editor, deep language understanding, search across everything, quick fixes, run/debug and Git. The visuals are its own. See [PRODUCT.md](PRODUCT.md) for product facts and [DESIGN.md](DESIGN.md) for the design system.

## Decisions so far

| Area | Decision |
|---|---|
| Stack | Rust + egui/eframe, one native binary, Windows first |
| Languages for v1 | TypeScript/JavaScript, Python |
| v1 features | Tool windows + layout, a project-wide code model, search across everything, refactors, inspections and quick fixes, run/test/debug, VCS |
| Code understanding | Hybrid: our own index (tree-sitter, every file) for structure and navigation, language servers for types, plus our own code where they fall short |
| Layout | JetBrains-style: top toolbar, tool-window stripes on both edges, project tree, tabs + breadcrumbs, bottom tool window, status bar |
| Themes | Dark (neutral charcoal, default), Light (pale mint), Forest (the icon's green), plus Black, Midnight, Ocean, Ember, Slate, Violet, Paper and Contrast; custom themes; text colours chosen separately |
| Corners | Square (flat, joined panels), Standard (floating panels, 8px, default), Rounded (16px panels, pill selections), or exact sizes with sliders |
| Change colours | Yellow = modified, green = added, grey = removed, everywhere (gutter, tree, tabs, toolbar) |
| Names | No JetBrains trademarks: "Find anything", "Quick fixes", etc. |
| Plugins | Not in v1. Everything goes through the internal command registry and extension points, so a plugin API can come later without a rewrite |

## What we take from JetBrains IDEs

Their strength is that they understand code rather than edit text. Each strength below has a home in the plan.

| Strength | How CodeCraft gets it | Milestone |
|---|---|---|
| **A semantic model of the code.** Every file parsed into a tree, with indexes over the whole project; navigation works on symbols, not strings | `model` crate: tree-sitter parses every project file incrementally into symbols, scopes, imports and references, kept in an on-disk index. Language servers add types and resolve what the tree alone can't. Go to definition, find usages and "what calls this?" use both | M2 (index), M3 (types) |
| **Refactoring you can trust.** Rename, extract, change signature, move and inline update every reference, including comments, strings and config | `refactor` crate. Language-server refactors where they're good (TS: rename, move to file, extract), our own where they're thin (Python extract method, change signature, inline). Every refactor shows a preview of all edits across files, applies them as **one undo step across files**, and offers matches in comments, strings and config separately so nothing changes by surprise | M3 (rename), M6 |
| **Inspections and quick fixes.** Many checks as you type, most with an Alt+Enter fix | Diagnostics from the language servers and linters (`ruff`, ESLint), plus our own checks on the syntax tree (unused imports and variables, unreachable code, shadowed names). Alt+Enter merges every source's fixes into one list. Results show in the gutter, scrollbar, Problems window and status bar. Any check can be suppressed per line, file or project | M3 |
| **Deep, language-specific tooling.** Each IDE knows its ecosystem and frameworks | TS/JS: `package.json` scripts, `tsconfig` paths, JSX. Python: interpreter and venv detection (venv, uv, poetry), `pyproject.toml`. Then framework support: React and Next.js (components, routes), Django and FastAPI (routes, models, settings) | M3, M8 |
| **Integrated workflow.** Debugger, tests, database, VCS with a good diff and merge, run configurations, all on the same code model | Run configurations and a test runner (pytest, Vitest/Jest) with run icons in the gutter and results linked to code. Git with side-by-side diff and a three-way merge view. A debugger. A database tool (SQLite, PostgreSQL) whose SQL completion uses the schema. All of them use `model` for symbols and locations | M4, M5, M7, M8 |
| **Consistency and polish.** Same keymap everywhere, search everywhere, local history, structural search, years-long stability | One command registry drives menus, keymap and "Find anything" (double Shift). Local history: every file's versions kept outside Git, browsable and restorable. Structural search and replace using tree-sitter patterns. Stability: no panics in app code (lint-enforced already), crash-safe saves (already), session restore, long-run soak tests | M1, M2, M4, M8, M9 |

Profilers are not planned for v1.

## What we avoid from JetBrains IDEs

Their weaknesses are heavy indexing, high RAM use and slow startup, and language servers exposing less than a native engine. Each has a fix in the plan and a number to hold it to.

| Weakness | How CodeCraft avoids it |
|---|---|
| **Heavy indexing** | Indexing runs in the background and never blocks typing, opening files or saving. It is incremental: only changed files are re-parsed, and the index is saved to disk so a restart picks up where it left off. It skips ignored files (`.gitignore`, `node_modules`, venvs), reading only the type declarations of packages the project imports. Progress shows in the status bar, and features that need the index say so instead of returning wrong answers |
| **High RAM use** | Language servers start only when a file of their language opens, and stop after a while unused. One server per language per project. The index lives on disk and is memory-mapped, not held in RAM. Editor caches are per visible line. Memory is measured on a reference project every milestone |
| **Slow startup** | The window and the last session appear before anything else loads. Indexing and language servers start after the first frame |
| **Language servers expose less than a native engine** | The hybrid model above: our index covers navigation, usages, structure and structural search on its own. For TypeScript, use `vtsls`, which exposes more of tsserver's refactors than `typescript-language-server`. Our own refactor code fills the gaps, mostly for Python |

### Performance budgets

Measured on a reference project of about 100k lines of TS and Python on a mid-range laptop. A milestone isn't done if it breaks one of these.

| Measure | Budget |
|---|---|
| Launch to an editable window with the last session | under 1 s |
| Keypress to frame | under 16 ms, also while indexing |
| First full index (cold) | under 20 s, in the background |
| Re-index after a file save | under 100 ms |
| App memory, language servers not counted | under 400 MB |
| Opening a 50k-line file | under 300 ms, scrolling at 60 fps |

## Architecture (Cargo workspace)

| Crate | Job | Main building blocks | Status |
|---|---|---|---|
| `codecraft-text` | Text buffer, cursors, selections, undo/redo, line index | `ropey` | started |
| `codecraft-theme` | Theme and corner tokens → `egui::Style` | `egui` | started |
| `codecraft` (app) | Window, tool-window layout, editor widget, menus | `eframe` | started |
| `codecraft-syntax` | Highlighting, folding, outline, structural selection | `tree-sitter` + TS/TSX/JS/Python/Rust/HTML/CSS/JSON grammars, a line lexer for the rest | started |
| `history` | Local history: file versions outside Git, multi-file undo for refactors | own, on-disk store | M1 |
| `project` | Project model, file watching, `.gitignore`-aware walking, interpreter and package detection | `notify`, `ignore` | M0–M3 |
| `codecraft-model` | The code model: per-file symbols, scopes, imports and references from tree-sitter, project-wide indexes, persisted and incremental | `tree-sitter`, own binary file read whole (memory mapping needs unsafe code, and 580,000 lines load in 0.06 s) | done |
| `index` | Fuzzy matching, find in files, structural search | own matching and `regex`, in the app for now | M2 done, M8 |
| `actions` | One registry of every command (id, name, shortcut) for menus, keymap and search | own, in the app (`commands.rs`) | done |
| `codecraft-lsp` | Language-server client (JSON-RPC over stdio); lazy start and idle stop are in the app | `serde_json`; `vtsls`, `basedpyright`, `rust-analyzer`, `ruff server`, our own for HTML/CSS/JSON and for ESLint and Prettier | type hints still to come in M3 |
| `inspect` | Our own inspections and quick fixes on the syntax tree, merged with server diagnostics | own | M3 |
| `refactor` | Refactor engine: plan edits, preview, apply as one undo step across files | own + language-server code actions, in the app for now (`rename.rs`, `changes.rs`) | M3 (rename) done, M6 |
| `codecraft-terminal` | Built-in terminal: runs a shell and keeps what it shows; the window is in the app (`terminal.rs`) | `alacritty_terminal`, `portable-pty` | done |
| `run` | Run configurations, output console, test runner | own | M4 |
| `vcs` | Changes, diff, three-way merge, commit, blame, log | `gix` (read), `git` CLI (write) | M5 |
| `debug` | Debugger client (DAP) | `js-debug`, `debugpy` | M7 |
| `db` | Database tool: connections, schema tree, query console | `sqlx` | M8 |

The editor is a custom widget, not `egui::TextEdit`: it lays out only visible lines, caches line layouts, and draws its own gutter, inlay hints and diagnostics.

## Milestones

The order follows what is missed most in daily work: first what helps while writing code, then running it, then committing it. Bigger refactors and the debugger come after that, as other tools can fill in for them.

Next, in this order:

1. Run (M4 part 3): run the current file and `package.json` scripts, with output and clickable stack traces.
2. Tests (M4 part 4): pytest, Vitest and Jest, with run icons in the gutter.
3. Git for every day (M5 part 1): changes, diff, commit, push, pull and branches.
4. Type hints and our own checks (M3 part 6).
5. The rest of Git, then refactoring and the debugger.

1. **M0 Skeleton:** window with the full layout, the three themes and corner styles, project tree, tabs, a basic editor (typing, selection, undo, scrolling) and save. *Done: layout, themes, tree with Git colours that follows the disk, a tab bar that scrolls to the active tab, editing (caret, selection, clipboard, bracket pairs, auto-indent, grouped undo/redo, line commands), save with unsaved-change prompts, reloading files changed on disk (asking first over unsaved changes), opening a folder from inside the app, live change bars, colour boxes with a picker, CSS highlighting.*
2. **M1 Editor quality:** tree-sitter highlighting, folding and outline, multiple cursors, find/replace, split views, bracket matching, large-file speed, local history. *Done. Tree-sitter highlighting, folding and outline for TS, TSX, JS, Python and Rust (other languages keep the line lexer and fold by indentation), find in file, bracket matching, large-file speed (slow parses, change bars and folds run in the background and very long lines draw only the part on screen; at 50k lines a file opens in about 35 ms and a keypress takes under 5 ms), replace (Ctrl+R), multiple cursors, split views (two, three or four, one shared tab bar) and local history.*
3. **M2 Code model and search:** the `model` index (symbols, references, imports across the project, persisted, incremental, in the background), the command registry, double-Shift "Find anything" over files, symbols, actions and settings, recent files, find in files, go to definition and find usages from the index. *Done. The index holds definitions, uses and imports for TS, TSX, JS, Python and Rust, goes by names, scopes and imports (types come with M3), and is saved, incremental and built in the background. On it: go to definition (Ctrl+B, Ctrl+click), find usages (Alt+F7), back and forward. Also a Find window for usages and find in files, one command list for shortcuts, menus and search, and double Shift.*
4. **M3 Language smarts:** language servers (types, completion, hover, signature help, inlay hints), inspections from servers, linters and our own checks, Alt+Enter quick fixes, formatting, the Problems tool window, interpreter and package detection. *Part 1 done: errors as you type for TS, JS, Python, Rust, HTML, CSS and JSON, the Problems window, a bar that installs a missing server and asks whether the folder is trusted, and the Languages page to install and remove them. HTML, CSS and JSON also got real parsing, outlines, definitions and usages. Part 2 done: code completion from the servers, with imports, documentation and places to fill in, and from the file and the index when there is no server. Part 3 done: types and documentation on hover and with Ctrl+Q, parameter hints, exact definitions and usages (also into packages), and the Python environment of the project. Part 4 done: Alt+Enter quick fixes from every source in one list, with a bulb in the gutter, and formatting by key and on save, with the project's own Prettier, ESLint and Ruff where it uses them. Part 5 done: rename across files through the language servers, with a preview and one undo step. Part 6, after everyday Git: type hints in the code and our own checks.*
5. **M4 Terminal, Run and Tests:** in four parts. 1: the pty terminal, and the last session (open files, splits, carets) back at launch. 2: tool windows that can be moved, before more of them are added. 3: run configurations, `package.json` scripts, and an output console with clickable stack traces. 4: a test runner for pytest and Vitest/Jest with gutter run icons and results linked to code. *Part 1 done: terminals in tabs with PowerShell and other shells, theme colours, selection, scrolling back, mouse support for programs and the Python environment of the project; files, views, carets and tool windows come back per folder, and indexing and language servers start after the first frame. Still open for the terminal: asking before closing one where something runs, searching in it, and links. Part 2 done: every tool window can go to one of six places by dragging its icon or from a menu, with two on a side; icons can be hidden, Ctrl+Shift+F12 hides every window, and the arrangement is kept. Floating windows for a second screen and named layouts come with M9.*
6. **M5 Git:** in two parts. 1, for every day: the changes tool window, side-by-side diff, commit, push, pull and branches. 2: three-way merge, blame and log.
7. **M6 Refactoring:** rename also offers comments, strings and config, separately. Extract variable, function and method, inline, change signature, move file or symbol with import updates. Every refactor with a preview and one undo step across files.
8. **M7 Debugger:** breakpoints that run (the gutter already sets them), debug tool window (call stack, variables, watches), stepping.
9. **M8 Frameworks and tools:** React and Next.js, Django and FastAPI support, structural search and replace, database tool.
10. **M9 Polish:** keymap editor, tool windows that float or go on another screen, named layouts, the rest of the settings, long-run soak tests. *Started early: the Appearance and Editor pages, more themes and custom themes.*

## Risks

- **Editor widget:** speed, IME input and screen-reader support (AccessKit) need care in a custom widget.
- **Code model scope:** a tree-sitter index can't resolve types the way a compiler can. It must hand those questions to the language servers and say when it isn't sure, instead of guessing.
- **Python refactoring:** Python is dynamic, so some references can only be guessed. Refactors must show guessed matches separately in the preview, never apply them silently.
- **Index size and speed:** monorepos and big `node_modules` can blow the budgets. Strict ignore rules and declaration-only package indexing are the plan; the budgets above are the check.
- **Debugger:** the biggest milestone after the editor; `js-debug` and `debugpy` each behave a bit differently.
- **Name:** "CodeCraft" is a working title. Check it against existing products before any public release.
