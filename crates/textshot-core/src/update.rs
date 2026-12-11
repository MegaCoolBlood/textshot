//! Automatic updates: versions, the release manifest and the install decision.
//!
//! Every release publishes an `update.toml` next to its `textshot.exe`:
//!
//! ```toml
//! version = "0.2.0"
//! url = "https://github.com/MegaCoolBlood/textshot/releases/download/v0.2.0/textshot.exe"
//! sha256 = "<64 hex digits of textshot.exe>"
//! ```
//!
//! The application fetches the manifest of the latest release, installs a newer version only
//! when the downloaded file has the announced SHA-256 and never downgrades.

use serde::Deserialize;
use std::cmp::Ordering;
use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;
use std::time::Duration;

/// Manifest of the newest published release; GitHub redirects this address to the latest
/// release that is neither a draft nor a pre-release.
pub const DEFAULT_MANIFEST_URL: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/releases/latest/download/update.toml"
);

/// Largest accepted manifest.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
/// Largest accepted executable (the release build is about 1 MB).
pub const MAX_EXE_BYTES: usize = 64 * 1024 * 1024;

/// The first automatic check waits this long after the start, so sign-in and the network are
/// settled and the startup stays fast.
pub const FIRST_CHECK_DELAY: Duration = Duration::from_secs(60);
/// Time between automatic checks of a running instance.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);
/// A failed check (offline, proxy, server error) is repeated after this time.
pub const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(60 * 60);
/// A downloaded update waits this long while a capture, dialog or recognition is running.
pub const RETRY_WHILE_BUSY: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    #[error("invalid version `{0}`")]
    Version(String),
    #[error("invalid update manifest: {0}")]
    Manifest(String),
    #[error("updates must be downloaded over https: {0}")]
    InsecureUrl(String),
}

/// A semantic version (`1.2.3`, `1.2.3-beta.1`); build metadata after `+` is ignored.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// Pre-release identifiers, e.g. `beta.1`; such a version precedes the plain one.
    pub pre: Option<String>,
}

impl Version {
    /// The version of this build.
    pub fn current() -> Version {
        // The workspace version is valid semver; Cargo rejects anything else.
        env!("CARGO_PKG_VERSION").parse().unwrap_or(Version {
            major: 0,
            minor: 0,
            patch: 0,
            pre: None,
        })
    }
}

impl FromStr for Version {
    type Err = UpdateError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || UpdateError::Version(s.to_string());
        let text = s.trim();
        let text = text
            .strip_prefix('v')
            .or_else(|| text.strip_prefix('V'))
            .unwrap_or(text);
        let text = text.split('+').next().unwrap_or_default();
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let number = |part: &str| {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            part.parse::<u64>().ok()
        };
        let mut parts = core.split('.');
        let (Some(major), Some(minor), Some(patch), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid());
        };
        let pre = match pre {
            Some(p)
                if p.split('.').all(|id| {
                    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }) =>
            {
                Some(p.to_string())
            }
            Some(_) => return Err(invalid()),
            None => None,
        };
        Ok(Version {
            major: number(major).ok_or_else(invalid)?,
            minor: number(minor).ok_or_else(invalid)?,
            patch: number(patch).ok_or_else(invalid)?,
            pre,
        })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(pre) = &self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

