//! Convert web fonts to SFNT for GPUI. Registration lasts for this process only.
use alula_platform::i18n::tr;
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, io::Read};
pub(super) const LIMIT: usize = 16 * 1024 * 1024;

fn woff(data: &[u8]) -> Option<Vec<u8>> {
    let u32_at = |i: usize| Some(u32::from_be_bytes(data.get(i..i + 4)?.try_into().ok()?) as usize);
    let n = u16::from_be_bytes(data.get(12..14)?.try_into().ok()?);
    if n == 0 || n > 256 || u32_at(8)? != data.len() {
        return None;
    }
    let mut out = vec![0; 12 + 16 * n as usize];
    out[..4].copy_from_slice(&data[4..8]);
    let power = n.ilog2() as u16;
    let span = 16 << power;
    for (i, v) in [n, span, power, 16 * n - span].iter().enumerate() {
        out[4 + i * 2..6 + i * 2].copy_from_slice(&v.to_be_bytes());
    }
    for i in 0..n as usize {
        let src = 44 + 20 * i;
        let dst = 12 + 16 * i;
        let offset = u32_at(src + 4)?;
        let len = u32_at(src + 8)?;
        let raw = u32_at(src + 12)?;
        let input = data.get(offset..offset.checked_add(len)?)?;
        let start = out.len();
        if len > raw || raw > LIMIT - start {
            return None;
        }
        out[dst..dst + 4].copy_from_slice(&data[src..src + 4]);
        out[dst + 4..dst + 8].copy_from_slice(data.get(src + 16..src + 20)?);
        out[dst + 8..dst + 12].copy_from_slice(&(start as u32).to_be_bytes());
        out[dst + 12..dst + 16].copy_from_slice(&(raw as u32).to_be_bytes());
        if len < raw {
            flate2::read::ZlibDecoder::new(input)
                .take(raw as u64 + 1)
                .read_to_end(&mut out)
                .ok()?;
            if out.len() != start + raw {
                return None;
            }
        } else {
            out.extend_from_slice(input);
        }
        out.resize(out.len().next_multiple_of(4), 0);
    }
    (out.len() == u32_at(16)?).then_some(out)
}

fn decode(mut data: &[u8]) -> Result<(String, Vec<u8>)> {
    ensure!((20..=LIMIT).contains(&data.len()), tr("字体文件大小异常"));
    let bytes = match &data[..4] {
        b"wOF2" => {
            ensure!(
                u32::from_be_bytes(data[16..20].try_into()?) as usize <= LIMIT,
                tr("字体解压后过大")
            );
            std::panic::catch_unwind(move || woff2_patched::convert_woff2_to_ttf(&mut data))
                .ok()
                .and_then(Result::ok)
                .context(tr("无法解码 WOFF2"))?
        }
        b"wOFF" => woff(data).context(tr("无法解码 WOFF"))?,
        _ => data.to_vec(),
    };
    ensure!(bytes.len() <= LIMIT, tr("字体过大"));
    let face = ttf_parser::Face::parse(&bytes, 0)
        .ok()
        .context(tr("无效字体"))?;
    let family = face
        .names()
        .into_iter()
        .find_map(|n| {
            if n.name_id == ttf_parser::name_id::FAMILY {
                n.to_string()
            } else {
                None
            }
        })
        .context(tr("字体缺少名称"))?;
    Ok((family, bytes))
}

#[derive(Default)]
pub(super) struct Fonts {
    aliases: BTreeMap<String, String>,
    bytes: Vec<Vec<u8>>,
}
impl Fonts {
    pub fn alias(&mut self, alias: &str, raw: &[u8]) -> Result<()> {
        if let std::collections::btree_map::Entry::Vacant(entry) =
            self.aliases.entry(alias.to_lowercase())
        {
            entry.insert(decode(raw)?.0);
        }
        Ok(())
    }
    pub fn add(&mut self, alias: &str, raw: &[u8]) -> Result<()> {
        let (name, bytes) = decode(raw)?;
        ensure!(
            self.bytes.iter().map(Vec::len).sum::<usize>() + bytes.len() <= LIMIT * 3,
            tr("主题字体过大")
        );
        self.aliases.insert(alias.to_lowercase(), name);
        self.bytes.push(bytes);
        Ok(())
    }
    pub fn register(&mut self, w: &gpui::Window) {
        if !self.bytes.is_empty()
            && w.text_system()
                .add_fonts(self.bytes.drain(..).map(std::borrow::Cow::Owned).collect())
                .is_err()
        {
            self.aliases.clear();
        }
    }
    pub fn family(&self, list: &str, w: &gpui::Window) -> Option<String> {
        let names = w.text_system().all_font_names();
        list.split(',')
            .map(|n| n.trim().trim_matches(['\'', '"']))
            .find_map(|name| {
                self.aliases
                    .get(&name.to_lowercase())
                    .cloned()
                    .or_else(|| names.iter().find(|s| s.eq_ignore_ascii_case(name)).cloned())
            })
    }
}

#[test]
fn alula_theme_font_limits() {
    for bogus in [
        b"wOF2".as_slice(),
        &[0; 48],
        b"wOFF invalid bytes of no use",
    ] {
        assert!(decode(bogus).is_err());
    }
    if cfg!(target_os = "macos") {
        let path = std::path::Path::new("/System/Library/Fonts/Supplemental/Arial.ttf");
        if path.is_file() {
            assert_eq!(decode(&std::fs::read(path).unwrap()).unwrap().0, "Arial");
        }
    }
}

#[test]
fn alula_theme_font_woff_compressed_table() {
    use std::io::Write;
    let raw = [42u8; 128];
    let mut compressor =
        flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    compressor.write_all(&raw).unwrap();
    let payload = compressor.finish().unwrap();
    let mut input = vec![0u8; 64];
    input[..4].copy_from_slice(b"wOFF");
    input[12..14].copy_from_slice(&1u16.to_be_bytes());
    for (offset, value) in [
        (8, 64 + payload.len()),
        (16, 28 + raw.len()),
        (48, 64),
        (52, payload.len()),
        (56, raw.len()),
    ] {
        input[offset..offset + 4].copy_from_slice(&(value as u32).to_be_bytes());
    }
    input.extend(payload);
    assert_eq!(&woff(&input).unwrap()[28..], &raw);
    input.truncate(64);
    assert!(woff(&input).is_none());
}
