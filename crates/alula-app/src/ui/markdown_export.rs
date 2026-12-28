//! Export a snapshot of the visible editor, including its unsaved draft.
//! The path picker runs on the UI thread. Parsing and file I/O do not.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Context as _, Result, ensure};
use std::io::Write;

#[cfg(target_os = "macos")]
mod pdf;
#[cfg(test)]
mod tests;

const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy)]
enum Format {
    Html,
    #[cfg(target_os = "macos")]
    Pdf,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Html => "html",
            #[cfg(target_os = "macos")]
            Self::Pdf => "pdf",
        }
    }
}

impl Workspace {
    pub(super) fn markdown_export_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        Button::new("markdown-export")
            .debug_selector(|| "markdown-export".into())
            .small()
            .ghost()
            .label(tr("导出"))
            .tooltip(tr("导出当前内容，包含未保存的编辑"))
            .dropdown_menu(move |mut menu, _, _| {
                for (label, format) in [
                    (tr("导出 HTML…"), Format::Html),
                    #[cfg(target_os = "macos")]
                    (tr("导出 PDF…"), Format::Pdf),
                ] {
                    let view = view.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        let _ = view.update(cx, |s, cx| s.export_markdown(format, cx));
                    }));
                }
                menu
            })
            .into_any_element()
    }

    fn export_markdown(&mut self, format: Format, cx: &mut Context<Self>) {
        let Some(selected) = self.selected.as_deref().filter(|p| media::markdown(p)) else {
            return;
        };
        if !(self.content_loaded && self.page == Page::Code) || self.editing_conflict {
            return;
        }
        let text = self.reader.read(cx).value();
        if text.len() > MAX_BYTES {
            self.status = tr("导出文档最大为 2 MiB，请分篇导出").into();
            cx.notify();
            return;
        }
        let source = self
            .reading
            .sources
            .get(selected)
            .map(|source| source.root().join(source.path()))
            .unwrap_or_else(|| {
                self.root
                    .as_deref()
                    .unwrap_or(Path::new("."))
                    .join(selected)
            });
        let title = source
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let suggested = format!("{title}.{}", format.extension());
        let picker =
            cx.prompt_for_new_path(source.parent().unwrap_or(Path::new(".")), Some(&suggested));
        let generation = self.repo_generation;
        cx.spawn(async move |weak, cx| {
            let result = match picker.await {
                Ok(Ok(Some(path))) => {
                    let _ = weak.update(cx, |s, cx| {
                        if s.repo_generation == generation {
                            s.status = tr("正在导出 Markdown…").into();
                            cx.notify();
                        }
                    });
                    cx.background_executor()
                        .spawn(async move { save(&text, &title, path, format) })
                        .await
                }
                Ok(Err(error)) => Err(error),
                _ => return,
            };
            let _ = weak.update(cx, |s, cx| {
                if s.repo_generation != generation {
                    return;
                }
                s.status = match result {
                    Ok(path) => tf!("已导出 {}", "Exported {}", path.display()),
                    Err(error) => tf!("导出失败 · {error}", "Export failed · {error}"),
                };
                cx.notify();
            });
        })
        .detach();
    }
}

fn save(text: &str, title: &str, mut path: PathBuf, format: Format) -> Result<PathBuf> {
    ensure!(text.len() <= MAX_BYTES, tr("导出文档最大为 2 MiB"));
    let ext = format.extension();
    if path.extension().is_none() {
        path.set_extension(ext);
    }
    ensure!(
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext)),
        tf!("请选择 .{ext} 文件", "Choose a .{ext} file")
    );
    ensure!(!path.try_exists()?, tr("目标文件已存在，请改用新文件名"));
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let prepared = extensions(text, format)?;
    let text = prepared.as_deref().unwrap_or(text);
    let mut output = tempfile::NamedTempFile::new_in(path.parent().context(tr("未选择导出目录"))?)?;
    match format {
        Format::Html => {
            let mut writer = std::io::BufWriter::new(&mut output);
            html(text, title, &mut writer)?;
            writer.flush()?;
        }
        #[cfg(target_os = "macos")]
        Format::Pdf => pdf::write(text, output.as_file())?,
    }
    output.as_file().sync_all()?;
    // The file might have appeared since the save panel closed.
    output.persist_noclobber(&path).map_err(|e| e.error)?;
    Ok(path)
}

