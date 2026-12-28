//! A file chosen explicitly by the user may be outside the project. Import
//! those files beside the note so preview never needs absolute file access.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Context as _, Result, ensure};
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};

pub(super) enum ImageData {
    File(PathBuf),
    Clipboard(gpui::Image),
}

fn is_image(path: &Path) -> bool {
    let ext = path.extension().unwrap_or_default();
    (media::supported(path) && !ext.eq_ignore_ascii_case("pdf")) || ext.eq_ignore_ascii_case("svg")
}

struct Attachment {
    path: PathBuf,
    imported: bool,
}
fn attach(root: &Path, doc: &Path, chosen: &Path) -> Result<Attachment> {
    let file = chosen.canonicalize().context(tr("无法读取所选图片"))?;
    ensure!(is_image(&file), tr("请选择支持的图片格式"));
    let name = file
        .file_name()
        .and_then(|s| s.to_str())
        .context(tr("图片文件名无效"))?;
    ensure!(
        !name.contains([':', '\\', '\r', '\n']),
        tr("请先修改图片文件名")
    );
    let local = file.strip_prefix(root).ok();
    let (base, path) = local.map_or(
        (file.parent().context(tr("图片路径无效"))?, Path::new(name)),
        |p| (root, p),
    );
    ensure!(
        path.to_str().is_some() && navigation::SourceId::project(base, path).is_ok(),
        tr("图片不在可预览目录")
    );
    let bytes = alula_code::read_file_bytes(base, path, 16 * 1024 * 1024)
        .context(tr("图片不可读或超过 16 MiB"))?;
    embeds::decode_file(path, &bytes).context(tr("无法预览该图片"))?;
    if let Some(relative) = local {
        return Ok(Attachment {
            path: relative.to_owned(),
            imported: false,
        });
    }
    store(root, doc, name, &bytes)
}

fn attach_image(root: &Path, doc: &Path, input: ImageData) -> Result<Attachment> {
    match input {
        ImageData::File(path) => attach(root, doc, &path),
        ImageData::Clipboard(image) => {
            use gpui::ImageFormat::*;
            let name = match image.format {
                Png => "image.png",
                Jpeg => "image.jpg",
                Gif => "image.gif",
                Webp => "image.webp",
                Bmp => "image.bmp",
                Tiff => "image.tiff",
                Svg => "image.svg",
            };
            ensure!(image.bytes.len() <= 16 * 1024 * 1024, tr("图片超过 16 MiB"));
            embeds::decode_file(Path::new(name), &image.bytes).context(tr("剪贴板图片无法读取"))?;
            store(root, doc, name, &image.bytes)
        }
    }
}

