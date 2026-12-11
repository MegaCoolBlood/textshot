# AGENTS.md

Instructions for AI coding agents (and humans) working on **TextShot**.
Keep this file short, accurate and up to date; update it in the same commit that changes a rule.

## Project

TextShot is a Windows screenshot tool with annotation and text recognition (OCR). It is a rewrite of an AutoIt
tool with the goals **extreme performance** (instant overlay, no polling, no temp-file round trips) and
**maintainability** (typed, tested, modular Rust).

- Language: **Rust** (stable, edition 2021, MSVC toolchain), target `x86_64-pc-windows-msvc`.
- UI: native Win32 + Direct2D/DirectWrite (`windows` crate). No web view, no GUI framework runtime.
- OCR: Windows built-in OCR (`Windows.Media.Ocr`) by default, Tesseract CLI optional.
- Everything (code, identifiers, comments, docs, commit messages, issues) is written in **English**.

## Repository layout

| Path | Purpose |
|---|---|
| `crates/textshot-core` | Platform independent logic: geometry, annotations + undo/redo, hotkey spec, config, naming, arg builders. **No Win32 here**, must be fully unit-testable. |
| `crates/textshot-ocr` | `OcrEngine` trait and its backends (Windows OCR, Tesseract). |
| `crates/textshot` | The Windows application (binary `textshot.exe`): tray, hotkeys, capture, overlay, rendering, clipboard, dialogs. |
| `assets/` | Icon and other static resources. |
| `docs/` | Design notes, the feature checklist and measured performance (`performance.md`). |
| `scripts/` | Helper scripts; `package.ps1` builds the portable release zip, `textshot.exe` and `update.toml` into `dist/`; `release-notes.ps1` extracts a version's CHANGELOG section. |
| `CHANGELOG.md` | User-visible changes per version (Keep a Changelog). Update it with every `feat`/`fix`/`perf` merge. |

## Git workflow (mandatory)

- **`main`** only contains finished, verified, releasable code. Never commit directly to `main` except the
  very first bootstrap commit; merge from `dev` after it was tested.
- **`dev`** is the integration and test branch. Features are merged here first (`git merge --no-ff`), then
  `cargo fmt --check`, `cargo clippy`, `cargo test` and a manual smoke test are run. Only a green `dev` is merged into `main`.
- **One branch per feature or fix**, created from `dev`, named `<type>/<short-kebab-description>`, e.g.
  `feat/overlay-selection`, `fix/dpi-offset`, `chore/ci`, `docs/readme`, `perf/capture-path`, `refactor/hotkey-parser`.
- Delete or ignore merged feature branches; never rewrite history of `main` or `dev` (no force push there).
- Keep branches small and focused; rebase or merge `dev` into your branch before merging back.

## Commit messages: Conventional Commits 1.0.0

Format: `<type>(<optional scope>)<!>: <imperative summary, lower case, no trailing period, <= 72 chars>`

Allowed types: `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `build`, `ci`, `chore`, `style`, `revert`.
Typical scopes: `core`, `ocr`, `app`, `overlay`, `capture`, `hotkey`, `tray`, `config`, `render`, `installer`.

- Body (optional) explains *why*, wrapped at ~72 columns. Footer for `BREAKING CHANGE:` and issue refs (`Closes #12`).
- Breaking changes use `!` after the type/scope and a `BREAKING CHANGE:` footer.
- One logical change per commit; the tree must build and tests must pass at every commit.
- Examples: `feat(overlay): add eight-handle selection resizing`, `fix(ocr): upscale small crops before recognition`,
  `perf(capture): reuse the staging bitmap between captures`.

## Build, test, lint

```powershell
cargo build --release           # optimized exe: target\release\textshot.exe
cargo test --workspace          # unit tests (core logic must stay >90 % covered by tests)
cargo fmt --all -- --check      # formatting (rustfmt.toml)
cargo clippy --workspace --all-targets -- -D warnings
```

Run all four before every merge into `dev`. CI (`.github/workflows/ci.yml`) runs the same on `windows-latest`.

## Automatic updates

Installed copies update themselves from the GitHub releases; every release is an update for every user.

- **Manifest:** `<repository>/releases/latest/download/update.toml` (`DEFAULT_MANIFEST_URL` in
  `textshot-core/src/update.rs`, built from `repository` in `Cargo.toml`). GitHub redirects it to the newest release
  that is neither a draft nor a pre-release; no API, no rate limit. The TOML has `version`, `url` (absolute and pinned
  to the tag, e.g. `.../releases/download/v1.2.0/textshot.exe`; a relative url resolves against the manifest) and
  `sha256` of the exe. Only `https` is accepted (`http` only to loopback, for the tests).
