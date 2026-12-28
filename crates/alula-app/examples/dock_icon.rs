//! Render the static brand artwork as an iconset for macOS iconutil.
use anyhow::{Context, Result};
use image::{RgbaImage, imageops};
use resvg::{tiny_skia, usvg};
use std::path::PathBuf;

fn main() -> Result<()> {
    let out = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .context("expected output .iconset path")?,
    );
    let source = include_str!("../../../resources/alula.svg");
    let document = roxmltree::Document::parse(source)?;
    let root = document.root_element();
    let defs = root
        .children()
        .find(|n| n.has_tag_name("defs"))
        .context("missing gradients")?;
    let wing = root
        .children()
        .find(|n| n.attribute("filter") == Some("url(#float-sh)"))
        .context("missing wing artwork")?;

    // Use the original tile bounds. macOS supplies the outer mask and shadow,
    // so omit the design preview's backdrop, inset rim and tile shadow.
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="128 128 768 768">
        {}
        <rect x="128" y="128" width="768" height="768" fill="url(#tile-bg)"/>
        <rect x="128" y="128" width="768" height="768" fill="url(#tile-pillow)"/>
        {}
    </svg>"#,
        &source[defs.range()],
        &source[wing.range()]
    );
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default())?;
    let mut pixmap = tiny_skia::Pixmap::new(1024, 1024).unwrap();
    resvg::render(
        &tree,
        tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    anyhow::ensure!(
        pixmap.pixels().iter().all(|p| p.alpha() == 255),
        "icon background must fill the canvas"
    );
    let full = RgbaImage::from_raw(1024, 1024, pixmap.take()).unwrap();

    std::fs::create_dir_all(&out)?;
    for size in [16, 32, 128, 256, 512] {
        for (scale, suffix) in [(1, ""), (2, "@2x")] {
            let n = size * scale;
            imageops::resize(&full, n, n, imageops::FilterType::Lanczos3)
                .save(out.join(format!("icon_{size}x{size}{suffix}.png")))?;
        }
    }
    Ok(())
}
