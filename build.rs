fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=app.rc");
    // Embed the requireAdministrator manifest only in release builds, so `cargo test`
    // binaries run without elevation (os error 740 otherwise).
    println!("cargo:rerun-if-env-changed=PROFILE");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("PROFILE").as_deref() == Ok("release")
    {
        embed_resource::compile("app.rc", embed_resource::NONE)
            .manifest_required()
            .unwrap();
    }
}
