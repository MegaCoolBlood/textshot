//! What happens with a finished capture: copy, save, open, text recognition, web search.

use super::ocr_options::{self, Mode, Settings};
use super::{App, JobGuard, WM_JOB_DONE};
use crate::image::Image;
use crate::overlay::Outcome;
use crate::win::tray;
use crate::win::{browser, clipboard, dialogs, shell, wic};
use anyhow::{anyhow, Context, Result};
use std::ffi::c_void;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use textshot_core::config::CaptureAction;
use textshot_core::naming::{next_screenshot_name, ImageFormat};
use textshot_core::search::search_url;
use textshot_ocr::OcrImage;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SetForegroundWindow};

/// Temporary image files older than this are removed at startup.
const TEMP_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const TEMP_PREFIX: &str = "screenshot-";

/// What recognized text is used for.
#[derive(Clone, Copy, Debug)]
pub(super) enum TextPurpose {
    Clipboard,
    Search,
}

/// The result of background work, delivered to the main window as `WM_JOB_DONE`.
pub(super) enum JobResult {
    Text {
        purpose: TextPurpose,
        result: Result<String, String>,
    },
    Notice {
        text: String,
        warning: bool,
    },
    LensReady {
        handoff: Result<browser::Handoff, String>,
        job: JobGuard,
    },
    Update(super::update::Checked),
}

/// Posts `job` to the main window; the window procedure takes ownership of it.
pub(super) fn post(hwnd: isize, job: JobResult) {
    let raw = Box::into_raw(Box::new(job));
    // SAFETY: posting to a window of this process; the pointer is reclaimed by the handler,
    // or here when the message cannot be delivered.
    unsafe {
        let target = HWND(hwnd as *mut c_void);
        if PostMessageW(Some(target), WM_JOB_DONE, WPARAM(0), LPARAM(raw as isize)).is_err() {
            drop(Box::from_raw(raw));
        }
    }
}

/// Removes temporary images left behind by earlier runs.
pub(super) fn purge_temp_files(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let stale = entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX)
            && entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > TEMP_MAX_AGE);
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

impl App {
    pub(super) fn on_overlay_done(&self, outcome: Outcome) {
        let Outcome::Finished { action, image } = outcome else {
            return;
        };
        let result = match action {
            CaptureAction::ScreenshotToClipboard => {
                clipboard::set_image(self.hwnd.get(), Arc::new(image))
            }
            CaptureAction::SaveScreenshot => self.save_image(image),
            CaptureAction::OpenScreenshot => self.open_image(&image),
            CaptureAction::TextToClipboard => self.recognize(image, TextPurpose::Clipboard, None),
            CaptureAction::TextWithOptions => self.recognize_with_options(image),
            CaptureAction::SearchText => self.recognize(image, TextPurpose::Search, None),
            CaptureAction::SearchImage => self.search_image(image),
            other => Err(anyhow!("\"{}\" cannot finish a capture", other.label())),
        };
        if let Err(e) = result {
            log::error!("{action:?} failed: {e:#}");
            tray::balloon(self.hwnd.get(), "TextShot", &format!("{e:#}"), true);
        }
    }

    /// Saves the image on the clipboard (tray menu).
    pub(super) fn save_clipboard(&self) -> Result<()> {
        let image = clipboard::get_image(self.hwnd.get())
            .ok_or_else(|| anyhow!("There is no image on the clipboard"))?;
        self.save_image(image)
    }

    /// Asks for a file name, writes the image and shows it in Explorer.
    fn save_image(&self, image: Image) -> Result<()> {
        let hwnd = self.hwnd.get();
        let folder = self.save_folder();
        let format = self.cfg.borrow().general.last_format();
        let name = next_screenshot_name(format.extension(), |n| folder.join(n).exists());

        // SAFETY: bringing our own hidden window to the front so the dialog is not buried.
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        let Some(choice) = self.modal(|| dialogs::save_image(hwnd, &folder, &name, format))? else {
            return Ok(());
        };
        let quality = self.cfg.borrow().save.jpeg_quality;
        let bytes = wic::encode(&image, choice.format, quality)?;
        std::fs::write(&choice.path, bytes)
            .with_context(|| format!("cannot write {}", choice.path.display()))?;
        log::info!("saved {}", choice.path.display());

        self.remember_save_location(&choice.path, choice.format);
        let (reveal, copy_text) = {
            let cfg = self.cfg.borrow();
            (cfg.save.reveal_in_explorer, cfg.save.copy_ocr_text)
        };
        if reveal {
            if let Err(e) = shell::reveal(&choice.path) {
                log::warn!("{e:#}");
            }
        }
        if copy_text {
            self.recognize(image, TextPurpose::Clipboard, None)?;
        }
        Ok(())
    }

