---
version: 1
slug: "editor-html"
primary_target: "editor.html"
related_targets: []
---

# Editor screen (main window)

Scope: the IDE's main window with a TypeScript file open. Mode: Operate. Build path: code-led (Operate surface). Direction pinned by the user: JetBrains-style layout and style, palette from the app icon; no concept roll.

Audience/job: the owner, mid-session, editing TS, reading a failing test, applying a quick fix.

## Direction contract

THESIS: A JetBrains-fluent developer knows where everything is at first glance; the icon's dark-green window becomes the whole shell. Refuses the default grey/blue dark IDE with one accent.

OWN-WORLD: Three themes on one token set: Dark (charcoal, default; brand green only on accents), Light (pale mint), Forest (the icon's green planes #072219 / #0B3126 / #0F3D30). Three corner styles: Square (flat, joined), Standard (floating panels, 8px, default), Rounded (16px, pill selections). Segoe UI for chrome, Cascadia Code for code.

STORY: See the file, its changes and its problems at once; apply a quick fix from the popup; jump from the failing test to the line.

FIRST VIEWPORT: 40px top toolbar (mark, project, branch, run config, run/debug, search, settings); 40px tool stripes left and right; project tree 264px; editor centre with tabs and breadcrumbs, a quick-fix popup open under line 4; run tool window 230px at the bottom with a failing test; 24px status bar.

FORM: Pinned (JetBrains-style IDE window, user brief). Signature move: the icon's three window dots are the change legend: yellow = modified, green #5BE0B0 = added, light grey = removed (a dot before the name as well as colour), used in the gutter, tree, tabs, and as live counts in the toolbar. seed: none (direction pinned by the user; no concept roll ran)

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
