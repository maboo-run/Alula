#![cfg(target_os = "macos")]

use std::process::Command;

#[test]
fn dmg_footer_fits_below_finder_labels_at_both_scales() {
    let out = tempfile::tempdir().unwrap();
    let status = Command::new("/usr/bin/swift")
        .arg("-module-cache-path")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../build/dmg-work/swift-cache"
        ))
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/dmg-background.swift"
        ))
        .arg(out.path())
        .arg(env!("CARGO_PKG_VERSION"))
        .status()
        .unwrap();
    assert!(status.success());

    // In a 640 × 350 Finder window the title bar and frame can leave only
    // 315 points of artwork visible. The two icon labels end at about 263.
    for scale in [1, 2] {
        let file = out.path().join(format!("layout-{scale}x.png"));
        let bitmap = image::open(file).unwrap().into_rgb8();
        assert_eq!(bitmap.dimensions(), (640 * scale, 350 * scale));
        // Only the text is dark below the arrow in the background image.
        let mut rows = (220 * scale..bitmap.height())
            .filter(|&y| (0..bitmap.width()).any(|x| bitmap.get_pixel(x, y)[1] < 160));
        let top = rows.next().expect("missing installer footer");
        let bottom = rows.next_back().unwrap_or(top) + 1;
        assert!(bottom - top >= 9 * scale, "incomplete {scale}x footer");
        assert!(
            top >= (263 + 12) * scale && bottom <= (315 - 20) * scale,
            "{scale}x footer at {top}..{bottom}px overlaps labels or bottom margin"
        );
        println!(
            "{scale}x footer at {top}..{bottom}px, bottom margin {}px",
            315 * scale - bottom
        );
    }
}