/// Semver precedence of two dot-separated pre-release strings.
fn compare_pre(a: &str, b: &str) -> Ordering {
    let mut left = a.split('.');
    let mut right = b.split('.');
    loop {
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let order = match (x.parse::<u64>(), y.parse::<u64>()) {
                    // Equal numbers with different spelling ("01") still order consistently.
                    (Ok(m), Ok(n)) => m.cmp(&n).then_with(|| x.cmp(y)),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_pre(a, b),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The parsed `update.toml` of a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub version: Version,
    /// Absolute address of the executable.
    pub url: String,
    pub sha256: [u8; 32],
}

#[derive(Deserialize)]
struct RawManifest {
    version: String,
    url: String,
    sha256: String,
}

impl Manifest {
    /// Parses a manifest downloaded from `source`; a relative `url` is resolved against it.
    pub fn parse(text: &str, source: &str) -> Result<Manifest, UpdateError> {
        let raw: RawManifest =
            toml::from_str(text).map_err(|e| UpdateError::Manifest(e.message().to_string()))?;
        let version = raw.version.parse()?;
        let sha256 = parse_sha256(&raw.sha256)
            .ok_or_else(|| UpdateError::Manifest("sha256 needs 64 hex digits".into()))?;
        let url = resolve_url(source, raw.url.trim());
        if !is_allowed_url(&url) {
            return Err(UpdateError::InsecureUrl(url));
        }
        Ok(Manifest {
            version,
            url,
            sha256,
        })
    }
}

/// The 32 bytes of a hex SHA-256 digest (either case).
pub fn parse_sha256(hex: &str) -> Option<[u8; 32]> {
    let hex = hex.trim().as_bytes();
    if hex.len() != 64 {
        return None;
    }
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = [0u8; 32];
    for (byte, pair) in out.iter_mut().zip(hex.chunks_exact(2)) {
        *byte = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    Some(out)
}

/// Lower-case hex of `bytes`.
pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `scheme://host[:port]` of an absolute URL.
fn origin(url: &str) -> Option<&str> {
    let start = url.find("://")? + 3;
    let end = url[start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |i| start + i);
    Some(&url[..end])
}

/// `href` as an absolute URL: unchanged when it has a scheme, else relative to `base`.
pub fn resolve_url(base: &str, href: &str) -> String {
    if href.contains("://") {
        return href.to_string();
    }
    let Some(origin) = origin(base) else {
        return href.to_string();
    };
    if href.starts_with('/') {
        return format!("{origin}{href}");
    }
    let path_end = base.find(['?', '#']).unwrap_or(base.len());
    let path = &base[..path_end];
    let dir_end = path
        .rfind('/')
        .filter(|&i| i >= origin.len())
        .map_or(path.len(), |i| i + 1);
    let dir = &path[..dir_end];
    if dir.ends_with('/') {
        format!("{dir}{href}")
    } else {
        format!("{dir}/{href}")
    }
}

/// Updates come over https only; plain http is accepted for this machine (tests, a local
/// mirror), where nothing travels over the network.
pub fn is_allowed_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_and_port = authority.rsplit('@').next().unwrap_or_default();
    let host = if let Some(v6) = host_and_port.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default()
    } else {
        host_and_port.split(':').next().unwrap_or_default()
    };
    if host.is_empty() {
        return false;
    }
    match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => {
            host.eq_ignore_ascii_case("localhost")
                || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
        }
        _ => false,
    }
}

/// What to do with the release that the manifest offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Not newer than this program.
    UpToDate,
    Install,
    /// This version was installed before, yet the program still reports an older one: the
    /// published file does not match its manifest. Installing it again would restart TextShot
    /// in a loop, so automatic checks leave it alone until a newer release appears.
    AlreadyAttempted,
}

/// Whether to install `offered` over `current`. `attempted` is the version whose installation
/// last restarted the program; a `manual` check (from the tray menu) tries again regardless.
pub fn decide(
    current: &Version,
    offered: &Version,
    attempted: Option<&Version>,
    manual: bool,
) -> Decision {
    if offered <= current {
        Decision::UpToDate
    } else if !manual && attempted == Some(offered) {
        Decision::AlreadyAttempted
    } else {
        Decision::Install
    }
}