fn store(root: &Path, doc: &Path, name: &str, bytes: &[u8]) -> Result<Attachment> {
    let (stem, ext) = name.rsplit_once('.').context(tr("图片扩展名无效"))?;
    let dir = doc.parent().context(tr("文档目录无效"))?;
    for i in 1..=999 {
        let path = if i == 1 {
            dir.join(name)
        } else {
            dir.join(format!("{stem}-{i}.{ext}"))
        };
        match alula_code::create_project_file_with_bytes(root, &path, bytes) {
            Ok(()) => {
                return Ok(Attachment {
                    path,
                    imported: true,
                });
            }
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == std::io::ErrorKind::AlreadyExists) =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    anyhow::bail!(tr("目录内同名文件过多"))
}

fn relative_url(doc: &Path, image: &Path) -> String {
    let dir = doc.parent().unwrap_or(Path::new(""));
    let shared = dir
        .iter()
        .zip(image.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts = vec![".."; dir.iter().count() - shared];
    parts.extend(image.iter().skip(shared).map(|p| p.to_str().unwrap()));
    const SPECIAL: &AsciiSet = &CONTROLS
        .add(b' ')
        .add(b'%')
        .add(b'#')
        .add(b'?')
        .add(b'(')
        .add(b')')
        .add(b'<')
        .add(b'>')
        .add(b'|')
        .add(b'"')
        .add(b'&');
    let path = parts.join("/");
    utf8_percent_encode(&path, SPECIAL).to_string()
}

pub(super) fn markup(alt: &str, url: &str) -> String {
    let url = url
        .replace(' ', "%20")
        .replace('(', "%28")
        .replace(')', "%29")
        .replace('|', "%7C");
    let alt = alt
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace('|', "\\|");
    format!("![{alt}]({url})")
}

impl Workspace {
    // A new image owns a source line, including when inserted between words.
    // In a table a newline would split the row, so use the cell's break syntax.
    pub(super) fn image_lines(
        &self,
        text: &str,
        range: &mut Range<usize>,
        images: &[String],
    ) -> String {
        let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let line = text[start..].split(['\r', '\n']).next().unwrap_or_default();
        let left = text[start..range.start].trim_start_matches('\u{feff}');
        let parsed;
        let doc = if self.rendered.is_some() && self.tools.live_task.is_none() {
            self.tools.live.as_deref()
        } else if line.contains('|') {
            parsed = Document::parse(text);
            Some(&parsed)
        } else {
            None
        };
        if let Some(blocks) = doc.map(|d| &d.blocks) {
            if let Some(rows) = blocks.projection(start) {
                let mut insert = images.join("<br>");
                if let Some(part) =
                    rows.0.iter().flatten().find(|part| {
                        start + part.start <= range.start && range.end <= start + part.end
                    })
                {
                    if start + part.start < range.start {
                        insert.insert_str(0, "<br>");
                    }
                    if range.end < start + part.end {
                        insert.push_str("<br>");
                    }
                }
                return insert;
            }
            if blocks.code_fence(start).is_some() {
                return images.join(" ");
            }
        }
        let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let mut continuation = nl.to_owned();
        let mut has_text = !left.trim().is_empty();
        if let Some(prefix) = lists::PREFIX.captures(left) {
            continuation.push_str(&prefix["quotes"]);
            continuation.push_str(&prefix["indent"]);
            if let Some(marker) = prefix.name("marker")
                && !prefix["gap"].is_empty()
                && doc.is_none_or(|d| d.blocks.item_or_quote(start) == Some(true))
            {
                continuation.push_str(&" ".repeat(marker.len() + prefix["gap"].len()));
                has_text = prefix[0].len() < left.len();
            } else if !prefix["quotes"].is_empty() {
                has_text = prefix[0].len() < left.len();
            }
        }
        let mut insert = String::new();
        if has_text {
            insert.push_str(&continuation);
        }
        insert.push_str(&images.join(&continuation));
        // Reuse an existing line ending in this undo step. The resulting
        // caret is at the next line, leaving the following paragraph intact.
        let rest = &text[range.end..];
        if let Some(ending) = ["\r\n", "\n"].into_iter().find(|end| rest.starts_with(end)) {
            range.end += ending.len();
            insert.push_str(ending);
        } else {
            insert.push_str(&continuation);
        }
        insert
    }

    pub(super) fn choose_image(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_image_prompt(None, w, cx)
    }

    pub(in crate::ui) fn paste_image(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_edit_markdown_text(cx) || !self.reader.read(cx).focus_handle(cx).is_focused(w)
        {
            return;
        }
        #[cfg(not(test))]
        {
            let files = alula_platform::desktop::pasted_files();
            if !files.is_empty() {
                if files.iter().all(|p| is_image(p)) {
                    cx.stop_propagation();
                    self.insert_images(
                        Some(files.into_iter().map(ImageData::File).collect()),
                        None,
                        w,
                        cx,
                    );
                }
                return;
            }
        }
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let images = item
            .into_entries()
            .filter_map(|entry| match entry {
                ClipboardEntry::Image(image) => Some(ImageData::Clipboard(image)),
                _ => None,
            })
            .collect::<Vec<_>>();
        if !images.is_empty() {
            cx.stop_propagation();
            self.insert_images(Some(images), None, w, cx);
        }
    }

    pub(in crate::ui) fn drop_images(
        &mut self,
        paths: &[PathBuf],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if paths.is_empty()
            || !self.can_edit_markdown_text(cx)
            || !paths.iter().all(|p| is_image(p))
        {
            return false;
        }
        let at = self
            .reader
            .read(cx)
            .index_for_mouse_position(w.mouse_position());
        let images = paths.iter().cloned().map(ImageData::File).collect();
        self.insert_images(Some(images), Some(at), w, cx);
        true
    }

    pub(super) fn insert_images(
        &mut self,
        images: Option<Vec<ImageData>>,
        at: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit_markdown_text(cx) {
            return;
        }
        let Some(embeds::Base { source, .. }) = self.markdown_base() else {
            return;
        };
        let Some(doc) = source.git_path().map(Path::to_owned) else {
            return;
        };
        let root = source.root().to_owned();
        let key = self.session.key();
        let text = self.reader.read(cx).value();
        let selection = self.source_selection(w, cx);
        let editing = self
            .tools
            .image_prompt
            .take()
            .and_then(|panel| panel.target);
        let mut range = editing.as_ref().map_or_else(
            || at.map_or_else(|| selection.clone(), |index| index..index),
            |t| t.range.clone(),
        );
        #[cfg(not(test))]
        let multiple = editing.is_none();
        if !text.is_char_boundary(range.end) {
            return;
        }
        if text[range.clone()].contains(['\n', '\r']) {
            self.status = tr("请选择单行文字作为图片说明").into();
            cx.notify();
            return;
        }
        let selected = if let Some(images) = images {
            Task::ready(Ok(Some(images)))
        } else {
            #[cfg(not(test))]
            {
                let paths = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple,
                    prompt: Some(tr("插入图片").into()),
                });
                cx.spawn(async move |_, _| {
                    paths
                        .await?
                        .map(|p| p.map(|paths| paths.into_iter().map(ImageData::File).collect()))
                })
            }
            #[cfg(test)]
            {
                let picked = self.image_choice.take().expect("missing image choice");
                Task::ready(Ok(picked.map(|p| vec![ImageData::File(p)])))
            }
        };
        cx.spawn_in(w, async move |weak, cx| {
            let choice: Result<Option<Vec<ImageData>>> = selected.await;
            let result = match choice {
                Ok(Some(images)) => {
                    if !weak
                        .update_in(cx, |s, _, cx| {
                            s.session.accepts(&key)
                                && s.can_edit_markdown_text(cx)
                                && s.reader.read(cx).value() == text
                        })
                        .unwrap_or(false)
                    {
                        return;
                    }
                    let document = doc.clone();
                    let prepared = cx
                        .background_executor()
                        .spawn(async move {
                            images
                                .into_iter()
                                .map(|image| attach_image(&root, &document, image))
                                .collect::<Vec<_>>()
                        })
                        .await;
                    Ok(Some(prepared))
                }
                other => other.map(|_| None),
            };
            let _ = weak.update_in(cx, |s, w, cx| {
                if !s.session.accepts(&key) || !s.can_edit_markdown_text(cx) {
                    return;
                }
                s.reader.update(cx, |r, cx| r.focus(w, cx));
                let prepared = match result {
                    Ok(Some(a)) => a,
                    Ok(None) => return,
                    Err(e) => {
                        s.status = tf!("插入图片失败 · {e}", "Failed to insert image · {e}");
                        cx.notify();
                        return;
                    }
                };
                let mut attachments = Vec::new();
                let mut error = None;
                for item in prepared {
                    match item {
                        Ok(image) => attachments.push(image),
                        Err(err) => error = Some(err),
                    }
                }
                if attachments.iter().any(|a| a.imported) {
                    // Discard directory snapshots that predate the import.
                    s.stop_automatic_refresh();
                    s.read_snapshot(true, cx);
                }
                if s.reader.read(cx).value() != text || s.source_selection(w, cx) != selection {
                    s.status = tr("插入位置已改变，请重新选择图片").into();
                    cx.notify();
                    return;
                }
                if !attachments.is_empty() {
                    let mut links = attachments
                        .iter()
                        .enumerate()
                        .map(|(i, a)| {
                            let url = relative_url(&doc, &a.path);
                            if let Some(target) = &editing {
                                return target.markup(&text, &url, None);
                            }
                            let alt = if i == 0 && !range.is_empty() {
                                &text[range.clone()]
                            } else {
                                a.path.file_stem().unwrap().to_str().unwrap()
                            };
                            markup(alt, &url)
                        })
                        .collect::<Vec<_>>();
                    let insert = if editing.is_some() {
                        links.remove(0)
                    } else {
                        s.image_lines(&text, &mut range, &links)
                    };
                    s.replace_markdown_text(range, &insert, w, cx);
                }
                s.status = match error {
                    Some(e) if attachments.is_empty() => {
                        tf!("插入图片失败 · {e}", "Failed to insert image · {e}")
                    }
                    Some(e) => tf!(
                        "已插入 {} 张，部分图片无法插入 · {e}",
                        "Images inserted: {}. Some failed · {e}",
                        attachments.len()
                    ),
                    None if attachments.len() == 1 && attachments[0].imported => {
                        tf!(
                            "已复制图片到 {}",
                            "Copied image to {}",
                            attachments[0].path.display()
                        )
                    }
                    None => tf!("已插入 {} 张图片", "Images inserted: {}", attachments.len()),
                };
                cx.notify();
            });
        })
        .detach();
    }
}
