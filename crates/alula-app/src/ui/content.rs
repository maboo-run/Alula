use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;

use image::AnimationDecoder;
use std::sync::OnceLock;

const BRAND_PNG: &[u8] = include_bytes!("../../../../resources/alula.png");

// Decode once at source resolution. The tile occupies the central 3/4.
// On About, leave two more source pixels inside the rim so linear filtering
// never mixes the translucent black WebP shadow into the white tile.
fn logo_tile(source: &image::RgbaImage, trim: u32) -> Arc<RenderImage> {
    let inset = source.width() / 8 + trim;
    let side = source.width() - 2 * inset;
    let mut tile = image::imageops::crop_imm(source, inset, inset, side, side).to_image();
    for pixel in tile.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(tile)]))
}

fn static_tile(trim: u32) -> Arc<RenderImage> {
    let logo = image::load_from_memory(BRAND_PNG)
        .expect("bundled logo")
        .into_rgba8();
    logo_tile(&logo, trim)
}

pub(super) fn about_frame(elapsed: Option<Duration>) -> (usize, Arc<RenderImage>) {
    type Frames = Vec<(Duration, Arc<RenderImage>)>;
    static ANIMATION: OnceLock<Frames> = OnceLock::new();
    static STILL: OnceLock<Arc<RenderImage>> = OnceLock::new();
    const TRIM: u32 = 2;
    let Some(elapsed) = elapsed else {
        return (0, STILL.get_or_init(|| static_tile(TRIM)).clone());
    };
    let frames = ANIMATION.get_or_init(|| {
        let bytes = include_bytes!("../../../../resources/alula.webp");
        let mut end = Duration::ZERO;
        let decoder = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(bytes))
            .expect("bundled logo");
        decoder
            .into_frames()
            .map(|frame| {
                let frame = frame.expect("bundled logo frame");
                end += Duration::from(frame.delay());
                (end, logo_tile(frame.buffer(), TRIM))
            })
            .collect()
    });
    let cycle = frames.last().unwrap().0.as_millis();
    let time = elapsed.as_millis() % cycle;
    let index = frames.partition_point(|(end, _)| end.as_millis() <= time);
    (index, frames[index].1.clone())
}

fn project_mark() -> impl IntoElement {
    static MARK: OnceLock<Arc<RenderImage>> = OnceLock::new();
    div()
        .debug_selector(|| "alula-logo".into())
        .size(px(84.))
        .flex_shrink_0()
        .child(
            canvas(
                |_, _, _| (),
                |bounds, _, w, cx| {
                    let mark = MARK.get_or_init(|| {
                        Image::from_bytes(ImageFormat::Png, BRAND_PNG.to_vec())
                            .to_image_data(cx.svg_renderer())
                            .expect("bundled logo")
                    });
                    let _ = w.paint_image(bounds, Default::default(), mark.clone(), 0, false);
                },
            )
            .size_full(),
        )
}

fn welcome_mark() -> impl IntoElement {
    static TILE: OnceLock<Arc<RenderImage>> = OnceLock::new();
    let tile = TILE.get_or_init(|| static_tile(0));
    div()
        .debug_selector(|| "alula-logo".into())
        .size(px(56.))
        .flex_shrink_0()
        .rounded(px(13.))
        .shadow_sm()
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, _| {
                    let _ = w.paint_image(bounds, px(13.).into(), tile.clone(), 0, false);
                },
            )
            .size_full(),
        )
}

pub(super) fn status_bar(cx: &App) -> Div {
    div()
        .h(px(28.))
        .px_3()
        .flex()
        .items_center()
        .border_t_1()
        .border_color(cx.theme().border)
        .text_xs()
        .text_color(cx.theme().muted_foreground)
}

pub(super) fn state_button(id: &'static str, active: bool, cx: &App) -> Button {
    Button::new(id)
        .debug_selector(move || id.into())
        .ghost()
        .rounded(px(12.))
        .selected(active)
        .when(active, |b| {
            b.custom(
                gpui_component::button::ButtonCustomVariant::new(cx)
                    .foreground(cx.theme().primary)
                    .active(cx.theme().primary.opacity(0.14)),
            )
        })
}

