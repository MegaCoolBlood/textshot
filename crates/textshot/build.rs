fn main() {
    println!("cargo:rerun-if-changed=textshot.rc");
    println!("cargo:rerun-if-changed=textshot.manifest");
    println!("cargo:rerun-if-changed=assets/textshot.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("textshot.rc", embed_resource::NONE)
            .manifest_required()
            .expect("failed to embed the Windows resources");
    }
}
