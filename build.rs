//! Gives the Windows executables their icon and version information.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set("ProductName", "ZinRustin")
            .set("FileDescription", "ZinRustin archive manager")
            .set("CompanyName", "Krisna Anggara")
            .set(
                "LegalCopyright",
                "Copyright (c) 2026 Krisna Anggara. MIT License.",
            );
        if let Err(e) = res.compile() {
            println!("cargo:warning=could not embed the Windows icon: {e}");
        }
    }
}
