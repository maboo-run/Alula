use super::*;
use alula_platform::i18n::tr;
pub(super) use alula_platform::preview::{decode, supported};
use anyhow::Result;
use live_markdown::{embeds, typography};

pub(super) struct Picture {
    pub image: Arc<RenderImage>,
    pub page: usize,
    pub pages: usize,
    pub loading: bool,
}
pub fn load(source: &navigation::SourceId, page: usize, preview: bool) -> Result<Picture> {
    let bytes = alula_code::read_file_bytes(source.root(), source.path(), 128 * 1024 * 1024)?;
    let edge = if preview { 1024 } else { 2048 };
    let (pixels, pages) = decode(
        &bytes,
        source
            .path()
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")),
        page,
        edge,
    )?;
    let image = Arc::new(RenderImage::new([image::Frame::new(pixels)]));
    Ok(Picture {
        image,
        page,
        pages,
        loading: false,
    })
}

impl Picture {
    pub fn view(&self) -> AnyElement {
        div()
            .size_full()
            .p_2()
            .debug_selector(|| "picture".into())
            .child(
                img(self.image.clone())
                    .object_fit(ObjectFit::Contain)
                    .size_full(),
            )
            .into_any_element()
    }
}
impl Workspace {
    pub(super) fn change_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some(source) = self
            .selected
            .as_ref()
            .and_then(|p| self.reading.sources.get(p))
            .cloned()
        else {
            return;
        };
        let Some(pic) = &mut self.picture else { return };
        if pic.loading || !(1..=pic.pages).contains(&page) {
            return;
        }
        pic.loading = true;
        let tx = self.sender.clone();
        let key = self.session.key();
        std::thread::spawn(move || {
            let _ = tx.send(Response::Picture(key, load(&source, page, false)));
        });
        cx.notify()
    }
    pub(super) fn media_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut bar = div().flex().items_center().gap_1();
        if let Some(pic) = &self.picture {
            let page = pic.page;
            if pic.pages > 1 {
                bar = bar
                    .child(
                        Button::new("prev-page")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronLeft)
                            .tooltip(tr("上一页"))
                            .disabled(pic.loading || page == 1)
                            .on_click(cx.listener(move |s, _, _, cx| s.change_page(page - 1, cx))),
                    )
                    .child(div().text_xs().child(format!("{page} / {}", pic.pages)))
                    .child(
                        Button::new("next-page")
                            .debug_selector(|| "next-page".into())
                            .small()
                            .ghost()
                            .icon(IconName::ChevronRight)
                            .tooltip(tr("下一页"))
                            .disabled(pic.loading || page == pic.pages)
                            .on_click(cx.listener(move |s, _, _, cx| s.change_page(page + 1, cx))),
                    );
            }
        } else if self.content_loaded
            && (self.page == Page::Code || self.preview_left.is_some())
            && !self.editing_conflict
            && self.selected.as_deref().is_some_and(markdown)
        {
            if self.page == Page::Code {
                bar = bar.child(self.markdown_export_button(cx));
                bar = bar.child(
                    content::state_button("markdown-split", self.tools.split.is_some(), cx)
                        .small()
                        .icon(IconName::PanelRight)
                        .tooltip(if self.tools.split.is_some() {
                            tr("返回单栏")
                        } else {
                            tr("源码和预览同步分栏")
                        })
                        .on_click(cx.listener(|s, _, w, cx| s.toggle_markdown_split(w, cx))),
                );
            }
            bar = bar.child(
                Button::new("markdown-toggle")
                    .debug_selector(|| "markdown-toggle".into())
                    .small()
                    .ghost()
                    .label(if self.rendered.is_some() {
                        tr("源码")
                    } else if self.tools.editing {
                        tr("实时渲染")
                    } else {
                        tr("预览")
                    })
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.tools.split = None;
                        if s.rendered.take().is_none() {
                            let text = s.reader.read(cx).value();
                            s.rendered = Some(Format::from(&s.settings).for_page(&text, s.page));
                            s.file_find_visible = false;
                            if !s.tools.editing {
                                s.focus.focus(w);
                            }
                        }
                        if s.tools.editing {
                            s.reader.update(cx, |r, cx| r.focus(w, cx));
                        }
                        if s.page == Page::Code
                            && let Some(path) = &s.selected
                        {
                            s.reading
                                .tabs
                                .markdown_modes
                                .insert(path.clone(), s.rendered.is_some());
                        }
                        cx.notify()
                    })),
            );
        }
        bar.into_any_element()
    }
}
pub fn markdown(path: &Path) -> bool {
    alula_code::LanguageId::detect(path) == alula_code::LanguageId::Markdown
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Format {
    numbered: bool,
    breaks: bool,
}
impl From<&Settings> for Format {
    fn from(p: &Settings) -> Self {
        Self {
            numbered: p.markdown_numbered,
            breaks: p.markdown_strict_breaks,
        }
    }
}
impl Workspace {
    pub(super) fn show_numbers(&self, path: Option<&Path>) -> bool {
        !self.settings.hide_line_numbers
            && (self.settings.markdown_line_numbers || !path.is_some_and(markdown))
    }
    pub(super) fn reformat_markdown(&mut self, cx: &App) {
        let format = Format::from(&self.settings);
        if self.rendered.is_some() {
            self.rendered = Some(format.for_page(&self.reader.read(cx).value(), self.page));
        }
        for draft in self
            .tools
            .drafts
            .values_mut()
            .filter(|d| d.rendered.is_some())
        {
            draft.rendered = Some(format.for_page(&draft.text, Page::Code));
        }
    }
}

#[derive(Default, Clone, Debug)]
pub(super) struct Rendered {
    text: SharedString,
    images: Arc<Vec<embeds::Picture>>,
    revision: u64,
}

impl std::ops::Deref for Rendered {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}
impl AsRef<str> for Rendered {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

impl Workspace {
    pub(super) fn markdown_base(&self) -> Option<embeds::Base> {
        if self.page != Page::Code || self.preview_left.is_some() {
            return None;
        }
        let source = self.reading.sources.get(self.selected.as_ref()?)?;
        Some(embeds::Base {
            source: source.clone(),
            generation: self.session.key().generation,
            remote: self.settings.markdown_remote_images && source.git_path().is_some(),
        })
    }
}

impl Format {
    // For a large editable document, the presence of Rendered only selects
    // the live view. Building a second TextView string here would parse the
    // entire file twice and block the UI on mode changes. Search and Git
    // snapshots still need the actual static rendering.
    pub(super) fn for_page(self, text: &str, page: Page) -> Rendered {
        if page == Page::Code && text.len() >= live_markdown::ASYNC_THRESHOLD {
            Rendered::default()
        } else {
            self.render(text)
        }
    }
    pub fn render(self, text: &str) -> Rendered {
        use markdown::mdast::Node;
        fn collect(
            node: &Node,
            spans: &mut Vec<(usize, usize, String)>,
            format: Format,
            levels: &mut [usize; 6],
            text: &str,
            defs: &embeds::Definitions,
            images: &mut Vec<embeds::Picture>,
        ) {
            // Link labels and image slots use the already collected definitions.
            // Never forward the raw destination rows to a Git/search TextView.
            if let Node::Definition(d) = node
                && let Some(pos) = &d.position
            {
                spans.push((pos.start.offset, pos.end.offset, String::new()));
                return;
            }
            if format.numbered
                && let Node::Heading(heading) = node
                && let Some(pos) = heading.children.first().and_then(Node::position)
            {
                spans.push((
                    pos.start.offset,
                    pos.start.offset,
                    typography::number(levels, heading.depth),
                ));
            }
            if let Node::Text(_) = node
                && let Some(pos) = node.position()
            {
                let start = pos.start.offset;
                let raw = &text[start..pos.end.offset];
                let base = spans.len();
                spans.extend(
                    live_markdown::inline::emojis(raw)
                        .map(|(r, value)| (start + r.start, start + r.end, value.to_owned())),
                );
                for (offset, _) in raw.match_indices('\n') {
                    let i = start + offset;
                    let left = if offset > 0 && raw.as_bytes()[offset - 1] == b'\r' {
                        i - 1
                    } else {
                        i
                    };
                    // Entities preserve the boundary when the viewer parses the adjusted document.
                    spans.push((
                        left,
                        i + 1,
                        if format.breaks { "&#10;" } else { "&#32;" }.to_string(),
                    ));
                }
                spans[base..].sort_by_key(|s| s.0);
            }
            if matches!(
                node,
                Node::Image(_) | Node::ImageReference(_) | Node::Html(_)
            ) {
                for piece in embeds::pieces(node, text, defs) {
                    let range = piece.range;
                    let mut label = embeds::reader(piece.part, &text[range.clone()], images);
                    if label.starts_with("\n\n")
                        && (range.start == 0 || text[..range.start].ends_with('\n'))
                    {
                        label.drain(..2);
                    }
                    if label.ends_with("\n\n")
                        && (range.end == text.len() || text[range.end..].starts_with(['\r', '\n']))
                    {
                        label.truncate(label.len() - 2);
                    }
                    spans.push((range.start, range.end, label));
                }
                return;
            }
            if matches!(node,Node::Link(l) if !l.url.starts_with("https://") && !l.url.starts_with("http://"))
                || matches!(node, Node::LinkReference(_))
            {
                if let Some(p) = node.position() {
                    let label = node.to_string();
                    let label = label.replace(['[', ']', '<', '>'], "");
                    spans.push((p.start.offset, p.end.offset, format!("⟦{label}⟧")));
                }
            } else if let Some(nodes) = node.children() {
                for child in nodes {
                    collect(child, spans, format, levels, text, defs, images);
                }
            }
        }
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let Ok(ast) = markdown::to_mdast(text, &live_markdown::options()) else {
            return Rendered {
                text: tr("无法解析，请切换到源码").into(),
                ..Default::default()
            };
        };
        let mut spans = vec![];
        let mut images = vec![];
        collect(
            &ast,
            &mut spans,
            self,
            &mut [0; 6],
            text,
            &embeds::definitions(&ast),
            &mut images,
        );
        let mut out = String::new();
        let mut offset = 0;
        for (start, end, label) in spans {
            out.push_str(&text[offset..start]);
            out.push_str(&label);
            offset = end;
        }
        out.push_str(&text[offset..]);
        static REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Rendered {
            revision: REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            text: out.into(),
            images: Arc::new(images),
        }
    }
}
#[cfg(test)]
thread_local! {
    // Observe the renderer's heading layout, not just the preview container.
    pub(super) static HEADING: std::cell::Cell<Option<(u8, Pixels)>> = const { std::cell::Cell::new(None) };
}

#[derive(IntoElement)]
pub(super) struct Markdown {
    view: WeakEntity<Workspace>,
    text: Rendered,
    base: Option<embeds::Base>,
    id: &'static str,
    paint: markdown_style::Paint,
    column_width: Option<Pixels>,
    leading: f32,
    font: Option<String>,
    size: Pixels,
}

impl Markdown {
    pub(super) fn new(
        text: &Rendered,
        settings: &Settings,
        search: bool,
        base: Option<embeds::Base>,
        cx: &Context<Workspace>,
    ) -> Self {
        Self {
            view: cx.weak_entity(),
            text: text.clone(),
            base,
            id: if search {
                "search-markdown"
            } else {
                "markdown"
            },
            paint: markdown_style::Paint::new(settings, cx),
            column_width: typography::column_width(settings),
            leading: typography::leading(settings),
            font: settings.markdown_font.clone(),
            size: px(settings.markdown_size.clamp(12, 24) as f32),
        }
    }
}

impl RenderOnce for Markdown {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_component::text::{TextView, TextViewStyle};
        let id = self.id;
        let view = self.view.entity_id();
        let images = self.text.images;
        // TextView caches parsed nodes and style callbacks by element ID.
        // Keep a resolver alive only for its own document and revision.
        let view_id = if images.is_empty() {
            SharedString::from(id)
        } else {
            format!(
                "{id}-{}-{:?}",
                self.text.revision,
                self.base.as_ref().map(|b| (b.generation, b.remote))
            )
            .into()
        };
        let style = TextViewStyle {
            source_line_height: Some(self.size * self.leading),
            normalized_html: true,
            image_preview: Some(Arc::new(move |url, block, w, cx| {
                let pic = url
                    .strip_prefix("alula-")
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|i| images.get(i).map(|pic| (i, pic)));
                live_markdown::figures::preview_image(
                    self.view.clone(),
                    pic,
                    self.base.as_ref(),
                    block,
                    self.size,
                    w,
                    cx,
                )
            })),
            paragraph_gap: rems(self.size / w.rem_size() * 0.5),
            heading_base_font_size: self.size,
            heading_font_size: Some(Arc::new(|level, base| {
                let size = base * typography::heading_scale(level);
                #[cfg(test)]
                HEADING.set(Some((level, size)));
                size
            })),
            highlight_theme: cx.theme().highlight_theme.clone(),
            code_block: live_markdown::panel::Panel::new(cx.theme().is_dark()).preview(self.size),
            code_preview: Some(live_markdown::figures::preview),
            code_styles: Some(live_markdown::syntax::styles),
            ..Default::default()
        };
        let text = TextView::markdown(view_id, self.text.text, w, cx)
            .code_block_actions(|block, _, _| live_markdown::panel::copy_button(block.code(), None))
            .style(style)
            .selectable(true)
            .scrollable(true)
            .show_scrollbar(false);
        let list = text.scroll_handle(cx);
        let leading = self.size * self.leading;
        let track_id = if id == "search-markdown" {
            "search-markdown-scrollbar"
        } else {
            "markdown-scrollbar"
        };
        div()
            .id(id)
            .relative()
            .debug_selector(|| id.into())
            .size_full()
            .flex()
            .justify_center()
            .bg(self.paint.paper)
            .text_color(self.paint.text)
            .text_size(self.size)
            .when_some(self.font, |d, font| d.font_family(font))
            .line_height(leading)
            .overflow_hidden()
            .p_4()
            .px(px(typography::MARGIN))
            .child(
                div()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .debug_selector(|| format!("{id}-column"))
                    .when_some(self.column_width, |d, width| d.max_w(width))
                    .child(text),
            )
            .child(markdown_scroll::preview_track(
                list.clone(),
                leading,
                track_id,
            ))
            .on_scroll_wheel(move |e, _, cx| {
                if !list.viewport_bounds().contains(&e.position) {
                    list.scroll_by(-e.delta.pixel_delta(leading).y);
                    cx.notify(view);
                }
            })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn alula_embed_reader_normalizes_html() {
        let preview = super::Format::default().render("<h2>中文</h2>\n<p>普通<strong>粗<em>斜</em></strong><br/>另行</p>\n\n<script>alert(1)</script>\n\n`<img src=x>`");
        assert!(preview.contains("## 中文") && preview.contains("普通<b>粗<i>斜</i></b>&#10;另行"));
        assert!(!preview.contains("alert(1)") && preview.contains("`<img src=x>`"));
        assert!(preview.images.is_empty());
    }
    #[test]
    fn markdown_new_snapshot_retains_editor_line_boundaries() {
        let prefs = super::Settings::default();
        let body =
            super::Format::from(&prefs).render("首行\r\n次行\n\n强制\\\n换行\n\n    a\n    b");
        assert!(body.contains("首行&#10;次行"));
        assert!(body.contains("强制\\\n换行") && body.contains("    a\n    b"));
    }
    #[test]
    fn heading_numbers_and_breaks_only_affect_prose() {
        let s = "# A\n\n## B\n\n正文\r\n换行\n\n```\n# sample\nx\n```\n\n# C";
        let body = super::Format {
            numbered: true,
            breaks: true,
        }
        .render(s);
        assert!(body.contains("1　A") && body.contains("1.1　B") && body.contains("2　C"));
        let prose = |input: &str| {
            markdown::to_mdast(input, &markdown::ParseOptions::gfm())
                .unwrap()
                .to_string()
        };
        assert!(prose(&body).contains("正文\n换行"));
        assert!(prose(&super::Format::default().render(s)).contains("正文 换行"));
        assert!(body.contains("正文&#10;换行") && body.contains("# sample\nx"));
    }
    #[test]
    fn markdown_ux_static_snapshot_keeps_reference_targets_private() {
        let body = super::Format::default().render(
            "[站点][site] · [定位][anchor] · ![示例图][img]\n\n[site]: https://example.org\n[anchor]: #标题\n[img]: assets/pic.png\n\n# 标题\n\n```md\n[例]: https://example.com\n```",
        );
        assert!(body.contains("⟦站点⟧") && body.contains("⟦定位⟧") && body.contains("# 标题"));
        assert_eq!(body.images[0].alt, "示例图");
        assert!(body.contains("[例]: https://example.com"));
        assert!(
            !body.contains("example.org")
                && !body.contains("[anchor]:")
                && !body.contains("assets/pic.png")
        );
    }

    #[test]
    fn markdown_keeps_code_examples_and_isolates_embeds() {
        assert_eq!(
            super::Format::default().render("\u{feff}# Title").as_ref(),
            "# Title"
        );
        let body = super::Format::default().render(
            "# 示例\n\n![文档](https://invalid/remote.png)\n\n[本地](file:///private/data)\n\n<img src=\"other.png\">\n\n~~~\n![literal](example.jpg)\n~~~",
        );
        assert!(body.contains("# 示例") && body.images[0].alt == "文档" && body.contains("本地"));
        assert!(body.contains("![literal](example.jpg)"));
        assert!(
            !body.contains("remote.png") && !body.contains("file:") && !body.contains("other.png")
        );
    }
}
