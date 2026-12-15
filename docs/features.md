# Feature checklist

Derived from the original AutoIt implementation (`TextShot.au3`, version 1.0). Tick a box when the feature is
implemented **and** verified in the Rust rewrite. "Improvement" items go beyond the original.

## Application shell
- [x] Single instance (mutex `ScreenShotToText`)
- [x] Tray icon; left click starts a capture, right click opens the menu (verified with the real shell: `Shell_NotifyIconGetRect` finds the icon while the app runs and fails after quit; the click callbacks were posted to the window)
- [x] Tray menu: Options, Make Screenshot, Last Screenshot, Open screenshot folder, Save Clipboard, Exit (items, shortcuts and enabled states read back from the popup menu; the commands themselves are verified individually)
- [x] Per-monitor-v2 DPI awareness, multi-monitor, negative virtual-desktop coordinates
- [x] Settings persistence (original: `settings.ini`), import of the legacy `settings.ini`
- [x] Autostart toggle (original installer wrote `HKCU\...\Run`): option in the dialog; the Run-key entry is covered by a registry round-trip test, the sign-in itself was not tried
- [x] Improvement: automatic updates from the GitHub releases (install automatically, notify only or off; tray menu entry "Check for updates"); the download is checked with SHA-256, installed only while TextShot is idle and a release that does not start as its version is not installed again (download, replacement, restart, checksum rejection and notify mode verified end to end against a local HTTP server; against GitHub through the corporate proxy a 1.0.1 build found release 1.1.0 by itself 60 s after its start, installed it and restarted as 1.1.0)

## Global hotkeys (defaults of the original)
- [x] Make screenshot - `PrintScreen`
- [x] Full screenshot to clipboard - `Ctrl+PrintScreen`
- [x] Active window screenshot to clipboard - `Shift+PrintScreen`
- [x] Last screenshot - `Ctrl+Shift+PrintScreen`
- [x] Open screenshot folder - `Ctrl+Alt+PrintScreen` (the hotkey message and the menu command open an Explorer window of the save folder)

## Selection overlay
- [x] Frozen screenshot of the whole virtual desktop is shown
- [x] Improvement: the screenshot is taken with DXGI desktop duplication and stays on the GPU (19-34 ms instead of 120-140 ms with GDI); GDI is the automatic fallback
- [x] Area outside the selection is dimmed, selection has a red border
- [x] Live size label `W x H` next to the cursor
- [x] Drag to select; `Esc` cancels (also before the first click)
- [x] Move the selection by dragging inside, resize by 8 handles with matching cursors
- [x] Nudge the selection with the arrow keys (1 px)
- [x] Improvement: `Shift` + arrow keys nudge by 10 px; the right mouse button is ignored in the overlay (it cancelled the capture and lost the drawings by accident; `Esc` cancels)
- [x] Toolbar placed next to the selection and kept inside the monitor under the cursor

## Annotation tools
- [x] Rectangle outline
- [x] Filled rectangle (block)
- [x] Blur rectangle (radius configurable 1-100)
- [x] Line (Shift = horizontal/vertical)
- [x] Arrow (Shift = horizontal/vertical)
- [x] Free-hand drawing
- [x] Text (font, size, weight, attributes, color; live caret)
- [x] `Tab` cycles tools; clicking the active tool returns to select
- [x] Color picker with alpha (transparency slider), pen size slider (1-100)
- [x] Font picker
- [x] Undo (`Ctrl+Z`)
- [x] Improvement: redo (`Ctrl+Y`)
- [x] Improvement: pixelate (mosaic) tool for safe redaction
- [x] Improvement: rectangle, oval or triangle contours for frames, fills, blur and pixelation; `Ctrl` constrains rectangles to squares and ovals to circles.
- [x] Improvement: rotate picked shapes and text around their center by dragging the round grip or using the settings flyout; masked effects keep sampling the screenshot in place.
- [x] Improvement: independently drag any of a triangle's three vertices, including after rotating it; one drag is one undo step.
- [x] Improvement: move drawn annotations afterwards: click/drag with the select tool (`Ctrl` + drag except when drawing squares or circles) or pick one and use the arrow keys (`Shift` = 10 px); drawings may leave the capture entirely and can be retrieved from the dimmed margin or the list. Moves are undoable; export is cropped to the selection.
- [x] Improvement: reshape a picked annotation by dragging its square handles: the start/end point of a line or arrow (crosshair cursor, so it differs from moving the selection or the whole drawing; `Shift` = horizontal/vertical), the corners and sides of a rectangle, block, blur, pixelate and free-hand drawing, and the corners of text to resize its font proportionally; one undo step per drag (verified end to end; text resize by posted mouse messages)
- [x] Improvement: delete (`Delete`) and duplicate (`Ctrl+D`) a picked annotation; both undoable and configurable in the options dialog
- [x] Improvement: edit a text afterwards (double-click, `Enter` or a click with the text tool); an emptied text is deleted
- [x] Improvement: a list of drawings (toolbar button or `L`) with one row per drawing, frontmost first: click a row to pick it, double-click the row of a text to edit it, buttons to bring it to the front / forward / backward / to the back, duplicate and delete it, drag a row to reorder, wheel and scrollbar for long lists, hover outlines the drawing; every change is one undo step (verified end to end with posted messages, and pixel exact on the clipboard for the stacking order)
- [x] Improvement: own hotkeys for the stacking order of the picked drawing: `Home` (to front), `PageUp` (forward), `PageDown` (backward), `End` (to back); configurable in the options dialog (verified end to end with posted key messages)
- [x] Improvement: change the color, transparency, pen size, blur radius, pixelation block size or font of a picked annotation with the pen color button, the font button and the flyout sliders (only what applies to the shape; the pen follows, the toolbar shows the picked values); one undo step per dialog result, slider drag or wheel notch (verified end to end with posted mouse messages, pixel exact on the clipboard for the transparency)
- [x] Improvement: the list of drawings remembers whether it was open and comes back that way in the next capture (`general.layers_open` in `config.toml`; verified end to end across three captures)