// Expand only parsed directives. Both exporters show the contents of
// collapsed callouts and keep literal examples in code blocks untouched.
fn extensions(text: &str, format: Format) -> Result<Option<String>> {
    use live_markdown::links::{Anchors, chapter_label, toc_directive};
    use markdown::mdast::Node;
    if !text.contains("[!")
        && !text
            .as_bytes()
            .windows(5)
            .any(|b| b.eq_ignore_ascii_case(b"[toc]"))
    {
        return Ok(None);
    }
    let root =
        markdown::to_mdast(text, &live_markdown::options()).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut edits = Vec::new();
    let mut toc = String::new();
    let mut anchors = Anchors::default();
    let mut directives = Vec::new();
    for node in root.children().into_iter().flatten() {
        if toc_directive(node, text)
            && let Some(p) = node.position()
        {
            directives.push(p.start.offset..p.end.offset);
        }
    }
    let mut stack = vec![&root];
    while let Some(node) = stack.pop() {
        match node {
            Node::Blockquote(quote) => {
                if let Some(p) = &quote.position
                    && let Some(line) = text[p.start.offset..p.end.offset].lines().next()
                    && let Some((at, title)) = live_markdown::export_callout_title(line)
                {
                    edits.push((p.start.offset + at..p.start.offset + line.len(), title));
                }
            }
            Node::Heading(h) if !directives.is_empty() => {
                if let Some((offset, label)) = navigation::markdown_heading(node) {
                    let id = anchors.insert(&label, offset);
                    let link = matches!(format, Format::Html) && !id.is_empty();
                    toc.push_str(&"　".repeat(usize::from(h.depth - 1)));
                    if link {
                        toc.push('[');
                    }
                    // This string is parsed again. Escape every Markdown
                    // delimiter so a heading can never inject another link.
                    for c in chapter_label(node, label).chars() {
                        if c.is_ascii_punctuation() {
                            toc.push('\\');
                        }
                        toc.push(c);
                    }
                    if link {
                        toc.push_str(&format!("](#{id})"));
                    }
                    toc.push_str("  \n");
                }
            }
            _ => {}
        }
        if let Some(children) = node.children() {
            stack.extend(children.iter().rev());
        }
    }
    if !toc.is_empty() {
        ensure!(
            toc.len().saturating_mul(directives.len()) <= 4 * MAX_BYTES,
            tr("目录展开后超出导出上限")
        );
        edits.extend(directives.into_iter().map(|r| (r, toc.clone())));
    }
    if edits.is_empty() {
        return Ok(None);
    }
    edits.sort_unstable_by_key(|(r, _)| r.start);
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    for (range, value) in edits {
        output.push_str(
            text.get(copied..range.start)
                .context(tr("导出段落范围无效"))?,
        );
        output.push_str(&value);
        copied = range.end;
    }
    output.push_str(&text[copied..]);
    Ok(Some(output))
}

