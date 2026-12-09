---
name: CodeCraft
description: A native IDE with the JetBrains-style tool-window layout, dressed in the app icon's greens.
colors:
  dark-shell: "#2A2C30"
  dark-panel: "#222327"
  dark-editor: "#1C1D20"
  dark-raised: "#2B2D31"
  dark-hover: "#33353A"
  dark-line: "#3A3C41"
  dark-line-soft: "#303236"
  dark-text: "#DFE1E5"
  dark-muted: "#A3A7AF"
  dark-select: "#1E5A45"
  dark-select-soft: "#1F4337"
  dark-indicator: "#5BE0B0"
  dark-line-number: "#82868E"
  light-shell: "#DCEDE5"
  light-panel: "#EAF5F0"
  light-editor: "#FAFDFB"
  light-raised: "#FFFFFF"
  light-hover: "#D4E9DF"
  light-line: "#BCD8CC"
  light-line-soft: "#CFE3DA"
  light-text: "#0E3328"
  light-muted: "#3F6457"
  light-select: "#BDE7D6"
  light-select-soft: "#D0EEE2"
  light-indicator: "#0E8C60"
  light-line-number: "#557A6D"
  forest-shell: "#03130D"
  forest-panel: "#082A20"
  forest-editor: "#0F3D30"
  forest-raised: "#14493A"
  forest-hover: "#17513F"
  forest-line: "#1E5C48"
  forest-line-soft: "#174D3C"
  forest-text: "#E8F3EE"
  forest-muted: "#9CC2B3"
  forest-select: "#1F6B52"
  forest-select-soft: "#185A45"
  forest-indicator: "#A8EAD3"
  forest-line-number: "#86B09F"
  brand-green: "#5BE0B0"
  brand-green-deep: "#0E8C60"
  brand-yellow: "#FFD54A"
  brand-mint: "#A8EAD3"
  brand-grey: "#D0D7D5"
  breakpoint: "#E5584A"
typography:
  ui:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.4
  ui-small:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 400
  title:
    fontFamily: "Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 600
  code:
    fontFamily: "Cascadia Code, Cascadia Mono, Consolas, monospace"
    fontSize: "13.5px"
    lineHeight: "22px"
  console:
    fontFamily: "Cascadia Mono, Consolas, monospace"
    fontSize: "13px"
    lineHeight: "18px"
rounded:
  square-control: "0px"
  square-popup: "0px"
  square-panel: "0px"
  standard-small: "4px"
  standard-control: "6px"
  standard-popup: "8px"
  standard-panel: "8px"
  rounded-small: "8px"
  rounded-control: "12px"
  rounded-popup: "16px"
  rounded-panel: "16px"
spacing:
  toolbar-height: "40px"
  stripe-width: "40px"
  status-height: "24px"
  tab-height: "36px"
  breadcrumb-height: "28px"
  row-height: "24px"
  code-line: "22px"
  project-width: "264px"
  bottom-height: "232px"
  island-gap-standard: "4px"
  island-gap-rounded: "6px"
components:
  tab-active:
    backgroundColor: "{colors.dark-editor}"
    textColor: "{colors.dark-text}"
    height: "36px"
  tree-row-selected:
    backgroundColor: "{colors.dark-select-soft}"
    textColor: "{colors.dark-text}"
    height: "24px"
  popup:
    backgroundColor: "{colors.dark-raised}"
    textColor: "{colors.dark-text}"
    rounded: "{rounded.standard-popup}"
    padding: "4px"
  popup-option-selected:
    backgroundColor: "{colors.dark-select}"
    textColor: "{colors.dark-text}"
    rounded: "{rounded.standard-control}"
    height: "28px"
---

# Design System: CodeCraft

## Overview

**Creative North Star: "The Lit Window"** (provisional; rename freely)

CodeCraft is a working tool first. Anyone fluent in a JetBrains IDE should find every tool window where they expect it before they notice the colours. The brand colours come from the first app icon, a dark green window with three coloured dots (the icon is now a fox head on the same green), and they show up in precise places: selection, the active tab, the run button, and the three-colour change marks. It never adds decoration. The layout is dense, flat and calm, with 1px dividers and no ornament.

