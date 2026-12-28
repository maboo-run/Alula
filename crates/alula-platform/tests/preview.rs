#![cfg(feature = "desktop")]

use alula_platform::preview::{decode, supported};
use std::path::Path;

#[test]
fn preview_extensions_follow_the_available_decoder() {
    for file in ["photo.JpG", "picture.PNG", "icon.ico", "scan.tiff"] {
        assert!(supported(Path::new(file)), "{file}");
    }
    for file in ["report.PDF", "photo.heic", "photo.HEIF"] {
        assert_eq!(supported(Path::new(file)), cfg!(target_os = "macos"));
    }
    for file in ["document.md", "photo.jpg.backup", "no-extension"] {
        assert!(!supported(Path::new(file)));
    }
}

#[test]
fn thumbnails_are_bounded_bgra_and_reject_invalid_input() {
    use image::{ImageEncoder, codecs::png::PngEncoder};
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(
            &[255, 0, 0, 255].repeat(8),
            4,
            2,
            image::ExtendedColorType::Rgba8,
        )
        .unwrap();
    let (bitmap, count) = decode(&png, false, 1, 2).unwrap();
    assert_eq!(count, 1);
    assert_eq!(bitmap.dimensions(), (2, 1));
    assert_eq!(bitmap.get_pixel(0, 0).0, [0, 0, 255, 255]);
    assert!(decode(b"broken", false, 1, 64).is_err());
    assert!(decode(&png, false, 1, 0).is_err());
    assert!(decode(&png, false, 1, usize::MAX).is_err());
    assert!(decode(&png, false, 0, 2).is_err());
    assert!(decode(&png, false, 2, 2).is_err());
    assert!(decode(&png, true, 1, 2).is_err());
}
