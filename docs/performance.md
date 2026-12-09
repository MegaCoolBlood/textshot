# Performance budgets

Measured on a typical dual 4K setup unless stated otherwise. Update the "measured" column when numbers change.

| Metric | Budget | Measured |
|---|---|---|
| Hotkey press -> frozen overlay visible | < 60 ms | _tbd_ |
| Mouse move -> repainted selection | < 1 frame (16 ms), GPU composited | _tbd_ |
| Copy image to clipboard after confirm | < 50 ms | _tbd_ |
| Windows OCR of a 1000x300 px crop | < 150 ms | _tbd_ |
| Idle CPU in the tray | 0 % (no timers, no polling) | _tbd_ |
| Idle working set | < 20 MB | _tbd_ |
| Release exe size | < 3 MB | _tbd_ |

## How to measure

Set `RUST_LOG=textshot=debug` (or `log_level = "debug"` in the config) – the app logs `capture`, `overlay_visible`,
`ocr_done`, ... durations with `Instant`. Do not optimize without a number from these logs.
