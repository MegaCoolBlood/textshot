//! Automatic updates from the GitHub releases (decisions in `textshot_core::update`).
//!
//! A worker thread fetches the release manifest and, when a newer version should be installed,
//! the executable, and checks its SHA-256. The main thread installs it at a quiet moment:
//! the running program file is renamed to `textshot.exe.old` (Windows allows renaming a running
//! executable), the new one takes its place, the new version is started and this instance
//! exits. The new instance waits for the old process, deletes the `.old` file and reports the
//! update.

use super::outputs::{post, JobResult};
use super::App;
use crate::win::tray;
use crate::win::{hash, http, util};
use anyhow::{bail, Context, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
use textshot_core::config::UpdateMode;
use textshot_core::update::{
    attempt_succeeded, decide, to_hex, Decision, Manifest, Version, CHECK_INTERVAL,
    FIRST_CHECK_DELAY, MAX_EXE_BYTES, MAX_MANIFEST_BYTES, RETRY_AFTER_FAILURE, RETRY_WHILE_BUSY,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, KillTimer, SetTimer};

/// Timer of the main window that drives update checks and installation. Posting `WM_TIMER`
/// with this id starts a check right away (used by the end-to-end tests).
pub(super) const ID_UPDATE_TIMER: usize = 1;

/// The new process waits this long for the old one to exit before it continues anyway.
const OLD_PROCESS_TIMEOUT: Duration = Duration::from_secs(15);

/// A downloaded and verified executable waiting for a quiet moment to be installed.
pub(super) struct Staged {
    version: Version,
    bytes: Vec<u8>,
}

/// Update state of the running instance.
#[derive(Default)]
pub(super) struct UpdateState {
    checking: bool,
    /// The running check was started from the tray menu and reports its result.
    manual: bool,
    /// A newer release found in notify mode.
    available: Option<Version>,
    pending: Option<Staged>,
    /// The failed installation of this version was reported already.
    warned: Option<Version>,
}

/// Outcome of a check on the worker thread.
pub(super) enum Checked {
    UpToDate,
    NoRelease,
    AlreadyAttempted(Version),
    Available(Version),
    Downloaded(Staged),
    Failed(String),
}

/// What the worker thread needs to know.
struct Request {
    url: String,
    current: Version,
    attempted: Option<Version>,
    manual: bool,
    download: bool,
}

fn check(request: &Request) -> Checked {
    check_release(request).unwrap_or_else(|e| Checked::Failed(format!("{e:#}")))
}

/// What a finished check means under `mode`, which the options may have changed while it ran:
/// an automatic check reports nothing once updates are off, and its download is only offered
/// after a switch to "Notify only". A check from the tray menu was asked for and counts as is.
fn under_mode(checked: Checked, mode: UpdateMode, manual: bool) -> Option<Checked> {
    if manual {
        return Some(checked);
    }
    match (mode, checked) {
        (UpdateMode::Off, _) => None,
        (UpdateMode::Notify, Checked::Downloaded(staged)) => {
            Some(Checked::Available(staged.version))
        }
        (_, checked) => Some(checked),
    }
}

fn check_release(request: &Request) -> Result<Checked> {
    let body = match http::get(&request.url, MAX_MANIFEST_BYTES)? {
        http::Fetched::NotFound => return Ok(Checked::NoRelease),
        http::Fetched::Body(body) => body,
    };
    let text = String::from_utf8(body).context("the update manifest is not UTF-8 text")?;
    let manifest = Manifest::parse(text.trim_start_matches('\u{feff}'), &request.url)?;
    match decide(
        &request.current,
        &manifest.version,
        request.attempted.as_ref(),
        request.manual,
    ) {
        Decision::UpToDate => return Ok(Checked::UpToDate),
        Decision::AlreadyAttempted => return Ok(Checked::AlreadyAttempted(manifest.version)),
        Decision::Install => {}
    }
    if !request.download {
        return Ok(Checked::Available(manifest.version));
    }
    let bytes = match http::get(&manifest.url, MAX_EXE_BYTES)? {
        http::Fetched::NotFound => bail!("{} was not found", manifest.url),
        http::Fetched::Body(bytes) => bytes,
    };
    verify(&bytes, &manifest.sha256)?;
    Ok(Checked::Downloaded(Staged {
        version: manifest.version,
        bytes,
    }))
}

/// The download must be the file the manifest describes, and a Windows program.
fn verify(bytes: &[u8], expected: &[u8; 32]) -> Result<()> {
    let actual = hash::sha256(bytes)?;
    if &actual != expected {
        bail!(
            "the download does not match its checksum (expected {}, got {})",
            to_hex(expected),
            to_hex(&actual)
        );
    }
    if !bytes.starts_with(b"MZ") {
        bail!("the download is not a Windows program");
    }
    Ok(())
}

/// `<exe>.<suffix>` next to the program file.
fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.as_os_str().to_owned();
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}

