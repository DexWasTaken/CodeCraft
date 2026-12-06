# CodeCraft plan

CodeCraft (working title) is a native IDE in Rust + egui, built for one developer's daily work in TypeScript/JavaScript and Python. It follows the JetBrains-style layout and workflow: tool windows docked around a central editor, deep language understanding, search across everything, quick fixes, run/debug and Git. The visuals are its own. See [PRODUCT.md](PRODUCT.md) for product facts and [DESIGN.md](DESIGN.md) for the design system.

## Decisions so far

| Area | Decision |
|---|---|
| Stack | Rust + egui/eframe, one native binary, Windows first |
| Languages for v1 | TypeScript/JavaScript, Python |
| v1 features | Tool windows + layout, search across everything, refactors/inspections/quick fixes, run/debug, VCS |
| Layout | JetBrains-style: top toolbar, tool-window stripes on both edges, project tree, tabs + breadcrumbs, bottom tool window, status bar |
| Themes | Dark (neutral charcoal, default), Light (pale mint), Forest (the icon's green) |
| Corners | Square (flat, joined panels), Standard (floating panels, 8px, default), Rounded (16px panels, pill selections) |
| Change colours | Yellow = modified, green = added, grey = removed, everywhere (gutter, tree, tabs, toolbar) |
| Names | No JetBrains trademarks: "Find anything", "Quick fixes", etc. |

## Architecture (Cargo workspace)

| Crate | Job | Main building blocks | Status |
|---|---|---|---|
| `codecraft-text` | Text buffer, cursors, selections, undo/redo, line index | `ropey` | started |
| `codecraft-theme` | Theme and corner tokens → `egui::Style` | `egui` | started |
| `codecraft` (app) | Window, tool-window layout, editor widget, menus | `eframe` | started |
| `syntax` | Highlighting, folding, outline, structural selection | `tree-sitter` + TS/TSX/JS/Python grammars | M1 |
| `lsp` | Language-server client (JSON-RPC over stdio) | `lsp-types`; `typescript-language-server`, `basedpyright`, `ruff server` | M3 |
| `project` | Project model, file watching, `.gitignore`-aware walking | `notify`, `ignore` | M0–M2 |
| `index` | File/symbol index, fuzzy matching, find in files | `nucleo`, `grep-searcher` | M2 |
| `actions` | One registry of every command (id, name, shortcut) for menus, keymap and search | own | M2 |
| `terminal` | Built-in terminal | `alacritty_terminal`, `portable-pty` | M4 |
| `run` | Run configurations and output console | own | M4 |
| `debug` | Debugger client (DAP) | `js-debug`, `debugpy` | M6 |
| `vcs` | Changes, diff, commit, blame, log | `gix` (read), `git` CLI (write) | M5 |

The editor is a custom widget, not `egui::TextEdit`: it lays out only visible lines, caches line layouts, and draws its own gutter, inlay hints and diagnostics.

## Milestones

1. **M0 Skeleton:** window with the full layout, the three themes and corner styles, project tree, tabs, a basic editor (typing, selection, undo, scrolling) and save. *Done: layout, themes, tree with Git colours, tabs, editing (caret, selection, clipboard, bracket pairs, auto-indent, grouped undo/redo, line commands), save with unsaved-change prompts, live change bars. Still open: reloading files changed on disk, and opening a folder from inside the app.*
2. **M1 Editor quality:** tree-sitter highlighting, multiple cursors, find/replace, split views, bracket matching, auto-indent, large-file speed.
3. **M2 Search:** command registry, double-Shift "Find anything" over files, symbols, actions and settings, recent files, find in files.
4. **M3 Language smarts:** diagnostics, completion, hover, go to definition, find usages, rename, Alt+Enter quick fixes, formatting, Problems tool window.
5. **M4 Terminal + Run:** pty terminal, run configurations, output console with clickable stack traces.
6. **M5 Git:** changes tool window, gutter change marks, commit dialog, side-by-side diff, blame, log.
7. **M6 Debugger:** gutter breakpoints, debug tool window (call stack, variables, watches), stepping.
8. **M7 Polish:** keymap editor, settings UI, session restore, more themes.

## Risks

- **Editor widget:** speed, IME input and screen-reader support (AccessKit) need care in a custom widget.
- **Python refactoring:** the Python language servers offer rename and a few quick fixes; extract-method may need its own code.
- **Debugger:** the biggest milestone after the editor; `js-debug` and `debugpy` each behave a bit differently.
- **Name:** "CodeCraft" is a working title. Check it against existing products before any public release.