- **Check:** a worker thread (`crates/textshot/src/app/update.rs`) fetches the manifest 60 s after the start, then
  every 12 h, after a failure again in 1 h; the tray menu item checks at once. Downloads go through WinINet
  (`win/http.rs`, honours the user's proxy, PAC and NTLM), are capped (manifest 64 KB, exe 64 MB) and are accepted
  only with the announced SHA-256 (`win/hash.rs`, CNG) and an `MZ` header. Never a downgrade (`decide()` in core).
- **Install:** only from the update timer (`WM_TIMER`, id 1) and only while `App::busy()` is false (no overlay,
  dialog, modal loop or OCR job); otherwise it retries every 60 s. It first saves `[update] attempted_version` (no
  install if the config cannot be written), writes `textshot.exe.new`, renames the running exe to `.old` and the new
  file into its place (rolled back on failure), starts it with `--after-update <pid>` (plus `--config-dir` and
  `--verbose` when set) and exits. The new instance waits up to 15 s for the old pid, deletes `.old`/`.new`, clears
  `attempted_version` once it runs that version or a newer one and shows a balloon.
- **Loop guard:** automatic checks do not install a version that is already `attempted_version` (it did not start as
  that version); a manual check still does.
- **Modes** (`[update] mode`): `auto` (default), `notify` (tray item "Install TextShot x.y.z"), `off`. A mode change
  during a running check is honoured when its result arrives. `[update] url` overrides the manifest (tests).
- **Releases** are made by `.github/workflows/release.yml` from a `v<version>` tag; `scripts/package.ps1` writes
  `dist/textshot.exe` and `dist/update.toml`.
- **Compatibility:** copies in the field only know the current contract. Keep the asset names `textshot.exe` and
  `update.toml`, the `releases/latest/download` address, the manifest fields and the `--after-update` flag working;
  change them only with a transition release that understands both. Builds before 1.1.0 have no updater.
- **Tests:** decisions and parsing are unit tested in core; `crates/textshot/tests/end_to_end.rs` runs real updates
  against a loopback `FileServer` (replace and restart, checksum rejection, unwritable config, notify mode).

## Releasing

Installed copies update themselves from `releases/latest/download/update.toml`, so a published release reaches
every user: only release from a green `main`, and **only after the user confirmed it**.

- After finishing a change for the user (a `feat`, `fix` or `perf` merged into `main`), **ask the user actively**
  (with the question tool, not just in passing) whether a new release should be published, and propose the version
  (patch for fixes, minor for features, see semver). Never create or push a release tag without that confirmation.
- The version lives only in the root `Cargo.toml` (`[workspace.package]`); `build.rs` derives the exe's version
  resource and manifest version from it.

1. On a `chore/release-x.y.z` branch: raise `version` in the root `Cargo.toml` (semver, never reuse a version or
   tag; build once so `Cargo.lock` follows) and rename `## [Unreleased]` in `CHANGELOG.md` to
   `## [x.y.z] - YYYY-MM-DD` above a new empty `## [Unreleased]`. Commit `chore(release): x.y.z`, merge into `dev`,
   then into `main`.
2. `git tag vx.y.z` on that `main` commit and `git push origin vx.y.z`. `.github/workflows/release.yml` checks the
   tag against the version, tests, packages and publishes the release with the version's CHANGELOG section as notes;
   a version with `-` becomes a pre-release, which installed copies ignore.
3. Check the run and `releases/latest/download/update.toml` (it must name the new version and its tag).
4. Never delete or replace the assets of a published release; publish a fixed version instead.

## Coding rules

- **Performance first, but measure.** The hot path (hotkey -> frozen overlay visible -> action finished) must not
  poll, sleep, spawn processes, or touch the disk. Use message-driven code (`GetMessageW`, timers only while animating).
  Reuse GPU/GDI resources, allocate outside of per-frame/per-mouse-move code, and prefer `Vec::with_capacity`.
  Document measurable budgets in `docs/performance.md` and add a timing log (`log` at `debug`, visible with
  `textshot.exe --verbose`) before optimizing.
- Put all decision logic in `textshot-core` (pure functions + tests). Keep `unsafe` confined to small, commented
  wrappers in the `textshot` crate (`win/` modules); every `unsafe` block needs a `// SAFETY:` comment.
- No `unwrap()`/`expect()` on fallible runtime paths (I/O, Win32, COM). Use `anyhow` in the app and
  `thiserror` in libraries. A failed screenshot must never crash the tray process.
- Release profile is size and speed tuned (`lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip`).
  Do not add dependencies lightly: justify each new crate in the PR/commit body (size, compile time, maintenance).
- The app must be **per-monitor-v2 DPI aware**, support negative virtual-desktop coordinates and multiple monitors.
- Coordinates: physical pixels everywhere inside the app; convert only at UI boundaries.
- Public items get `///` docs; comments explain *why*, not *what*. Do not leave commented-out code.
- Config lives in `%APPDATA%\TextShot\config.toml` (or next to the exe when `portable.flag` exists). Never write
  user data into the repository. The legacy AutoIt `settings.ini` is only *read* by the importer.

## Testing rules

- Unit tests live next to the code (`#[cfg(test)] mod tests`); integration tests in `crates/*/tests`.
- Every bug fix starts with a failing test (when feasible for non-UI logic).
- UI/GDI code is verified by building, running the exe and, where possible, by rendering to an offscreen bitmap and
  asserting on pixels. Describe manual smoke-test steps in the PR/commit body when automated checks are impossible.
- Some tests briefly open real windows (dialogs, a colored swatch for the capture test) and the capture test needs
  a real desktop; it returns early when desktop duplication is unavailable (for example without a GPU). Do not
  send keystrokes or clicks to other applications in tests or manual checks; post messages to our own windows.
- `dev` is where integration testing happens; do not merge to `main` with failing or skipped checks.
- End-to-end tests live in `crates/textshot/tests/end_to_end.rs` (helpers in `tests/common/mod.rs`). They start the
  real exe with its own `--config-dir` (that makes it a separate instance, so it never touches the user's running
  TextShot) and a test-only set of global hotkeys, and drive it with posted window messages. A test that shows
  windows takes the `desktop()` guard (runs one at a time, skips without an interactive desktop). Tests that replace
  the clipboard are `#[ignore]`d and run with `-- --ignored`. New user-visible behavior gets an e2e test when it can
  be observed through windows, the log, the clipboard or the exit code.

## Things that must never be committed

Compiled binaries, Tesseract installers/traineddata, the original `.au3` sources, user `settings.ini`/`config.toml`,
logs, secrets or tokens. See `.gitignore`.

## Reference

The behaviour of the original tool is documented in `docs/features.md` (feature checklist with the original
hotkeys and defaults). Keep that checklist in sync when a feature is implemented (tick the box).
