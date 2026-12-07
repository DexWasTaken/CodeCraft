# Vim mode

**Decided on 7 December 2026: CodeCraft doesn't get a Vim mode.** It would be hard to build (a guess of 2 to 3 parts, see [PLAN.md](PLAN.md)).

Neovim is still worth learning from.

## What to take from it

- **It feels instant.** Starting, typing and opening files never make you wait. The performance budgets in the plan guard this, and measuring them comes right after everyday Git.
- **Hands stay on the keyboard.** Everything can be done without the mouse, and every command is in Find anything.
- **It is calm.** Nothing pops up or takes the keyboard without a reason. Ctrl+Shift+F12 leaves only the code.
- **It stays small.** Neovim is 35 MB installed and CodeCraft 27 MB (release build, without language servers). New features shouldn't bring a browser engine or a big runtime.
- **It is yours.** Keys, themes, snippets and tools can be changed without changing CodeCraft (M9 and M11).

## What not to take

- **Modes and Vim keys.** The JetBrains-style keys stay.
- **Building your own editor from plugins.** CodeCraft works right away.
- **Settings as code.** Settings have a page, not a script to keep working.
- **Running inside a terminal.** CodeCraft is a desktop app.
