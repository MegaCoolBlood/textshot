# TextShot

Fast screenshot tool for Windows with annotation and text recognition (OCR).

TextShot lives in the system tray. Press a hotkey, drag a rectangle over the frozen screen, optionally annotate it
and then copy the image, save it, open it, or extract the text from it – all within a fraction of a second.

> This is a ground-up rewrite in Rust of the original AutoIt tool. It keeps every feature of the original and
> removes its performance bottlenecks (polling loops, stacked GUI windows, temp-file round trips, process spawning).

## Features

- **Capture**: region, full virtual desktop (multi-monitor, mixed DPI), active window, re-open the last capture
- **Selection**: move, resize by 8 handles, nudge with the arrow keys, live `W x H` label
- **Annotation**: rectangle, filled block, blur, line, arrow, free-hand, text; color with alpha, pen size, font; undo/redo
- **Outputs**: copy image, save (png/jpg/bmp/gif/tif), open in default viewer, copy text (OCR), Google search of the
  recognized text, Google Lens
- **OCR**: Windows built-in OCR by default (no installation, very fast); Tesseract optional with language,
  page-segmentation-mode, engine-mode, pre-config and command-line options
- **Configurable** global and in-capture hotkeys, tray menu, autostart

Feature checklist and original defaults: [docs/features.md](docs/features.md).

## Default hotkeys

| Global hotkey | Action |
|---|---|
| `PrintScreen` | Start region capture |
| `Ctrl+PrintScreen` | Full virtual desktop to clipboard |
| `Shift+PrintScreen` | Active window to clipboard |
| `Ctrl+Shift+PrintScreen` | Re-open the last capture |
| `Ctrl+Alt+PrintScreen` | Open the temp folder |

| In capture | Action |
|---|---|
| `Esc` | Cancel |
| `Tab` | Next tool |
| `Ctrl+Z` | Undo |
| `Ctrl+C` | Copy image |
| `Ctrl+S` | Save image |
| `Ctrl+O` | Open image |
| `Ctrl+X` | Copy recognized text |
| `Ctrl+T` | Recognize text with options |
| `Ctrl+F` | Google search |
| `Ctrl+G` | Google Lens |
| Arrow keys | Nudge selection by 1 px |

All of them can be changed in the options dialog.

## Build

Requirements: Windows 10 1809+ / Windows 11, [Rust](https://rustup.rs) stable (MSVC toolchain) and the Visual Studio
Build Tools with the Windows SDK.

```powershell
cargo build --release
.\target\release\textshot.exe
```

Run the checks used by CI:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Command line

```powershell
textshot.exe                       # start (or reuse) the tray application
textshot.exe --capture             # start a capture in the running instance
textshot.exe --quit                # close the running instance
textshot.exe ocr shot.png          # print the text of an image file
textshot.exe ocr shot.png --engine tesseract --lang deu+eng --psm 6
textshot.exe ocr --list-languages  # languages of the configured OCR engine
```

## Configuration

Right-click the tray icon and choose **Options...** to change the general settings (start with Windows, keep the
graphics ready for faster captures, dimming, JPEG quality, search address), the global and in-capture hotkeys
(click a box and press the new combination; conflicts are rejected) and the text recognition (engine, language,
Tesseract path and default options). Everything is stored in
`%APPDATA%\TextShot\config.toml` (or next to `textshot.exe` if a `portable.flag` file exists). On first start the
settings of an existing AutoIt `settings.ini` next to the executable are imported.

## Project layout

```
crates/textshot-core   platform independent logic (geometry, annotations, hotkeys, config)
crates/textshot-ocr    OCR engines (Windows OCR, Tesseract)
crates/textshot        Windows application
docs/                  design notes and feature checklist
```

## Contributing

Read [AGENTS.md](AGENTS.md): branching model (`main` / `dev` / feature branches), Conventional Commits and coding rules.

## License

[MIT](LICENSE) © MEGACoolBlood
