# Changelog

All notable changes are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- Drawn annotations can be moved afterwards. With the select tool (the default) click or drag an annotation to
  pick it up; `Ctrl` + drag does the same with any tool. A picked annotation gets a frame and moves with the
  arrow keys (`Shift` = 10 px); `Esc` drops the pick first, then cancels. Moves stay inside the selection, one
  drag or one run of arrow key presses is one undo step (`Ctrl+Z` / `Ctrl+Y`).

## [0.1.0] - Unreleased

First version of the Rust rewrite of the AutoIt tool; it has every feature of the original (see
[docs/features.md](docs/features.md) for the checklist and for what is verified).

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