/// Whether the loop guard can be dropped after an update started `current`: the update
/// delivered at least the version that was installed.
pub fn attempt_succeeded(current: &Version, attempted: &Version) -> bool {
    current >= attempted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        s.parse().unwrap()
    }

    const HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn parses_and_prints_versions() {
        assert_eq!(
            v("v1.20.3"),
            Version {
                major: 1,
                minor: 20,
                patch: 3,
                pre: None
            }
        );
        assert_eq!(v(" 0.2.0-beta.1+build.7 ").to_string(), "0.2.0-beta.1");
        assert_eq!(v("V2.0.0").to_string(), "2.0.0");
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "1.x.3",
            "1.2.-3",
            "1.2.3-",
            "1.2.3-a..b",
            "+1.2.3",
        ] {
            assert!(bad.parse::<Version>().is_err(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn orders_versions_by_semver_precedence() {
        let ordered = [
            "0.9.9",
            "0.10.0",
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.1.0",
            "2.0.0",
        ];
        for pair in ordered.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{} < {}", pair[0], pair[1]);
        }
        assert_eq!(v("1.0.0+a").cmp(&v("1.0.0+b")), Ordering::Equal);
    }

    #[test]
    fn current_version_is_the_package_version() {
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn default_manifest_is_on_the_github_releases() {
        assert!(DEFAULT_MANIFEST_URL.starts_with("https://github.com/"));
        assert!(DEFAULT_MANIFEST_URL.ends_with("/releases/latest/download/update.toml"));
    }

    #[test]
    fn parses_a_manifest() {
        let text = format!(
            "# published with the release\nversion = \"0.2.0\"\n\
             url = \"https://github.com/o/r/releases/download/v0.2.0/textshot.exe\"\n\
             sha256 = \"{}\"\nnotes = \"ignored\"\n",
            HASH.to_uppercase()
        );
        let m = Manifest::parse(&text, DEFAULT_MANIFEST_URL).unwrap();
        assert_eq!(m.version, v("0.2.0"));
        assert_eq!(
            m.url,
            "https://github.com/o/r/releases/download/v0.2.0/textshot.exe"
        );
        assert_eq!(to_hex(&m.sha256), HASH);
    }

    #[test]
    fn a_relative_executable_is_next_to_the_manifest() {
        let text = format!("version = \"1.0.0\"\nurl = \"textshot.exe\"\nsha256 = \"{HASH}\"\n");
        let m = Manifest::parse(&text, "http://127.0.0.1:8080/feed/update.toml?x=1").unwrap();
        assert_eq!(m.url, "http://127.0.0.1:8080/feed/textshot.exe");
    }

    #[test]
    fn rejects_broken_or_insecure_manifests() {
        let with = |version: &str, url: &str, sha: &str| {
            format!("version = \"{version}\"\nurl = \"{url}\"\nsha256 = \"{sha}\"\n")
        };
        let src = DEFAULT_MANIFEST_URL;
        assert!(matches!(
            Manifest::parse("version = \"1.0.0\"", src),
            Err(UpdateError::Manifest(_))
        ));
        assert!(matches!(
            Manifest::parse("<html>Not Found</html>", src),
            Err(UpdateError::Manifest(_))
        ));
        assert_eq!(
            Manifest::parse(&with("one", "https://h/t.exe", HASH), src),
            Err(UpdateError::Version("one".into()))
        );
        assert!(matches!(
            Manifest::parse(&with("1.0.0", "https://h/t.exe", &HASH[1..]), src),
            Err(UpdateError::Manifest(_))
        ));
        assert_eq!(
            Manifest::parse(&with("1.0.0", "http://example.com/t.exe", HASH), src),
            Err(UpdateError::InsecureUrl("http://example.com/t.exe".into()))
        );
        // A relative address inherits the scheme of an insecure manifest address.
        assert!(matches!(
            Manifest::parse(&with("1.0.0", "t.exe", HASH), "http://example.com/u.toml"),
            Err(UpdateError::InsecureUrl(_))
        ));
    }

    #[test]
    fn parses_hex_digests() {
        let bytes = parse_sha256(HASH).unwrap();
        assert_eq!(bytes[0], 0xba);
        assert_eq!(bytes[31], 0xad);
        assert_eq!(to_hex(&bytes), HASH);
        assert_eq!(parse_sha256(&format!(" {HASH}\n")), Some(bytes));
        assert!(parse_sha256(&HASH.replace('b', "g")).is_none());
        assert!(parse_sha256("ab").is_none());
    }

    #[test]
    fn resolves_relative_addresses() {
        let base = "https://example.com/a/b/update.toml";
        assert_eq!(resolve_url(base, "t.exe"), "https://example.com/a/b/t.exe");
        assert_eq!(resolve_url(base, "/t.exe"), "https://example.com/t.exe");
        assert_eq!(
            resolve_url(base, "https://other.org/t.exe"),
            "https://other.org/t.exe"
        );
        assert_eq!(
            resolve_url("https://example.com", "t.exe"),
            "https://example.com/t.exe"
        );
        assert_eq!(
            resolve_url("https://example.com/u.toml#top", "t.exe"),
            "https://example.com/t.exe"
        );
    }

    #[test]
    fn only_https_or_this_machine_is_allowed() {
        for ok in [
            "https://github.com/o/r/releases/latest/download/update.toml",
            "HTTPS://objects.example.com/x",
            "http://127.0.0.1:5000/update.toml",
            "http://127.4.5.6/update.toml",
            "http://localhost/update.toml",
            "http://[::1]:80/u",
        ] {
            assert!(is_allowed_url(ok), "{ok}");
        }
        for bad in [
            "http://github.com/update.toml",
            "http://127.0.0.1.evil.com/u",
            "http://localhost.evil.com/u",
            "http://user@evil.com/u",
            "ftp://127.0.0.1/u",
            "file:///C:/t.exe",
            "https:///nohost",
            "update.toml",
        ] {
            assert!(!is_allowed_url(bad), "{bad}");
        }
    }

    #[test]
    fn installs_only_newer_versions() {
        let current = v("0.2.0");
        assert_eq!(
            decide(&current, &v("0.2.0"), None, false),
            Decision::UpToDate
        );
        assert_eq!(
            decide(&current, &v("0.1.9"), None, true),
            Decision::UpToDate
        );
        assert_eq!(
            decide(&current, &v("0.3.0-rc.1"), None, false),
            Decision::Install
        );
        assert_eq!(
            decide(&current, &v("0.2.1"), None, false),
            Decision::Install
        );
    }

    #[test]
    fn a_release_that_does_not_deliver_its_version_is_not_reinstalled_automatically() {
        let current = v("0.2.0");
        let attempted = v("0.3.0");
        assert_eq!(
            decide(&current, &v("0.3.0"), Some(&attempted), false),
            Decision::AlreadyAttempted
        );
        assert_eq!(
            decide(&current, &v("0.3.0"), Some(&attempted), true),
            Decision::Install
        );
        assert_eq!(
            decide(&current, &v("0.3.1"), Some(&attempted), false),
            Decision::Install
        );
        assert!(!attempt_succeeded(&current, &attempted));
        assert!(attempt_succeeded(&attempted, &attempted));
        assert!(attempt_succeeded(&v("0.4.0"), &attempted));
    }
}
