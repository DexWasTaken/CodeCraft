# Contributing to CodeCraft

Thank you for wanting to help. There are three ways in, from small to large:

- **Without writing Rust:** a language pack, snippets or a theme. These are small files that CodeCraft reads, and you can try them without building anything.
- **A small change to the code:** see [Small first tasks](#small-first-tasks) below.
- **Something bigger:** open an issue first and say what you have in mind, so that we can agree on it before you spend time on it. [PLAN.md](PLAN.md) says what is planned and in which order.

## Build it

You need Windows 10 or 11, Rust 1.95 or newer, and [CMake](https://cmake.org/download/), which the WebAssembly runtime for grammars needs. Linux and macOS come later (M12 in the plan).

```powershell
cargo run -p codecraft -- C:\path\to\a\project
```

The first build takes several minutes. Try your changes on a throwaway project, not on the CodeCraft folder itself.

To try something without touching your own settings, point CodeCraft at another settings folder:

```powershell
$env:CODECRAFT_CONFIG="C:\temp\codecraft-test"; cargo run -p codecraft -- C:\temp\some-project
```

## The checks

GitHub runs these on every push to main and on every pull request ([checks.yml](.github/workflows/checks.yml)). Run them yourself before you send a change:

```powershell
cargo fmt --all --check
```

```powershell
cargo clippy --all-targets -- -D warnings
```

```powershell
cargo test
```

## How the code is written

- **No crashes on purpose.** The lints forbid `unsafe`, `unwrap`, `expect` and `panic!` outside tests. Clippy also refuses `panic!()` inside tests. Return an error, or carry on with a sensible default.
- **Plain words.** Doc comments are short and say what something is for. Messages in the app are short too, and say what to do next.
- **Small functions,** each doing one thing.
- **Tests at the end of the file,** in a `tests` module, with names that read as a sentence: `a_broken_pack_is_skipped`.
- **Formatting** is `rustfmt` with lines of up to 160 characters. Source files use LF line endings.
- **Short work in the background** goes through `codecraft_text::background::run`, not a new thread each time.
- **egui 0.37:** use `ui.scope_id()`, not `ui.id()`.
- **Names:** no JetBrains product names or trademarks in the app. Say "Find anything", not their name for it.

## Safety rules

CodeCraft opens other people's code, so these always hold:

- **Nothing from a project runs before you trust its folder.** That covers language servers, formatters, linters, build scripts and Git hooks.
- **A language pack never comes from a project.** Only from CodeCraft itself and your own settings folder.
- **Snippets and themes are data.** Reading them never runs anything.
- **Nothing is downloaded without a click,** and what CodeCraft installs has a fixed version and checksum.

A change that weakens one of these won't be taken.

## Send a change

1. Fork the repository and make a branch.
2. Keep one change to one pull request, and say what it does and how you tried it.
3. For anything you can see, add a screenshot. The app can take its own (see "Screenshots without the screen" in the [README](README.md#screenshots-without-the-screen)).
4. The checks have to pass.

## Make a language pack

A pack adds a language to CodeCraft: colours, comments, and if you like a language server, a formatter, a linter, a grammar, snippets and an icon. You need no Rust for it. The [README](README.md#language-packs) lists everything `pack.json` can say.

1. **Make the folder.** `%APPDATA%\CodeCraft\languages\lua`, for example.
2. **Write `pack.json`** with the least it needs:

   ```json
   {
     "format": 1,
     "name": "Lua",
     "extensions": ["lua"],
     "comment": "--",
     "keywords": ["function", "local", "end", "if", "then", "return"],
     "constants": ["true", "false", "nil"]
   }
   ```

3. **Load it.** Press Shift twice, type **Reload language packs** and press Enter. Open a `.lua` file: the words now have colours, and Ctrl+/ comments lines.
4. **If nothing changed,** open **Languages** in the settings. A pack that was skipped is listed there with the reason, such as a mistake in the JSON or a file type that already has a language.
5. **Add a language server.** Name the program as it is called on `PATH`, and where to get it:

   ```json
   "server": { "program": "lua-language-server", "get": "https://luals.github.io/" }
   ```

   Install the server yourself, trust a folder with Lua files in it, and open one. Errors, completion, hover and go to definition then work as far as the server does them.
6. **Add a formatter or linter** the same way, with `formatter` and `linter`. `{file}` in `args` stands for the path of the file.
7. **Add snippets,** in a file next to `pack.json`, and name it: `"snippets": "snippets.json"`. See [Snippets](#snippets) below.
8. **Add an icon,** as `icon.svg` next to `pack.json`.
9. **Add a grammar** for better colours, folds and the outline: a tree-sitter grammar as `.wasm`, with `highlights.scm` and `outline.scm`. The Go pack in [crates/codecraft/packs/go](crates/codecraft/packs/go) is a full example, and the README says how the queries are named.

To share your pack, put the folder in a repository or a zip file. Anyone can drop it into their own `languages` folder.

To bring a pack into CodeCraft itself, so that it comes with every copy:

- Put the folder in `crates/codecraft/packs`, and add it to `BUILT_IN` in [packs.rs](crates/codecraft/src/packs.rs), with its other files listed there.
- Add a row to the table of packs in the README.
- A program that CodeCraft installs in one click needs a fixed version and a checksum: from npm with a lock file (`setup.rs`), or a download with its size and SHA-256 (`download.rs`). Without one, the pack only says where to get it, which is fine too.
- Check the licence of anything you bring along, such as a grammar, and put it next to it (see the Go pack's `LICENSE`).

## Snippets

A snippet is text with places to fill in. You type its prefix and pick it from the completion list, or press **Ctrl+J** for a list of only snippets. Tab goes to the next place.

Yours go in `%APPDATA%\CodeCraft\snippets`. **Open the folder of your snippets** in Find anything opens it. The files are in the same format as VS Code's, so you can copy those over:

```json
{
  "Print": {
    "prefix": ["log", "pr"],
    "body": ["print(f\"${1:name} = {$1}\")", "$0"],
    "description": "Print a value with its name"
  }
}
```

- **One file for each language,** named after it: `python.json`, `typescript.json`, `go.json`. VS Code's names work, and so do file endings (`py.json`) and the names of packs. `all.json` is for every language.
- **A `.code-snippets` file** holds snippets for several languages. Each says which in `"scope": "javascript,typescript"`, and one without a scope is for all of them.
- **Places:** `$1`, `$2` and so on are where Tab goes, in that order, and `$0` is where it ends. `${1:text}` starts with text in it. A place used more than once gets what you type in all of its copies. `${1|one,two|}` starts with the first choice.
- **Variables:** `$TM_FILENAME`, `$TM_FILENAME_BASE`, `$TM_DIRECTORY`, `$TM_FILEPATH`, `$TM_LINE_NUMBER`, `$TM_LINE_INDEX`, `$LINE_COMMENT`, `$BLOCK_COMMENT_START` and `$BLOCK_COMMENT_END`. Others are left empty, or get their default as in `${CLIPBOARD:text}`.
- **After a change,** run **Reload language packs**, which reads the snippets again. A file with a mistake is listed on the Languages page.

## Themes

- **Your own theme:** in the settings, **Appearance**, pick a theme and press **Make my own from this**. Every colour can be changed, and it shows at once.
- **From VS Code:** **Import a VS Code theme…** on the same page takes a theme's `.json` file (not the extension) and makes a theme and a set of text colours from it. Files it includes from the same folder are read too. Afterwards it says which colours it had to work out and what it couldn't use.
- **To share one,** send the file from the `themes` or `text-colours` folder in `%APPDATA%\CodeCraft`. It is a short list of colours.

## Small first tasks

Each of these is small, and none needs much knowledge of the code. Say in an issue which one you take, so two people don't do the same.

1. **A pack for Lua.** The README has its `pack.json`. Add an `icon.svg` and a few snippets, and try it with lua-language-server and StyLua.
2. **A pack for Dockerfiles,** found by their whole name with `"files": ["dockerfile"]`, with comments and keywords.
3. **A pack for Makefiles,** with `"files": ["makefile", "gnumakefile"]`.
4. **A pack for INI files** (`.ini`, `.cfg`), with `"keys": "="` so that names before the `=` get their own colour.
5. **Snippets for the C and C++ pack,** like those of the Go pack in [crates/codecraft/packs/go/snippets.json](crates/codecraft/packs/go/snippets.json).
6. **Snippets for the Shell pack:** a function, a loop over files, reading arguments.
7. **Snippets for YAML,** such as the start of a GitHub workflow.
8. **A theme that imports badly.** Find a VS Code theme whose import looks wrong, and improve the colour names that `vscode.rs` looks for. Add a test with the part of the theme that went wrong.
9. **A test for a pack that names a snippets file that isn't there.** It should be skipped with a clear reason (see the tests in `packs.rs`).
10. **Words in the app or the README** that are unclear or too long. Plain, short sentences are the aim.
