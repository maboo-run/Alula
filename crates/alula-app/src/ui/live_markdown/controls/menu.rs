use super::super::transform::{FORMATS, IMAGE_KEY};
use super::formatting::FormatText;
use super::insert::Insert;
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::RopeExt;
use gpui_component::menu::PopupMenu;

#[derive(Clone)]
struct Menu {
    view: WeakEntity<Workspace>,
    doc: std::sync::Weak<Document>,
    caret: usize,
}

impl Menu {
    fn for_caret(doc: &Arc<Document>, caret: usize, cx: &Context<Workspace>) -> Self {
        Self {
            view: cx.weak_entity(),
            doc: Arc::downgrade(doc),
            caret,
        }
    }

    fn item(
        &self,
        id: &'static str,
        title: &'static str,
        icon: impl Into<gpui_component::Icon>,
        cmd: Command,
    ) -> PopupMenuItem {
        let this = self.clone();
        let view = self.view.clone();
        let key = match cmd {
            Command::Image => Some(IMAGE_KEY),
            Command::Convert(kind) => FORMATS
                .iter()
                .find(|(_, _, f)| *f == kind)
                .map(|(_, key, _)| *key),
            _ => None,
        };
        PopupMenuItem::element(move |_, cx| {
            let label = key.and_then(|key| {
                let gesture = platform_key(key);
                let workspace = view.upgrade()?;
                workspace
                    .read(cx)
                    .shortcut_runtime
                    .resolve(&gesture)
                    .is_none()
                    .then(|| crate::shortcuts::label(&gesture))
            });
            div()
                .debug_selector(|| id.into())
                .flex_1()
                .when(
                    matches!(cmd, Command::Delete | Command::RequestDeleteTable),
                    |d| d.text_color(cx.theme().danger),
                )
                .child(title)
                .when_some(label, |d, label| {
                    d.flex().items_center().justify_between().gap_2().child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .debug_selector(move || format!("block-key-{id}"))
                            .child(label),
                    )
                })
        })
        .icon(icon)
        .on_click(move |_, w, cx| {
            let _ = this.view.update(cx, |s, cx| {
                if s.reader.read(cx).cursor() == this.caret
                    && s.editable_block(cx)
                        .is_some_and(|doc| std::sync::Weak::ptr_eq(&this.doc, &Arc::downgrade(doc)))
                {
                    s.run_block(cmd, w, cx);
                }
            });
        })
    }

    fn table(&self, m: PopupMenu, s: Selection, can_split: bool) -> PopupMenu {
        use IconName::*;
        let single = s.anchor == s.head || can_split;
        let title = if single {
            tf!(
                "第 {} 行 · 第 {} 列",
                "Row {} · Column {}",
                s.anchor.row + 1,
                s.anchor.col + 1
            )
        } else {
            tf!(
                "已选 {} 行 × {} 列",
                "Selection: {} × {}",
                s.rows().len(),
                s.cols().len()
            )
        };
        let edit = |id, title, icon, op| self.item(id, title, icon, Command::Edit(op));
        m.min_w(px(206.))
            .max_h(px(620.))
            .scrollable(true)
            .label(title)
            .item(self.item(
                "table-select-row",
                tr("选中整行"),
                PanelBottom,
                Command::SelectRow,
            ))
            .item(self.item(
                "table-select-col",
                tr("选中整列"),
                PanelLeft,
                Command::SelectColumn,
            ))
            .item(
                self.item("table-merge", tr("合并单元格"), Frame, Command::Merge)
                    .disabled(single),
            )
            .when(can_split, |menu| {
                menu.item(self.item("table-split", tr("拆分单元格"), PanelLeft, Command::Split))
            })
            .separator()
            .item(edit(
                "table-row-before",
                tr("在上方插入行"),
                ArrowUp,
                Edit::AddRow(false),
            ))
            .item(edit(
                "table-row-after",
                tr("在下方插入行"),
                ArrowDown,
                Edit::AddRow(true),
            ))
            .item(edit(
                "table-col-before",
                tr("在左侧插入列"),
                ArrowLeft,
                Edit::AddColumn(false),
            ))
            .item(edit(
                "table-col-after",
                tr("在右侧插入列"),
                ArrowRight,
                Edit::AddColumn(true),
            ))
            .separator()
            .item(edit(
                "table-cell-left",
                tr("单元格左对齐"),
                PanelLeft,
                Edit::AlignCells(":---"),
            ))
            .item(edit(
                "table-cell-center",
                tr("单元格居中"),
                Frame,
                Edit::AlignCells(":---:"),
            ))
            .item(edit(
                "table-cell-right",
                tr("单元格右对齐"),
                PanelRight,
                Edit::AlignCells("---:"),
            ))
            .separator()
            .item(edit(
                "table-align-left",
                tr("列左对齐"),
                PanelLeft,
                Edit::Align(":---"),
            ))
            .item(edit(
                "table-align-center",
                tr("列居中"),
                Frame,
                Edit::Align(":---:"),
            ))
            .item(edit(
                "table-align-right",
                tr("列右对齐"),
                PanelRight,
                Edit::Align("---:"),
            ))
            .separator()
            .item(
                edit(
                    "table-row-delete",
                    tr("删除选中行"),
                    Minus,
                    Edit::RemoveRows,
                )
                .disabled(s.rows().len() == s.grid.rows),
            )
            .item(
                edit(
                    "table-col-delete",
                    tr("删除选中列"),
                    Minus,
                    Edit::RemoveColumns,
                )
                .disabled(s.cols().len() == s.grid.cols),
            )
            .item(self.item(
                "table-delete",
                tr("删除整个表格…"),
                Delete,
                Command::RequestDeleteTable,
            ))
            .separator()
            .item(self.item("block-copy", tr("复制一份"), Copy, Command::Duplicate))
            .item(self.item("block-new", tr("下方新建段落"), Plus, Command::Paragraph))
    }

    fn formatting(&self, mut m: PopupMenu) -> PopupMenu {
        use IconName::*;
        for &(name, _, format) in formatting::COMMANDS {
            let (label, icon) = match format {
                FormatText::Code => (tr("行内代码"), SquareTerminal),
                FormatText::Link => (name, ExternalLink),
                FormatText::Emphasis("~~") => (name, Minus),
                _ => (name, ALargeSmall),
            };
            m = m.item(self.item(
                label,
                tr(label),
                icon,
                Command::Insert(Insert::Inline(format)),
            ));
        }
        m.item(self.item(
            tr("高亮"),
            tr("高亮"),
            Palette,
            Command::Insert(Insert::Inline(FormatText::HIGHLIGHT)),
        ))
    }

    fn paragraph(&self, m: PopupMenu, w: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
        let menu = self.clone();
        m.item(self.item(
            "block-copy",
            tr("复制一份"),
            IconName::Copy,
            Command::Duplicate,
        ))
        .submenu_with_icon(
            Some(IconName::Replace.into()),
            tr("转换为"),
            w,
            cx,
            move |mut m, _, _| {
                use IconName::*;
                let insert =
                    |name, icon: IconName, kind| menu.item(name, name, icon, Command::Insert(kind));
                for &(name, _, kind) in FORMATS {
                    let icon: gpui_component::Icon = match kind {
                        Format::Text | Format::Heading(_) => IconName::ALargeSmall.into(),
                        Format::Quote => IconName::PanelLeft.into(),
                        Format::Tasks => IconName::Check.into(),
                        Format::Ordered | Format::Bullets => IconName::SortAscending.into(),
                        Format::Fence("", _) => IconName::SquareTerminal.into(),
                        Format::Fence(..) => IconName::ChartPie.into(),
                        Format::Table => {
                            gpui_component::Icon::default().path("icons/alula-table.svg")
                        }
                    };
                    m = m.item(menu.item(name, tr(name), icon, Command::Convert(kind)));
                    if matches!(kind, Format::Table) {
                        // Unlike a text transform, this opens a picker at the selection.
                        m = m.item(menu.item(
                            "block-image",
                            tr("图片…"),
                            gpui_component::Icon::default().path("icons/alula-image.svg"),
                            Command::Image,
                        ));
                    }
                    if matches!(kind, Format::Quote) {
                        m = m
                            .separator()
                            .item(insert(
                                tr("高亮"),
                                Palette,
                                Insert::Inline(FormatText::HIGHLIGHT),
                            ))
                            .item(insert(tr("上标"), ArrowUp, Insert::Inline(FormatText::SUP)))
                            .item(insert(
                                tr("下标"),
                                ArrowDown,
                                Insert::Inline(FormatText::SUB),
                            ))
                            .item(insert(tr("折叠区"), ChevronRight, Insert::Details))
                            .separator();
                    }
                }
                m.separator()
                    .item(insert(
                        tr("Wiki 链接"),
                        File,
                        Insert::Inline(FormatText::WIKI),
                    ))
                    .item(insert(tr("引用式链接"), ExternalLink, Insert::Reference))
                    .item(insert(tr("脚注"), Asterisk, Insert::Footnote))
                    .item(insert(tr("强制换行"), ArrowDown, Insert::Break))
                    .item(insert(tr("目录"), Menu, Insert::Contents))
                    .item(insert(tr("定义列表"), BookOpen, Insert::Definition))
                    .min_w(px(if cfg!(target_os = "macos") {
                        226.
                    } else {
                        292.
                    }))
                    .max_h(px(900.))
                    .scrollable(true)
            },
        )
        .item(self.item(
            "block-new",
            tr("下方新建段落"),
            IconName::Plus,
            Command::Paragraph,
        ))
        .separator()
        .item(self.item(
            "block-delete",
            tr("删除块"),
            IconName::Delete,
            Command::Delete,
        ))
    }
}

