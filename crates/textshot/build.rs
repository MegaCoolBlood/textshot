//! Embeds the icon, the application manifest and the version resource into `textshot.exe`.
//!
//! Both version numbers come from `Cargo.toml`, so the file properties of every build show the version
//! it reports itself and a release only has to change `Cargo.toml`.

use std::{env, fs, path::PathBuf};

/// Placeholder in `textshot.manifest` for the four-part version.
const MANIFEST_VERSION: &str = "@VERSION@";

fn main() {
    println!("cargo:rerun-if-changed=textshot.rc");
    println!("cargo:rerun-if-changed=textshot.manifest");
    println!("cargo:rerun-if-changed=assets/textshot.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let var = |name: &str| env::var(name).unwrap_or_else(|_| panic!("cargo did not set {name}"));
    let (major, minor, patch) = (
        var("CARGO_PKG_VERSION_MAJOR"),
        var("CARGO_PKG_VERSION_MINOR"),
        var("CARGO_PKG_VERSION_PATCH"),
    );

    let template =
        fs::read_to_string("textshot.manifest").expect("failed to read textshot.manifest");
    assert!(
        template.contains(MANIFEST_VERSION),
        "textshot.manifest must contain {MANIFEST_VERSION} as the assembly version"
    );
    // Manifests only take numbers, so a pre-release such as 1.2.0-beta.1 becomes 1.2.0.0.
    let manifest = template.replace(MANIFEST_VERSION, &format!("{major}.{minor}.{patch}.0"));
    let generated = PathBuf::from(var("OUT_DIR")).join("textshot.manifest");
    fs::write(&generated, manifest).expect("failed to write the generated manifest");

    // RC string literals treat a backslash as an escape; Windows takes forward slashes in paths too.
    let manifest_path = generated.to_string_lossy().replace('\\', "/");
    let macros = [
        format!("TEXTSHOT_VERSION_MAJOR={major}"),
        format!("TEXTSHOT_VERSION_MINOR={minor}"),
        format!("TEXTSHOT_VERSION_PATCH={patch}"),
        format!("TEXTSHOT_VERSION=\"{}\"", var("CARGO_PKG_VERSION")),
        format!("TEXTSHOT_MANIFEST=\"{manifest_path}\""),
    ];
    embed_resource::compile("textshot.rc", &macros)
        .manifest_required()
        .expect("failed to embed the Windows resources");
}
