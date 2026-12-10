# TextShot

Fast screenshot tool for Windows with annotation and text recognition (OCR).

TextShot lives in the system tray. Press a hotkey, drag a rectangle over the frozen screen, optionally annotate it
and then copy the image, save it, open it, or extract the text from it – all within a fraction of a second.

> This is a ground-up rewrite in Rust of the original AutoIt tool. It keeps every feature of the original and
> removes its performance bottlenecks (polling loops, stacked GUI windows, temp-file round trips, process spawning).

## Features

- **Capture**: region, full virtual desktop (multi-monitor, mixed DPI), active window, re-open the last capture;
  the desktop is grabbed on the GPU (DXGI desktop duplication) so the overlay appears in about 45 ms even on a
  three-monitor setup (GDI is the automatic fallback)
- **Selection**: move, resize by 8 handles, nudge with the arrow keys, live `W x H` label
- **Annotation**: frame, fill, blur and pixelate in three shapes; line, arrow, free-hand and text; undo/redo;
  drawn elements can be edited afterwards: move (drag or arrow keys), reshape by handles (e.g. an arrow's start or
  end point or a text's font size), delete, duplicate, change a text and restyle it (color, transparency, pen size,
  font); a list of all
  drawings (`L`) picks, deletes, duplicates and reorders them (to front / back, step by step or by drag and drop)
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
| `Esc` | Cancel (first drops a picked annotation) |
| `Tab` | Next tool |
| `Ctrl+Z` | Undo |
| `Ctrl+C` | Copy image |
| `Ctrl+S` | Save image |
| `Ctrl+O` | Open image |
| `Ctrl+X` | Copy recognized text |
| `Ctrl+T` | Recognize text with options |
| `Ctrl+F` | Google search |
| `Ctrl+G` | Google Lens |
| Arrow keys | Nudge the picked annotation, or the selection if none is picked (`Shift` = 10 px) |
| `Delete` | Delete the picked annotation |
| `Ctrl+D` | Duplicate the picked annotation |
| `Enter` | Edit the picked text (double-click does the same) |
| `L` | Show or hide the list of drawings |
| `Home` / `PageUp` | Bring the picked annotation to the front / one step forward |
| `PageDown` / `End` | Send the picked annotation one step backward / to the back |

For a frame, fill, blur or pixelation, click the shape button just after the text tool to cycle through
**Rectangle** (default), **Oval** and **Triangle**. Hold `Ctrl` while drawing a rectangle or oval to make a square
or circle. The shape button affects new drawings, not existing ones.

Pick an annotation with the select tool (or `Ctrl` + click when `Ctrl` is not used for a square or circle); drag the square
handles that appear to reshape it. On a triangle, each handle moves just that vertex; the other two stay put.
Drag a drawing or use the arrow keys to move it partly or entirely outside the capture. Only the part inside the
capture is exported. Drag it back from the dimmed margin, or pick it in the list and nudge it back with the arrow keys.
The list of drawings (toolbar button or `L`) picks a drawing by its row, changes
its stacking order (buttons, hotkeys or drag a row) and duplicates or deletes it; a double-click on the row of a text
edits it. The list stays open (or closed) for the next capture, as you left it.

To rotate a shape or text, pick it and drag the **round handle** on the short stem above it.
Alternatively, open the settings flyout and adjust **Rotation**. The wheel over that slider changes the
angle by 1 degree per notch (`Shift` + wheel: 5 degrees). Rotation affects only the picked drawing; rotating blur
or pixelation turns the mask, not the screenshot beneath it. The color, font and pen controls still change both
the picked drawing (where applicable) and the pen. One slider drag is one undo step.

The global and in-capture hotkeys can be changed in the options dialog.

## Install

Download `textshot-<version>-windows-x64.zip` (see the CI artifacts or build it yourself, see below), extract it
anywhere and start `textshot.exe`. The zip contains an empty `portable.flag`, so the settings and the log are stored
next to the executable; delete that file to store them in `%APPDATA%\TextShot` instead. No installer, no runtime and
no OCR installation are needed (Windows' built-in OCR is used; Tesseract is optional).

## Performance

Measured with the release build on a three-monitor laptop (5760 x 1311 px): hotkey to visible overlay 40-51 ms (the
GDI based first version needed about 170 ms), Windows OCR of a text crop about 40 ms, 0 % CPU while idle, 1 MB
executable. Details, budgets and how to measure: [docs/performance.md](docs/performance.md).

`prewarm` in the options keeps the graphics devices ready (default, fastest first frame, about 50 MB idle). Switch
it off to release the devices and trim the memory after every capture (about 2-19 MB idle, 50-100 ms slower captures).

## Build

Requirements: Windows 10 1809+ / Windows 11, [Rust](https://rustup.rs) stable (MSVC toolchain) and the Visual Studio
Build Tools with the Windows SDK.

```powershell
cargo build --release
.\target\release\textshot.exe
```

Pack the portable zip (`dist\textshot-<version>-windows-x64.zip` with a SHA-256 file):

```powershell
.\scripts\package.ps1
```

Run the checks used by CI:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`cargo test --workspace` includes the end-to-end tests (`crates/textshot/tests/end_to_end.rs`). They start the real
`textshot.exe` with a temporary `--config-dir`, so they run next to your own TextShot and only post messages to the
windows of the test instance (no keys or clicks go to other programs). While they run, the capture overlay and a
tray icon flash briefly; without an interactive desktop they skip themselves. Two tests read the screenshot back from
the clipboard, which replaces its content; they only run on request:

```powershell
cargo test -p textshot --test end_to_end -- --ignored
```

## Command line

```powershell
textshot.exe                       # start (or reuse) the tray application
textshot.exe --capture             # start a capture in the running instance
textshot.exe --quit                # close the running instance
textshot.exe --config-dir D        # separate instance with config.toml and the log in directory D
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
docs/                  design notes, feature checklist, performance numbers
scripts/               packaging script
```

## Known limitations

- Content that Windows protects against capture (some video players, DRM) is black, like with every screenshot tool.
- HDR displays have not been tested; the desktop is captured as 8-bit SDR.
- Another program that already owns a global hotkey (for example the original AutoIt TextShot with `PrintScreen`)
  blocks it; TextShot logs the conflict and the hotkey can be changed in the options.

## Contributing

Read [AGENTS.md](AGENTS.md): branching model (`main` / `dev` / feature branches), Conventional Commits and coding rules.

## License

[MIT](LICENSE) © MEGACoolBlood
