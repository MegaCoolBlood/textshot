//! Tesseract through its command-line interface (`tesseract stdin stdout ...`).

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use textshot_core::tesseract::{
    parse_list_langs, parse_numbered_help, NumberedOption, TesseractOptions,
};

use crate::error::OcrError;
use crate::image::OcrImage;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The executable to start: the configured path when it exists, otherwise `tesseract` from PATH.
fn executable(configured: &str) -> String {
    let configured = configured.trim();
    if configured.is_empty() || !Path::new(configured).is_file() {
        "tesseract".into()
    } else {
        configured.into()
    }
}

fn command(exe: &str) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn spawn_error(exe: &str, e: &std::io::Error) -> OcrError {
    if e.kind() == std::io::ErrorKind::NotFound {
        OcrError::TesseractMissing(exe.to_string())
    } else {
        OcrError::Io(format!("cannot start {exe}: {e}"))
    }
}

pub fn recognize(
    configured_path: &str,
    options: &TesseractOptions,
    image: &OcrImage,
) -> Result<String, OcrError> {
    let exe = executable(configured_path);
    let mut child = command(&exe)
        .args(["stdin", "stdout"])
        .args(options.to_args())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| spawn_error(&exe, &e))?;

    let bmp = image.to_bmp24();
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| OcrError::Io("no stdin".into()))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| OcrError::Io("no stdout".into()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| OcrError::Io("no stderr".into()))?;

    // Writing and reading concurrently avoids a deadlock on full pipes.
    let (text, errors) = std::thread::scope(|scope| {
        scope.spawn(move || {
            // A broken pipe means Tesseract already failed; its stderr explains why.
            let _ = stdin.write_all(&bmp);
        });
        let err_reader = scope.spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf);
            buf
        });
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        (out, err_reader.join().unwrap_or_default())
    });

    let status = child.wait().map_err(|e| OcrError::Io(e.to_string()))?;
    if !status.success() {
        let message = String::from_utf8_lossy(&errors).trim().to_string();
        return Err(OcrError::TesseractFailed {
            code: status.code().unwrap_or(-1),
            message,
        });
    }
    Ok(String::from_utf8_lossy(&text).into_owned())
}

fn run_capture(configured_path: &str, args: &[&str]) -> Result<String, OcrError> {
    let exe = executable(configured_path);
    let output = command(&exe)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| spawn_error(&exe, &e))?;
    // Older versions print the lists on stderr.
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(text)
}

/// Names of the pre-configuration files (`digits`, `hocr`, ...) that ship with the installation
/// of the configured executable.
pub fn list_config_files(configured_path: &str) -> Vec<String> {
    let Some(dir) = Path::new(configured_path.trim())
        .parent()
        .map(|p| p.join("tessdata").join("configs"))
    else {
        return Vec::new();
    };
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort_unstable_by_key(|n| n.to_lowercase());
    names
}

/// Installed language packs, from `tesseract --list-langs`.
pub fn list_languages(configured_path: &str) -> Result<Vec<String>, OcrError> {
    Ok(parse_list_langs(&run_capture(
        configured_path,
        &["--list-langs"],
    )?))
}

/// Page segmentation modes, from `tesseract --help-psm`.
pub fn list_page_segmentation_modes(
    configured_path: &str,
) -> Result<Vec<NumberedOption>, OcrError> {
    Ok(parse_numbered_help(&run_capture(
        configured_path,
        &["--help-psm"],
    )?))
}

/// OCR engine modes, from `tesseract --help-oem`.
pub fn list_engine_modes(configured_path: &str) -> Result<Vec<NumberedOption>, OcrError> {
    Ok(parse_numbered_help(&run_capture(
        configured_path,
        &["--help-oem"],
    )?))
}
