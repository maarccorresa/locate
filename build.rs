fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() == "windows" {
        let mut res = winres::WindowsResource::new();
        // When using MinGW/GNU toolchain, windres needs gcc as preprocessor.
        // Set the full path to avoid "gcc not found" errors.
        res.set_ar_path("C:/ProgramData/mingw64/mingw64/bin/x86_64-w64-mingw32-gcc-16.2.0.exe");
        res.set_windres_path("C:/ProgramData/mingw64/mingw64/bin/windres.exe");
        res.set_icon("icon.ico");
        res.set("ProductName", "everything-rs");
        res.set("FileDescription", "Fast file search");
        res.set("LegalCopyright", "2026");
        // Don't panic on failure — resource embedding is optional for functionality
        if let Err(e) = res.compile() {
            println!("cargo:warning=Windows resource compilation skipped: {}", e);
        }
    }
}
