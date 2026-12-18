# Performance

Every number below was measured with the release build (`cargo build --release`) on the development machine:
a Windows 11 laptop (Intel UHD + NVIDIA RTX A2000 Laptop GPU) with three monitors (internal display and two
DisplayLink USB monitors) forming a 5760 x 1311 px virtual desktop at 59-60 Hz, `prewarm = true` unless stated.
The numbers are not guaranteed on other hardware, and a heavily loaded machine is slower (during one run the
capture needed 1.8 s because duplication hit its deadline and GDI took 840 ms); measure again with the instructions
at the end.

| Metric | Budget | Measured |
|---|---|---|
| Hotkey press -> frozen overlay visible | < 60 ms | **40-51 ms** warm (capture 19-23 ms + overlay 20-27 ms); the first capture after start takes about 85 ms because the first `ShowWindow` costs ~50 ms inside Windows |
| Mouse move -> repainted selection | < 1 frame (16 ms), GPU composited | **one repaint per refresh**: 200 posted mouse moves produced 197 frames in 3.3 s (median 15.75 ms per frame including the wait for the vertical blank), so every move is painted within one refresh at 60 Hz |
| Copy image to clipboard after confirm | < 50 ms | pixel conversion to the clipboard DIB: **1.0 ms** (1000 x 600), 3.6 ms (1920 x 1080), 13 ms (all three monitors); the PNG format is encoded lazily, only when a program asks for it |
| Windows OCR of a 1000 x 300 px crop | < 150 ms | **about 40 ms** (4 lines of text); Tesseract needs 370-440 ms for the same crop, including the start of `tesseract.exe` |
| Idle CPU in the tray | 0 % (no polling; the only timer is the update check a minute after the start and then every 12 hours) | **0 ms** of CPU time in 15 s |
| Idle working set | < 20 MB | **19 MB** with `prewarm = false` (1.7 MB after a capture, because the working set is trimmed when the graphics are released); **51 MB** with the default `prewarm = true` (the graphics drivers stay loaded), growing to about 120 MB after captures because of the frozen frame and driver buffers |
| Release exe size | < 3 MB | **1.25 MiB** (1,308,672 bytes with the direct Lens handoff; WinINet, Winsock and CNG are Windows DLLs) |

The Lens action encodes its PNG and prepares its local upload page on a worker thread. It no longer samples
foreground-window titles or waits an arbitrary interval before pasting. Its one-shot loopback listener uses
blocking socket-readiness waits with an absolute 120-second deadline, and disappears after delivery; no server
or polling loop remains in the tray. `--verbose` logs PNG encoding, handoff preparation and local delivery times
without image contents or capability URLs. These are not Google search completion times. The user confirmed
direct upload and an unchanged clipboard in the final browser smoke check. No realistic-image timing benchmark
has been recorded.

## What makes the capture fast

The slowest part of the original (and of a naive rewrite) is copying the desktop. GDI `BitBlt` of the 5760 x 1311
desktop took 103-122 ms plus 8-17 ms to copy the pixels, so a hotkey press needed about 170 ms until the overlay was
visible. TextShot therefore asks the GPU for the picture:

1. DXGI desktop duplication copies every monitor into one Direct3D texture (`win/duplication.rs`), which the overlay
   wraps as a Direct2D bitmap without a CPU round trip (`win/capture.rs`, `gfx.rs`). Capturing takes 19-34 ms,
   mostly waiting for the next refresh of the monitor that holds the mouse cursor.
2. The overlay window, swap chain and brushes are created while the picture is already available; the first frame
   is presented without waiting for the vertical blank.
3. Pixels are only read back to the CPU for the selected rectangle (clipboard, save, OCR).

GDI `BitBlt` stays as an automatic fallback (logged as `desktop duplication is not available (...), using GDI`) for
rotated monitors, monitors on a second graphics adapter, software renderers, access denied (for example on the secure
desktop) and when no new frame arrives within 60 ms. Content that Windows protects against capture (some video
players) is black in either path.

`prewarm` trades memory for latency: with the default `true` the Direct3D/Direct2D devices are created at startup
(about 100 ms once) and kept; with `false` they are created per capture (about 50-85 ms more per capture, about
200 ms for the first one after start) and released after the overlay closes, and the working set is trimmed
(1.7 MB right after a capture, 19 MB at the start). The last screenshot is then kept as CPU memory.

If the graphics device or Direct2D target is lost while opening the overlay, TextShot discards the cached devices
and retries once. It keeps the last screenshot in CPU memory if the old device can still read it back. An already
visible overlay retries a lost target using the original GPU bitmap and annotations, never a new desktop capture.
If the device itself is gone, the overlay closes and the next capture creates fresh devices.

## Measurements before the GPU capture (GDI only, debug build)

| Step | Time |
|---|---|
| `BitBlt` of the virtual desktop | 103-122 ms |
| Copy into the overlay bitmap | 8-17 ms |
| Overlay window + first frame | 27-55 ms |
| Hotkey -> overlay visible | about 160-180 ms |
| Working set after six captures | 234 MB |

## How to measure

Start the application with `--verbose` (for example `textshot.exe --config-dir C:\tmp\ts --verbose`). The log file
`textshot.log` in the config directory then contains the durations of the stages:

- `froze the screen by desktop duplication in ...` / `captured WxH in ...` - the capture
- `overlay ready in ...` and `overlay stages: window ..., resources ..., first frame ..., show ...` - the overlay
- `graphics devices created in ...` - the (pre)warm cost
- `OCR with Windows finished in ...` (also printed by `textshot.exe ocr image.png --verbose`)
- `image of WxH copied to the clipboard in ...` - the clipboard copy

Do not optimize without a number from these logs.