fn html(text: &str, title: &str, out: &mut impl Write) -> Result<()> {
    use markdown::mdast::{AlignKind, Node};
    use std::{
        fmt::Write as _,
        hash::{BuildHasher, RandomState},
    };
    let options = markdown::Options {
        parse: alula_code::markdown_options(),
        ..markdown::Options::gfm()
    };
    let mut anchors = live_markdown::links::Anchors::default();
    let mut ids = Vec::new();
    // Escaped examples and real metadata compile to identical text. Tag only
    // parsed cell prefixes for this pass, even if footnotes reorder tables.
    let token = RandomState::new().hash_one(0_u8);
    let mut marked = String::new();
    let mut copied = 0;
    if text.contains(['#', '=', '-', '[', '<', ':']) {
        let root = markdown::to_mdast(text, &options.parse).map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut nodes = vec![&root];
        let mut refs = Vec::new();
        let mut lengths = std::collections::HashMap::new();
        while let Some(node) = nodes.pop() {
            match node {
                Node::Heading(_) => {
                    ids.push(
                        navigation::markdown_heading(node)
                            .map(|(off, label)| anchors.insert(&label, off))
                            .unwrap_or_default(),
                    );
                }
                Node::TableCell(cell) => {
                    if let (Some((align, bytes)), _) =
                        live_markdown::aligned_contents(&cell.children)
                        && let Some(pos) = cell.children[0].position()
                    {
                        let name = match align {
                            AlignKind::Center => "center",
                            AlignKind::Right => "right",
                            _ => "left",
                        };
                        marked.push_str(
                            text.get(copied..pos.start.offset)
                                .context(tr("表格范围无效"))?,
                        );
                        write!(marked, "<!--{token:x}:{name}-->")?;
                        copied = pos.start.offset + bytes;
                    }
                }
                Node::Html(tag) => {
                    // Only the exact, attribute-free tags get a per-export
                    // marker. Raw HTML, escaped tags and code stay escaped.
                    if let Some(pos) = &tag.position
                        && (tag.value.eq_ignore_ascii_case("<kbd>")
                            || tag.value.eq_ignore_ascii_case("</kbd>"))
                    {
                        let close = if tag.value.starts_with("</") { "/" } else { "" };
                        marked.push_str(
                            text.get(copied..pos.start.offset)
                                .context(tr("按键标签范围无效"))?,
                        );
                        write!(marked, "<{close}kbd-{token:x}>")?;
                        copied = pos.end.offset;
                    }
                }
                Node::Text(t) => {
                    if let Some(p) = &t.position {
                        let start = p.start.offset;
                        for (span, emoji) in
                            live_markdown::inline::emojis(&text[start..p.end.offset])
                        {
                            marked.push_str(
                                text.get(copied..start + span.start)
                                    .context(tr("表情范围无效"))?,
                            );
                            marked.push_str(emoji);
                            copied = start + span.end;
                        }
                    }
                }
                Node::Definition(d) => {
                    lengths
                        .entry(&d.identifier)
                        .or_insert(d.url.len() + d.title.as_ref().map_or(0, String::len));
                }
                Node::LinkReference(r) => refs.push(&r.identifier),
                Node::ImageReference(r) => refs.push(&r.identifier),
                _ => {}
            }
            if let Some(children) = node.children() {
                nodes.extend(children.iter().rev());
            }
        }
        // Shared link definitions may amplify a short document on expansion.
        let mut budget = 8 * MAX_BYTES;
        for id in refs {
            budget = budget
                .checked_sub(*lengths.get(id).unwrap_or(&0))
                .context(tr("重复链接展开后超出导出上限"))?;
        }
    }
    let mut openings = String::from(r"<h[1-6]>");
    let text = if copied > 0 {
        marked.push_str(text.get(copied..).context(tr("表格范围无效"))?);
        write!(
            openings,
            r#"|<(th|td)(?: align="(?:left|center|right)")?>&lt;!--{token:x}:(left|center|right)--&gt;"#
        )?;
        write!(openings, r"|&lt;(/?)kbd-{token:x}&gt;")?;
        marked.as_str()
    } else {
        text
    };
    let body =
        markdown::to_html_with_options(text, &options).map_err(|e| anyhow::anyhow!("{e}"))?;
    let title = title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    writeln!(
        out,
        r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title}</title>
<style>{}</style></head><body><main>"#,
        include_str!("markdown_export/print.css")
    )?;
    // Raw HTML is escaped by markdown-rs. Only generated opening headings
    // match, so a title in a code block cannot consume an anchor.
    let mut offset = 0;
    let mut ids = ids.into_iter();
    for found in regex::Regex::new(&openings)?.captures_iter(&body) {
        let opening = found.get(0).unwrap();
        if let Some(close) = found.get(3) {
            out.write_all(&body.as_bytes()[offset..opening.start()])?;
            write!(out, "<{}kbd>", close.as_str())?;
            offset = opening.end();
            continue;
        }
        if let Some(tag) = found.get(1) {
            out.write_all(&body.as_bytes()[offset..opening.start()])?;
            write!(out, r#"<{} align="{}">"#, tag.as_str(), &found[2])?;
            offset = opening.end();
            continue;
        }
        let Some(id) = ids.next() else { continue };
        if id.is_empty() {
            continue;
        }
        let before_close = opening.end() - 1;
        out.write_all(&body.as_bytes()[offset..before_close])?;
        write!(out, r#" id="{}""#, id)?;
        offset = before_close;
    }
    out.write_all(&body.as_bytes()[offset..])?;
    writeln!(out, "\n</main></body></html>")?;
    Ok(())
}
