# Debugger plan (M7)

**Nothing of this is built yet.**

Goal: pause Python, JavaScript and TypeScript on any line, see every value, and step through the code, with JetBrains' keys and layout. After this, no other IDE is needed on a normal day.

## What you can do when it's done

- Click next to a line to set a breakpoint, press Shift+F9, and the program pauses there.
- See the variables in a tree, and their values at the end of each line in the editor.
- Step over, into and out of functions, or run to the caret.
- Evaluate any expression, and keep watches.
- Change a value while the program is paused.
- Pause on errors that nothing catches.
- Give a breakpoint a condition, or let it write a line to the console instead of pausing.
- Debug files, `package.json` scripts, your own run setups, web pages in Chrome or Edge, and single tests.

## How it works

CodeCraft doesn't debug anything itself. It talks to a debug adapter, which does the hard part, through the open Debug Adapter Protocol (DAP).

| | Python | JavaScript and TypeScript |
|---|---|---|
| Adapter | `debugpy` 1.8.22, MIT | `js-debug` 1.140.1, MIT (the one in VS Code) |
| Size | 5.4 MB | 1.2 MB |
| From | PyPI, one file per Python version | GitHub releases of `microsoft/vscode-js-debug` |
| Needs | Python 3.10 or newer | Node.js |
| Talks over | its input and output | a port on this computer only |

Checked in their source code: both can ask the editor to start the program in its own terminal (`runInTerminal`), and both can report child processes with the same message (`startDebugging`). So one client can do for both.

**Installing** goes the way language servers do. The first time you press Debug, CodeCraft asks before it downloads anything. The version is fixed and the checksum is built in. `curl.exe` and `tar.exe` come with Windows 10 1809 and newer, so it also works for Python environments without pip. It goes into CodeCraft's own folder, never into your project, and the Languages page can remove it.

### In the code

| Where | Job |
|---|---|
| New crate `codecraft-dap` | The protocol: messages, requests, events and child sessions. Built like `codecraft-lsp`: one thread reads, one writes, and the window never waits |
| `adapters.rs` | Finds, installs and starts the two adapters |
| `breakpoints.rs` | All breakpoints of a project, saved per folder. Now they are in the open file and gone when its tab closes |
| `debug.rs` | What is being debugged: threads, frames, variables, watches, stepping |
| `debug_window.rs` | The Debug window |
| `launch.rs` | Turns a prepared run into a debug request, so Run and Debug start things in the same way |
| `editor.rs` | The paused line, values at line ends, values on hover, breakpoint marks |
| `terminal`, `console.rs` | The program runs in a real terminal, so it can ask for input, as in the Run window |

### Rules it keeps

- **Trust:** nothing starts by itself. Debug is a button you press, as Run is.
- **The project can't replace the adapter:** it starts by its full path, outside the project folder. Otherwise a `debugpy.py` in a project would run in its place.
- **Looking changes nothing:** hovering only reads names and fields (`user.name`), and never calls a function. Watches and Evaluate can run code, but only what you typed. Watches don't run for a project that isn't being debugged.
- **Stop always works:** first a polite request, after 2 seconds everything it started is ended. Closing the tab, folder or window asks first, as it does now.
- **It stays light:** without a debug session no adapter runs. Long lists load 100 items at a time, and only when you open them.

## The window

Alt+5, at the bottom, with a tab for each session:

```
 Rerun  Stop | Resume  Pause | Over  Into  Out | Breakpoints  ...      [ app.py x ]
 Threads & Variables | Console
 ------------------------+---------------------------------------------------------
 MainThread  v           | Evaluate an expression, or add a watch
 > total      cart.py:12 | watch  len(items) = 3
   checkout   cart.py:40 | v items = [3 items]
   <module>   app.py:8   |     0 = {'name': 'Tea', 'price': 4}
   library code (6)      |   price = 4
```

- A click on a frame goes to its line and shows its variables. Frames of libraries are folded away.
- In the editor, the paused line has a coloured bar, and values show in grey at the line ends. New values stand out.
- When it pauses, the window comes to the front and the file opens at the line.

## Keys

