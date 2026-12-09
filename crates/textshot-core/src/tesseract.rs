//! Tesseract command-line options and parsers for its `--list-langs` / `--help-*` output.

use serde::{Deserialize, Serialize};

/// Options passed to the `tesseract` executable. Empty strings mean "not set".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TesseractOptions {
    /// Language codes, e.g. `eng` or `deu+eng`.
    pub language: String,
    /// Page segmentation mode (`--psm`).
    pub psm: String,
    /// OCR engine mode (`--oem`). Called `OSD` in the legacy settings file.
    pub oem: String,
    /// Name of a Tesseract config file such as `digits`.
    pub config_file: String,
    /// Extra arguments, split like a Windows command line.
    pub command_line: String,
}

impl TesseractOptions {
    /// Returns a copy where every empty field is taken from `fallback`.
    pub fn or(&self, fallback: &TesseractOptions) -> TesseractOptions {
        fn pick(a: &str, b: &str) -> String {
            if a.trim().is_empty() {
                b.to_string()
            } else {
                a.to_string()
            }
        }
        TesseractOptions {
            language: pick(&self.language, &fallback.language),
            psm: pick(&self.psm, &fallback.psm),
            oem: pick(&self.oem, &fallback.oem),
            config_file: pick(&self.config_file, &fallback.config_file),
            command_line: pick(&self.command_line, &fallback.command_line),
        }
    }

    /// The arguments to append after `tesseract <input> <output>`.
    pub fn to_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if !self.language.trim().is_empty() {
            args.push("-l".into());
            args.push(self.language.trim().into());
        }
        if !self.psm.trim().is_empty() {
            args.push("--psm".into());
            args.push(self.psm.trim().into());
        }
        if !self.oem.trim().is_empty() {
            args.push("--oem".into());
            args.push(self.oem.trim().into());
        }
        args.extend(split_command_line(&self.command_line));
        args.extend(split_command_line(&self.config_file));
        args
    }
}

/// Splits a command line into arguments; double quotes group words containing spaces.
pub fn split_command_line(s: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut has_token = false;
    for c in s.chars() {
        match c {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    args.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        args.push(current);
    }
    args
}

/// Parses the output of `tesseract --list-langs`; the pseudo language `osd` is hidden.
pub fn parse_list_langs(output: &str) -> Vec<String> {
    let mut langs: Vec<String> = output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("List of available languages"))
        .filter(|l| *l != "osd")
        .map(str::to_string)
        .collect();
    langs.sort_unstable();
    langs.dedup();
    langs
}

/// One numbered entry of `--help-psm` / `--help-oem`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NumberedOption {
    pub value: u8,
    pub description: String,
}

impl NumberedOption {
    pub fn label(&self) -> String {
        format!("{} - {}", self.value, self.description)
    }
}

/// Parses the output of `tesseract --help-psm` or `--help-oem`.
///
/// Entries look like `  3    Fully automatic page segmentation, but no OSD. (Default)`;
/// longer descriptions continue on deeper-indented lines.
pub fn parse_numbered_help(output: &str) -> Vec<NumberedOption> {
    let mut options: Vec<NumberedOption> = Vec::new();
    for line in output.lines() {
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let first = parts.next().unwrap_or_default();
        let rest = parts.next().unwrap_or_default().trim();
        match first.parse::<u8>() {
            Ok(value) if indent < 4 && !rest.is_empty() => {
                options.push(NumberedOption {
                    value,
                    description: rest.to_string(),
                });
            }
            _ => {
                if let Some(last) = options.last_mut() {
                    last.description.push(' ');
                    last.description.push_str(trimmed);
                }
            }
        }
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    const PSM: &str = "Page segmentation modes:
  0    Orientation and script detection (OSD) only.
  1    Automatic page segmentation with OSD.
  3    Fully automatic page segmentation, but no OSD. (Default)
  12   Sparse text with OSD.
  13   Raw line. Treat the image as a single text line,
       bypassing hacks that are Tesseract-specific.
";

    #[test]
    fn args_follow_tesseract_cli_syntax() {
        let o = TesseractOptions {
            language: "deu+eng".into(),
            psm: "6".into(),
            oem: "1".into(),
            config_file: "digits".into(),
            command_line: "-c preserve_interword_spaces=1".into(),
        };
        assert_eq!(
            o.to_args(),
            [
                "-l",
                "deu+eng",
                "--psm",
                "6",
                "--oem",
                "1",
                "-c",
                "preserve_interword_spaces=1",
                "digits"
            ]
        );
    }

    #[test]
    fn empty_options_produce_no_args() {
        assert!(TesseractOptions::default().to_args().is_empty());
        let blank = TesseractOptions {
            language: "  ".into(),
            ..Default::default()
        };
        assert!(blank.to_args().is_empty());
    }

    #[test]
    fn preset_falls_back_field_by_field() {
        let default = TesseractOptions {
            language: "eng".into(),
            psm: "3".into(),
            ..Default::default()
        };
        let preset = TesseractOptions {
            config_file: "digits".into(),
            psm: "8".into(),
            ..Default::default()
        };
        let merged = preset.or(&default);
        assert_eq!(merged.language, "eng");
        assert_eq!(merged.psm, "8");
        assert_eq!(merged.config_file, "digits");
    }

    #[test]
    fn splits_quoted_arguments() {
        assert_eq!(
            split_command_line(r#"-c "a b" --x  y"#),
            ["-c", "a b", "--x", "y"]
        );
        assert_eq!(split_command_line(r#""" z"#), ["", "z"]);
        assert!(split_command_line("   ").is_empty());
    }

    #[test]
    fn parses_language_list_and_hides_osd() {
        let out = "List of available languages in \"C:\\Program Files\\Tesseract-OCR/tessdata/\" (3):\neng\nosd\ndeu\n";
        assert_eq!(parse_list_langs(out), ["deu", "eng"]);
        assert_eq!(
            parse_list_langs("List of available languages (1):\r\nfra\r\n"),
            ["fra"]
        );
    }

    #[test]
    fn parses_numbered_help_with_wrapped_lines() {
        let o = parse_numbered_help(PSM);
        assert_eq!(o.len(), 5);
        assert_eq!(
            o[0],
            NumberedOption {
                value: 0,
                description: "Orientation and script detection (OSD) only.".into()
            }
        );
        assert_eq!(o[4].value, 13);
        assert_eq!(
            o[4].description,
            "Raw line. Treat the image as a single text line, bypassing hacks that are Tesseract-specific."
        );
        assert_eq!(
            o[2].label(),
            "3 - Fully automatic page segmentation, but no OSD. (Default)"
        );
    }

    #[test]
    fn parses_oem_help() {
        let o = parse_numbered_help(
            "OCR Engine modes:\n  0    Legacy engine only.\n  1    Neural nets LSTM engine only.\n",
        );
        assert_eq!(o.iter().map(|x| x.value).collect::<Vec<_>>(), [0, 1]);
    }
}
