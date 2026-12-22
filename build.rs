//! Puts the icon and the version inside the Windows executable.

fn main() {
    println!("cargo:rerun-if-changed=assets/open-rustide.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/open-rustide.ico").set("ProductName", "Open RustIDE").set("FileDescription", "Open RustIDE").set("CompanyName", "Open World");
        // Only the looks of the file depend on this, so a machine without the Windows SDK still builds.
        if let Err(e) = res.compile() {
            println!("cargo:warning=executável sem ícone: {e}");
        }
    }
}
