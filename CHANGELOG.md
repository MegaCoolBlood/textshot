# Changelog

All notable changes are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [1.1.2] - 2026-12-18

### Fixed
- TextShot retries once with fresh graphics devices if the capture or first frame fails with a lost Direct2D
  target (`0x8899000C`) or a device reset. An open overlay tries to redraw the frozen screenshot and annotations
  without capturing the desktop again.

## [1.1.1] - 2026-12-15

### Fixed
- Google Lens now receives the selected image through a browser-native PNG upload instead of waiting for a
  matching window title and simulating Ctrl+V. A token-protected, loopback-only handoff keeps the image in memory
  and closes after delivery or 120 seconds; no temporary image file or external image host is used.
- The Lens action no longer replaces the clipboard or forces a browser window to the foreground. Encoding,
  browser-launch and handoff errors are reported; images above 20 MiB PNG are rejected without quality loss.
  Google consent, CAPTCHA and rate limits remain visible in the browser and are not retried automatically.

## [1.1.0] - 2026-12-11

The first version published as a GitHub release and the first one that keeps itself up to date: install it once by
hand (see the README), later versions arrive automatically. It contains everything from 1.0.0, the first version of
the Rust rewrite, and adds:

### Added
- A round handle on the picked shape or text rotates it directly on the canvas. On triangles, drag any of the
  three vertex handles independently, including on rotated frames, fills, blur and pixelation.
- Drawings can be dragged or nudged beyond the capture border and picked up again in the dimmed margin or via
  the list. Export still includes only what is inside the capture.
- Frames, fills, blur and pixelation can use a rectangle, oval or triangle. The shape button after the text tool
  cycles through them; holding `Ctrl` while drawing a rectangle or oval makes a square or circle.
- Pick a drawing (including text) and use **Settings > Rotation** to turn it about its center. The wheel adjusts
  by 1 degree (`Shift` + wheel: 5 degrees). Rotation is undoable and is preserved when duplicating the drawing.
- Drawn annotations can be changed afterwards. With the select tool (the default) click an annotation to pick it
  up, or press `Ctrl` + drag when not drawing a square or circle. A picked annotation gets a frame and handles:
  - Drag it to move it, or use the arrow keys (`Shift` = 10 px). `Esc` drops the pick first, then cancels.
  - Drag a handle to reshape it: the start or end point of a line or arrow (crosshair cursor; `Shift` =
    horizontal/vertical), the corners and sides of a rectangle, block, blur, pixelate or free-hand drawing,
    and the corners of text to resize its font (resize cursors).
  - `Delete` removes it, `Ctrl+D` adds a copy next to it (the copy is picked).
  - Texts are edited again with a double-click, `Enter` or a click with the text tool; a text that is emptied
    is deleted.
  One drag, one run of arrow key presses or one edit is one undo step
  (`Ctrl+Z` / `Ctrl+Y`).
- The options dialog has the three new in-capture actions (delete, duplicate, edit text) and grew taller to
  show all of them.
- A list of drawings. The new toolbar button (stacked layers) or `L` shows a panel next to the selection with one
  row per drawing, the frontmost on top; each row has the tool icon, its name (a text shows its beginning) and its
  color. It is for drawings that are hard to hit or that lie on top of each other:
  - Click a row to pick that drawing (it gets the frame and handles); the list scrolls to the picked drawing.
    A double-click on the row of a text edits the text.
  - The buttons below the list bring it to the front, one step forward or backward, or to the back, duplicate it
    or delete it. A button is greyed out when it would do nothing.
  - Drag a row to another place in the list to change the stacking order; a line shows where it will land.
  - Hovering a row outlines its drawing; the mouse wheel and the scrollbar scroll a long list.
  - Every change is one undo step (`Ctrl+Z` / `Ctrl+Y`), including the stacking order.
- A new in-capture hotkey for the list (`L`, configurable in the options dialog). The options dialog is a little
  taller again.
- Own hotkeys for the stacking order of the picked drawing: `Home` brings it to the front, `PageUp` one step
  forward, `PageDown` one step backward and `End` sends it to the back. They do nothing without a pick, work with
  or without the list open, are one undo step each and can be changed in the options dialog (which grew taller
  for the four new rows). The tooltips of the list's buttons show them.
