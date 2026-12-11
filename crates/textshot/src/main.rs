#![cfg_attr(not(test), windows_subsystem = "windows")]
// Several helpers are only used by features that land in later milestones.
#![allow(dead_code)]

mod app;
mod cli;
mod gfx;
mod image;
mod logger;
mod ocr_cli;
mod overlay;
mod paths;
mod win;

use cli::Cli;
use log::LevelFilter;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        win::console::attach();
    }
    let cli = match Cli::parse(args) {
        Ok(cli) => cli,
        Err(e) => {
            eprintln!("error: {e}\n\n{}", cli::USAGE);
            return ExitCode::from(2);
        }
    };
    if cli.help {
        print!("{}", cli::USAGE);
        return ExitCode::SUCCESS;
    }
    if cli.version {
        println!("textshot {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let paths = paths::AppPaths::resolve(cli.config_dir.as_deref());
    if let Some(ocr) = &cli.ocr {
        logger::init(
            None,
            if cli.verbose {
                LevelFilter::Debug
            } else {
                LevelFilter::Warn
            },
        );
        return match ocr_cli::run(ocr, &paths) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e:#}");
                ExitCode::FAILURE
            }
        };
    }
    logger::init(
        Some(&paths.log_file()),
        if cli.verbose {
            LevelFilter::Debug
        } else {
            LevelFilter::Info
        },
    );
    match app::run(
        paths,
        app::Launch {
            capture: cli.capture,
            quit: cli.quit,
            after_update: cli.after_update,
        },
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}
