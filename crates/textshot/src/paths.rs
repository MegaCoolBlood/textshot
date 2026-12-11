//! Locations of the configuration, log and temporary files, and loading/saving the settings.

use std::path::{Path, PathBuf};
use textshot_core::config::{self, Config};

#[derive(Clone, Debug)]
pub struct AppPaths {
    pub exe_dir: PathBuf,
    pub config_dir: PathBuf,
    pub temp_dir: PathBuf,
    /// Set when `--config-dir` was given: such an instance is separate from the regular one, so
    /// a test or portable copy neither blocks nor controls the user's running TextShot.
    pub instance: Option<String>,
}

/// Stable name of the instance that uses `dir` (FNV-1a over the case-folded absolute path).
fn instance_id(dir: &Path) -> String {
    let absolute = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let text = absolute.to_string_lossy().to_lowercase().replace('/', "\\");
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.trim_end_matches('\\').bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

impl AppPaths {
    /// `override_dir` (from `--config-dir`) wins; otherwise a `portable.flag` file next to the
    /// executable selects portable mode, else `%APPDATA%\TextShot` is used.
    pub fn resolve(override_dir: Option<&Path>) -> AppPaths {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        let config_dir = match override_dir {
            Some(d) => d.to_path_buf(),
            None => {
                let portable = exe_dir.join("portable.flag").exists();
                let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
                config::config_dir(portable, &exe_dir, appdata.as_deref())
            }
        };
        AppPaths {
            exe_dir,
            config_dir,
            temp_dir: std::env::temp_dir().join("TextShot"),
            instance: override_dir.map(instance_id),
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    pub fn log_file(&self) -> PathBuf {
        self.config_dir.join("textshot.log")
    }

    /// Settings file of the original AutoIt program, imported once.
    fn legacy_ini(&self) -> PathBuf {
        self.exe_dir.join("settings.ini")
    }

    /// Loads the settings: `config.toml`, else an import of the legacy `settings.ini`, else
    /// the defaults. A broken file is kept as `config.toml.bad`.
    pub fn load_config(&self) -> Config {
        let file = self.config_file();
        let mut cfg = match std::fs::read_to_string(&file) {
            Ok(text) => {
                let (cfg, err) = Config::from_toml_or_default(&text);
                if let Some(e) = err {
                    log::error!("{}: {e}; using defaults", file.display());
                    let _ = std::fs::rename(&file, file.with_extension("toml.bad"));
                }
                cfg
            }
            Err(_) => match std::fs::read(self.legacy_ini()) {
                Ok(bytes) => {
                    log::info!("importing {}", self.legacy_ini().display());
                    let cfg = Config::from_legacy_ini(&config::decode_ini_bytes(&bytes));
                    self.save_config(&cfg);
                    cfg
                }
                Err(_) => Config::default(),
            },
        };
        cfg.sanitize();
        cfg
    }

    /// Writes `cfg` to `config.toml`; a failure is logged.
    pub fn save_config(&self, cfg: &Config) {
        if let Err(e) = self.try_save_config(cfg) {
            log::error!("{e}");
        }
    }

    /// Writes `cfg` to `config.toml`, for callers that must not go on without it.
    pub fn try_save_config(&self, cfg: &Config) -> anyhow::Result<()> {
        let result = std::fs::create_dir_all(&self.config_dir)
            .map_err(|e| e.to_string())
            .and_then(|()| cfg.to_toml().map_err(|e| e.to_string()))
            .and_then(|text| std::fs::write(self.config_file(), text).map_err(|e| e.to_string()));
        result.map_err(|e| anyhow::anyhow!("cannot save {}: {e}", self.config_file().display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instances_are_named_after_their_config_dir() {
        let a = instance_id(Path::new(r"C:\Temp\One"));
        assert_eq!(a, instance_id(Path::new(r"c:\temp\one\")));
        assert_eq!(a, instance_id(Path::new("C:/Temp/One")));
        assert_ne!(a, instance_id(Path::new(r"C:\Temp\Two")));
        assert_eq!(a.len(), 16);
    }

    #[test]
    fn only_an_explicit_config_dir_makes_a_separate_instance() {
        assert!(AppPaths::resolve(None).instance.is_none());
        assert!(AppPaths::resolve(Some(Path::new(r"C:\Temp\One")))
            .instance
            .is_some());
    }
}