- The look of a picked drawing can be changed afterwards with the controls you already know: the pen color
  button (color and transparency), the font button (a picked text: font, size, style and color) and the sliders
  of the settings flyout (transparency, pen size, blur radius, pixelation block size). Only what applies to the
  picked drawing changes (a block has no pen size, a line no font); the pen or font changes with it, so the next
  drawing looks the same. While a drawing is picked, the toolbar shows its values instead of the pen's. A color or
  font dialog result is one undo step, and so is one slider drag or one wheel notch. The tooltips of the three
  controls say that they also change the picked drawing.
- The list of drawings remembers whether it was open: it comes back in the next capture as the last one left it
  (`layers_open` in the `[general]` section of `config.toml`; closed by default and for older files).
- Automatic updates from the GitHub releases. TextShot checks a minute after it starts and then every 12 hours,
  downloads a newer `textshot.exe`, checks its SHA-256 against the release's `update.toml`, waits until no capture,
  dialog or text recognition is running, replaces its program file and restarts. **Options > General > New
  versions** chooses *Install automatically* (default), *Notify only* or *Off*; the tray menu has **Check for
  updates** (`[update]` in `config.toml`). A release whose new program does not start as that version is not
  installed again automatically, so a broken release cannot restart TextShot over and over.
- Pushing a tag `v<version>` publishes a GitHub release (workflow `release.yml`): zip, `textshot.exe`,
  `update.toml` and the CHANGELOG section of the version as release notes (`scripts/release-notes.ps1`).
  `scripts/package.ps1` also writes `dist\textshot.exe` and `dist\update.toml` and honours `CARGO_TARGET_DIR`.

### Changed
- The right mouse button no longer cancels a capture; it did so anywhere in the overlay and threw the drawings
  away by accident. `Esc` or the toolbar's cancel button cancels.

## [1.0.0] - 2026-12-10

First version of the Rust rewrite of the AutoIt tool; it has every feature of the original (see
[docs/features.md](docs/features.md) for the checklist and for what is verified). Tagged as `v1.0.0` but not
published as a release; its program file still reported version 0.1.0.

### Added
- Region, full-desktop, active-window and last-screenshot capture with global hotkeys, tray icon and menu
- Frozen-desktop selection overlay (Direct2D): move/resize/nudge, live size label, toolbar
- Annotation: rectangle, block, blur, pixelate, line, arrow, free-hand, text; color with alpha, pen size, font;
  undo and redo
- Outputs: clipboard (DIB and lazily encoded PNG), save with numbering, open, Google search of the recognized text,
  Google Lens
- OCR with the built-in Windows engine (default) and Tesseract (language, PSM, OEM, pre-config, command line);
  `textshot ocr <image>` on the command line
- Options dialog with hotkey recording, autostart, OCR options; settings in `config.toml`, import of the legacy
  `settings.ini`, portable mode via `portable.flag`
- `scripts/package.ps1` builds the portable zip
- `--config-dir <dir>` runs a separate instance (own tray icon, hotkeys and log) next to a regular one
- End-to-end tests that start the real `textshot.exe` and drive it with window messages
  (`cargo test -p textshot --test end_to_end`)

### Fixed
- A crash (`STATUS_ACCESS_VIOLATION`) when the Windows OCR was used repeatedly, for example by pressing `Ctrl+T`
  several times or by opening the options dialog (language list): every call ran on a new short-lived COM apartment
  and the next call used a factory of the destroyed one. The apartment now stays alive for the whole process.
- Turning "Start with Windows" on failed on user profiles that have no `Run` registry key yet; the key is created
  when needed, and turning it off without the key is a no-op.

### Performance
- The screenshot is captured with DXGI desktop duplication and stays on the GPU: capture 19-34 ms instead of
  120-140 ms with GDI, hotkey to visible overlay 40-51 ms (about 170 ms before); GDI remains as fallback
- `prewarm = false` releases the graphics devices and trims the memory after each capture
