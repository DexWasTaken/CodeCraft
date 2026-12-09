# Product

<!-- impeccable:product-schema 1 -->

## Platform

desktop (native, Windows first; Linux and macOS as the last step of 1.0). Not one of web/ios/android: the shipped app draws its own UI in egui. HTML in this folder is a design sketch only.

## Stack

Rust + egui/eframe (user's choice). Editor widget is custom (rope buffer, tree-sitter highlighting, LSP client). HTML mocks are throwaway references for the egui build.

## Users

For now one developer (the owner) using it as a personal daily-driver IDE for long sessions on TypeScript/JavaScript and Python projects, on a Windows desktop. Later, developers who want a free, open source alternative to the JetBrains IDEs, in many languages.

## Product Purpose

CodeCraft (working title) is a fast native IDE with the layout and working style of the JetBrains family of IDEs: dockable tool windows around a central editor, deep language understanding, search across everything, refactoring and quick fixes, run/debug, and Git. The final product is a fast, customisable and open source IDE: a free alternative to the JetBrains IDEs. The first success is that the owner stops reaching for another editor for daily TS/JS and Python work.

## Positioning

A single native Rust binary with the full tool-window workflow, without a JVM or a webview.

## Operating Context

Long coding sessions at a desk. Mixed TS frontend/backend and Python services in one workspace. Language intelligence comes from LSP servers (typescript-language-server, basedpyright, ruff), debugging from DAP (js-debug, debugpy), Git from gix/git CLI, terminal from a pty.

## Capabilities and Constraints

- v1 scope: tool windows + layout; universal search over files, symbols, actions and settings; refactors, inspections and Alt+Enter quick fixes; run/debug; VCS.
- Language focus for 1.0: TypeScript/JavaScript and Python. Other languages come as language packs (see PLAN.md).
- Working title: CodeCraft (user choice, fits their Craft app naming). Undecided: final name, the plugin API for 2.x, settings format.
- Must not use JetBrains' trademarked product or feature names; features get their own names.

## Brand Commitments

- App icon (user-supplied): a fox head with `<` and `>` for eyes, white on a flat green tile (#12A875). The UI palette comes from the first icon, a dark green window (#0F3D30) on a green gradient tile (#5BE0B0 to #0E8C60) with three dots (yellow #FFD54A, mint #A8EAD3, grey #D0D7D5), and stays as it is.
- Layout and working style follow the JetBrains IDE family (user's explicit request); visuals are original.

## Evidence on Hand

- The icon, in three variants (white fox on a tile, dark fox on a tile, transparent). No screenshots, users, or benchmarks exist; demo code and project names in mocks are synthetic.

## Product Principles

1. The editor is the product: speed and text quality beat chrome.
2. Familiar where it counts: anyone fluent in JetBrains IDEs finds every tool window where they expect it.
3. Every action is a command: menus, shortcuts and search all reach the same registry.
4. Keyboard first, mouse friendly.
