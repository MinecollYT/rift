//! Build script: puts the app icon into `rift.exe`.

fn main() {
    // Only the icon and its resource script can change the result. Without
    // these lines Cargo would run the script again after a change to any
    // file of the package.
    println!("cargo:rerun-if-changed=assets/rift.rc");
    println!("cargo:rerun-if-changed=assets/rift.ico");
    // `i18n!` reads the locale files while compiling, which Cargo cannot see.
    // Running this script again also compiles the program again.
    println!("cargo:rerun-if-changed=locales");
    // A build script runs on the build machine, so `cfg!(windows)` would
    // describe that one. The target the exe is built for is in this variable.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::path::Path::new("assets/rift.ico").exists()
    {
        embed_resource::compile("assets/rift.rc", embed_resource::NONE)
            // Without a resource compiler the build goes on and the exe has no
            // icon.
            .manifest_optional()
            .unwrap();
    }
}
