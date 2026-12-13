// Embeds the program icon (assets/icon.ico) into the Windows EXE.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "LFM Report Recorder");
        res.set("FileDescription", "LFM Report Recorder");
        if let Err(e) = res.compile() {
            // Without a resource compiler (Windows SDK) the build still works, just without the EXE icon
            println!("cargo:warning=Could not embed the program icon: {e}");
        }
    }
}