pub(super) fn context_position(
    input: &Entity<InputState>,
    at: usize,
    w: &mut Window,
    cx: &mut App,
) {
    let range = input.read(cx).code_selection();
    if range.is_empty() || !(range.start..=range.end).contains(&at) {
        input.update(cx, |r, cx| {
            let pos = r.text().offset_to_position(at);
            r.set_cursor_position(pos, w, cx);
        });
    }
}

impl Controls {
    fn menu_table(&self, doc: &Document, caret: usize) -> Option<Selection> {
        self.merged
            .as_ref()
            .and_then(|ed| ed.selection())
            .or(self.selection)
            .or_else(|| doc.table_at(caret))
    }
}

impl Workspace {
    // Capture before either Input (the document or an HTML cell) installs
    // the code editor menu. A click inside a selection acts on that selection.
    pub(in crate::ui::live_markdown) fn markdown_context(
        &mut self,
        marker: &Marker,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui_component::input::{Copy, Cut, Paste, SelectAll};
        use source_tools::command;
        w.prevent_default();
        cx.stop_propagation();
        if self.editable_block(cx).is_none()
            || self.tools.controls.confirming_delete
            || self
                .tools
                .controls
                .cell_input()
                .is_some_and(|i| i.read(cx).has_marked_text())
        {
            return;
        }
        self.tools.controls.active_image = None;
        self.tools.controls.drag = None;
        if !self.merged_press(marker, e, w, cx) {
            let input = self.reader.read(cx);
            let at = input.index_for_mouse_position(e.position);
            let cell = self.tools.live.as_ref().and_then(|d| d.table_at(at));
            let rect = &mut self.tools.controls.selection;
            *rect = rect.filter(|sel| {
                cell.is_some_and(|hit| {
                    hit.grid == sel.grid
                        && sel.rows().contains(&hit.head.row)
                        && sel.cols().contains(&hit.head.col)
                })
            });
            if rect.is_none() {
                context_position(&self.reader, at, w, cx);
            }
        }
        let Some(doc) = self.editable_block(cx) else {
            return;
        };
        let caret = self.reader.read(cx).cursor();
        let menu = Menu::for_caret(doc, caret, cx);
        let controls = &self.tools.controls;
        let merged = controls.merged.as_deref();
        let input = controls.cell_input().unwrap_or(&self.reader).read(cx);
        let range = input.code_selection();
        let selected = !range.is_empty();
        // A linear selection may end in an unrelated table (e.g. Select All).
        let grid = controls.menu_table(doc, caret).filter(|_| {
            !selected || merged.is_some() || controls.selection.is_some() || doc.inside_cell(&range)
        });
        let focus = self.reader.read(cx).focus_handle(cx);
        // A structural table edit can replace the cell's temporary input.
        // Restore focus via the stable reader, but dispatch text commands to
        // the input that actually owns the selected text.
        let target = input.focus_handle(cx);
        let clipboard = |id, label, action: Box<dyn Action>| {
            let target = target.clone();
            command(id, label, "").on_click(move |_, w, cx| {
                target.focus(w);
                w.dispatch_action(action.boxed_clone(), cx);
            })
        };
        let popup = PopupMenu::build(w, cx, |m, w, cx| {
            let mut m = m
                .vertical_viewport(controls.menu_viewport.clone())
                .min_w(px(180.))
                .action_context(focus);
            if selected && merged.is_none() && controls.selection.is_none() {
                m = menu.formatting(m).separator();
            }
            if let Some(sel) = grid {
                // Leave room for the clipboard actions below the table commands.
                m = menu.table(m.small(), sel, merged.is_some_and(|e| e.can_split()));
                if controls.selection.is_some() || merged.is_some_and(|ed| !ed.single()) {
                    return m;
                }
                m = m.separator();
            }
            m = m
                .item(clipboard("md-cut", tr("剪切"), Box::new(Cut)).disabled(!selected))
                .item(clipboard("md-copy", tr("复制"), Box::new(Copy)).disabled(!selected))
                .item(clipboard("md-paste", tr("粘贴"), Box::new(Paste)))
                .item(clipboard("md-select-all", tr("全选"), Box::new(SelectAll)));
            if grid.is_some() {
                m
            } else if selected {
                m.scrollable(true).max_h(px(500.))
            } else {
                menu.paragraph(m.separator(), w, cx)
            }
        });
        self.mount_editor_menu(e.position, popup, w, cx);
    }

