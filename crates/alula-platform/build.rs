fn main() {
    // Build scripts run on the host. Only the *target* selects AppKit.
    #[cfg(feature = "desktop")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let dir = std::path::Path::new("src/desktop/macos");
        println!("cargo:rerun-if-changed={}", dir.display());
        cc::Build::new()
            .file(dir.join("preview_macos.c"))
            .file(dir.join("export_pdf.c"))
            .compile("preview_macos");
        cc::Build::new()
            .files(
                [
                    "force_click.m",
                    "tab_strip.m",
                    "window_menu.m",
                    "image_paste.m",
                ]
                .map(|f| dir.join(f)),
            )
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("force_click");
        for framework in [
            "CoreFoundation",
            "CoreGraphics",
            "CoreText",
            "ImageIO",
            "AppKit",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
