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

With no path it opens the current folder. The **Theme** menu in the toolbar switches Dark / Light / Forest and Square / Standard / Rounded corners.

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

## Screenshots without the screen

The app can save its own window, which works even when the desktop is locked:

```powershell
$env:CODECRAFT_THEME="Dark"; $env:CODECRAFT_CORNERS="Rounded"; $env:CODECRAFT_OPEN="PLAN.md"; $env:CODECRAFT_CAPTURE="shot.png"; cargo run -p codecraft
```

`CODECRAFT_OPEN` takes several files separated by `;` (the last one is active), and `CODECRAFT_BOTTOM` picks the bottom tool window (`Run`, `Terminal`, `Problems` or `Git`). `CODECRAFT_CAPTURE_MS` sets how long to wait before saving (2000 by default).

## Layout

| Path | What |
|---|---|
| `crates/codecraft-text` | Text buffer: rope, edits, undo/redo, load/save |
| `crates/codecraft-theme` | Theme and corner tokens, egui style |
| `crates/codecraft` | The desktop app: window layout, project tree, Git status (`git.rs`), interim syntax colours (`syntax.rs`) |
| `crates/codecraft/icons` | Line icons shared with the sketch (mostly Lucide, ISC licence) |
| `assets/icon` | App icon (tile, full-bleed, transparent) |
| `design/` | HTML sketch and screenshots |
