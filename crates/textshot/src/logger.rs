//! Minimal logger: writes to a log file and, when a console is attached, to stderr.

use log::{LevelFilter, Log, Metadata, Record};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

/// Logs larger than this are truncated at startup.
const MAX_LOG_BYTES: u64 = 512 * 1024;

struct Logger {
    start: Instant,
    file: Mutex<Option<File>>,
}

impl Log for Logger {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }

    fn log(&self, r: &Record) {
        let line = format!(
            "[{:>8.3}] {:<5} {}: {}\n",
            self.start.elapsed().as_secs_f64(),
            r.level(),
            r.target(),
            r.args()
        );
        let _ = std::io::stderr().write_all(line.as_bytes());
        if let Ok(mut guard) = self.file.lock() {
            if let Some(f) = guard.as_mut() {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }

    fn flush(&self) {}
}

pub fn init(path: Option<&Path>, level: LevelFilter) {
    let file = path.and_then(|p| {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let too_big = std::fs::metadata(p)
            .map(|m| m.len() > MAX_LOG_BYTES)
            .unwrap_or(false);
        let mut opts = OpenOptions::new();
        opts.create(true).write(true);
        if too_big {
            opts.truncate(true);
        } else {
            opts.append(true);
        }
        opts.open(p).ok()
    });
    let logger = Logger {
        start: Instant::now(),
        file: Mutex::new(file),
    };
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(level);
    }
}
