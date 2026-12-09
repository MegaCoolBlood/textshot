//! Command-line interface.

use std::path::PathBuf;

pub const USAGE: &str = "\
TextShot - screenshot, annotation and OCR

USAGE:
    textshot [OPTIONS]

OPTIONS:
    --capture            Start a capture in the running instance (starts one if needed)
    --quit               Close the running instance
    --config-dir <DIR>   Use DIR for config.toml and the log file
    -v, --verbose        Log debug messages
    -h, --help           Show this help
    -V, --version        Show the version
";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cli {
    pub capture: bool,
    pub quit: bool,
    pub verbose: bool,
    pub help: bool,
    pub version: bool,
    pub config_dir: Option<PathBuf>,
}

impl Cli {
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Cli, String> {
        let mut cli = Cli::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--capture" => cli.capture = true,
                "--quit" => cli.quit = true,
                "-v" | "--verbose" => cli.verbose = true,
                "-h" | "--help" => cli.help = true,
                "-V" | "--version" => cli.version = true,
                "--config-dir" => {
                    let dir = args.next().ok_or("--config-dir needs a directory")?;
                    cli.config_dir = Some(dir.into());
                }
                other => match other.strip_prefix("--config-dir=") {
                    Some(dir) => cli.config_dir = Some(dir.into()),
                    None => return Err(format!("unknown argument `{other}`")),
                },
            }
        }
        Ok(cli)
    }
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
    fn no_arguments_means_defaults() {
        assert_eq!(parse(&[]).unwrap(), Cli::default());
    }
}