The reference implementation is [design/editor-sketch.html](design/editor-sketch.html); screenshots of every theme and corner style are in [design/screenshots/](design/screenshots/). The Rust tokens live in `crates/codecraft-theme`.

**Key Characteristics:**
- Three main themes on one token set: Dark (charcoal, default), Light (pale mint), Forest (the icon's green). Nine more (Black, Midnight, Ocean, Ember, Slate, Frosted, Violet, Paper, Contrast) and the user's own use the same tokens, some with their own accent colour.
- Three corner styles that change layout, not just radii: Square (flat, joined panels), Standard (floating panels), Rounded (large radii, pill selections).
- One change-colour code everywhere, taken from the window dots of the first icon.

## Colors

Restrained: neutral (or icon-tinted) planes, with brand green carrying only meaning.

### Primary
- **Window Green** (#5BE0B0, dark theme; #0E8C60 on light): active tab underline, focus ring, run button, success, the selected-row tint.

### Secondary
- **Dot Yellow** (#FFD54A; #C08A00 marks and #8F5E00 text on light): modified files and lines, the caret, the quick-fix bulb.

### Problems
- **Error:** the theme's `error`. **Warning Orange** (#E88B35, made darker or lighter until it clears 4.5:1 on the editor): warnings, because yellow means modified. Each also has its own icon (a crossed circle, a triangle), so colour is never the only signal.

### Neutral
- **Planes:** three steps per theme, shell (toolbar, stripes, status bar), panel (tool windows, tabs bar) and editor. On Dark the shell is the lightest plane; on Forest it is the darkest. The steps must stay visibly different. The all-black themes (Black, Contrast) use outlines instead.
- **Hairlines:** `line` for structural borders, `line-soft` for dividers inside panels.
- **Text:** `text`, `muted` (labels, inactive tabs), `faint` (icons, secondary counts). All text clears 4.5:1 on every plane it sits on. On a selected row, muted labels switch to `text`, which also clears the selection tint.

### Named Rules
**The Three Dots Rule.** Yellow means modified, green means added, grey means removed, in the gutter, project tree, tabs and toolbar counts. These colours are never used for anything else, and a changed file also gets a small dot, so colour is never the only signal. The toolbar counts say the word next to the number when the window is at least 1100px wide. Custom themes may change the colours, not the meanings.

**The Brand-on-Meaning Rule.** Brand green appears only where it carries state (selection, active, run, success, added). A green panel background exists only in the Forest theme. Themes with another accent use it in the same places.

## Typography

**UI Font:** Segoe UI Variable Text (with Segoe UI, system-ui)
**Code Font:** Cascadia Code (with Cascadia Mono, Consolas)

**Character:** The platform's UI sans for every label, and a ligature-capable mono for code and console output only.

### Hierarchy
- **Title** (600, 13px): panel headers, the project name widget.
- **Body/UI** (400, 13px, 1.4): rows, tabs, menu items, buttons.
- **Small** (400, 12px): breadcrumbs, status bar, durations.
- **Code** (400, 13.5px, 22px line): the editor.
- **Terminal** (Cascadia Mono 400, 13px, 18px line): terminals and run output. No ligatures, as every sign counts there.
- **Inlay hint** (UI 11.5px on a hint chip): parameter and type hints inside code.

## Layout

A fixed IDE frame: a 40px toolbar on top, a 24px status bar at the bottom, and 40px tool-window stripes on both edges. Inside: tool windows on the left (264px at first), on the right (240px) and across the bottom (232px), around the editor (tabs 36px, breadcrumbs 28px, code lines 22px). The user can resize them and move them between sides. Two windows on a side share one panel with a 1px divider. The editor always keeps 240 by 120px. A split editor shows two, three or four views with 1px dividers under one shared tab bar; tabs in the other views have a grey underline, and only the view with the keyboard has its file name in full text colour. Find anything is a 640px window, 80px from the top. Rows are 24px. Under Standard and Rounded the work areas float as islands with 4px and 6px between them, and half that along the edges.

The Find window has a 36px head, a search field with its options or the name whose usages are listed, over 24px rows: a file with its folder and count, then its results with the line number and the match on a tinted ground. The picked row uses the selection colour while the window has the keyboard and the soft one otherwise. "possible" at the right edge marks usages that only match by name. With Ctrl held, the name under the pointer is underlined.

## Elevation & Depth

Flat by default. Depth comes from tonal planes (shell, panel, editor), not shadows. Only floating overlays (quick-fix popup, theme menu) cast a shadow: a soft two-layer drop, 0 12px 28px plus 0 2px 6px, tinted to the theme.

## Shapes

Corner radius is a user setting with three presets, and sliders for panels (0 to 24px) and controls (0 to 12px). Panels join edge to edge at 0, and controls become pills at 12:
- **Square:** 0 everywhere, panels joined edge to edge with 1px dividers.
- **Standard** (default): 4px small parts, 6px controls, 8px popups and panels; tabs get rounded tops.
- **Rounded:** 8 / 12 / 16px; selected tree and test rows, toolbar widgets and bottom tabs become pills.

## Components

- **Tabs:** file-type badge, name coloured by change state, close button. The active tab takes the editor background and a 2px indicator underline. While a tool window has the keyboard, that underline is `faint` and the window has the 2px `indicator` line under its head.
- **Gutter:** line number, marker column (breakpoint, quick-fix bulb), fold arrow, then a 4px change bar (yellow modified, green added) or a grey wedge for removed lines, and a 1px line in faint, see-through `muted` before the code.
- **Scroll bars:** 8px, see-through, in the colour of muted text, over the content. They always show when something scrolls, and get wider and clearer under the pointer. The project tree scrolls sideways too. The editor has five empty lines after the last one, and nothing springs back at the end.
- **Problems:** a wavy underline, the line number in the problem's colour with its icon at the gutter's left edge, and a 6x3px mark on the right edge of the editor. Unused code is faded, except on the caret's line.
- **Indent lines:** 1px `line_soft` lines from under a block's first line to above its last, none at the left edge. The one for the block around the caret uses `line_number` at 70%.
- **Completion list:** a `raised` popup whose names line up with the code, under the caret's line or above it. At most ten 24px rows in the code font: a letter badge, the name with the typed letters in the accent colour and underlined, and where it is from at the right edge. The picked row uses `select`, and a footer names the keys. Documentation shows beside it after half a second.
- **Explain popup:** a `raised` popup under the name (above it when there is more room), at most 560px wide and 320px high, then it scrolls. Problems come first, then a `line` divider, the type as coloured code, and the documentation.
- **Parameter popup:** a small `raised` popup above the call, in the code font. Text is `muted`; the parameter at the caret is in `text` with an underline.
- **Language bar:** a `raised` strip under the breadcrumbs that says what is missing and from where it comes, with the main answer in `select` and the others plain. It never covers code and never takes the keyboard.
- **Quick-fix popup:** the reason on top in `muted`, at most three lines, then 26px options with icons: a yellow bulb for a fix, a file for another way to write the code, a minus for hiding the problem. At most ten, then it scrolls. The selected option uses `select`; a key-hint footer.
- **Quick-fix bulb:** in the marker column of the caret's line, 14px in the yellow for text. A breakpoint there wins.
- **Rename field:** a small `raised` popup under the name with one field in the code font, the old name selected. A key hint below it makes room for what is wrong with the new name.
- **Rename preview:** a 760px dialog. Files and, indented under them, the lines that change, each with a checkbox. In a line the old text is `muted` and struck through, and the new text follows on a soft `indicator` background. Only Rename is filled with `select`.
- **Terminal:** a 32px head with 24px tabs, **+** and a menu of shells, over text on the `panel` plane. The 16 basic colours come from the theme (`Palette::terminal`): `error`, `ok` and `link` are red, green and blue. Text a program prints always clears 4.5:1 on what is behind it, unless it asks for dim text. The cursor uses `caret`, filled with the keyboard and an outline without. Lines of boxes and bars are drawn, not from the font, so they join.
- **Run window:** looks like the terminal, with Run again (`ok`) and Stop (`error`) before the tabs. A tab has a green dot while it runs and an error icon after a failure. The last line says how it ended: green for finished, red for failed, plain for stopped. Links are underlined in `link`, always, not only under the pointer.
- **Run list:** a 300px menu under the toolbar chip: Current File, then your run setups and each `package.json` under a small heading. The picked row uses `select`, and every row has a play button at the right. While the picked thing runs, the Run button shows Run again. With several running, Stop lists them.
- **Run setups dialog:** the list with **+** and **−** at the left, the fields at the right. Empty fields say what happens without them. Only Save is filled with `select`.
- **Git window:** at the left, in the place of the project tree. A 30px row of 24px icon buttons, then 24px rows with a 16px tick box under "Changes" and "New files", and the message below. From 560px wide, the message is next to the files; under about 230px the buttons stack and the state is one letter. Only Commit is filled with `select`. What went wrong shows above the files on `raised`, with a button when there is a next step.
- **Diff:** both sides are editors with a 34px strip between them that links the changes. Yellow, green and grey tints follow the Three Dots Rule, with a stronger yellow on the changed words. Lines that are only on one side are a 1px line on the other.
- **Branch list:** a 320px popup under the branch, with a field on top and 28px rows: Fetch, Pull and Push, then the branches, then those only on the remote.
- **Tool-window heads:** 34px. The windows that share a place are tabs; without room for those, the name is a menu. **…** and Hide are at the right.
- **Moving a tool window:** its name follows the pointer on a small plate, and the place it would go to gets a 2px `indicator` outline over a light fill of it.
- **Tool-window stripes:** 30px icon buttons, with a short line between the windows for the top and the lower half of a side, and those for the bottom side at the end; active ones use the `raised` fill, or `hover` where `raised` would not show; badge counts in the error colour. The Run icon has a small green dot while something runs.
- **Theme menu:** "Theme" and "Corners" groups of radio items, with swatches or a corner preview on each row, then **More…**.
- **Welcome screen:** fills the window when nothing is open, and for New project and Clone over an open project (Back or Escape returns). A 230px list on the shell with 30px rows, next to one island. Projects are 50px rows with a 30px initials badge; without any there are 56px tiles in the middle. Forms are at most 760px wide, with 80px labels, and fields and checkboxes get a `line` border.
- **Start screen:** shown in a project without an open file. The fox head as a faint `line_soft` tile with the fox cut out, then rows with an icon, a name and its keys in boxes. The mark goes when there is little room.
- **Settings tab:** a tab in the editor area with three pages, picked with the buttons at its top.
- **Editor page:** checkboxes with a `muted` line under each that says what it does. Switches for how the editor shows code, and for what saving does to a file, go here.
- **Languages page:** one `panel` card per language with what it finds, its state and one button. Only Install is filled with `select`.
- **Picture tab:** a 36px bar with size, type and zoom, over the picture on the editor plane, with grey squares behind see-through parts. It fits the tab at first, but is never made larger than it is.
- **Sound tab:** a card in the middle with a round play button, a time bar and the volume. Nothing plays by itself.
- **Appearance page:** corners, the code font (a list of installed fonts, its size in steps of 0.5, line height in steps of 0.1, and ligatures), theme cards, text colour cards and a live code preview.

## Do's and Don'ts

- **Do** keep the JetBrains-style placement of every tool window as the default; familiarity is the point.
- **Do** keep all built-in themes in step: every new colour needs a value in each of them.
- **Don't** use JetBrains product or feature names in the UI.
- **Don't** use brand green or the change colours as decoration.
- **Don't** use monospace for anything except code, console output and measurements.

Not canonized: the TS/PY file badges are 9px text drawn as icons, below the 11px text floor; they should become drawn icons in the egui build.