impl Workspace {
    pub(super) fn about_logo(&self) -> impl IntoElement {
        let radius = px(15.);
        let start = (!self.settings.reduced_motion && !alula_platform::prefers_reduced_motion())
            .then_some(self.about_started);
        div()
            .debug_selector(|| "alula-logo".into())
            .size(px(84.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .debug_selector(|| "about-logo-tile".into())
                    .size(px(64.))
                    .rounded(radius)
                    .shadow_sm()
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, w, cx| {
                                let elapsed = start.map(|t| {
                                    cx.background_executor().now().saturating_duration_since(t)
                                });
                                let (_index, frame) = about_frame(elapsed);
                                let painted = w.paint_image(bounds, radius.into(), frame, 0, false);
                                #[cfg(test)]
                                if painted.is_ok()
                                    && bounds.size.width > px(0.)
                                    && bounds.size.height > px(0.)
                                {
                                    LOGO_FRAME.set(start.map(|_| _index));
                                }
                                if painted.is_ok() && start.is_some() {
                                    w.request_animation_frame();
                                }
                            },
                        )
                        .size_full(),
                    ),
            )
    }

    fn project_guide(&self, name: String, detail: String, cx: &mut Context<Self>) -> AnyElement {
        let keycap = |action: &str| {
            let key = if action == "implementation"
                && let Some(pointer) = self.shortcut_runtime.pointer_hint(action)
            {
                pointer
            } else {
                self.shortcut_runtime.hint(action, "").trim().to_owned()
            };
            (!key.is_empty()).then(|| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .px_2()
                    .py(px(2.))
                    .rounded_md()
                    .bg(cx.theme().foreground.opacity(0.055))
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_color(cx.theme().foreground)
                    .child(key)
            })
        };
        let card = |id: &'static str, label: &'static str, icon: gpui_component::Icon| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .h(px(34.))
                .px_2()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .cursor_pointer()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .hover(|d| {
                    d.bg(cx.theme().primary.opacity(0.07))
                        .border_color(cx.theme().primary.opacity(0.35))
                })
                .active(|d| d.bg(cx.theme().primary.opacity(0.12)))
                .child(icon.small().text_color(cx.theme().primary))
                .child(div().flex_1().min_w_0().truncate().child(label))
        };
        let actions = div()
            .debug_selector(|| "start-card".into())
            .flex()
            .flex_col()
            .gap_2()
            .child(
                card(
                    "start-quick",
                    tr("快速打开文件"),
                    gpui_component::Icon::new(IconName::File),
                )
                .children(keycap("quickOpen"))
                .on_click(cx.listener(|s, _, w, cx| s.show_quick_open(w, cx))),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        card(
                            "start-search",
                            tr("全局搜索"),
                            gpui_component::Icon::new(IconName::Search),
                        )
                        .flex_1()
                        .children(keycap("search"))
                        .on_click(
                            cx.listener(|s, _, w, cx| s.show_overlay(Overlay::Search, w, cx)),
                        ),
                    )
                    .when(self.snapshot.is_some(), |d| {
                        d.child(
                            card("start-git", tr("查看 Git 改动"), compare_icon())
                                .w(px(155.))
                                .max_w(relative(0.43))
                                .on_click(cx.listener(|s, _, _, cx| s.nav(Page::Changes, cx))),
                        )
                    }),
            );
        let (caption, shortcuts) = if self.plain_folder {
            (
                tr("打开文本文件后"),
                [
                    ("start-find", tr("文件内查找"), "find"),
                    ("start-go-line", tr("跳转行号"), "goLine"),
                ],
            )
        } else {
            (
                tr("在代码符号上"),
                [
                    ("start-declaration", tr("跳转声明"), "declaration"),
                    ("start-implementation", tr("跳转实现"), "implementation"),
                ],
            )
        };
        let tips = shortcuts
            .into_iter()
            .filter_map(|(id, label, action)| {
                let binding = keycap(action)?;
                Some(
                    div()
                        .debug_selector(move || id.into())
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .child(div().flex_1().min_w_0().truncate().child(label))
                        .child(binding),
                )
            })
            .collect::<Vec<_>>();
        div()
            .id("project-guide")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .w(px(456.))
                    .max_w_full()
                    .p_4()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .debug_selector(|| "start-watermark".into())
                                    .flex_shrink_0()
                                    .opacity(0.25)
                                    .child(project_mark()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate()
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .truncate()
                                            .child(detail),
                                    ),
                            ),
                    )
                    .child(actions)
                    .when(!tips.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .px_3()
                                .pt_3()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(caption),
                                )
                                .children(tips),
                        )
                    }),
            )
            .child(div().flex_1())
            .into_any_element()
    }

    fn welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let recent = &self.settings.recent_projects;
        let header = div()
            .flex()
            .items_center()
            .gap_4()
            .child(welcome_mark())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .debug_selector(|| "start-title".into())
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Alula"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .truncate()
                            .text_color(muted)
                            .child(tr("本地文件与 Git 仓库")),
                    ),
            );
        let card =
            div()
                .debug_selector(|| "start-card".into())
                .w(px(448.))
                .max_w_full()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .p_5()
                .child(header)
                .child(
                    action_button("start-open")
                        .debug_selector(|| "start-open".into())
                        .primary()
                        .w_full()
                        .mt_4()
                        .h(px(32.))
                        .icon(IconName::FolderOpen)
                        .label(
                            self.shortcut_runtime
                                .hint("addRepository", tr("打开文件夹或文件")),
                        )
                        .on_click(cx.listener(|s, _, w, cx| s.choose_repository(w, cx))),
                )
                .child(
                    div()
                        .mt_2()
                        .text_xs()
                        .text_center()
                        .text_color(muted)
                        .child(tr("也可以将文件夹或文件拖到这里")),
                )
                .when(!recent.is_empty(), |d| {
                    d.child(
                        div()
                            .mt_5()
                            .pt_3()
                            .mb_1()
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(tr("最近打开")),
                            )
                            .when(recent.len() > 5, |d| {
                                d.child(
                                    Button::new("start-all")
                                        .debug_selector(|| "start-all".into())
                                        .link()
                                        .small()
                                        .label(tr("查看全部"))
                                        .on_click(cx.listener(|s, _, w, cx| {
                                            s.show_overlay(Overlay::Projects, w, cx)
                                        })),
                                )
                            }),
                    )
                    .children(recent.iter().take(5).enumerate().map(|(i, path)| {
                        self.project_row(i, path, panels::ProjectList::Welcome, cx)
                    }))
                });
        div()
            .id("start-scroll")
            .debug_selector(|| "start-scroll".into())
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .child(div().flex_1())
            .child(card)
            .child(div().flex_1())
            .into_any_element()
    }

    fn project_start(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(root) = self.root.as_ref() else {
            return self.welcome(cx);
        };
        let name = root
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Alula".to_owned());
        let project = self.snapshot.as_ref();
        let detail = project
            .map(|s| {
                tf!(
                    "{}   ·   {} 个文件   ·   {} 个改动",
                    "{}   ·   Files: {}   ·   Changes: {}",
                    s.branch,
                    self.files.len(),
                    s.changes.len()
                )
            })
            .unwrap_or_else(|| {
                if self.plain_folder {
                    tf!(
                        "普通文件夹 · {} 个文件",
                        "Folder · Files: {}",
                        self.files.len()
                    )
                } else {
                    self.status.clone()
                }
            });
        if self.project_ready() {
            return self.project_guide(name, detail, cx);
        }
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .debug_selector(|| "start-card".into())
                    .max_w_full()
                    .p_4()
                    .gap_2()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(name),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .truncate()
                            .child(detail),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn file_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let is_diff = self.is_diff_view();
        let conflict = matches!(self.page, Page::Changes | Page::Code) && self.selected_conflict();
        div()
            .flex()
            .gap_1()
            .flex_shrink_0()
            .when(self.can_format(), |d| {
                d.child(
                    text_button("format-document")
                        .debug_selector(|| "format-document".into())
                        .ghost()
                        .label(tr("格式化文档"))
                        .tooltip(tr("格式化文档 · ⇧⌥F"))
                        .on_click(cx.listener(|s, _, w, cx| s.format_document(w, cx))),
                )
            })
            .when(self.can_edit_source(), |d| d.child(self.lock_button(cx)))
            .child(
                state_button("expand-reader", self.reading_expanded, cx)
                    .icon(if self.reading_expanded {
                        IconName::Minimize
                    } else {
                        IconName::Maximize
                    })
                    .small()
                    .tooltip(if self.reading_expanded {
                        tr("还原文件视图")
                    } else {
                        tr("展开文件视图")
                    })
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.reading_expanded = !s.reading_expanded;
                        cx.notify();
                    })),
            )
            .child(self.media_controls(cx))
            .when_some(self.selected.as_deref().filter(|_| is_diff), |d, path| {
                let unavailable = if self.tools.saving {
                    Some(tr("正在保存文件"))
                } else if self.load_error.is_some() {
                    Some(tr("差异加载失败"))
                } else if !self.content_loaded {
                    Some(tr("等待差异加载完成"))
                } else if !self.has_worktree_file(path) {
                    Some(tr("工作区中没有这个文件"))
                } else {
                    None
                };
                d.child(
                    Button::new("compare-worktree")
                        .debug_selector(|| "compare-worktree".into())
                        .small()
                        .ghost()
                        .icon(IconName::ExternalLink)
                        .disabled(unavailable.is_some())
                        .tooltip(unavailable.unwrap_or(tr("在工作区打开文件")))
                        .on_click(cx.listener(|s, _, _, cx| s.open_comparison_source(cx))),
                )
            })
            .when(is_diff && self.content_loaded, |d| {
                d.child(
                    text_button("unified")
                        .debug_selector(|| "diff-layout".into())
                        .label(if self.unified {
                            tr("单栏")
                        } else {
                            tr("并排")
                        })
                        .ghost()
                        .selected(!self.unified)
                        .tooltip(if self.unified {
                            tr("切换为并排差异")
                        } else {
                            tr("切换为单栏差异")
                        })
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.set_unified(!s.unified, w, cx);
                        })),
                )
            })
            .when(
                self.page == Page::Changes
                    && !conflict
                    && self.content_loaded
                    && !self.review_readonly(),
                |d| {
                    d.child(
                        Button::new("stage")
                            .debug_selector(|| "stage-current".into())
                            .icon(if self.staged {
                                IconName::Minus
                            } else {
                                IconName::Plus
                            })
                            .ghost()
                            .tooltip(if self.staged {
                                tr("取消暂存整个文件")
                            } else {
                                tr("暂存整个文件")
                            })
                            .small()
                            .disabled(!self.can_stage_file())
                            .on_click(cx.listener(|s, _, _, cx| s.set_staged(!s.staged, cx))),
                    )
                },
            )
            .when(self.can_rollback_selected(), |d| {
                d.child(
                    Button::new("rollback")
                        .icon(IconName::Undo2)
                        .ghost()
                        .small()
                        .disabled(self.busy || self.has_any_edits(cx))
                        .tooltip(tr("回滚整个文件的未暂存修改…"))
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.rollback_files(s.selected.clone().into_iter().collect(), w, cx)
                        })),
                )
            })
            .flex_shrink_0()
            .items_center()
            .into_any_element()
    }

    pub(super) fn content_panel(
        &self,
        live: Option<Arc<live_markdown::Document>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(snapshot) = &self.lookup.review {
            return self.review_file_view(snapshot, cx);
        }
        if self.page == Page::Changes && self.selected.is_none() {
            return self.empty_changes(cx);
        }
        let start = self.page == Page::Code && self.selected.is_none();
        let body = if start {
            self.project_start(cx)
        } else {
            self.document_body(live, cx)
        };
        if !self.show_file_tabs() {
            return body;
        }
        let right = self.settings.right_tabs;
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .flex()
            .when(!right, |d| d.flex_col().child(self.file_tabs(cx)))
            .child(div().min_w_0().min_h_0().flex_1().child(body))
            .when(right && self.motion.right_tabs_fraction > 0., |d| {
                self.with_right_tabs(d, cx)
            })
            .into_any_element()
    }

    fn document_body(
        &self,
        live: Option<Arc<live_markdown::Document>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_diff = self.is_diff_view();
        let conflict = matches!(self.page, Page::Changes | Page::Code) && self.selected_conflict();
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            // Merge actions must remain reachable when both sidebars are collapsed.
            .when(self.editing_conflict && self.settings.right_tabs, |d| {
                d.child(
                    div()
                        .flex()
                        .justify_end()
                        .flex_shrink_0()
                        .px_1()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(self.file_controls(cx)),
                )
            })
            .children(self.disk_banner(cx))
            .when(self.file_find_visible, |d| d.child(self.file_find_bar(cx)))
            .when(self.page != Page::Code && !self.editing_conflict, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .px_3()
                        .h(px(40.))
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    self.selected
                                        .as_ref()
                                        .map(|p| p.display().to_string().replace('/', "  ›  "))
                                        .unwrap_or_else(|| tr("选择文件以查看内容").to_owned()),
                                ),
                        )
                        .child(self.file_controls(cx)),
                )
            })
            .when(is_diff && self.content_loaded, |d| {
                d.child(self.diff_toolbar(conflict, cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .when(
                        self.tools.editing
                            && self.page == Page::Code
                            && self.selected.as_deref().is_some_and(media::markdown),
                        |d| {
                            d.capture_action(cx.listener(
                                |s, _: &gpui_component::input::Paste, w, cx| s.paste_image(w, cx),
                            ))
                            .on_drop(cx.listener(|s, paths: &ExternalPaths, w, cx| {
                                if !s.drop_images(paths.paths(), w, cx) {
                                    s.open_paths(paths.paths(), w, cx);
                                }
                            }))
                            .on_drop(cx.listener(
                                |s, file: &tabs::TreeFile, w, cx| {
                                    s.drop_tree_file(file, true, w, cx)
                                },
                            ))
                        },
                    )
                    .bg(cx
                        .theme()
                        .highlight_theme
                        .style
                        .editor_background
                        .unwrap_or(cx.theme().background))
                    .text_color(
                        cx.theme()
                            .highlight_theme
                            .style
                            .editor_foreground
                            .unwrap_or(cx.theme().foreground),
                    )
                    .when(self.selected.is_none(), |d| {
                        d.flex().items_center().justify_center().child(
                            div().text_color(cx.theme().muted_foreground).child(
                                if matches!(
                                    self.page,
                                    Page::History | Page::Compare | Page::Stashes
                                ) {
                                    if self.comparison.loading
                                        || self.history_loading && self.page == Page::History
                                    {
                                        tr("正在读取差异…").to_owned()
                                    } else if let Some(err) = &self.comparison.error {
                                        err.clone()
                                    } else if self.page == Page::Stashes {
                                        if self.selected_stash.is_none() {
                                            tr("暂无贮藏")
                                        } else {
                                            tr("没有变更文件")
                                        }
                                        .to_owned()
                                    } else if self.page == Page::Compare {
                                        tr("两个版本没有文件差异").to_owned()
                                    } else if self.history.is_empty() {
                                        tr("尚无提交").to_owned()
                                    } else {
                                        tr("这次提交没有文件变化").to_owned()
                                    }
                                } else {
                                    tr("选择左侧文件，查看代码或差异").to_owned()
                                },
                            ),
                        )
                    })
                    .when(self.selected.is_some(), |d| {
                        d.child(if self.loading_markdown() {
                            div()
                                .size_full()
                                .bg(cx.theme().background)
                                .into_any_element()
                        } else if !self.content_loaded {
                            let failed = self.load_error.is_some();
                            div()
                                .debug_selector(|| {
                                    if failed {
                                        "file-load-error".into()
                                    } else {
                                        "file-loading".into()
                                    }
                                })
                                .p_4()
                                .child(
                                    self.load_error
                                        .clone()
                                        .unwrap_or_else(|| tr("正在加载文件…").into()),
                                )
                                .into_any_element()
                        } else if let Some(pic) = &self.picture {
                            pic.view()
                        } else if let Some(doc) = live {
                            if let Some(split) = &self.tools.split {
                                self.split_markdown(split, doc, cx)
                            } else {
                                self.live_editor(doc, cx)
                            }
                        } else if let Some(text) = &self.rendered {
                            media::Markdown::new(
                                text,
                                &self.settings,
                                false,
                                self.markdown_base(),
                                cx,
                            )
                            .into_any_element()
                        } else if self.editing_conflict {
                            self.conflict_view(cx)
                        } else if is_diff && self.preview_left.is_some() {
                            self.reader_view(false, cx)
                        } else if is_diff {
                            self.diff_view(cx)
                        } else {
                            self.source_view(cx)
                        })
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
thread_local! { pub(super) static LOGO_FRAME: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) }; }
