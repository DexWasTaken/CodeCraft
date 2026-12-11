<div align="center">

<img src="assets/icon/icon-tile.png" alt="" width="128">

# CodeCraft

**A fast, native IDE for TypeScript, JavaScript and Python, built in Rust.**

The layout and keys of a JetBrains-style IDE, in one small program that opens in a blink.

[![Release](https://img.shields.io/github/v/release/DexWasTaken/CodeCraft?color=0E8C60)](https://github.com/DexWasTaken/CodeCraft/releases/latest)
![Runs on Windows 10 and 11](https://img.shields.io/badge/runs_on-Windows_10_%C2%B7_11-0E8C60)
[![MIT licence](https://img.shields.io/badge/licence-MIT-0E8C60)](LICENSE)

**[Download for Windows](https://github.com/DexWasTaken/CodeCraft/releases/latest)**

<img src="design/screenshots/readme/dark.png" alt="CodeCraft with a TypeScript file open, the project at the left and the output of a run below">

</div>

| See what you changed | Find anything |
|---|---|
| ![Two versions of a file side by side, with the Git window at the left](design/screenshots/readme/forest.png) | ![A search box with symbols, files and text that match](design/screenshots/readme/light.png) |

- **Understands your code:** errors as you type, completion, go to definition, find usages, rename and quick fixes
- **Find anything:** press Shift twice for files, symbols, actions and text
- **Git built in:** commit, push, pull, branches and a side-by-side diff
- **Run and Terminal windows:** start a file or a `package.json` script with one key
- **Yours to style:** see below

It also works with Rust, HTML, CSS and JSON, and colours SCSS, Less, TOML, XML and Markdown. Tests run with pytest, Vitest and Jest. The debugger is new and basic, and only for Python so far.

## Make it yours

![The same window in all 12 themes](design/screenshots/readme/themes.png)

- **12 themes**, from Black to Paper, and one with high contrast
- **Your own themes:** copy any theme, then change every colour of the window and watch it happen
- **Text colours apart from the theme:** 9 sets for code that go with any theme, or your own
- **Code font:** any installed font with equally wide letters, in any size from 8 to 28, with the line height you like, and ligatures on or off
- **Corners:** square, standard or rounded, or set them with two sliders
- **From VS Code:** import a colour theme's `.json` file as a theme and text colours
- **Share them:** a theme is one small file

| Every colour of your own theme | Text colours for any theme |
|---|---|
| ![The settings with a list of colours to change](design/screenshots/readme/own-theme.png) | ![The settings with sets of text colours](design/screenshots/readme/text-colours.png) |

## About the project

- [PLAN.md](PLAN.md): architecture, milestones, risks
- [CONTRIBUTING.md](CONTRIBUTING.md): how to build it, send a change, make a language pack, and small first tasks to start with
- [PRODUCT.md](PRODUCT.md): who it is for and what it must do
- [DESIGN.md](DESIGN.md): themes, corner styles, tokens and rules
- [design/editor-sketch.html](design/editor-sketch.html): the HTML design sketch (open it in a browser; the paint-roller button switches theme and corners)

## Run

Building needs Rust 1.95 or newer and [CMake](https://cmake.org/download/), which the WebAssembly runtime for grammars needs.

```powershell
cargo run -p codecraft -- C:\path\to\a\project
```

With no path it opens the folder you had open last, with the same files, views, carets and tool windows; `.` is the current folder, a file opens just that file, and `--new` starts without a folder. A window with nothing open shows the welcome screen: your recent projects, **New project**, **Open folder**, **Clone repository** and **Open file**, with the Appearance, Editor and Languages pages at the left. New project makes an empty, Website, Node.js, Express, Python or Rust project itself, and runs the official npm generators for React, Vue, Svelte, Next.js and Vite. It can create a Git repository and install the packages too. The menu under the project name in the toolbar has New project and Clone repository as well, opens a folder or file, closes the folder, opens a new window and lists recent folders (kept in `%APPDATA%\CodeCraft\folders.txt`). Files opened without a folder aren't checked for errors. The **Theme** menu in the toolbar (the paint roller) switches between the main themes (keys 1–3 while it is open) and corner styles (4–6).

**More…** in that menu, or the settings cog, opens the **Settings** tab, with the pages **Appearance**, **Editor** (indent lines, and what saving does to a file) and **Languages** (error checking, see below). Appearance has corner sliders, the font and size of code (also in the terminal), its line height and ligatures, 12 themes, text colours that go with any theme, and your own of both (**Make my own from this** copies the current one, then you can name it and change every colour). Changes show at once and are kept in `%APPDATA%\CodeCraft\appearance.toml`; your own are files in the `themes` and `text-colours` folders next to it. **Import a VS Code theme…** takes a colour theme's `.json` file (not the extension), and the files next to it that it includes, and makes a theme and text colours of your own from it. Only colours are taken, not italics or bold, and it says which colours it had to work out and what it couldn't use.

## Install

```powershell
powershell -ExecutionPolicy Bypass -File tools\install.ps1
```

This builds a release and installs it for your Windows user, without admin rights, in `%LOCALAPPDATA%\Programs\CodeCraft`, with a Start menu entry. Run it again to update, also while CodeCraft is open: the new version starts the next time. Uninstall it from the installed apps in Windows; the settings in `%APPDATA%\CodeCraft` stay. The installed app and one from `cargo run` can be open at the same time and share those settings.

**Updates:** once a day CodeCraft asks GitHub for the newest release. When there is a newer one, **Update CodeCraft** shows in the toolbar, at the left of the settings. It shows the release notes, and **Download and install** downloads the setup file, saves your files, closes CodeCraft, installs the new version and starts it again. **Updates** in the settings has **Check now** and two settings: **Check for updates** (on at first) and **Install updates automatically** (off at first), which downloads a new version in the background and installs it when you close the last CodeCraft window. **Check for updates** in Find anything checks at once. The check sends nothing about you or your projects, only the request for the release. A setup file is only used when its size and SHA-256 are those GitHub gives for it, and it only comes over `https` from github.com and GitHub's own file hosts. Only a copy that the setup file installed updates itself; one from `cargo run` doesn't. What GitHub said last is kept in `%APPDATA%\CodeCraft\updates.json`.

**For other PCs** there is a setup file for Windows 10 (1809 or newer) and 11. Raise the version in `Cargo.toml`, commit, and push a tag with the same version, such as `v0.2.1`: GitHub builds it (`.github/workflows/release.yml`, `tools/installer.iss`) and puts it in a draft release, which you publish on the Releases page.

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
| Ctrl+B, Ctrl+click | Go to the definition of a name, in any file. On the definition itself, Ctrl+B lists its usages |
| Ctrl+Q | Explain the name at the caret: its type and documentation. Resting the mouse on a name does the same |
| Ctrl+P | Show the parameters of the call around the caret. They also show by themselves after `(` and `,` |
| Alt+F7 | Find usages |
| Ctrl+Alt+Left / Ctrl+Alt+Right, mouse side buttons | Go back to where you were before a jump / forward again |
| F2 / Shift+F2 | Go to the next / previous problem in the file |
| Alt+Enter | Quick fixes: what can be done about the problem at the caret, or to the code there. Also a click on the bulb in the gutter |
| Ctrl+Alt+L | Format the selection, or the whole file without one |
| Shift+F6 | Rename what is at the caret, everywhere it is used. In the project tree, rename the file or folder |
| Ctrl+Shift+F | Find in files; arrows and Enter open a result, Escape goes back to the code |
| Ctrl+Space | Complete the name at the caret (the list also opens as you type). Up and Down pick, Enter inserts, Tab also replaces the rest of the word, Escape closes |
| Ctrl+J | A list of only the snippets for the language |
| Shift twice, or Ctrl+Shift+A | Find anything: files, symbols, actions, themes, text in files, or `:12` for a line. Also the search button in the toolbar |
| Ctrl+F | Find in the file (starts with the selected text); Enter / Shift+Enter or F3 / Shift+F3 step through matches, Escape closes |
| Ctrl+R or Ctrl+H | Replace in the file; Enter in the second field replaces a match and goes to the next. In regex mode `$1`, `\n` and `\t` work |
| Alt+J / Shift+Alt+J | Select the next place with the same text / let go of the last one; Ctrl+Alt+Shift+J selects them all |
| Ctrl+Alt+Up / Ctrl+Alt+Down, Alt+click | Add a caret above, below, or where you click (a second Alt+click removes it); Escape goes back to one |
| Ctrl+\ / F6 | Split the editor in two or go back to one view / go to the next view |
| Ctrl+- / Ctrl+= | Fold / unfold at the caret; with Shift, everything. Or click the arrow in the gutter |
| Shift+F10 / Ctrl+Shift+F10 | Run what is picked in the toolbar / the current file, or its tests in a test file |
| Ctrl+F5 / Ctrl+F2 | Run again / stop |
| Ctrl+K | Commit: saves your files and opens the Git window at the message. There, Ctrl+Enter commits and Ctrl+Alt+K commits and pushes |
| Ctrl+Shift+K / Ctrl+T | Push / pull |
| Ctrl+Shift+` | Branches |
| F7 / Shift+F7, or Ctrl+Alt+Shift+Down / Up | Go to the next / previous change since the last commit |
| Ctrl+Alt+Z | Undo the changes in the file since the last commit (asks first) |
| Alt+9 or Alt+0 | Show or hide the Git window |
| Alt+1 | Go to the project tree, or hide it when the keyboard is there |
| Alt+4 | Show or hide the Run window |
| Alt+7 | Show or hide the outline |
| Alt+F12 | Go to the terminal, or hide it when the keyboard is there |
| Ctrl+Shift+F12 | Hide all tool windows, or bring them back |
| Ctrl+Alt+= / Ctrl+Alt+- / Ctrl+Alt+0 | Zoom the window in, out, back to normal |
| Ctrl+Shift+M | Jump between a bracket and its partner (both are highlighted when the caret touches one) |
| Shift+Enter | Start a new line below, wherever the caret is in this one |
| Ctrl+D / Ctrl+Y | Duplicate / delete line |
| Ctrl+/ | Comment or uncomment lines |
| Tab / Shift+Tab | Indent / outdent (whole lines when several are selected) |
| Ctrl+Arrows, Ctrl+Backspace, Ctrl+Delete | Move or delete by word |
| Home, Ctrl+Home, Ctrl+End | Smart home, start and end of file |
| Ctrl+Shift+O / Ctrl+O | Open another folder in this window / a single file |
| Ctrl+Shift+N | New window without a folder |
| Ctrl+F4 | Close tab (asks first if it has unsaved changes) |

Click the gutter beside a line number to toggle a breakpoint, or the run icon there to run a test; click a line number to select the line.

Files changed by other programs reload by themselves, as one undo step. If the tab has unsaved changes, CodeCraft asks which version to keep, also when you save before it noticed. A deleted file keeps its tab with the name struck through; saving creates it again.

The split button at the right of the tab bar has the layouts (keys 1–5 while it is open): one view, left and right, left and right with a wide one on top or at the bottom, and one in each corner. Three and four views fill up with files that are open but not on screen. A tab you click opens in the view with the keyboard; drag the dividers to resize. Closing a file closes its views, and what is next to them grows.

**Definitions and usages** work for TypeScript, JavaScript, Python, Rust, HTML, CSS and JSON. With a language server they are exact, and Ctrl+B also goes into packages and libraries outside the project. Without one, or when it takes too long, they go by names, scopes and imports, not types, so after `a.` a name can be any member called that: Ctrl+B then lets you pick, and such usages are marked "possible". The index is built in the background (the status bar shows how far it is), follows changes on disk, uses unsaved text, and is kept in `%APPDATA%\CodeCraft\index`. Files over 1 MB are left out.

In HTML, CSS and JSON they cover classes, ids, `--custom-properties`, `@keyframes`, the files in `src`, `href` and `@import`, and `$ref` in JSON. They work across files and from scripts too: `className="card"`, `styles.card`, `getElementById("menu")`. These go by name alone. Scripts and styles inside HTML count as JavaScript and CSS. SCSS and Less only have colours, folding and errors.

**Errors as you type** work for TypeScript, JavaScript, Python, Rust, HTML, CSS, SCSS, Less and JSON: wavy underlines (red for errors, orange for warnings), marks in the gutter and on the right edge, faded code where it isn't used, and the **Problems** window. Hover an underline for the message. Files that aren't open are only listed for Rust, whose compiler also runs on every save.

**Quick fixes** come from the language server and from the project's own ESLint and Ruff, in one list: the best fix for the worst problem first, then other ways to write the code, and last what only hides the problem. A yellow bulb shows when the caret rests at a problem that has a fix. Fixes that would add, move or delete files aren't possible yet.

**Formatting** uses Prettier or Ruff where the project uses them, and otherwise what comes with the language: TypeScript's own formatter, `rustfmt`, and VS Code's for HTML, CSS and JSON. Python needs Ruff and Markdown needs Prettier. Rust only formats whole files, and Prettier formats the whole block around a selection. **Editor** in the settings has two switches for Ctrl+S, both off at first: format the code, and let ESLint and Ruff fix what is safe. If that takes over 3 seconds, the file is saved without it. Saving from the question you get when closing a file doesn't format.

ESLint, Prettier and Ruff are never installed by CodeCraft. ESLint and Prettier are used when they are in a `node_modules` folder at or above the file, and Ruff when it is in the project's environment or set up in `pyproject.toml` or `ruff.toml`. They only run in folders you trust.

**Rename** works for TypeScript, JavaScript, Python and Rust, through the language server. A name that is only used in one file changes right away. Otherwise a preview lists every place, and you can leave some out. Files without unsaved changes are saved, also those that aren't open. Ctrl+Z in any of the files undoes it in all of them; if one was changed again since, CodeCraft asks whether to undo it in this file only. This works for the last 20 such changes, until you open another folder. Comments, text and config files are left alone.

**The Python environment** is found by itself: a virtual environment in the project folder, or the one Poetry or Pipenv made for it. The status bar names it. When an environment in the project or its packages change, the Python server starts again once you are back in the window.

**Code completion** gets its names from the same language servers as the errors. Parts of a name are enough: `gUN` finds `getUserName`. A name from another file brings its import, as one undo step, and a function gets its brackets; Tab goes on to the next place to fill in and then out of them. After going through the list with the arrows, `.`, `,`, `;` and `(` insert the picked name too. A click picks a name and a double click inserts it. When Ctrl+Space finds only one name, it goes in right away. While there is no server, or it takes over half a second, the list has names from the file, the project index and the language instead, without imports; after a dot those go by name, not by type. In plain text, Markdown, and HTML, XML and JSON without a server, that list only opens with Ctrl+Space.

**Snippets** are in the same list, after the names that fit as well, and Ctrl+J lists only them. A place used more than once gets what you type in all of its copies, and Tab goes on to the next place. Your own are in `%APPDATA%\CodeCraft\snippets`, in the format of VS Code's snippet files: `python.json` for Python, `all.json` for every language, or `.code-snippets` files that name their languages. **Open the folder of your snippets** in Find anything opens it, and **Reload language packs** reads them again. A pack can bring its own, as the Go pack does. [CONTRIBUTING.md](CONTRIBUTING.md#snippets) says more.

The errors come from language servers. **Languages** in the settings (or a click on the language in the status bar) shows which are installed, with buttons to install and remove them. When one is missing, a bar above the code offers to install it too: [vtsls](https://github.com/yioneko/vtsls) and [basedpyright](https://github.com/DetachHead/basedpyright) go into `%APPDATA%\CodeCraft\servers` in a fixed, checked version and need Node.js; so does our own small server for HTML, CSS and JSON, which uses [html-validate](https://html-validate.org) and VS Code's CSS and JSON checkers and needs Node.js 22.22 or 24.8 and up; rust-analyzer is added to your Rust by `rustup`. Nothing is installed without a click, and a server you already have is used. The JSON checker looks up what belongs in `package.json`, `tsconfig.json` and files with a `$schema` online. HTML files with template code (`{{ }}`, `<% %>`, PHP) aren't checked. Checking code can run parts of it (build scripts, macros, plugins), so CodeCraft first asks once per folder whether you trust it; folders inside a trusted one count too. A server starts with the first open file in its language and stops 5 minutes after the last one closes. Rust checks use `target\rust-analyzer`, so they don't hold up your own builds. **Restart language support** in Find anything starts them again and brings back bars you dismissed. The answers are kept in `%APPDATA%\CodeCraft\languages.txt`.

**The project tree** takes the keyboard when you click in it. The arrows move and open or close folders, Enter or a double click goes to the file, and Escape goes back to the code. Shift+click, or Shift with the arrows, picks a stretch of rows, and Ctrl+click picks them one by one. Delete, cut, copy, dragging and copying paths then take all of them, with one question for the lot and a **Skip** button when a name is taken. New, Rename and Show in Explorer take one at a time. A right click has New file, New folder, Cut, Copy, Paste, Copy path, Copy relative path, Rename, Delete and Show in Explorer. Shift+F6, Delete, Ctrl+X, Ctrl+C, Ctrl+V and Ctrl+Shift+C (copy path) only act on files while the tree has the keyboard. Dragging moves, after asking, and copies with Ctrl held. Nothing is replaced without asking: when a name is taken, you give another one or replace what is there, which goes to the Recycle Bin. Delete asks first and only ever moves to the Recycle Bin, with unsaved changes saved into the file before. Open tabs follow a new name or place with their unsaved changes, undo and breakpoints, and so does local history. Git is told, so the old and new name show as changes. Imports and run setups aren't updated. Cut, copy and paste work inside CodeCraft, not with Explorer, and a copy leaves out links.

The dots next to the branch in the toolbar count files with changes that aren't committed yet: yellow is modified, green is added, grey is removed. A click lists them.

**The Git window** lists changed, new and removed files. Tick the ones to commit; new files start without a tick. Only the ticked files are committed. A double click, Enter or Ctrl+D shows what changed, F4 opens the file, Space ticks it, and a right click has a menu. Undoing the changes in a file asks first: what you had stays in local history where that keeps the file, and a file that isn't in a commit yet goes to the recycle bin.

**The diff** shows the last commit at the left and the file at the right, in its own tab. The right side is the normal editor, so you can type and save there. The arrow between the sides puts the old lines back. **Compare with the last commit** in Find anything opens and closes it.

**Push, pull and branches** use your own Git with its settings and hooks. A pull merges when both sides have new commits, or rebases if your Git is set up that way. If it would overwrite files that aren't in Git, such as an ignored `.env`, nothing is pulled and you are told which files. A push never overwrites what is on the remote, and a branch that isn't there yet is only made after you say yes. The branch in the toolbar opens the list of branches: type to find one or to name a new one. Uncommitted changes come along when you switch; if they would be overwritten, nothing happens and you are told which files. Git never waits for a password you can't see: sign-in windows still open, and everything else fails with a message. SSH keys with a passphrase need the SSH agent.

When a pull ends in a conflict, choose between the marked lines in the files and commit, or cancel the merge in the Git window. In a folder you haven't trusted, the Git status is read without the hooks, filters and other programs the repository's settings name; they only run when you press a button. Unsaved files are saved before a commit, pull, switch or undo.

**Tool windows** (Project, Outline, Find, Run, Terminal, Problems, Git and Local history) open and close with the icons at both edges. Drag an icon to another edge, or onto a side of the window, to move it; the place it goes to lights up, and Escape stops the drag. Dropped onto a side it also opens; dropped among the icons only its icon moves. A right click on an icon, or **…** in a window, has a menu for it, with a choice between two halves of a side when another window is open there. The left, the right and the bottom each have room for two windows: drag the edges and the line between them to resize. Windows in the same place take turns. **…** under the icons at the left picks which icons show and restores the default places; a window without an icon still opens from Find anything. Where the windows are is the same for every folder and is kept in `%APPDATA%\CodeCraft\windows.txt`.

**Run** starts what is picked in the list next to the green button: the current file, one of your own run setups, or a script from a `package.json` in the project folder or up to two folders below it. The play button on a row runs it right away. Changed files are saved first. Python files run with the project's environment, or else the newest Python it finds; JavaScript runs with Node.js. TypeScript runs with the project's own `tsx` or `ts-node`, or else with Node.js itself, from 22.6 on; that doesn't check types and can't run enums. Scripts run with npm, pnpm, yarn or bun, going by the lock file. When something is missing, the Run window says what.

**Edit run setups…** in that list adds, changes and removes your own: a file, a script or a command, with arguments, a working folder and variables. They are kept per folder in `%APPDATA%\CodeCraft\runs`, not in the project, as variables can hold secrets.

The **Run window** has a tab for each thing you ran, at most 10; running it again uses the same tab. Click in it to type into the program. File places in the output jump to the line, and web addresses open in the browser. Stop asks the program to end with Ctrl+C and after 2 seconds ends it with everything it started; a second Stop does that at once. Closing the tab, the folder or the window ends it too, and asks first. Listing scripts runs nothing, and pressing Run also works in a folder you haven't trusted.

**Debugging** works for Python files. Click next to a line number to set a breakpoint, or press Ctrl+F8, and start with Shift+F9. The program pauses there, and the Debug window (Alt+5) shows the calls, the variables and the console. F8 steps over a line, F7 into a function and Shift+F8 out of it, and F9 goes on. Breakpoints are kept per project. It needs Python 3.10 or newer, and CodeCraft asks before it installs `debugpy`. JavaScript, TypeScript and tests come later.

**Pictures and sound** open in a tab as well: PNG, JPEG and GIF, which plays, and MP3. Zoom with Ctrl and the wheel or with + and -, drag to move, 0 fits the picture and 1 shows its real size. Space plays and pauses sound, and the arrow keys skip 5 seconds. Video isn't supported.

**Tests** run with the project's own pytest, Vitest or Jest. Files named `test_*.py`, `*_test.py`, `*.test.ts`, `*.spec.ts` and the like, and scripts in a `__tests__` folder, get a run icon next to each test, class and `describe`, which turns into a tick or a cross after a run. `test.each` has one icon for all its cases. **All tests** in the run list runs everything. The results come in as the tests run, in a tree next to the output of the picked test. Double-click a test to go to it, or to the line where it failed. **Run failed** runs only those again. The icons come from reading the code, so showing them runs nothing, and CodeCraft adds no files of its own to the project. Vitest and Jest start without coverage, and use the config file they find themselves, not the options in your `package.json` scripts. Tests for Playwright, Cypress, Node's own runner, Angular and Create React App get no icons.

**The terminal** runs PowerShell in the project folder. The arrow next to **+** has the other shells it finds: PowerShell 7, Command Prompt and Git Bash. Colours come from the theme, and text that would be hard to read is made lighter or darker. The last 5,000 lines are kept. In a folder you trust, the Python environment of the project is on: `python` and `pip` are the project's own, and `deactivate` turns it off (in PowerShell). Terminals that were open before you trusted the folder don't have it. A shell only starts by itself in a trusted folder. Closing a terminal, the folder or the window ends what runs in it, and asks first; a terminal that waits for a command just closes.

With the keyboard in the terminal, almost every key goes to the shell, also Escape, Ctrl+R, Ctrl+F, Ctrl+K and most F keys. These don't, and the Run window has the same ones, apart from new terminal:

| Keys | Does |
|---|---|
| Ctrl+C | Copy when text is selected; otherwise it goes to the shell and stops what runs |
| Ctrl+V, Ctrl+Shift+C, Ctrl+Shift+V | Paste, copy, paste |
| Ctrl+Shift+T / Ctrl+F4 | New terminal / close this one |
| Alt+Left / Alt+Right | Go to the terminal before / after this one, when there are several |
| Shift+PageUp / Shift+PageDown | Scroll |
| Alt+F12, Alt+1, Alt+4, Alt+7, Alt+9, Alt+0, Shift+F10, Ctrl+Shift+F10, Ctrl+F5, Ctrl+F2, Ctrl+Shift+F12, Shift twice, Ctrl+Shift+F, Ctrl+Shift+S, Ctrl+Shift+O, Ctrl+Shift+N, Ctrl+Alt+Left / Right, and zoom | Work as everywhere |

Drag, double-click or triple-click to select; a right click has a menu. Programs that use the mouse themselves get it, and Shift selects anyway.

**What was open** comes back per folder: files, views, the active tab, carets, scroll positions and tool windows. Files that are gone are left out. Folds, the Settings tab and what was in the Terminal and Run windows don't come back. It is kept in `%APPDATA%\CodeCraft\sessions`.

**Local history** lists earlier versions of the open file, shows what changed since, and can restore one; a restore is one undo step. A version is kept when you open or save a file, when another program changes it, every minute while there are unsaved changes, and before unsaved changes are dropped. They are plain copies in `%APPDATA%\CodeCraft\history`: at most 100 per file, for 30 days. Files over 2 MB and likely secrets (`.env`, private keys) are left out.

When tabs don't fit, the tab bar scrolls to the active one; the mouse wheel over it scrolls the rest.

Colour values (`#5BE0B0`, `#fff8`, `rgb(…)`, `rgba(…)`) get a small colour box in front of them: in CSS and HTML anywhere outside comments, in code only inside strings. Click the box to open a colour picker; the value is rewritten in its own format as you pick (hex keeps its case and length unless the colour needs more digits), and everything picked in one go is one undo step. Escape or a click elsewhere closes it.

## Language packs

A pack adds a language: colours, comments and, if it names them, a grammar, language servers, a formatter, a linter and snippets. [CONTRIBUTING.md](CONTRIBUTING.md#make-a-language-pack) shows how to make one, step by step. It is a folder in `%APPDATA%\CodeCraft\languages` with a `pack.json` and, if you like, an `icon.svg`. Packs are read as CodeCraft starts, and again with **Reload language packs** from Find anything.

These come with CodeCraft in the same format. A pack of your own that claims the same file types takes their place.

| Pack | Server | Formatter | Linter |
|---|---|---|---|
| [YAML](crates/codecraft/packs/yaml/pack.json) | [yaml-language-server](https://github.com/redhat-developer/yaml-language-server), installed in one click (Node.js 22.13 or newer) | | |
| [Go](crates/codecraft/packs/go/pack.json), with its grammar | [gopls](https://pkg.go.dev/golang.org/x/tools/gopls), installed in one click | gofmt, installed in one click | |
| [C and C++](crates/codecraft/packs/c/pack.json) | [clangd](https://clangd.llvm.org), installed in one click | [clang-format](https://clang.llvm.org/docs/ClangFormat.html), installed in one click | |
| [Shell](crates/codecraft/packs/shell/pack.json) | [bash-language-server](https://github.com/bash-lsp/bash-language-server), installed in one click (Node.js 20 or newer) | [shfmt](https://github.com/mvdan/sh), installed in one click | [shellcheck](https://www.shellcheck.net), installed in one click |

Each language is one row on the Languages page, and its one Install button installs its server, formatter and linter together. **Install all** next to the heading presses all of them. The servers of YAML and Shell come from npm, from a lock file with checksums. Go's is built by Go at a fixed version that Go checks against its own checksum database, which takes a minute. If you have no Go, the Install of Go or gofmt downloads Go 1.27.5 first (79 MB, from go.dev), and gofmt comes with it. clangd, shfmt, shellcheck, clang-format and Go are downloaded over `https` from the project's own release (GitHub, go.dev or PyPI), as one fixed version whose size and SHA-256 are in CodeCraft, and are put in `%APPDATA%\CodeCraft\servers`. A file that doesn't match is thrown away. They are separate programs with their own licences and aren't part of CodeCraft. That works on Windows for now. A program that you installed on `PATH` yourself is used if CodeCraft's own isn't there. A pack for Lua could look like this:

```json
{
  "format": 1,
  "name": "Lua",
  "extensions": ["lua"],
  "comment": "--",
  "block_comment": ["--[[", "]]"],
  "keywords": ["and", "break", "do", "else", "elseif", "end", "for", "function", "goto", "if", "in", "local", "not", "or", "repeat", "return", "then", "until", "while"],
  "constants": ["true", "false", "nil"],
  "server": { "program": "lua-language-server", "get": "https://luals.github.io/" },
  "formatter": { "program": "stylua", "args": ["--stdin-filepath", "{file}", "-"], "get": "https://github.com/JohnnyMorganz/StyLua" },
  "linter": { "program": "luacheck", "args": ["--formatter=plain", "--codes", "-"], "get": "https://github.com/mpeterv/luacheck" }
}
```

| Name | What it is |
|---|---|
| `format` | `1` |
| `name` | What the language is called |
| `extensions`, `files` | Endings, and whole file names. At least one of the two |
| `comment`, `block_comment` | The mark of a line comment, and the two around a longer one |
| `keys` | For files of settings: what stands after a name, such as `:` or `=` |
| `keywords`, `constants` | Words to colour |
| `grammar` | A grammar in WebAssembly, for colours, folds and an outline that follow the code: `file`, and if needed `name`, `highlights` and `outline` |
| `server`, or a list in `servers` | Language servers. The first one also does completion, definitions and rename; the others add their mistakes and fixes |
| `formatter` | A program that gets a file's text and writes it back formatted |
| `linter` | A program that gets the text and writes a line such as `file:3:5: warning: …` for each mistake |
| `snippets` | A file of snippets next to `pack.json`, in the format of VS Code's snippet files |

Each server, formatter and linter has:

| Name | What it is |
|---|---|
| `program` | A program on `PATH`. A server talks the Language Server Protocol over its input and output |
| `args` | What to start it with. For a formatter or linter, `{file}` stands for the path of the file |
| `get` | Where to get it, an `https://` address |
| `note` | A sentence for the Languages page |
| `language`, `settings`, `options` | Servers only: what it calls the language (the name in lower case if left out), what it asks for as settings, and gets when it starts |
| `on_save` | Linters only: `true` for one that reads the saved file. Otherwise it runs a moment after you stop typing |

### Grammars

A pack can bring a grammar built for [tree-sitter](https://tree-sitter.github.io) as a `.wasm` file (the tree-sitter project publishes them for many languages). It runs in a box, a Wasmtime that comes with CodeCraft, and can't reach your files. Colours, folds and the outline then follow the structure of the code instead of the words of the line lexer.

```json
"grammar": { "file": "grammar.wasm", "name": "go" }
```

- `file` is next to `pack.json`. `name` is what the grammar calls itself, as in `tree_sitter_go`. If it is left out it is the name of the pack in lower case.
- **`highlights.scm`** says which parts get which colour, as a [tree-sitter query](https://tree-sitter.github.io/tree-sitter/using-parsers/queries): `(comment) @comment`. The captures are `comment`, `string` (`string.escape` for escapes), `number`, `keyword`, `function`, `type`, `constant`, `operator` and `punctuation`, and a dot goes on with a more exact name. When two patterns name the same text, the later one wins.
- **`outline.scm`** says what is in the outline: `@name` is the name, and `@definition.function` (also `method`, `class`, `struct`, `interface`, `enum`, `type`, `module`, `variable` and `constant`) is all of the definition. If two patterns name the same definition, the first one counts. Folds come from the brackets and need no query.
- Name the files with `"highlights"` and `"outline"` in `grammar`, or leave them out for these names.

The grammar is tried when the first file for it opens. If it or a query is wrong, the file keeps the colours of the line lexer, and the Languages page says why. Each open file has a box of its own, about 1 MB. A parse that takes long goes on over several frames, so typing stays smooth, but a grammar that never ends can still hold the editor up, so use grammars you trust, as with a server.

All of them only run in a trusted folder. Packs are never read from a project, and one can't take over a file type CodeCraft already knows. The Languages page says why a pack was skipped.

## Speed and long runs

```powershell
node tools\measure.mjs target\release\codecraft.exe
```

```powershell
node tools\soak.mjs target\release\codecraft.exe 60
```

The first makes a project of 100k lines and measures the budgets in PLAN.md. The second uses that project for an hour (open, edit, save, search, run, terminal, Git, other folders and branches) and shows memory, handles, threads and what was left running. Both play in a window off the screen (`CODECRAFT_ASIDE`) and read the times the app writes to the file in `CODECRAFT_TIMINGS`.

## Screenshots without the screen

The app can save its own window, which works even when the desktop is locked:

```powershell
$env:CODECRAFT_THEME="Dark"; $env:CODECRAFT_CORNERS="Rounded"; $env:CODECRAFT_OPEN="PLAN.md"; $env:CODECRAFT_CAPTURE="shot.png"; cargo run -p codecraft
```

`CODECRAFT_OPEN` takes several files separated by `;` (the last one is active), and `CODECRAFT_BOTTOM` opens a tool window (`Project`, `Outline`, `Find`, `Run`, `Terminal`, `Problems`, `Git` or `Local history`). `CODECRAFT_CAPTURE_MS` sets how long to wait before saving (2000 by default). `CODECRAFT_SCRIPT` plays editor input first, for example `goto:3:0|type:hello|key:Enter|key:ctrl+S` (see `crates/codecraft/src/script.rs`). With `CODECRAFT_OPEN`, the files from last time don't come back and nothing is kept for next time. `CODECRAFT_UPDATE_FEED` names a file with a release as GitHub's API gives it, which the update check reads instead of asking GitHub; without it, captures don't check for updates. Captures ignore your saved appearance settings unless `CODECRAFT_CONFIG` names a settings folder to use.

## Layout

| Path | What |
|---|---|
| `crates/codecraft-text` | Text buffer (rope, grouped undo/redo, load/save), caret movement (`cursor.rs`), editing commands (`ops.rs`), several carets at once (`multi.rs`), and threads for short work (`background.rs`) |
| `crates/codecraft-syntax` | Colours, folds and the outline: tree-sitter for TS, TSX, JS, Python, Rust, HTML, CSS and JSON (`tree.rs`), a line lexer for other languages (`lexer.rs`), and the names in a file (`names.rs`) |
| `crates/codecraft-model` | The project index: follows names to their definitions and usages across files (`resolve.rs`), finds modules (`modules.rs`, `config.rs`) and saves it all (`store.rs`) |
| `crates/codecraft-dap` | The debugger client: it talks to debug adapters such as `debugpy` |
| `crates/codecraft-lsp` | Talks to a language server: starts it, tells it about open files, reads what it finds, and asks it to complete names (`items.rs`) and to change code (`edits.rs`) |
| `crates/codecraft-terminal` | Runs a shell or a program and keeps what it shows (`alacritty_terminal`, `portable-pty`), and what keys and the mouse send to it (`keys.rs`) |
| `crates/codecraft-theme` | Theme and corner tokens, egui style, the built-in themes and text colours (`presets.rs`) |
| `crates/codecraft` | The desktop app: window layout, project tree, the editor view (`editor.rs`), Git status (`git.rs`), what you do with Git (`vcs.rs`), the Git window (`commit.rs`), the side-by-side diff (`diff.rs`), the list of branches (`branches.rs`), the folder watcher (`watch.rs`), find and replace in file (`find.rs`), Find anything (`search.rs`), the background index (`index.rs`), the Find window (`results.rs`), language servers (`servers.rs`), finding and installing them (`setup.rs`), debugging (`debug.rs`, `adapters.rs`, `breakpoints.rs`), tabs for pictures and sound (`media.rs`), the code font (`fonts.rs`), the tool windows and where they go (`dock.rs` and `tools.rs`), the Terminal window (`terminal.rs`, with its shells in `shells.rs`), the Run window and the run list (`runs.rs`, with how things are started in `launch.rs`, your own setups in `setups.rs`, the links in `links.rs`, and test results in `testing.rs` with what reports them from pytest, Vitest and Jest in `reporters`), what those two windows share (`console.rs`, with the drawing in `cells.rs`), what was open last time (`session.rs`), the welcome screen (`welcome.rs`), new files and folders and the tree's right-click menu (`new.rs`), renaming, deleting and moving from the tree (`manage.rs`, with the work on disk in `files.rs`), making projects (`create.rs`, with its files in `templates`), the Problems window and install bar (`problems.rs`), code completion (`complete.rs`, with how letters fit a name in `fit.rs`, places to fill in in `snippet.rs` and names without a server in `words.rs`), the popups for names and parameters (`tips.rs`) and their documentation (`docs.rs`), quick fixes (`fixes.rs`), formatting (`format.rs`), rename (`rename.rs`), changes to several files with one undo (`changes.rs`) and the text work for them (`edits.rs`), every command and its keys (`commands.rs`), local history (`history.rs`), the split layouts (`layout.rs`), the start screen (`start.rs`) and recent folders (`recent.rs`), the indent lines (`guides.rs`), the Languages page (`languages.rs`), language packs (`packs.rs`, with those that come with CodeCraft in `packs`, and their formatters and linters in `external.rs`), snippets (`snippets.rs`, with JSON that has comments in `jsonc.rs`), importing VS Code themes (`vscode.rs`), the Editor page (`options.rs`), the Appearance page (`appearance.rs`) and its saved settings (`look.rs`), and updates (`update.rs`, with the button, dialog and Updates page in `updates.rs`) |
| `crates/codecraft/servers` | The npm lock files of the language servers CodeCraft installs, and our own server for HTML, CSS and JSON (`web/server.js`; raise the version in its `package.json`, the lock file and `setup.rs` with every change). `tools/server.js` runs the ESLint and Prettier of a project; it is part of the app, so it has no version |
| `crates/codecraft/icons` | Line icons shared with the sketch (mostly Lucide, ISC licence). `files` has the icons of file types and folders, from Material Icon Theme (MIT); `node tools/fileicons.mjs` picks them and writes the table that finds them (`fileicons.rs`) |
| `assets/icon` | App icon, a fox head: on a green tile (and a dark one), transparent, `icon.ico` for the exe, and the small `icon-mark.png` and white `icon-silhouette.png` that the toolbar and the start screen draw (`brand.rs`) |
| `tools` | The installer, and the scripts that measure speed and long runs |
| `design/` | HTML sketch and screenshots |

## Licence

CodeCraft is under the [MIT licence](LICENSE). Most line icons are from Lucide, under [their own licence](crates/codecraft/icons/LICENSE). The icons of files and folders are from [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme), under the [MIT licence](crates/codecraft/icons/files/LICENSE); the logos in them belong to their owners. MP3 files play with [Symphonia](https://github.com/pdeljanov/Symphonia), used unchanged under the [Mozilla Public License 2.0](https://mozilla.org/MPL/2.0/). The installer puts the licences of everything else in `LICENCES.txt` next to the program.

CodeCraft is not connected to or endorsed by JetBrains. JetBrains and the names of its products are trademarks of JetBrains s.r.o.