| Keys | Does |
|---|---|
| Shift+F9 / Ctrl+Shift+F9 | Debug what is picked in the toolbar / the current file |
| F8 | Step over |
| F7 | Step into |
| Shift+F8 | Step out |
| F9 | Resume |
| Alt+F9 | Run to the caret |
| Alt+F8 | Evaluate an expression |
| Alt+F10 | Go to the paused line |
| Ctrl+F8 | Set or remove a breakpoint |
| Ctrl+Shift+F8 | Change this breakpoint, or list all of them |
| Ctrl+F5 / Ctrl+F2 | Again / stop, as for Run |

F7 goes to the next Git change now. It keeps doing that, except while a program is paused. Ctrl+Alt+Shift+Down always works for changes.

## Build order

Each part ends with something that works in the real app, with tests, shown before it is committed.

### Part 1: Python pauses

The `codecraft-dap` crate, installing `debugpy`, breakpoints that are saved, the Debug button, the paused line, resume, stepping and stop. A simple list of frames and variables.

*Done when:* a Python file with a breakpoint pauses, you can step through it and answer an `input()`, and Stop leaves nothing running.

### Part 2: the Debug window

The variable tree, watches, Evaluate, changing values, values at line ends and on hover, threads, folded library frames, the console.

*Done when:* finding a wrong value in a nested dictionary takes no `print`, and a list of 100,000 items opens without a hitch.

### Part 3: JavaScript and TypeScript

`js-debug`, child sessions, source maps, files through tsx, ts-node or Node itself, and `package.json` scripts with npm, pnpm and yarn.

*Done when:* breakpoints in `.ts` files hit for a plain file, for an Express server started with `npm run dev`, and again after it reloads itself.

### Part 4: breakpoints that think

Conditions, hit counts, log messages, switching one or all off, the list of breakpoints, pausing on errors, and a clear mark with the reason for a breakpoint that can't be hit. Child processes in Python, such as the reloader of FastAPI and Django.

*Done when:* a breakpoint with `price < 0` pauses only then, and one in a FastAPI route hits with reload on.

### Part 5: web pages

Debug a page in Chrome or Edge, in a browser profile of its own. A new kind of run setup with an address, and optionally the script that starts the server. Server and page together in one session.

*Done when:* breakpoints in a React component and in its API both hit in one Vite project.

### Part 6: tests

"Debug" next to "Run" for a test, for pytest, Vitest and Jest. This needs the test runner (M4 part 4). The other parts don't.

*Done when:* a failing test pauses at a breakpoint in the code it tests, for all three.

Parts 1 to 3 are already worth having by themselves. Part 3 can also come right after part 1, if TypeScript matters more than the full window.

## What can go wrong

| Risk | What to do about it |
|---|---|
| **Source maps.** A breakpoint in TypeScript lands on the wrong line or is never hit, mostly with bundlers (Next.js, Vite, monorepos) | Leave the mapping to `js-debug`. Show a hollow mark with the reason until a breakpoint is really set. Try real projects in part 3 |
| **Many processes.** A dev server starts others, and each is a session of its own | Sessions are a tree from the start. The one that pauses comes to the front |
| **Code changes while paused.** The lines no longer match what runs | Say so above the file, with "Debug again" |
| **Adapters hang or crash** | Every request has a time limit. The window says what happened, and the program is ended |
| **Other programs on this PC can reach the port of `js-debug`** | It only listens on this computer, on a random port, while you debug |
| **Debugged Python is slower** | Newer Python versions are much better at this. Only the Debug button uses the adapter, never Run |
| **A new Python version comes out** | `debugpy` also has a slower file that works with every version, as a way out |

## Testing

- **The protocol:** a small fake adapter in the tests, with slow, broken and unexpected answers.
- **For real:** throwaway projects for every "done when" above, played by a script in a window off the screen.
- **Long runs:** debug, pause, step and stop 100 times. Nothing may be left running, and memory has to stay level.
- **Budgets in PLAN.md:** measured again after part 2 with a program paused. A keypress has to stay under 16 ms.

## Not in this plan

- Rust, and other languages. M11 lets you add adapters of your own.
- Debugging on another computer, in containers or in WSL.
- Attaching to a program that already runs.
- Changing code while it runs, stepping back in time, and profiling.
- Special views for data frames and images.
