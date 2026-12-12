fn main() {
    // Embed the app icon (Windows only); a resource compile adds nothing to startup.
    println!("cargo:rerun-if-changed=assets/rift.rc");
    println!("cargo:rerun-if-changed=assets/rift.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::path::Path::new("assets/rift.ico").exists()
    {
        embed_resource::compile("assets/rift.rc", embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}