/// Puts `bytes` in place of the (running) program file `exe`, keeping the old file as
/// `<exe>.old`. Nothing is changed when it fails.
fn replace_executable(exe: &Path, bytes: &[u8]) -> Result<()> {
    let new = sibling(exe, "new");
    let old = sibling(exe, "old");
    let _ = std::fs::remove_file(&old);
    std::fs::write(&new, bytes).with_context(|| format!("cannot write {}", new.display()))?;
    if let Err(e) = std::fs::rename(exe, &old) {
        let _ = std::fs::remove_file(&new);
        return Err(e).with_context(|| format!("cannot move {} aside", exe.display()));
    }
    if let Err(e) = std::fs::rename(&new, exe) {
        let _ = std::fs::rename(&old, exe);
        let _ = std::fs::remove_file(&new);
        return Err(e).with_context(|| format!("cannot replace {}", exe.display()));
    }
    Ok(())
}

/// Restores the program file that `replace_executable` moved aside.
fn restore_executable(exe: &Path) -> Result<()> {
    std::fs::rename(sibling(exe, "old"), exe)
        .with_context(|| format!("cannot restore {}", exe.display()))
}

/// Removes what an earlier update left next to the program file.
fn remove_leftovers(exe: &Path) {
    for suffix in ["old", "new"] {
        let path = sibling(exe, suffix);
        if path.exists() {
            match std::fs::remove_file(&path) {
                Ok(()) => log::debug!("removed {}", path.display()),
                Err(e) => log::debug!("cannot remove {} yet: {e}", path.display()),
            }
        }
    }
}

/// Arguments of the updated program: it waits for `pid` and keeps the separate configuration
/// and the log level of this instance.
fn restart_args(pid: u32, config_dir: Option<&Path>, verbose: bool) -> Vec<OsString> {
    let mut args = vec![OsString::from("--after-update"), pid.to_string().into()];
    if let Some(dir) = config_dir {
        args.push("--config-dir".into());
        args.push(dir.as_os_str().to_owned());
    }
    if verbose {
        args.push("--verbose".into());
    }
    args
}

/// Called first by a process that an update started: waits until the old one has exited, so
/// its single-instance lock and program file are released.
pub(super) fn wait_for_previous(pid: u32) {
    if !util::wait_for_process(pid, OLD_PROCESS_TIMEOUT) {
        log::warn!("the previous TextShot (pid {pid}) is still running");
    }
}

impl App {
    fn update_mode(&self) -> UpdateMode {
        self.cfg.borrow().update.mode
    }

    /// Whether a restart now would interrupt the user.
    fn busy(&self) -> bool {
        self.dialog_open.get()
            || self.modal.get() > 0
            || self.jobs.active()
            || crate::overlay::is_open()
    }

