//! Core Text export is independent of the main-thread AppKit adapters.
use crate::i18n::tr;
use anyhow::{Result, ensure};
use std::{fs::File, os::fd::AsRawFd};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum PdfStyle {
    Body,
    Strong,
    Emphasis,
    Code,
    Title,
    Heading,
    Subtitle,
}

#[repr(C)]
struct TextRun {
    bytes: *const u8,
    len: usize,
    style: PdfStyle,
}

pub fn write_pdf(output: &File, runs: &[(PdfStyle, String)]) -> Result<()> {
    unsafe extern "C" {
        fn alula_pdf_export(
            fd: i32,
            runs: *const TextRun,
            count: usize,
            utf16_length: usize,
        ) -> bool;
    }
    ensure!(runs.len() <= 65_536, tr("PDF 排版片段过多，请分篇导出"));
    let length: usize = runs.iter().map(|(_, t)| t.len()).sum();
    ensure!(
        length > 0 && length <= 4 * 1024 * 1024,
        tr("PDF 正文为空或过长")
    );
    let mut utf16 = 0;
    let runs: Vec<_> = runs
        .iter()
        .filter(|(_, s)| !s.is_empty())
        .map(|(style, text)| {
            utf16 += text.encode_utf16().count();
            TextRun {
                bytes: text.as_ptr(),
                len: text.len(),
                style: *style,
            }
        })
        .collect();
    // SAFETY: All strings and the descriptor outlive the synchronous call.
    // Core Graphics finishes the document before the consumer is released.
    let ok = unsafe { alula_pdf_export(output.as_raw_fd(), runs.as_ptr(), runs.len(), utf16) };
    ensure!(
        ok,
        tr("PDF 生成失败，请检查可用空间或将长文分篇导出（最多 256 页、64 MiB）")
    );
    Ok(())
}
