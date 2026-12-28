//! A slash on an empty line opens the block picker without mutating the
//! document. A separate input owns marked text and its undo history.
use alula_platform::i18n::tr;
use alula_platform::tf;
mod catalog;
use super::*;
use catalog::Entry;
use gpui_component::menu::PopupMenu;

pub(super) struct Slash {
    caret: usize,
    input: Entity<InputState>,
    _watch: Subscription,
    query: SharedString,
    composing: bool,
    anchor: Bounds<Pixels>,
    entries: Vec<&'static Entry>,
    selected: usize,
    scroll: ScrollHandle,
}

impl Slash {
    fn navigate(&mut self, key: &str) -> bool {
        let len = self.entries.len();
        if len == 0 {
            return false;
        }
        let last = len - 1;
        self.selected = match key {
            "up" => (self.selected + last) % len,
            "down" => (self.selected + 1) % len,
            "home" => 0,
            "end" => last,
            "pageup" => self.selected.saturating_sub(8),
            "pagedown" => (self.selected + 8).min(last),
            _ => return false,
        };
        self.scroll.scroll_to_item(self.selected);
        true
    }
}

impl Workspace {
    pub(in crate::ui::live_markdown) fn dismiss_slash(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(slash) = self.tools.controls.slash.take() {
            if slash.input.read(cx).focus_handle(cx).is_focused(w) {
                self.reader.update(cx, |r, cx| r.focus(w, cx));
            }
            cx.notify();
        }
    }

    // Marked updates notify observers without emitting InputEvent::Change.
    // Read the entire field: the IME replaces, rather than appends, its range.
    fn sync_slash(&mut self, input: Entity<InputState>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(slash) = self.tools.controls.slash.as_mut() else {
            return;
        };
        if slash.input != input {
            return;
        }
        let field = input.read(cx);
        let query = field.value();
        let composing = field.has_marked_text();
        if slash.query == query && slash.composing == composing {
            return;
        }
        slash.composing = composing;
        slash.entries = catalog::matching(&query);
        slash.query = query;
        slash.selected = 0;
        slash.scroll.scroll_to_item(0);
        if slash.entries.is_empty() && !composing {
            self.literal_slash(w, cx);
        }
        cx.notify();
    }