    /// Runs the update timer once after `delay`.
    fn set_update_timer(&self, delay: Duration) {
        let ms = u32::try_from(delay.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: a timer of our own window; setting it again replaces the earlier one.
        unsafe {
            SetTimer(Some(self.hwnd.get()), ID_UPDATE_TIMER, ms, None);
        }
    }

    fn kill_update_timer(&self) {
        // SAFETY: killing a timer that does not run just fails.
        unsafe {
            let _ = KillTimer(Some(self.hwnd.get()), ID_UPDATE_TIMER);
        }
    }

    /// Plans the next automatic check, unless automatic checks are off.
    fn schedule_update_check(&self, delay: Duration) {
        if self.update.borrow().pending.is_some() {
            return;
        }
        if self.update_mode() == UpdateMode::Off {
            self.kill_update_timer();
        } else {
            self.set_update_timer(delay);
        }
    }

    /// Startup: cleans up after an earlier update, reports a finished one and plans the
    /// first check.
    pub(super) fn start_updates(&self, after_update: bool) {
        if let Ok(exe) = std::env::current_exe() {
            remove_leftovers(&exe);
        }
        let current = Version::current();
        let attempted = self.cfg.borrow().update.attempted();
        if let Some(attempted) = attempted {
            if attempt_succeeded(&current, &attempted) {
                let mut cfg = self.cfg.borrow_mut();
                cfg.update.attempted_version.clear();
                self.paths.save_config(&cfg);
                drop(cfg);
                if after_update {
                    log::info!("updated to TextShot {current}");
                    tray::balloon(
                        self.hwnd.get(),
                        "TextShot",
                        &format!("TextShot was updated to version {current}."),
                        false,
                    );
                }
            } else if after_update {
                log::warn!(
                    "the update to TextShot {attempted} started version {current}; \
                     it is not installed again automatically"
                );
            }
        }
        self.schedule_update_check(FIRST_CHECK_DELAY);
    }

    /// The update mode was changed in the options.
    pub(super) fn update_mode_changed(&self) {
        {
            let mut state = self.update.borrow_mut();
            state.available = None;
            state.pending = None;
        }
        self.schedule_update_check(FIRST_CHECK_DELAY);
    }

    /// `WM_TIMER`: installs a downloaded update when nothing is going on, else checks.
    pub(super) fn on_update_timer(&self) {
        self.kill_update_timer();
        if self.update.borrow().pending.is_some() {
            if self.busy() {
                log::debug!("update postponed while TextShot is in use");
                self.set_update_timer(RETRY_WHILE_BUSY);
                return;
            }
            let staged = self.update.borrow_mut().pending.take();
            if let Some(staged) = staged {
                self.install(staged);
            }
        } else if self.update_mode() != UpdateMode::Off {
            self.start_update_check(false);
        }
    }

    /// Label of the update entry in the tray menu, and whether it can be chosen.
    pub(super) fn update_menu_label(&self) -> (String, bool) {
        let state = self.update.borrow();
        if state.checking {
            ("Checking for updates...".into(), false)
        } else if let Some(staged) = &state.pending {
            (format!("Install TextShot {} now", staged.version), true)
        } else if let Some(version) = &state.available {
            (format!("Install TextShot {version}"), true)
        } else {
            ("Check for updates".into(), true)
        }
    }

    /// The update entry of the tray menu was chosen.
    pub(super) fn on_update_menu(&self) {
        let (pending, available) = {
            let state = self.update.borrow();
            (state.pending.is_some(), state.available.is_some())
        };
        if pending {
            self.kill_update_timer();
            self.on_update_timer();
        } else {
            let install = available || self.update_mode() != UpdateMode::Notify;
            self.start_check(true, install);
        }
    }

    fn start_update_check(&self, manual: bool) {
        let download = self.update_mode() == UpdateMode::Auto;
        self.start_check(manual, download);
    }

    fn start_check(&self, manual: bool, download: bool) {
        if self.update.borrow().checking {
            return;
        }
        let request = {
            let cfg = self.cfg.borrow();
            Request {
                url: cfg.update.manifest_url().to_string(),
                current: Version::current(),
                attempted: cfg.update.attempted(),
                manual,
                download,
            }
        };
        log::info!("checking for updates at {}", request.url);
        let hwnd = self.hwnd.get().0 as isize;
        let started = std::thread::Builder::new()
            .name("update".into())
            .spawn(move || post(hwnd, JobResult::Update(check(&request))));
        match started {
            Ok(_) => {
                let mut state = self.update.borrow_mut();
                state.checking = true;
                state.manual = manual;
            }
            Err(e) => {
                log::warn!("cannot start the update check: {e}");
                self.schedule_update_check(RETRY_AFTER_FAILURE);
            }
        }
    }

    /// The result of a check arrived from the worker thread.
    pub(super) fn on_update_checked(&self, checked: Checked) {
        let manual = {
            let mut state = self.update.borrow_mut();
            state.checking = false;
            std::mem::take(&mut state.manual)
        };
        let Some(checked) = under_mode(checked, self.update_mode(), manual) else {
            log::info!("update check ignored: updates were turned off");
            return;
        };
        let current = Version::current();
        let hwnd = self.hwnd.get();
        let tell = |text: &str, warning: bool| {
            if manual {
                tray::balloon(hwnd, "TextShot", text, warning);
            }
        };
        match checked {
            Checked::UpToDate => {
                log::info!("TextShot {current} is up to date");
                tell(&format!("TextShot {current} is up to date."), false);
                self.schedule_update_check(CHECK_INTERVAL);
            }
            Checked::NoRelease => {
                log::info!("no TextShot release has been published yet");
                tell("No TextShot release has been published yet.", false);
                self.schedule_update_check(CHECK_INTERVAL);
            }
            Checked::AlreadyAttempted(version) => {
                log::warn!(
                    "TextShot {version} was installed before but did not start as that \
                     version; skipping it"
                );
                self.schedule_update_check(CHECK_INTERVAL);
            }
            Checked::Available(version) => {
                log::info!("TextShot {version} is available");
                let known = self.update.borrow().available.as_ref() == Some(&version);
                if manual || !known {
                    tray::balloon(
                        hwnd,
                        "TextShot",
                        &format!(
                            "TextShot {version} is available. Choose \"Install TextShot \
                             {version}\" in the tray menu to update."
                        ),
                        false,
                    );
                }
                self.update.borrow_mut().available = Some(version);
                self.schedule_update_check(CHECK_INTERVAL);
            }
            Checked::Downloaded(staged) => {
                log::info!(
                    "downloaded TextShot {} ({} bytes)",
                    staged.version,
                    staged.bytes.len()
                );
                {
                    let mut state = self.update.borrow_mut();
                    state.available = None;
                    state.pending = Some(staged);
                }
                // A timer message comes after all posted messages, so pending results such
                // as recognized text are handled before the restart.
                self.set_update_timer(Duration::ZERO);
            }
            Checked::Failed(error) => {
                log::warn!("update check failed: {error}");
                tell(&format!("Update failed: {error}"), true);
                self.schedule_update_check(RETRY_AFTER_FAILURE);
            }
        }
    }

    /// Replaces the program file, starts the new version and closes this instance.
    fn install(&self, staged: Staged) {
        let version = staged.version.clone();
        match self.replace_and_restart(&staged) {
            Ok(()) => {
                log::info!("installed TextShot {version}; restarting");
                // SAFETY: closing our own window ends the message loop; the clipboard is
                // rendered on the way out.
                unsafe {
                    let _ = DestroyWindow(self.hwnd.get());
                }
            }
            Err(e) => {
                log::error!("cannot install TextShot {version}: {e:#}");
                let first = self.update.borrow().warned.as_ref() != Some(&version);
                if first {
                    self.update.borrow_mut().warned = Some(version.clone());
                    tray::balloon(
                        self.hwnd.get(),
                        "TextShot",
                        &format!("TextShot {version} could not be installed: {e:#}"),
                        true,
                    );
                }
                self.schedule_update_check(CHECK_INTERVAL);
            }
        }
    }

    fn replace_and_restart(&self, staged: &Staged) -> Result<()> {
        let exe = std::env::current_exe().context("cannot find the program file")?;
        // The new process learns from the saved settings that it was started by this attempt;
        // without that guard a release that does not start as its version would be installed
        // again and again.
        let previous_attempt = self
            .set_attempted_version(staged.version.to_string())
            .context("cannot remember the version being installed")?;
        if let Err(e) = replace_executable(&exe, &staged.bytes) {
            self.set_attempted_version_or_log(previous_attempt);
            return Err(e);
        }
        let config_dir = self
            .paths
            .instance
            .as_ref()
            .map(|_| self.paths.config_dir.as_path());
        let verbose = log::max_level() >= log::LevelFilter::Debug;
        let args = restart_args(std::process::id(), config_dir, verbose);
        if let Err(e) = std::process::Command::new(&exe).args(&args).spawn() {
            if let Err(restore) = restore_executable(&exe) {
                log::error!("{restore:#}");
            }
            self.set_attempted_version_or_log(previous_attempt);
            return Err(e).context("cannot start the new version");
        }
        Ok(())
    }

    /// Saves `version` as the one being installed and returns the previous value; nothing
    /// changes when the settings cannot be written.
    fn set_attempted_version(&self, version: String) -> Result<String> {
        let mut cfg = self.cfg.borrow_mut();
        let previous = std::mem::replace(&mut cfg.update.attempted_version, version);
        if let Err(e) = self.paths.try_save_config(&cfg) {
            cfg.update.attempted_version = previous;
            return Err(e);
        }
        Ok(previous)
    }

    fn set_attempted_version_or_log(&self, version: String) {
        if let Err(e) = self.set_attempted_version(version) {
            log::error!("{e:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_exe(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("textshot-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("textshot.exe");
        std::fs::write(&exe, b"MZ old").unwrap();
        exe
    }

    #[test]
    fn replacing_keeps_the_old_file_until_it_is_cleaned_up() {
        let exe = temp_exe("replace");
        std::fs::write(sibling(&exe, "old"), b"stale").unwrap();
        replace_executable(&exe, b"MZ new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ new");
        assert_eq!(std::fs::read(sibling(&exe, "old")).unwrap(), b"MZ old");
        assert!(!sibling(&exe, "new").exists());

        restore_executable(&exe).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ old");

        replace_executable(&exe, b"MZ new").unwrap();
        remove_leftovers(&exe);
        assert!(!sibling(&exe, "old").exists());
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ new");
        let _ = std::fs::remove_dir_all(exe.parent().unwrap());
    }

    #[test]
    fn a_failed_replacement_changes_nothing() {
        let exe = temp_exe("missing");
        std::fs::remove_file(&exe).unwrap();
        assert!(replace_executable(&exe, b"MZ new").is_err());
        assert!(!exe.exists());
        assert!(!sibling(&exe, "new").exists());
        let _ = std::fs::remove_dir_all(exe.parent().unwrap());
    }

    #[test]
    fn only_the_announced_program_is_accepted() {
        let program = b"MZ program".to_vec();
        let digest = hash::sha256(&program).unwrap();
        assert!(verify(&program, &digest).is_ok());

        let err = verify(b"MZ tampered", &digest).unwrap_err();
        assert!(
            err.to_string().contains("does not match its checksum"),
            "{err}"
        );

        let page = b"<html>".to_vec();
        let err = verify(&page, &hash::sha256(&page).unwrap()).unwrap_err();
        assert!(err.to_string().contains("not a Windows program"), "{err}");
    }

    #[test]
    fn a_result_follows_the_mode_chosen_while_the_check_ran() {
        let downloaded = || {
            Checked::Downloaded(Staged {
                version: "9.0.0".parse().unwrap(),
                bytes: b"MZ".to_vec(),
            })
        };
        let auto = under_mode(downloaded(), UpdateMode::Auto, false);
        assert!(matches!(auto, Some(Checked::Downloaded(_))));
        let notify = under_mode(downloaded(), UpdateMode::Notify, false);
        assert!(matches!(notify, Some(Checked::Available(v)) if v.to_string() == "9.0.0"));
        assert!(under_mode(downloaded(), UpdateMode::Off, false).is_none());
        assert!(under_mode(Checked::UpToDate, UpdateMode::Off, false).is_none());

        let asked_for = under_mode(downloaded(), UpdateMode::Off, true);
        assert!(matches!(asked_for, Some(Checked::Downloaded(_))));
    }

    #[test]
    fn the_new_version_inherits_the_instance_settings() {
        assert_eq!(restart_args(42, None, false), ["--after-update", "42"]);
        assert_eq!(
            restart_args(7, Some(Path::new(r"C:\cfg")), true),
            [
                "--after-update",
                "7",
                "--config-dir",
                r"C:\cfg",
                "--verbose"
            ]
        );
    }
}