    fn remember_save_location(&self, file: &Path, format: ImageFormat) {
        let Some(folder) = file.parent() else { return };
        let mut cfg = self.cfg.borrow_mut();
        let folder = folder.to_string_lossy().into_owned();
        if cfg.general.last_save_folder != folder || cfg.general.last_format() != format {
            cfg.general.last_save_folder = folder;
            cfg.general.last_extension = format.extension().into();
            self.paths.save_config(&cfg);
        }
    }

    /// Opens the image in the default viewer through a temporary file.
    fn open_image(&self, image: &Image) -> Result<()> {
        std::fs::create_dir_all(&self.paths.temp_dir).context("cannot create the temp folder")?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let path = self
            .paths
            .temp_dir
            .join(format!("{TEMP_PREFIX}{stamp}.png"));
        std::fs::write(&path, wic::encode(image, ImageFormat::Png, 100)?)
            .with_context(|| format!("cannot write {}", path.display()))?;
        shell::open_path(&path)
    }

    /// Asks for the engine and Tesseract options of this run, remembers them for the next
    /// one and starts the recognition. Cancelling the dialog drops the capture.
    fn recognize_with_options(&self, image: Image) -> Result<()> {
        let hwnd = self.hwnd.get();
        let (path, initial) = {
            let ocr = &self.cfg.borrow().ocr;
            (
                ocr.tesseract_path.clone(),
                Settings {
                    engine: ocr.preset_engine.unwrap_or(ocr.engine),
                    windows_language: ocr
                        .preset_windows_language
                        .clone()
                        .unwrap_or_else(|| ocr.windows_language.clone()),
                    tesseract: ocr.tesseract_preset.clone(),
                },
            )
        };
        // SAFETY: bringing our own hidden window to the front so the dialog is not buried.
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        self.dialog_open.set(true);
        let chosen = ocr_options::show(hwnd, Mode::PerRun, &path, initial);
        self.dialog_open.set(false);
        let Some(chosen) = chosen else {
            return Ok(());
        };
        {
            let mut cfg = self.cfg.borrow_mut();
            cfg.ocr.tesseract_preset = chosen.tesseract.clone();
            cfg.ocr.preset_engine = Some(chosen.engine);
            cfg.ocr.preset_windows_language = Some(chosen.windows_language.clone());
            self.paths.save_config(&cfg);
        }
        self.recognize(image, TextPurpose::Clipboard, Some(chosen))
    }

    /// Recognizes the text on a worker thread; the result returns as `WM_JOB_DONE`. `run`
    /// replaces the configured engine and Tesseract options for this one recognition.
    fn recognize(&self, image: Image, purpose: TextPurpose, run: Option<Settings>) -> Result<()> {
        let image = OcrImage::new(image.width, image.height, image.bgra)
            .ok_or_else(|| anyhow!("The selection is empty"))?;
        let mut config = self.cfg.borrow().ocr.clone();
        let mut tesseract_options = None;
        if let Some(run) = run {
            config.engine = run.engine;
            config.windows_language = run.windows_language;
            tesseract_options = Some(run.tesseract);
        }
        let hwnd = self.hwnd.get().0 as isize;
        let job = self.jobs.start();
        std::thread::Builder::new()
            .name("ocr".into())
            .spawn(move || {
                let _job = job;
                let result = textshot_ocr::recognize(&config, tesseract_options.as_ref(), &image)
                    .map_err(|e| e.to_string());
                post(hwnd, JobResult::Text { purpose, result });
            })
            .context("cannot start the text recognition")?;
        Ok(())
    }

    pub(super) fn on_job_done(&self, job: JobResult) {
        let hwnd = self.hwnd.get();
        match job {
            JobResult::Update(checked) => self.on_update_checked(checked),
            JobResult::LensReady { handoff, job } => {
                let result = handoff
                    .map_err(anyhow::Error::msg)
                    .and_then(|handoff| launch_lens(handoff, job, hwnd.0 as isize, shell::open));
                if let Err(e) = result {
                    log::error!("Google Lens failed: {e:#}");
                    tray::balloon(hwnd, "TextShot", &format!("Google Lens: {e:#}"), true);
                }
            }
            JobResult::Notice { text, warning } => tray::balloon(hwnd, "TextShot", &text, warning),
            JobResult::Text { result: Err(e), .. } => {
                log::error!("text recognition failed: {e}");
                let text = format!("Text recognition failed: {e}");
                tray::balloon(hwnd, "TextShot", &text, true);
            }
            JobResult::Text {
                result: Ok(text), ..
            } if text.is_empty() => {
                tray::balloon(hwnd, "TextShot", "No text found in the selection", true);
            }
            JobResult::Text {
                purpose,
                result: Ok(text),
            } => {
                let outcome = match purpose {
                    TextPurpose::Clipboard => clipboard::set_text(hwnd, &text).map(|()| {
                        let preview: String = text.chars().take(120).collect();
                        tray::balloon(hwnd, "Text copied to the clipboard", &preview, false);
                    }),
                    TextPurpose::Search => {
                        let url = search_url(&self.cfg.borrow().search.url_template, &text);
                        shell::open(&url)
                    }
                };
                if let Err(e) = outcome {
                    log::error!("{purpose:?} failed: {e:#}");
                    tray::balloon(hwnd, "TextShot", &format!("{e:#}"), true);
                }
            }
        }
    }

