# CodeCraft

A native IDE in Rust + egui with the JetBrains-style tool-window layout, built for daily TypeScript/JavaScript and Python work. Working title.

- [PLAN.md](PLAN.md): architecture, milestones, risks
- [PRODUCT.md](PRODUCT.md): who it is for and what it must do
- [DESIGN.md](DESIGN.md): themes, corner styles, tokens and rules
- [design/editor-sketch.html](design/editor-sketch.html): the HTML design sketch (open it in a browser; the paint-roller button switches theme and corners)

## Run

```powershell
cargo run -p codecraft -- C:\path\to\a\project
```

With no path it opens the current folder. To switch folders, use **Open folder…** under the project name in the toolbar (Ctrl+Shift+O). The **Theme** menu in the toolbar (the paint roller) switches between the main themes (keys 1–3 while it is open) and corner styles (4–6).

**More…** in that menu, or the settings cog, opens the **Appearance** page: corner sliders, 11 themes, text colours that go with any theme, and your own of both (**Make my own from this** copies the current one, then you can name it and change every colour). Changes show at once and are kept in `%APPDATA%CodeCraftappearance.toml`; your own are files in the `themes` and `text-colours` folders next to it.

## Checks

```powershell
cargo fmt --all --check
```

```powershell
cargo clippy --all-targets -- -D warnings
```

```powershell
cargo test
```

## Editor keys

JetBrains-style defaults on Windows:

| Keys | Does |
|---|---|
| Ctrl+S / Ctrl+Shift+S | Save / save all |
| Ctrl+Z / Ctrl+Shift+Z | Undo / redo (typing and deleting undo a run at a time) |
| Ctrl+C, Ctrl+X, Ctrl+V | Copy, cut, paste; with nothing selected they act on the whole line |
| Ctrl+F | Find in the file (starts with the selected text); Enter / Shift+Enter or F3 / Shift+F3 step through matches, Escape closes |
| Ctrl+- / Ctrl+= | Fold / unfold at the caret; with Shift, everything. Or click the arrow in the gutter |
| Alt+7 | Show or hide the outline |
| Ctrl+Alt+= / Ctrl+Alt+- / Ctrl+Alt+0 | Zoom the window in, out, back to normal |
| Ctrl+Shift+M | Jump between a bracket and its partner (both are highlighted when the caret touches one) |
| Ctrl+D / Ctrl+Y | Duplicate / delete line |
| Ctrl+/ | Comment or uncomment lines |
| Tab / Shift+Tab | Indent / outdent (whole lines when several are selected) |
| Ctrl+Arrows, Ctrl+Backspace, Ctrl+Delete | Move or delete by word |
| Home, Ctrl+Home, Ctrl+End | Smart home, start and end of file |
| Ctrl+Shift+O | Open another folder in this window |
| Ctrl+F4 | Close tab (asks first if it has unsaved changes) |

Click the gutter beside a line number to toggle a breakpoint; click a line number to select the line.

Files changed by other programs reload by themselves, as one undo step. If the tab has unsaved changes, CodeCraft asks which version to keep, also when you save before it noticed. A deleted file keeps its tab with the name struck through; saving creates it again.

When tabs don't fit, the tab bar scrolls to the active one; the mouse wheel over it scrolls the rest.

Colour values (`#5BE0B0`, `#fff8`, `rgb(…)`, `rgba(…)`) get a small colour box in front of them: in CSS and HTML anywhere outside comments, in code only inside strings. Click the box to open a colour picker; the value is rewritten in its own format as you pick (hex keeps its case and length unless the colour needs more digits), and everything picked in one go is one undo step. Escape or a click elsewhere closes it.

## Screenshots without the screen

The app can save its own window, which works even when the desktop is locked:

```powershell
$env:CODECRAFT_THEME="Dark"; $env:CODECRAFT_CORNERS="Rounded"; $env:CODECRAFT_OPEN="PLAN.md"; $env:CODECRAFT_CAPTURE="shot.png"; cargo run -p codecraft
```

`CODECRAFT_OPEN` takes several files separated by `;` (the last one is active), and `CODECRAFT_BOTTOM` picks the bottom tool window (`Run`, `Terminal`, `Problems` or `Git`). `CODECRAFT_CAPTURE_MS` sets how long to wait before saving (2000 by default). `CODECRAFT_SCRIPT` plays editor input first, for example `goto:3:0|type:hello|key:Enter|key:ctrl+S` (see `crates/codecraft/src/script.rs`). Captures ignore your saved appearance settings unless `CODECRAFT_CONFIG` names a settings folder to use.

## Layout

| Path | What |
|---|---|
| `crates/codecraft-text` | Text buffer (rope, grouped undo/redo, load/save), caret movement (`cursor.rs`) and editing commands (`ops.rs`) |
| `crates/codecraft-syntax` | Colours, folds and the outline: tree-sitter for TS, TSX, JS, Python and Rust (`tree.rs`), a line lexer for other languages (`lexer.rs`) |
| `crates/codecraft-theme` | Theme and corner tokens, egui style, the built-in themes and text colours (`presets.rs`) |
| `crates/codecraft` | The desktop app: window layout, project tree, the editor view (`editor.rs`), Git status (`git.rs`), the folder watcher (`watch.rs`), find in file (`find.rs`), the Appearance page (`appearance.rs`) and its saved settings (`look.rs`) |
| `crates/codecraft/icons` | Line icons shared with the sketch (mostly Lucide, ISC licence) |
| `assets/icon` | App icon (tile, full-bleed, transparent) |
| `design/` | HTML sketch and screenshots |
