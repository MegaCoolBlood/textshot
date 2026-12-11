//! Command-line interface.

use std::path::PathBuf;

use textshot_core::config::OcrEngineKind;
pub const USAGE: &str = "\
TextShot - screenshot, annotation and OCR

USAGE:
    textshot [OPTIONS]
    textshot ocr <IMAGE> [OCR OPTIONS]
    textshot ocr --list-languages [OCR OPTIONS]

OPTIONS:
    --capture            Start a capture in the running instance (starts one if needed)
    --quit               Close the running instance
    --config-dir <DIR>   Use DIR for config.toml and the log file
    -v, --verbose        Log debug messages
    -h, --help           Show this help
    -V, --version        Show the version

OCR OPTIONS (the `ocr` command prints the recognized text of an image file):
    --engine <NAME>      windows or tesseract (default: from config.toml)
    --lang <LANG>        Windows: BCP-47 tag such as de-DE; Tesseract: codes such as deu+eng
    --psm <N>            Tesseract page segmentation mode
    --oem <N>            Tesseract OCR engine mode
    --no-enhance         Do not invert, pad or enlarge the image before recognition
    --list-languages     List the languages of the selected engine
";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct OcrArgs {
    pub file: Option<PathBuf>,
    pub engine: Option<OcrEngineKind>,
    pub language: Option<String>,
    pub psm: Option<String>,
    pub oem: Option<String>,
    pub no_enhance: bool,
    pub list_languages: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cli {
    pub capture: bool,
    pub quit: bool,
    pub verbose: bool,
    pub help: bool,
    pub version: bool,
    pub config_dir: Option<PathBuf>,
    /// Internal: started by an update; waits for this process id to exit.
    pub after_update: Option<u32>,
    pub ocr: Option<OcrArgs>,
}

impl Cli {
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Cli, String> {
        let mut cli = Cli::default();
        let mut args = args.into_iter().peekable();
        if args.peek().map(String::as_str) == Some("ocr") {
            args.next();
            cli.ocr = Some(OcrArgs::default());
        }
        while let Some(arg) = args.next() {
            let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
            match arg.as_str() {
                "--capture" => cli.capture = true,
                "--quit" => cli.quit = true,
                "-v" | "--verbose" => cli.verbose = true,
                "-h" | "--help" => cli.help = true,
                "-V" | "--version" => cli.version = true,
                "--config-dir" => cli.config_dir = Some(value("--config-dir")?.into()),
                "--after-update" => {
                    let pid = value("--after-update")?;
                    let pid = pid
                        .parse()
                        .map_err(|_| format!("invalid process id `{pid}`"))?;
                    cli.after_update = Some(pid);
                }
                "--engine" | "--lang" | "--psm" | "--oem" | "--no-enhance" | "--list-languages"
                    if cli.ocr.is_none() =>
                {
                    return Err(format!("`{arg}` is only valid for the `ocr` command"));
                }
                "--engine" => {
                    let name = value("--engine")?;
                    let engine = match name.to_ascii_lowercase().as_str() {
                        "windows" => OcrEngineKind::Windows,
                        "tesseract" => OcrEngineKind::Tesseract,
                        _ => return Err(format!("unknown engine `{name}`")),
                    };
                    ocr_args(&mut cli).engine = Some(engine);
                }
                "--lang" => ocr_args(&mut cli).language = Some(value("--lang")?),
                "--psm" => ocr_args(&mut cli).psm = Some(value("--psm")?),
                "--oem" => ocr_args(&mut cli).oem = Some(value("--oem")?),
                "--no-enhance" => ocr_args(&mut cli).no_enhance = true,
                "--list-languages" => ocr_args(&mut cli).list_languages = true,
                other => {
                    if let Some(dir) = other.strip_prefix("--config-dir=") {
                        cli.config_dir = Some(dir.into());
                    } else if !other.starts_with('-') && cli.ocr.is_some() {
                        ocr_args(&mut cli).file = Some(other.into());
                    } else {
                        return Err(format!("unknown argument `{other}`"));
                    }
                }
            }
        }
        if let Some(ocr) = &cli.ocr {
            if ocr.file.is_none() && !ocr.list_languages && !cli.help {
                return Err("`ocr` needs an image file or --list-languages".into());
            }
        }
        Ok(cli)
    }
}

fn ocr_args(cli: &mut Cli) -> &mut OcrArgs {
    cli.ocr.get_or_insert_with(OcrArgs::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, String> {
        Cli::parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_flags_and_values() {
        let cli = parse(&["--capture", "-v", "--config-dir", r"C:\tmp\cfg"]).unwrap();
        assert!(cli.capture && cli.verbose && !cli.quit);
        assert_eq!(cli.config_dir, Some(PathBuf::from(r"C:\tmp\cfg")));
        assert_eq!(
            parse(&["--config-dir=x"]).unwrap().config_dir,
            Some(PathBuf::from("x"))
        );
    }

    #[test]
    fn rejects_unknown_and_incomplete_arguments() {
        assert!(parse(&["--nope"]).is_err());
        assert!(parse(&["--config-dir"]).is_err());
    }

    #[test]
    fn an_updated_instance_knows_its_predecessor() {
        let cli = parse(&["--after-update", "4242", "--config-dir", "x"]).unwrap();
        assert_eq!(cli.after_update, Some(4242));
        assert!(parse(&["--after-update", "me"]).is_err());
        assert!(parse(&["--after-update"]).is_err());
    }

    #[test]
    fn no_arguments_means_defaults() {
        assert_eq!(parse(&[]).unwrap(), Cli::default());
    }

    #[test]
    fn parses_the_ocr_command() {
        let cli = parse(&[
            "ocr",
            "shot.png",
            "--engine",
            "Tesseract",
            "--lang",
            "deu+eng",
            "--psm",
            "6",
            "--no-enhance",
        ])
        .unwrap();
        let ocr = cli.ocr.unwrap();
        assert_eq!(ocr.file, Some(PathBuf::from("shot.png")));
        assert_eq!(ocr.engine, Some(OcrEngineKind::Tesseract));
        assert_eq!(ocr.language.as_deref(), Some("deu+eng"));
        assert_eq!(ocr.psm.as_deref(), Some("6"));
        assert!(ocr.no_enhance && !ocr.list_languages);
    }

    #[test]
    fn ocr_needs_input_and_its_options_need_the_command() {
        assert!(parse(&["ocr"]).is_err());
        assert!(parse(&["ocr", "--list-languages"]).is_ok());
        assert!(parse(&["--lang", "de-DE"]).is_err());
        assert!(parse(&["ocr", "a.png", "--engine", "nope"]).is_err());
    }
}