    /// Prepares the image off the UI thread; the browser owns the eventual Google upload.
    fn search_image(&self, image: Image) -> Result<()> {
        let hwnd = self.hwnd.get().0 as isize;
        let job = self.jobs.start();
        std::thread::Builder::new()
            .name("lens".into())
            .spawn(move || {
                let handoff = prepare_lens(&image).map_err(|e| format!("{e:#}"));
                post(hwnd, JobResult::LensReady { handoff, job });
            })
            .context("cannot start the Lens helper")?;
        Ok(())
    }
}

fn prepare_lens(image: &Image) -> Result<browser::Handoff> {
    let began = Instant::now();
    let png = wic::encode(image, ImageFormat::Png, 100)?;
    log::debug!(
        "Lens PNG encoded ({} bytes) in {:?}",
        png.len(),
        began.elapsed()
    );
    let handoff = browser::Handoff::new(&png)?;
    log::debug!("Lens handoff prepared in {:?}", began.elapsed());
    Ok(handoff)
}

fn launch_lens(
    handoff: browser::Handoff,
    job: JobGuard,
    hwnd: isize,
    open_browser: impl FnOnce(&str) -> Result<()>,
) -> Result<()> {
    // Shell errors include their target. Do not leak the image capability into the log.
    open_browser(&handoff.url())
        .map_err(|_| anyhow!("Cannot open the default browser for Lens"))?;
    std::thread::Builder::new()
        .name("lens-handoff".into())
        .spawn(move || {
            let _job = job;
            let began = Instant::now();
            match handoff.serve() {
                Ok(()) => log::debug!("Lens image handed to the browser in {:?}", began.elapsed()),
                Err(e) => {
                    log::warn!("Google Lens handoff failed: {e:#}");
                    post(
                        hwnd,
                        JobResult::Notice {
                            text: format!("Google Lens: {e:#}. Please try the Lens action again."),
                            warning: true,
                        },
                    );
                }
            }
        })
        .context("cannot start the local Lens handoff")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Jobs;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use windows::Win32::Security::Cryptography::{CryptStringToBinaryA, CRYPT_STRING_BASE64};
    use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

    fn image() -> Image {
        Image::new(2, 1, vec![0, 0, 255, 255, 0, 255, 0, 255])
    }

    #[test]
    fn lens_transfers_the_rendered_image_without_touching_the_clipboard() {
        // SAFETY: reading a sequence number neither opens nor changes the shared clipboard.
        let before = unsafe { GetClipboardSequenceNumber() };
        let jobs = Jobs::default();
        let handoff = prepare_lens(&image()).unwrap();
        let url = handoff.url();
        let tail = url.strip_prefix("http://").unwrap();
        let (host, path) = tail.split_once('/').unwrap();
        launch_lens(handoff, jobs.start(), 0, |opened| {
            assert_eq!(opened, url);
            Ok(())
        })
        .unwrap();
        assert!(jobs.active());
        let mut stream = TcpStream::connect(host).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(stream, "GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200"));
        let encoded = response
            .split("atob('")
            .nth(1)
            .unwrap()
            .split('\'')
            .next()
            .unwrap();
        let mut png = vec![0; encoded.len()];
        let mut length = png.len() as u32;
        // SAFETY: the decoder receives the full writable buffer and its size.
        unsafe {
            CryptStringToBinaryA(
                encoded.as_bytes(),
                CRYPT_STRING_BASE64,
                Some(png.as_mut_ptr()),
                &mut length,
                None,
                None,
            )
        }
        .unwrap();
        png.truncate(length as usize);
        assert_eq!(png, wic::encode(&image(), ImageFormat::Png, 100).unwrap());
        let until = Instant::now() + Duration::from_secs(2);
        while jobs.active() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!jobs.active(), "update guard outlived the handoff");
        // SAFETY: the same read-only query as above.
        assert_eq!(unsafe { GetClipboardSequenceNumber() }, before);
    }

    #[test]
    fn lens_launch_failure_releases_the_image_and_update_guard() {
        let handoff = prepare_lens(&image()).unwrap();
        let url = handoff.url();
        let host = url
            .strip_prefix("http://")
            .unwrap()
            .split('/')
            .next()
            .unwrap();
        let jobs = Jobs::default();
        let error =
            launch_lens(handoff, jobs.start(), 0, |_| Err(anyhow!("failed {url}"))).unwrap_err();
        assert!(!error.to_string().contains(&url));
        assert!(!jobs.active());
        assert!(TcpStream::connect(host).is_err());
    }
}
