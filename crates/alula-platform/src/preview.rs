//! Pixel buffers use GPUI's BGRA channel order. The native decoder also
//! premultiplies alpha, which needs to be undone for a PNG clipboard copy.
use crate::i18n::tr;
use anyhow::{Result, ensure};
use std::path::Path;

pub const PREMULTIPLIED: bool = cfg!(target_os = "macos");

pub fn supported(path: &Path) -> bool {
    let ext = extension(path);
    matches!(
        ext.as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "ico" | "tif" | "tiff"
    ) || (cfg!(target_os = "macos") && matches!(ext.as_str(), "pdf" | "heic" | "heif"))
}
fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

/// Decode a single, one-based page. Bound the output before allocating
/// or converting sizes to the narrower native types.
pub fn decode(
    bytes: &[u8],
    pdf: bool,
    page: usize,
    edge: usize,
) -> Result<(image::RgbaImage, usize)> {
    ensure!((1..=4096).contains(&edge), tr("预览尺寸无效"));
    ensure!(page > 0 && (pdf || page == 1), tr("预览页码无效"));
    #[cfg(target_os = "macos")]
    {
        native(bytes, pdf, page, edge)
    }
    #[cfg(not(target_os = "macos"))]
    {
        ensure!(!pdf, tr("当前平台不支持 PDF 预览"));
        portable(bytes, edge)
    }
}

#[cfg(target_os = "macos")]
fn native(bytes: &[u8], pdf: bool, page: usize, edge: usize) -> Result<(image::RgbaImage, usize)> {
    unsafe extern "C" {
        fn alula_preview(
            bytes: *const u8,
            len: usize,
            pdf: bool,
            page: usize,
            out: *mut u8,
            edge: i32,
            width: *mut usize,
            height: *mut usize,
        ) -> usize;
    }
    let mut data = vec![0u8; edge * edge * 4];
    let (mut w, mut h) = (0, 0);
    // The adapter bounds each side by edge before drawing BGRA pixels.
    // No references to the Rust buffers escape this synchronous call.
    let count = unsafe {
        alula_preview(
            bytes.as_ptr(),
            bytes.len(),
            pdf,
            page,
            data.as_mut_ptr(),
            edge as i32,
            &mut w,
            &mut h,
        )
    };
    ensure!(
        count >= page && page > 0 && w > 0 && h > 0 && w <= edge && h <= edge,
        tr("无法预览，请检查文件是否损坏或加密")
    );
    data.truncate(w * h * 4);
    data.shrink_to_fit();
    Ok((
        image::RgbaImage::from_raw(w as u32, h as u32, data).unwrap(),
        count,
    ))
}
#[cfg(any(test, not(target_os = "macos")))]
fn portable(bytes: &[u8], edge: usize) -> Result<(image::RgbaImage, usize)> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode()?;
    ensure!(decoded.width() > 0 && decoded.height() > 0, tr("空图片"));
    let mut image = decoded.thumbnail(edge as u32, edge as u32).into_rgba8();
    for p in image.pixels_mut() {
        p.0.swap(0, 2);
    }
    Ok((image, 1))
}

#[test]
fn portable_decoder_keeps_straight_alpha_on_every_test_host() {
    use image::{ImageEncoder, codecs::png::PngEncoder};
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&[192, 64, 32, 128], 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    let (bitmap, pages) = portable(&png, 1).unwrap();
    assert_eq!(pages, 1);
    assert_eq!(bitmap.get_pixel(0, 0).0, [32, 64, 192, 128]);
    assert!(portable(&[], 16).is_err());
}
