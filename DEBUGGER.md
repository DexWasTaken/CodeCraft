# Debugger plan (M7)

**Part 1 is built:** Python files pause at breakpoints. The rest isn't there yet.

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

**Installing** goes the way language servers do. The first time you press Debug, CodeCraft asks before it downloads anything. The version is fixed and the checksum is built in. `curl.exe` comes with Windows 10 1803 and newer, and the project's own Python checks and unpacks the file, so it also works for environments without pip. It goes into CodeCraft's own folder, never into your project, and the Languages page can remove it.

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

### What is there already

Checked in the code on 8 December 2026:

- **The Run window does most of the Debug window's work:** tabs, a real terminal, stopping the whole process tree, running again, and the question before closing. The Debug window is a second `Runs` with its own tabs, so Run and Debug don't get in each other's way.
- **`launch::prepare`** already finds the right Python or Node, the environment and the folder. Debug asks it for the same thing, hands that to the adapter, and starts what the adapter asks for in our terminal, with the same variables.
- **Breakpoints** can be set in the gutter and move along while you type. They only have to be kept.
- **`codecraft-lsp`** reads messages in the same form (`Content-Length`). That bit is copied, as it is 20 lines.

Two things need care:

- **Stop:** Run stops a program with Ctrl+C, but a paused program doesn't react to that. Debug asks the adapter first, then ends the process tree.
- **Checksums:** there is no library for them in CodeCraft, but every Python has one.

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

### Part 1: Python pauses (done)

The `codecraft-dap` crate, installing `debugpy`, breakpoints that are saved, the Debug button, the paused line, resume, stepping and stop. A simple list of frames and variables.

*Done when:* a Python file with a breakpoint pauses, you can step through it and answer an `input()`, and Stop leaves nothing running.

*Steps:*

1. **Protocol.** `codecraft-dap`: requests with a time limit, events, and questions from the adapter (`runInTerminal`). Over input and output, and over a port, so part 3 needs no second client. Tested with a fake adapter.
2. **Breakpoints that stay.** `breakpoints.rs` keeps them per project, also for closed files and after a restart. Ctrl+F8 sets one.
3. **Getting `debugpy`.** The file for your Python version, with its checksum, after a question. On the Languages page it can be removed.
4. **Starting.** The Debug button and Shift+F9 save everything, start the adapter, hand it the breakpoints and run the program in the Debug window's terminal.
5. **Pausing.** The file opens at the paused line, which gets a coloured bar. F8, F7, Shift+F8 and F9 work, and buttons do the same.
6. **Looking.** A list of frames, and the variables of the one that is picked.
7. **Ending.** Stop, running again, the program ending by itself, a crashed adapter, and closing the window while paused. Then 100 sessions in a row, and nothing may be left running.

### Part 2: the Debug window

The variable tree, watches, Evaluate, changing values, values at line ends and on hover, threads, folded library frames, the console.

*Done when:* finding a wrong value in a nested dictionary takes no `print`, and a list of 100,000 items opens without a hitch.

*Steps:*

1. The variable tree, which loads what you open, 100 items at a time.
2. Evaluate and watches in one field above it.
3. Changing a value, and copying one.
4. Values at line ends and on hover. New ones stand out.
5. Threads, folded library frames, run to the caret, and the Console tab.
6. Measuring the budgets with a program paused.

### Part 3: JavaScript and TypeScript

`js-debug`, child sessions, source maps, files through tsx, ts-node or Node itself, and `package.json` scripts with npm, pnpm and yarn.

*Done when:* breakpoints in `.ts` files hit for a plain file, for an Express server started with `npm run dev`, and again after it reloads itself.

*Steps:*

1. Getting and starting `js-debug`, over a port.
2. Child sessions: every process `js-debug` reports gets its own connection, under the same tab.
3. JavaScript files, then TypeScript files through tsx, ts-node and Node itself.
4. `package.json` scripts with npm, pnpm and yarn, and servers that reload.
5. Hollow marks with the reason for breakpoints that aren't set yet.
6. Trying it on real projects: Express, Vite, Next.js and a monorepo.

### Part 4: breakpoints that think

Conditions, hit counts, log messages, switching one or all off, the list of breakpoints, pausing on errors, and a clear mark with the reason for a breakpoint that can't be hit. Child processes in Python, such as the reloader of FastAPI and Django.

*Done when:* a breakpoint with `price < 0` pauses only then, and one in a FastAPI route hits with reload on.

### Part 5: web pages

Debug a page in Chrome or Edge, in a browser profile of its own. A new kind of run setup with an address, and optionally the script that starts the server. Server and page together in one session.

*Done when:* breakpoints in a React component and in its API both hit in one Vite project.

### Part 6: tests

"Debug" next to "Run" for a test, for pytest, Vitest and Jest. The test runner it needs is there (M4 part 4).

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