    fn literal_slash(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(slash) = self.tools.controls.slash.take() else {
            return;
        };
        let reader = self.reader.read(cx);
        if reader.cursor() == slash.caret
            && reader.code_selection().is_empty()
            && self.can_edit_markdown_text(cx)
        {
            let text = format!("/{}", slash.input.read(cx).value());
            self.reader.update(cx, |r, cx| {
                r.focus(w, cx);
                r.replace_text_in_range(None, &text, w, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn slash_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = k.modifiers;
        if let Some(slash) = self.tools.controls.slash.as_mut() {
            let field = slash.input.read(cx);
            if !field.focus_handle(cx).is_focused(w) {
                self.dismiss_slash(w, cx);
                return false;
            }
            if field.has_marked_text() {
                // A candidate confirmation must never also run a command.
                return k.key == "enter";
            }
            let plain = m == Modifiers::default();
            match k.key.as_str() {
                key if plain && slash.navigate(key) => {
                    cx.notify();
                    return true;
                }
                "enter" | "tab" if plain => {
                    let index = slash.selected;
                    self.choose_slash(index, w, cx);
                    return true;
                }
                "escape" => {
                    self.dismiss_slash(w, cx);
                    return true;
                }
                "backspace" if plain && field.value().is_empty() => {
                    self.dismiss_slash(w, cx);
                    return true;
                }
                "alt" | "control" | "cmd" | "shift" => return false,
                _ if m.platform || m.control => {
                    let paste = crate::shortcuts::capture(k)
                        .and_then(|key| self.shortcut_runtime.resolve(&key))
                        .is_some_and(|action| action.id == "paste");
                    if paste || !slash.query.is_empty() {
                        self.literal_slash(w, cx);
                    } else {
                        self.dismiss_slash(w, cx);
                    }
                    return false;
                }
                _ => return false,
            }
        }
        if m.platform || m.control || m.alt || k.key_char.as_deref() != Some("/") {
            return false;
        }
        let input = self.reader.read(cx);
        if !input.focus_handle(cx).is_focused(w)
            || !self.can_edit_markdown_text(cx)
            || !input.code_selection().is_empty()
        {
            return false;
        }
        let caret = input.cursor();
        let Some(doc) = self.editable_block(cx) else {
            return false;
        };
        if doc.blocks.in_block(caret) || !doc.block_range(&input.value(), caret).is_empty() {
            return false;
        }
        let Some(anchor) = input.caret_bounds() else {
            return false;
        };
        let input = cx.new(|cx| InputState::new(w, cx).placeholder(tr("输入名称筛选")));
        let watch = cx.observe_in(&input, w, Self::sync_slash);
        input.update(cx, |r, cx| r.focus(w, cx));
        self.tools.controls.slash = Some(Slash {
            caret,
            anchor,
            input,
            _watch: watch,
            composing: false,
            entries: catalog::matching(""),
            query: SharedString::default(),
            selected: 0,
            scroll: ScrollHandle::new(),
        });
        cx.notify();
        true
    }

    fn choose_slash(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(slash) = self.tools.controls.slash.take() else {
            return;
        };
        cx.notify();
        let input = self.reader.read(cx);
        if input.cursor() == slash.caret
            && input.code_selection().is_empty()
            && self.can_edit_markdown_text(cx)
            && let Some(entry) = slash.entries.get(index)
        {
            self.reader.update(cx, |r, cx| r.focus(w, cx));
            self.run_block(entry.command, w, cx);
        }
    }

    pub(in crate::ui::live_markdown) fn slash_menu(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let controls = &self.tools.controls;
        let slash = controls.slash.as_ref()?;
        let viewport = controls.menu_viewport.clone();
        let pane = viewport.get();
        let caret = self.reader.read(cx).caret_bounds().unwrap_or(slash.anchor);
        let top = caret.top() - pane.top();
        let bottom = pane.bottom() - caret.bottom();
        let (corner, position) = if bottom < px(280.) && top > bottom {
            (Corner::BottomLeft, caret.origin)
        } else {
            (Corner::TopLeft, caret.bottom_left())
        };
        let rows = slash.entries.iter().enumerate().map(|(i, entry)| {
            let name = tr(entry.name);
            div()
                .id(("slash-item", i))
                .debug_selector(|| name.into())
                .h(px(30.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .px_2()
                .rounded_md()
                .cursor_pointer()
                .when(i == slash.selected, |d| d.bg(cx.theme().accent))
                .hover(|d| d.bg(cx.theme().accent))
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .when(i == 0, |d| {
                            d.debug_selector(|| format!("slash-first-{}", entry.alias()))
                        })
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(name),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("/{}", entry.alias())),
                )
                .on_click(cx.listener(move |s, _, w, cx| s.choose_slash(i, w, cx)))
        });
        let card = popover_card(cx)
            .debug_selector(|| "markdown-slash".into())
            .occlude()
            .p_1()
            .w(px(256.))
            .text_sm()
            .text_color(cx.theme().popover_foreground)
            .on_mouse_down_out(cx.listener(|s, _, w, cx| s.dismiss_slash(w, cx)))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .items_center()
                    .h(px(32.))
                    .px_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("/")
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&slash.input).small().appearance(false)),
                    )
                    .child(if slash.entries.is_empty() {
                        tr("组词中…").into()
                    } else {
                        tf!("{} 项  ↑↓  ↵", "Results: {}  ↑↓  ↵", slash.entries.len())
                    }),
            )
            .child(
                div()
                    .id("slash-list")
                    .flex()
                    .flex_col()
                    .max_h((pane.size.height - px(46.)).clamp(px(0.), px(270.)))
                    .track_scroll(&slash.scroll)
                    .overflow_y_scroll()
                    .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    .children(rows),
            );
        Some(
            anchored()
                .anchor(corner)
                .position(position)
                .snap_to_window_with_margin(px(8.))
                .child(PopupMenu::bounded(viewport, card))
                .into_any_element(),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::super::insert::Insert;
    use super::{Command, Document, Format, catalog};
    #[test]
    fn markdown_slash_aliases_resolve_and_cover_every_insertable_format() {
        for entry in catalog::ALL.iter() {
            let first = catalog::matching(entry.alias())[0];
            assert_eq!(first.name, entry.name, "{}", entry.alias());
        }
        for &(name, _, kind) in super::transform::FORMATS {
            if kind != Format::Text {
                assert!(
                    catalog::ALL.iter().any(
                        |e| matches!(e.command, Command::Insert(Insert::Block(k)) if k == kind)
                    ),
                    "{name}"
                );
            }
        }
        assert_eq!(catalog::matching("标题").len(), 6);
        assert_eq!(catalog::matching("链接")[0].name, "链接");
        assert_eq!(catalog::matching("IMG")[0].name, "图片");
        assert!(catalog::matching("usr/").is_empty());
    }

    #[test]
    fn markdown_slash_templates_keep_bom_line_endings_and_undo_range() {
        let text = "\u{feff}前文\r\n\r\n尾段";
        let at = text.find("\r\n\r\n").unwrap() + 2;
        let doc = Document::parse(text);
        for entry in catalog::ALL.iter() {
            let name = entry.name;
            let Command::Insert(block) = entry.command else {
                continue;
            };
            let (edit, value, focus) = block.edit(text, at..at, &doc, "\r\n");
            assert_eq!(edit, at..at, "{name}");
            if !matches!(
                block,
                Insert::Break | Insert::Footnote | Insert::Reference | Insert::Inline(_)
            ) {
                assert!(
                    value.starts_with("\r\n") && value.ends_with("\r\n"),
                    "{name}"
                );
            }
            assert!(!value.replace("\r\n", "").contains('\n'), "{name}");
            let body = value.trim();
            let rel = focus.start - at;
            assert!(value.get(rel..focus.end - at).is_some(), "{name}");
            match block {
                Insert::Block(Format::Table) => {
                    assert!(body.contains("| --- |"));
                    assert_eq!(&value[rel..rel + 1], " ");
                }
                Insert::Block(Format::Fence("mermaid", _)) => {
                    assert!(body.starts_with("```mermaid"))
                }
                Insert::Math => assert_eq!(&value[rel..], "\r\n$$\r\n"),
                Insert::Callout(tag) => assert_eq!(body, format!("> [!{tag}]\r\n>")),
                Insert::Divider => assert_eq!(body, "***"),
                _ => assert!(!body.is_empty()),
            }
        }
    }
}