## Output actions
- [x] Copy image to clipboard (`Ctrl+C`) (verified end to end: a selection on a test window of a known color arrives on the clipboard pixel by pixel, and so does the full-screen hotkey; see the ignored e2e tests)
- [x] Save image (`Ctrl+S`): dialog, `ScreenShot_NN` numbering, remembers folder and extension, jpg/bmp/gif/png/tif,
      reveals the file in Explorer (reuses an already open window of that folder)
- [ ] Original quirk: saving also OCRs the image into the clipboard -> option `save.copy_ocr_text` (default off; implemented, not yet verified)
- [x] Open image in the default viewer (`Ctrl+O`)
- [x] Copy recognized text (`Ctrl+X`)
- [ ] Recognize text with options (`Ctrl+T`), with remembered preset (the dialog is verified; the end-to-end key flow with a real Tesseract run is still to be tried)
- [x] Search the recognized text (`Ctrl+F`); URL template is configurable
- [x] Google Lens (`Ctrl+G`): a one-use loopback page submits the selected PNG with the default browser's native multipart form; the clipboard is unchanged, with no input injection or temporary image files. Unit/in-process tests cover the handoff, size limit, rejected requests, deadlines, independent sessions and failed browser launch. A synthetic loopback-form prototype was intercepted in an isolated browser and its PNG verified byte-for-byte. The user confirmed that the final implementation uploads directly and leaves the clipboard unchanged; the browser/version was not recorded. The installed-browser matrix remains unverified because Chrome automation is blocked by administrator policy. An earlier synthetic Google upload encountered HTTP 429; no CAPTCHA or policy is bypassed.
- [x] Tray: Save Clipboard (save the clipboard image with the save dialog)
- [x] Cancel (`Esc`)

## OCR
- [x] Windows built-in OCR backend (default)
- [x] Tesseract backend: path, language (multi-select `eng+deu`), PSM, OEM, pre-config file, free command line
- [x] Default options dialog and per-run options dialog (in-process tests of the real dialogs: round trip, edits, cancel, engine-dependent controls)
- [x] Improvement: OCR runs off the UI thread; small crops are upscaled; no startup cost for option discovery

## Options UI
- [x] Hotkey options (global + in capture) with key capture boxes, conflict and availability checks (recording control and dialog logic covered by in-process tests; real key presses were not tried on the shared machine)
- [x] Tesseract default options (nested dialog reachable from the options)
- [x] Options pages General, Global hotkeys, Capture hotkeys, Text recognition render correctly (checked on screen); "Restore page defaults" per page
- [x] Settings flyout: transparency, blur value, pen size (and pixelate block size)

## Original defaults worth keeping
| Setting | Default |
|---|---|
| Pen color | `0xFFFF0000` (opaque red) |
| Pen width | 2 |
| Blur radius | 10 |
| Font | Arial 12 |
| Font color | `0xFF0000` |
| Last extension | `.jpg` |
| Save folder | `%USERPROFILE%\Pictures` |
| Arrow head | length 6, width 5 (scaled with pen size in the rewrite) |
