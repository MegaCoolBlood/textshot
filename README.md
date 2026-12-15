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
- **Automatic updates** from the GitHub releases (verified with SHA-256), or only a notification, or off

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

### Google Lens

`Ctrl+G` sends the selected, annotated image to Google through your default browser's normal file-upload form.
TextShot briefly serves an in-memory page on `127.0.0.1`, protected by a random one-use address. The browser submits
the PNG directly to Google Lens; there is no simulated paste, window-title detection or fixed page-loading delay.
**The clipboard is left unchanged.** TextShot writes no temporary image or HTML file and uses no image-hosting service.

The local handoff closes after delivery or after 120 seconds. PNGs larger than 20 MiB are rejected with a message,
not silently resized. JavaScript must be enabled in the browser. Google may still ask for consent, sign-in or a
CAPTCHA, or reject a request due to rate limits; TextShot neither bypasses these prompts nor uploads again automatically.
This uses Google's web upload interface, not a guaranteed public API. A local handoff succeeding does not mean
Google has returned search results. If the browser cannot submit the image, save it in TextShot and upload it manually.

## Install

Download `textshot-<version>-windows-x64.zip` from the
[latest release](https://github.com/MegaCoolBlood/textshot/releases/latest) (or build it yourself, see below), extract
it into a folder you can write to, for example `%LOCALAPPDATA%\Programs\TextShot`, and start `textshot.exe`. The zip
contains an empty `portable.flag`, so the settings and the log are stored next to the executable; delete that file to
store them in `%APPDATA%\TextShot` instead. No installer, no runtime and no OCR installation are needed (Windows'
built-in OCR is used; Tesseract is optional).

## Updates

TextShot checks the latest GitHub release a minute after it starts and then every 12 hours. When there is a newer
version it downloads `textshot.exe`, checks its SHA-256 against the release's `update.toml`, waits until no capture,
dialog or text recognition is running, replaces its own program file and restarts (settings, hotkeys and the tray
icon stay as they are). A balloon reports the new version. **Check for updates** in the tray menu checks right away.

**Options > General > New versions** chooses between *Install automatically* (default), *Notify only* (the tray
menu then offers **Install TextShot x.y.z**) and *Off*. The folder of `textshot.exe` must be writable, so do not put
it under `C:\Program Files` without administrator rights. A failed download or installation is tried again later
(after an hour, or with the next check). Nothing is installed while `config.toml` cannot be written, and a release
whose new program does not start as that version is not installed again automatically.
Pre-releases are not offered, because they are never the latest release. Versions before 1.1.0 have no updater;
install 1.1.0 or newer once by hand as described under [Install](#install).

## Performance

Measured with the release build on a three-monitor laptop (5760 x 1311 px): hotkey to visible overlay 40-51 ms (the
GDI based first version needed about 170 ms), Windows OCR of a text crop about 40 ms, 0 % CPU while idle, 1.25 MiB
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

Pack the portable zip (`dist\textshot-<version>-windows-x64.zip` with a SHA-256 file, plus `textshot.exe` and the
update manifest `update.toml` for a release):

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

### Publishing a release

1. Raise `version` in the root `Cargo.toml` (e.g. `1.2.0`; it must be new, never reuse a version or tag) and
   rename `## [Unreleased]` in `CHANGELOG.md` to `## [1.2.0] - <date>` (a new empty `## [Unreleased]` goes above it).
   The version resource of `textshot.exe` follows `Cargo.toml` on its own.
2. Merge into `dev`, let CI pass, merge into `main`.
3. Tag the `main` commit and push the tag:

   ```powershell
   git tag v1.2.0
   git push origin v1.2.0
   ```

The [release workflow](.github/workflows/release.yml) checks that the tag matches the version, runs the tests,
builds the zip, `textshot.exe` and `update.toml` and publishes the GitHub release with the CHANGELOG section as its
text. Installed copies pick it up with their next check. A version with a hyphen (`1.2.0-beta.1`) becomes a
pre-release, which installed copies ignore.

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
graphics ready for faster captures, dimming, JPEG quality, search address, updates), the global and in-capture hotkeys
(click a box and press the new combination; conflicts are rejected) and the text recognition (engine, language,
Tesseract path and default options). Everything is stored in
`%APPDATA%\TextShot\config.toml` (or next to `textshot.exe` if a `portable.flag` file exists). On first start the
settings of an existing AutoIt `settings.ini` next to the executable are imported.

The `[update]` section holds `mode` (`"auto"`, `"notify"` or `"off"`) and `url`, the address of an `update.toml`
manifest (empty means the GitHub releases); `attempted_version` is managed by TextShot.

## Project layout

```
crates/textshot-core   platform independent logic (geometry, annotations, hotkeys, config)
crates/textshot-ocr    OCR engines (Windows OCR, Tesseract)
crates/textshot        Windows application
docs/                  design notes, feature checklist, performance numbers
scripts/               packaging and release-notes scripts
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