    pub(in crate::ui::live_markdown) fn block_handle(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let controls = &self.tools.controls;
        let (top, caret) = controls.marker?;
        let doc = self.editable_block(cx)?;
        let menu = Menu::for_caret(doc, caret, cx);
        let merged = controls.merged.as_deref();
        let focus = self.reader.read(cx).focus_handle(cx);
        let can_split = merged.is_some_and(|e| e.can_split());
        let grid = controls.menu_table(doc, caret);
        let viewport = controls.menu_viewport.clone();
        let button = Button::new("block-handle")
            .debug_selector(|| "block-handle".into())
            .disabled(controls.confirming_delete)
            .small()
            .ghost()
            .compact()
            .w(px(22.))
            .h(px(22.))
            .when_else(
                grid.is_some(),
                |b| {
                    b.w(px(24.))
                        .cursor_pointer()
                        .text_color(cx.theme().primary)
                        .bg(cx.theme().primary.opacity(0.10))
                        .icon(gpui_component::Icon::default().path("icons/alula-table.svg"))
                        .tooltip(tr("表格操作 · Tab 下一格 · Shift+Tab 上一格"))
                },
                |b| b.label("¶").tooltip(tr("段落操作")),
            )
            .dropdown_menu_with_anchor(Corner::TopLeft, move |m, w, cx| {
                let m = m
                    .vertical_viewport(viewport.clone())
                    .min_w(px(168.))
                    .action_context(focus.clone());
                if let Some(s) = grid {
                    menu.table(m, s, can_split)
                } else {
                    menu.paragraph(m, w, cx)
                }
            });
        Some(
            div()
                .absolute()
                .left(-px(26.))
                .top(top)
                .text_color(cx.theme().muted_foreground)
                .when_some(controls.selection, |d, s| {
                    d.debug_selector(|| {
                        format!("table-selection-{}x{}", s.rows().len(), s.cols().len())
                    })
                })
                .child(button)
                .when(controls.confirming_delete && grid.is_some(), |d| {
                    let buttons = div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_1()
                        .child(
                            Button::new("table-cancel")
                                .debug_selector(|| "table-cancel".into())
                                .small()
                                .ghost()
                                .label(tr("取消"))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.tools.controls.cancel_table_action();
                                    s.tools
                                        .controls
                                        .cell_input()
                                        .unwrap_or(&s.reader)
                                        .update(cx, |r, cx| r.focus(w, cx));
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("table-confirm-delete")
                                .debug_selector(|| "table-confirm-delete".into())
                                .small()
                                .danger()
                                .label(tr("删除表格"))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.run_block(Command::DeleteTable, w, cx);
                                })),
                        );
                    d.child(PopupMenu::bounded(
                        controls.menu_viewport.clone(),
                        crate::ui::popover_card(cx)
                            .debug_selector(|| "table-confirm-card".into())
                            .absolute()
                            .left(px(26.))
                            .top_0()
                            .occlude()
                            .flex()
                            .gap_1()
                            .p_1()
                            .child(buttons),
                    ))
                })
                .into_any_element(),
        )
    }
}
