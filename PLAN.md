# CodeCraft plan

CodeCraft (working title) is a native IDE in Rust + egui. The goal is a fast, customisable and open source IDE: a free alternative to the JetBrains IDEs. It starts with TypeScript, JavaScript and Python, the daily work of its maker. It follows the JetBrains-style layout and workflow: tool windows docked around a central editor, deep language understanding, search across everything, quick fixes, run/debug and Git. The visuals are its own. See [PRODUCT.md](PRODUCT.md) for product facts and [DESIGN.md](DESIGN.md) for the design system.

## Decisions so far

| Area | Decision |
|---|---|
| Stack | Rust + egui/eframe, one native binary. Windows first; Linux and macOS are the last step of 1.0, once the product works (M12) |
| Languages | Deep support for TypeScript/JavaScript and Python in 1.0. Others come as language packs, see "Versions" |
| v1 features | Tool windows + layout, a project-wide code model, search across everything, refactors, inspections and quick fixes, run/test/debug, VCS |
| Code understanding | Hybrid: our own index (tree-sitter, every file) for structure and navigation, language servers for types, plus our own code where they fall short |
| Layout | JetBrains-style: top toolbar, tool-window stripes on both edges, project tree, tabs + breadcrumbs, bottom tool window, status bar |
| Themes | Dark (neutral charcoal, default), Light (pale mint), Forest (the icon's green), plus Black, Midnight, Ocean, Ember, Slate, Frosted, Violet, Paper and Contrast; custom themes; text colours and the code font chosen separately |
| Corners | Square (flat, joined panels), Standard (floating panels, 8px, default), Rounded (16px panels, pill selections), or exact sizes with sliders |
| Change colours | Yellow = modified, green = added, grey = removed, everywhere (gutter, tree, tabs, toolbar) |
| Names | No JetBrains trademarks: "Find anything", "Quick fixes", etc. |
| Plugins | No VS Code extensions. In 1.0, language packs, snippets and themes can be added without changing CodeCraft (M11). A plugin API comes in 2.x, as it is hard to change once people depend on it. Everything goes through one command registry, which prepares for that |

## Versions

| Version | Goal |
|---|---|
| **1.0** | Excellent for TypeScript, JavaScript and Python on Windows: debugger, refactoring, language packs, your own keys, snippets and themes. Then, as its last step, Linux and macOS |
| **1.x** | Frameworks, the database tool, and good packs for Rust, Go, PHP, C and C++: colours, errors, completion, go to definition, formatting and debugging |
| **2.x** | Packs for Java, Kotlin, C# and Ruby with colours, errors and completion, where a good free language server exists. A plugin API |

Speed, open source and one IDE for every language are what set CodeCraft apart. Matching JetBrains in every language isn't the aim: most languages come from people who use them, through language packs.

Not planned: Unity, Unreal Engine, and special support for Spring, Rails, Laravel and Symfony. With the plugin API, others can make those.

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

## The best of both worlds

The goal by the end of the plan: how JetBrains IDEs understand code and bring every tool together, with how light, open and easy to extend VS Code is. This table is for TypeScript, JavaScript and Python. What comes for other languages is under "Versions".

Work is counted in parts. One part is about as much as the terminal, or Run. The numbers are guesses, and the hard ones are the least certain. The rows are in the order they get built.

| Version | Goal | Best in | Milestone | Difficulty | Parts | What to expect |
|---|---|---|---|---|---|---|
| 1.0 | Git for every day: changes, diff, commit, push, pull, branches | both | M5 part 1, done | Medium | 2–3 | As good as both for daily use |
| 1.0 | Speed and stability: measure the budgets, long runs, a release build with an installer | VS Code | M9 part 1, done | Medium | 1–2 | Lighter than both, if the measurements agree |
| 1.0 | Tests: pytest, Vitest, Jest | JetBrains | M4 part 4, done | Medium | 2–3 | Close to JetBrains for these three |
| 1.0 | Debugger: breakpoints, stepping, variables, watches, also for tests | both | M7 | Hard | 4–6 | The everyday parts. Source maps and child processes are the hard bit |
| 1.0 | Language packs, snippets and themes that anyone can add without changing CodeCraft | VS Code | M11, done | Medium | 3–4 | Covers most of what extensions are used for, not the extensions themselves |
| 1.0 | Type hints and our own checks | JetBrains | M3 part 6 | Medium | 2–3 | Hints as good as both; far fewer checks than JetBrains |
| 1.0 | The rest of Git: three-way merge, parts of a file, log, blame | JetBrains | M5 part 2 | Hard | 3–4 | The merge view close to JetBrains, the log simpler |
| 1.0 | Refactoring TypeScript and JavaScript: extract, inline, move | JetBrains | M6 part 1 | Medium | 2–3 | As good as VS Code, with a preview and one undo step on top |
| 1.0 | Refactoring Python: extract, inline, move, change signature | JetBrains | M6 part 2 | Very hard | 4–6 | The common cases. JetBrains stays ahead |
| 1.0 | AI: an agent in a tool window, with its changes as a diff to accept | VS Code | M10 part 1 | Medium | 2–3 | Good, as the agent itself is made by others |
| 1.0 | AI: suggestions while typing | VS Code | M10 part 2 | Hard | 2–3 | Depends on which model service can be used, and costs money |
| 1.0 | Polish: keymap editor with a VS Code keymap, floating windows, layouts, terminal search and links | both | M9 part 2 | Medium | 2–4 | Good |
| 1.0 | Linux and macOS, once everything above works well on Windows | VS Code | M12 | Hard | 4–6 | The same app on all three. It needs computers and people to test it on |
| 1.x | React, Next.js, Django and FastAPI | JetBrains | M8 part 1 | Very hard | 4–6 | Routes, components and models. Never finished, as frameworks keep changing |
| 1.x | Database tool: SQLite and PostgreSQL | JetBrains | M8 part 2 | Hard | 3–4 | Browse, query and edit rows; much smaller than theirs |
| 1.x | Structural search and a Markdown preview | both | M8 part 3 | Medium | 2 | Good |

Together that is 42–62 parts, 33–50 of them for 1.0. There are three points to stop and look:

1. **No other IDE needed on a normal day:** after the debugger, 4–6 parts from now. Realistic.
2. **Better than VS Code for this work:** after refactoring TypeScript and the AI agent. Realistic, apart from extensions and remote work.
3. **As good as JetBrains at understanding code:** not realistic in full. They have over 20 years of work in it. The aim is the part used every day.

From the Git window on, CodeCraft is used for real work every day, and what annoys there goes before the next row. A row that isn't missed in daily use can be dropped, apart from language packs and Linux and macOS, which are there for other people.

Not planned, as the work is far bigger than the gain:

- **Running VS Code extensions.** They need VS Code's own extension host and a browser engine. M11 covers the languages and tools most of them bring.
- **Remote work (SSH, containers).** It splits the app in two halves that talk over a network, which touches everything. WSL comes first if it is ever needed; 6 parts or more.
- **Notebooks, profilers, live sharing** for now.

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

| Measure | Budget | Measured on 7 December 2026 |
|---|---|---|
| Launch to an editable window with the last session | under 1 s | 0.27 s |
| Keypress to frame | under 16 ms, also while indexing | 1 ms, at most 5 ms in a 50k-line file. The index was done before the first key |
| First full index (cold) | under 20 s, in the background | 0.3 s |
| Re-index after a file save | under 100 ms | 6 ms |
| App memory, language servers not counted | under 400 MB | 118 MB |
| Opening a 50k-line file | under 300 ms, scrolling at 60 fps | 38 ms, scrolling 1 ms a frame, the slowest 17 ms |

The numbers are from a release build on a desktop (Ryzen 5 7600X, RTX 4060 Ti, 32 GB), so a laptop will be slower. They are the cost of a frame without waiting for the screen. `tools/measure.mjs` repeats them.

The window is drawn with OpenGL (`glow`), as `wgpu` took 0.3 s longer to start and about 280 MB more. With it, every new thread costs some 27 KB that never comes back (seen with an NVIDIA driver), so short work goes through `codecraft_text::background`, which uses threads again.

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
| `codecraft-terminal` | Runs a shell or a program and keeps what it shows; the Terminal and Run windows are in the app (`terminal.rs`, `runs.rs`) | `alacritty_terminal`, `portable-pty` | done |
| `run` | Run configurations, output console, test runner | own, in the app for now (`runs.rs`, `launch.rs`, `setups.rs`, `links.rs`, `testing.rs`) | done |
| `vcs` | Changes, diff, three-way merge, commit, blame, log | `git` CLI | M5 |
| `debug` | Debugger client (DAP) | `js-debug`, `debugpy` | M7 |
| `db` | Database tool: connections, schema tree, query console | `sqlx` | M8 |

The editor is a custom widget, not `egui::TextEdit`: it lays out only visible lines, caches line layouts, and draws its own gutter, inlay hints and diagnostics.

## Milestones

The order follows what is missed most in daily work: first what helps while writing code, then running it, committing it, testing it and debugging it. Bigger refactors come after that.

The order is in the table under "The best of both worlds". Git for every day (M5 part 1), speed and stability (M9 part 1), tests (M4 part 4) and language packs (M11) are done; next is the row after those. The milestone numbers say what belongs together, not what comes first.

1. **M0 Skeleton:** window with the full layout, the three themes and corner styles, project tree, tabs, a basic editor (typing, selection, undo, scrolling) and save. *Done: layout, themes, tree with Git colours that follows the disk, a tab bar that scrolls to the active tab, editing (caret, selection, clipboard, bracket pairs, auto-indent, grouped undo/redo, line commands), save with unsaved-change prompts, reloading files changed on disk (asking first over unsaved changes), opening a folder from inside the app, live change bars, colour boxes with a picker, CSS highlighting.*
2. **M1 Editor quality:** tree-sitter highlighting, folding and outline, multiple cursors, find/replace, split views, bracket matching, large-file speed, local history. *Done. Tree-sitter highlighting, folding and outline for TS, TSX, JS, Python and Rust (other languages keep the line lexer and fold by indentation), find in file, bracket matching, large-file speed (slow parses, change bars and folds run in the background and very long lines draw only the part on screen; at 50k lines a file opens in about 35 ms and a keypress takes under 5 ms), replace (Ctrl+R), multiple cursors, split views (two, three or four, one shared tab bar) and local history.*
3. **M2 Code model and search:** the `model` index (symbols, references, imports across the project, persisted, incremental, in the background), the command registry, double-Shift "Find anything" over files, symbols, actions and settings, recent files, find in files, go to definition and find usages from the index. *Done. The index holds definitions, uses and imports for TS, TSX, JS, Python and Rust, goes by names, scopes and imports (types come with M3), and is saved, incremental and built in the background. On it: go to definition (Ctrl+B, Ctrl+click), find usages (Alt+F7), back and forward. Also a Find window for usages and find in files, one command list for shortcuts, menus and search, and double Shift.*
4. **M3 Language smarts:** language servers (types, completion, hover, signature help, inlay hints), inspections from servers, linters and our own checks, Alt+Enter quick fixes, formatting, the Problems tool window, interpreter and package detection. *Part 1 done: errors as you type for TS, JS, Python, Rust, HTML, CSS and JSON, the Problems window, a bar that installs a missing server and asks whether the folder is trusted, and the Languages page to install and remove them. HTML, CSS and JSON also got real parsing, outlines, definitions and usages. Part 2 done: code completion from the servers, with imports, documentation and places to fill in, and from the file and the index when there is no server. Part 3 done: types and documentation on hover and with Ctrl+Q, parameter hints, exact definitions and usages (also into packages), and the Python environment of the project. Part 4 done: Alt+Enter quick fixes from every source in one list, with a bulb in the gutter, and formatting by key and on save, with the project's own Prettier, ESLint and Ruff where it uses them. Part 5 done: rename across files through the language servers, with a preview and one undo step. Part 6, after the debugger: type hints in the code and our own checks.*
5. **M4 Terminal, Run and Tests:** in four parts. 1: the pty terminal, and the last session (open files, splits, carets) back at launch. 2: tool windows that can be moved, before more of them are added. 3: run configurations, `package.json` scripts, and an output console with clickable stack traces. 4: a test runner for pytest and Vitest/Jest with gutter run icons and results linked to code. *Part 1 done: terminals in tabs with PowerShell and other shells, theme colours, selection, scrolling back, mouse support for programs and the Python environment of the project; files, views, carets and tool windows come back per folder, and indexing and language servers start after the first frame. Closing a terminal, run, folder or window where something still runs asks first. Still open for the terminal: searching in it, and links. Part 2 done: every tool window can go to one of six places by dragging its icon or from a menu, with two on a side; icons can be hidden, Ctrl+Shift+F12 hides every window, and the arrangement is kept. Floating windows for a second screen and named layouts come with M9. Part 3 done: the Run button and its list run the current file (Python, JavaScript, TypeScript), `package.json` scripts and your own run setups, kept per project; the Run window has a tab for each, takes input, links file places and web addresses, and Stop ends the whole process tree. Part 4 done, for pytest, Vitest and Jest: run icons in the gutter, "All tests" in the run list, live results in a tree with the output of each test, and running only the failed ones. Debugging a test comes with the debugger.*
6. **M5 Git:** in two parts. 1, for every day: the changes tool window, side-by-side diff, commit, push, pull and branches. 2: three-way merge, committing parts of a file, blame and log. *Part 1 done: the Git window with ticked files, commit, commit and push, and undoing a file; a side-by-side diff in the file's own tab that can be edited; push, pull and fetch with plain messages; a list of branches to switch, make and delete them; and JetBrains' keys, so Find anything moved from Ctrl+K to Shift twice and Ctrl+Shift+A. Conflicts are solved by hand in the file until part 2.*
7. **M6 Refactoring:** in two parts, first TypeScript and JavaScript, then Python. Rename also offers comments, strings and config, separately. Extract variable, function and method, inline, change signature, move file or symbol with import updates. Every refactor with a preview and one undo step across files.
8. **M7 Debugger:** breakpoints that run (the gutter already sets them), debug tool window (call stack, variables, watches), stepping, conditions on breakpoints, and debugging a test. Python first, as `debugpy` is the simpler one. The full plan is in [DEBUGGER.md](DEBUGGER.md). *Part 1 done: Python files pause at breakpoints, with stepping, the calls and the variables.*
9. **M8 Frameworks and tools:** in three parts. 1: React and Next.js, Django and FastAPI. 2: the database tool. 3: structural search and replace, and a Markdown preview.
10. **M9 Polish:** in two parts. 1, early: measure the budgets above, long-run soak tests, a release build with an installer. 2: keymap editor with a VS Code keymap, tool windows that float or go on another screen, named layouts, search and links in the terminal, the rest of the settings. *Started early: the Appearance and Editor pages, more themes and custom themes. Part 1 done: every budget is measured and met, `tools/soak.mjs` plays long runs, and `tools/install.ps1` installs and updates CodeCraft.*
11. **M10 AI:** 1: a tool window for a coding agent (such as Claude Code), through an open protocol if that works well enough. Its changes show as a diff to accept or refuse, and are one undo step. 2: suggestions while typing. Both are off until you set them up, and no code leaves the PC before that.
12. **M11 Language packs:** a pack is a small folder with what one language needs: grammar, language server, formatter, linter, debug adapter and file icon. Also your own snippets, and importing VS Code themes. Together with a guide for making a pack and for contributing, automatic checks for every change, and a list of small first tasks. As now, project tools only run in trusted folders. The full plan is in [LANGUAGE-PACKS.md](LANGUAGE-PACKS.md). *Done, in four parts: packs with colours, servers, formatters, linters and grammars, and YAML, Go, C and C++ and Shell in CodeCraft, installed in one click; your own snippets and those of packs, in the completion list and with Ctrl+J; importing VS Code themes; [CONTRIBUTING.md](CONTRIBUTING.md) with small first tasks; and checks on GitHub for every push to main and every pull request. Debug adapters in packs come with the debugger.*
13. **M12 Linux and macOS:** the last step of 1.0, when CodeCraft is a working product on Windows. The terminal, stopping programs, finding Python and Node, the keys on a Mac, installing and updating, and builds and tests for all three systems.

## Risks

- **Too much, too fast:** the first two days gave 34,000 lines of code, so nothing has been through weeks of real work yet. Daily use finds what tests don't, so fixing comes before new rows.
- **Editor widget:** speed, IME input and screen-reader support (AccessKit) need care in a custom widget.
- **Code model scope:** a tree-sitter index can't resolve types the way a compiler can. It must hand those questions to the language servers and say when it isn't sure, instead of guessing.
- **Python refactoring:** Python is dynamic, so some references can only be guessed. Refactors must show guessed matches separately in the preview, never apply them silently.
- **Index size and speed:** monorepos and big `node_modules` can blow the budgets. Strict ignore rules and declaration-only package indexing are the plan; the budgets above are the check.
- **Debugger:** the hardest step before CodeCraft can stand on its own; `js-debug` and `debugpy` each behave a bit differently.
- **Name:** "CodeCraft" is a working title. Check it against existing products soon, as renaming gets harder with every user.
- **Licence of the MP3 decoder:** Symphonia is under MPL-2.0. The README and the installer's licence file mention it, with a link to its source (https://github.com/pdeljanov/Symphonia).
