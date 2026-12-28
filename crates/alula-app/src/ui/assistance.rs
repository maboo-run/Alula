use super::*;
use alula_platform::i18n::tr;
use gpui_component::input::{CompletionEdit, RopeExt};
use navigation::lsp::{
    self,
    editing::{Editor, Reply, Request, Signature},
};
mod brackets;
mod worker;
mod yaml;
use worker::Worker;

pub(super) struct Assistance {
    reader: Entity<InputState>,
    source: navigation::SourceId,
    yaml: bool,
    client: Option<std::sync::Weak<lsp::Client>>,
    worker: Option<Worker>,
    timer: Option<Task<()>>,
    pub(super) signature: Option<Signature>,
    cursor: usize,
}

impl Workspace {
    pub(super) fn prepare_assistance(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.tools.editing && self.assistance.is_none() {
            return;
        }
        let source = self
            .selected
            .as_ref()
            .filter(|_| {
                self.tools.editing
                    && self.page == Page::Code
                    && self.content_loaded
                    && !self.editing_conflict
                    && self.rendered.is_none()
            })
            .and_then(|p| self.reading.sources.get(p))
            .filter(|id| id.git_path().is_some());
        // Resetting LSP settings replaces the shared client even if the same
        // file stays focused. Never keep the old process alive through the editor.
        let server = self
            .server
            .as_ref()
            .filter(|s| self.reader.read(cx).text().len() <= s.file_limit_bytes());
        if let Some(a) = &mut self.assistance {
            if source == Some(&a.source)
                && self.reader == a.reader
                && a.client.as_ref().map(std::sync::Weak::as_ptr) == server.map(Arc::as_ptr)
            {
                let reader = a.reader.read(cx);
                if reader.cursor() != a.cursor
                    || reader.has_marked_text()
                    || !reader.focus_handle(cx).is_focused(w)
                    || self.overlay != Overlay::None
                {
                    a.cursor = reader.cursor();
                    a.signature = None;
                    if let Some(worker) = &mut a.worker {
                        worker.supersede()
                    }
                    if reader.completion_visible(cx) {
                        a.reader.update(cx, |r, cx| r.dismiss_completions(cx));
                    }
                }
                return;
            }
            a.reader.update(cx, |r, cx| {
                r.edit_filter = None;
                r.dismiss_completions(cx)
            });
            self.assistance = None;
        }
        let Some(source) = source else { return };
        let yaml = source
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("yaml") || s.eq_ignore_ascii_case("yml"));
        let reader = self.reader.read(cx);
        let cursor = reader.cursor();
        let worker = server
            .filter(|server| {
                server.enabled_for(source.path())
                    && (server.config().language_for(source.path()).is_some()
                        || lsp::SERVERS
                            .iter()
                            .any(|(id, _, _)| *id == server.language_for(source.path())))
            })
            .map(|server| Worker::start(self, server.clone(), source.clone(), reader));
        if !media::markdown(source.path()) {
            self.reader.update(cx, |r, _| {
                r.edit_filter = Some(if yaml {
                    brackets::yaml_filter
                } else {
                    brackets::filter
                })
            });
        }
        self.assistance = Some(Box::new(Assistance {
            reader: self.reader.clone(),
            source: source.clone(),
            yaml,
            client: server.map(Arc::downgrade),
            worker,
            timer: None,
            signature: None,
            cursor,
        }));
    }

    pub(super) fn assistance_changed(&mut self, cx: &mut Context<Self>) {
        let Some(a) = &mut self.assistance else {
            return;
        };
        let Some(worker) = &mut a.worker else { return };
        worker.supersede();
        a.timer = None;
        a.reader.update(cx, |r, cx| r.dismiss_completions(cx));
        let r = a.reader.read(cx);
        a.cursor = r.cursor();
        let last = r.text().char_before(r.cursor());
        if !r.typed_text || matches!(last, Some(')' | ',' | '(')) {
            a.signature = None
        }
        if r.has_marked_text() {
            return;
        }
        // Esc or movement may cancel hints during the debounce. Still sync the edit.
        worker.pending_hint = self.settings.lsp_assistance && r.typed_text && last != Some(')');
        let timer = cx.background_executor().timer(Duration::from_millis(60));
        a.timer = Some(cx.spawn(async move |weak, cx| {
            timer.await;
            let _ = weak.update(cx, |s, cx| {
                if s.tools.editing
                    && let Some(a) = &mut s.assistance
                    && let Some(worker) = &mut a.worker
                {
                    let r = a.reader.read(cx);
                    let request = if worker.pending_hint && r.cursor() == a.cursor {
                        Request::Typed
                    } else {
                        Request::Sync
                    };
                    worker.submit(r, request);
                }
            });
        }));
    }

    pub(super) fn assistance_saved(&self, text: &str) {
        if let Some(worker) = self.assistance.as_ref().and_then(|a| a.worker.as_ref())
            && self
                .server
                .as_ref()
                .is_some_and(|s| text.len() <= s.file_limit_bytes())
        {
            worker.save(text)
        }
    }

    pub(super) fn poll_assistance(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &mut self.assistance else {
            return;
        };
        let Some(worker) = &mut a.worker else { return };
        let Ok(answer) = worker.answers.try_recv() else {
            return;
        };
        if a.client.as_ref().map(std::sync::Weak::as_ptr) != self.server.as_ref().map(Arc::as_ptr)
            || (answer.request != Request::Sync && answer.cancel.load(Ordering::Relaxed))
            || !self.tools.editing
            || self.page != Page::Code
            || self.selected.as_deref() != a.source.git_path()
            || self.reader != a.reader
        {
            return;
        }
        let reply = match answer.result {
            Ok(reply) => reply,
            Err(e) => {
                if matches!(answer.request, Request::Format | Request::Complete) {
                    self.status = e.to_string();
                    cx.notify()
                }
                return;
            }
        };
        if reply.format_supported != worker.format {
            worker.format = reply.format_supported;
            cx.notify();
        }
        if a.reader.read(cx).has_marked_text()
            || a.reader.read(cx).code_revision() != answer.revision
        {
            return;
        }
        if answer.request == Request::Format {
            if let Some((text, at)) = reply.formatted {
                self.apply_format(&text, at, w, cx)
            }
            return;
        }
        let reader = a.reader.read(cx);
        if !reader.focus_handle(cx).is_focused(w)
            || !reader.code_selection().is_empty()
            || self.overlay != Overlay::None
            || reader.cursor() != a.cursor
        {
            return;
        }
        if let Some(signature) = reply.signature {
            a.signature = Some(signature);
            cx.notify();
        }
        if !reply.items.is_empty() {
            let items = reply
                .items
                .into_iter()
                .map(|item| {
                    let icon = match item.kind {
                        2..=4 => "ƒ",
                        5 | 6 | 10 => "𝑥",
                        7 | 8 | 22 => "◇",
                        9 => "▣",
                        14 => "⌘",
                        15 => "⋯",
                        _ => "·",
                    };
                    CompletionEdit {
                        label: format!("{icon}  {}", item.label),
                        detail: item.detail,
                        range: item.range,
                        text: item.insert,
                        caret: item.caret,
                    }
                })
                .collect();
            a.reader.update(cx, |r, cx| {
                r.show_completions(items, self.reading.bounds[0].clone(), w, cx)
            });
        }
    }

    pub(super) fn can_format(&self) -> bool {
        self.tools.editing
            && self
                .assistance
                .as_ref()
                .is_some_and(|a| a.yaml || a.worker.as_ref().is_some_and(|worker| worker.format))
    }
    pub(super) fn format_document(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &mut self.assistance else {
            return;
        };
        let reader = a.reader.read(cx);
        if !self.tools.editing || reader.has_marked_text() {
            return;
        }
        if !a.yaml && !a.worker.as_ref().is_some_and(|worker| worker.format) {
            self.toast(tr("当前语言服务器尚未提供文档格式化"), cx);
            return;
        }
        a.signature = None;
        a.timer = None;
        a.reader.update(cx, |r, cx| {
            r.dismiss_completions(cx);
            r.focus(w, cx)
        });
        let r = a.reader.read(cx);
        a.cursor = r.cursor();
        if a.yaml {
            let text = yaml::format_block(&r.value());
            let pos = r.cursor_position();
            let start = text
                .split_inclusive('\n')
                .take(pos.line as usize)
                .map(str::len)
                .sum::<usize>();
            let at = start
                + text[start..]
                    .split('\n')
                    .next()
                    .unwrap()
                    .chars()
                    .take(pos.character as usize)
                    .map(char::len_utf8)
                    .sum::<usize>();
            self.apply_format(&text, at, w, cx);
        } else if let Some(worker) = &mut a.worker {
            worker.submit(r, Request::Format)
        }
    }
    fn apply_format(&mut self, text: &str, at: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.reader.update(cx, |r, cx| {
            let old = r.value();
            if old.as_ref() == text {
                return;
            }
            let scroll = r.code_scroll();
            let (range, replacement) = format_change(&old, text);
            r.apply_structural_edit(
                range,
                replacement,
                text.floor_char_boundary(at.min(text.len())),
                w,
                cx,
            );
            r.sync_code_scroll(scroll, cx);
        });
        self.toast(tr("已格式化文档"), cx);
        cx.notify();
    }
    pub(super) fn assistance_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(a) = &mut self.assistance else {
            return false;
        };
        let r = a.reader.read(cx);
        if !self.tools.editing
            || !r.focus_handle(cx).is_focused(w)
            || r.has_marked_text()
            || self.overlay != Overlay::None
            || self.dialog != Dialog::None
        {
            return false;
        }
        let m = &k.modifiers;
        match k.key.as_str() {
            "f" if m.alt
                && m.shift
                && !m.control
                && !m.platform
                && (a.yaml || a.worker.is_some()) =>
            {
                self.format_document(w, cx)
            }
            "space"
                if m.control
                    && !m.alt
                    && !m.platform
                    && !m.shift
                    && self.settings.lsp_assistance
                    && a.worker.is_some() =>
            {
                a.timer = None;
                a.cursor = r.cursor();
                a.worker.as_mut().unwrap().submit(r, Request::Complete)
            }
            "tab" | "enter" if r.completion_visible(cx) && *m == Modifiers::default() => {
                a.reader.update(cx, |r, cx| {
                    r.handle_action_for_context_menu(
                        Box::new(gpui_component::input::Enter { secondary: false }),
                        w,
                        cx,
                    )
                });
            }
            "escape" => {
                let visible = a.signature.take().is_some() || r.completion_visible(cx);
                if let Some(worker) = &mut a.worker {
                    worker.supersede()
                }
                a.reader.update(cx, |r, cx| r.dismiss_completions(cx));
                if !visible {
                    return false;
                }
                cx.notify()
            }
            "enter" | "backspace"
                if *m == Modifiers::default()
                    && let Some((range, text, at)) = brackets::edit(r, &k.key) =>
            {
                a.reader.update(cx, |r, cx| {
                    r.apply_structural_edit(range, &text, at, w, cx);
                });
            }
            "enter" if a.yaml && !r.completion_visible(cx) && *m == Modifiers::default() => {
                a.reader.update(cx, |r, cx| {
                    let selection = r.code_selection();
                    let text = r.text();
                    if !text.valid_bytes(&selection) {
                        return;
                    }
                    let start = text.line_start_offset(text.offset_to_point(selection.start).row);
                    let (end, mut newline) =
                        yaml::newline(&text.slice(start..selection.start).to_string());
                    if text.chars().take(4096).find(|ch| matches!(ch, '\n' | '\r')) == Some('\r') {
                        newline.insert(0, '\r')
                    }
                    let Some(from) = start.checked_add(end).filter(|&i| i <= selection.start)
                    else {
                        return;
                    };
                    r.apply_structural_edit(
                        from..selection.end,
                        &newline,
                        from + newline.len(),
                        w,
                        cx,
                    );
                });
            }
            _ => return false,
        }
        true
    }

    pub(super) fn signature_bar(&self, w: &Window, cx: &App) -> Option<AnyElement> {
        let a = self.assistance.as_ref()?;
        let sig = a.signature.as_ref()?;
        let caret = a.reader.read(cx).caret_bounds()?;
        let bounds = self.reading.bounds[0].get();
        if !bounds.contains(&caret.center()) {
            return None;
        }
        let width = px(540.).min(w.viewport_size().width - px(16.));
        let x = caret
            .left()
            .min(w.viewport_size().width - width - px(8.))
            .max(px(8.));
        let y = if caret.top() > bounds.top() + px(34.) {
            caret.top() - px(32.)
        } else {
            caret.bottom() + px(4.)
        };
        let highlight = HighlightStyle {
            color: Some(cx.theme().primary),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let label = StyledText::new(sig.label.clone())
            .with_highlights(sig.active.clone().map(|range| (range, highlight)));
        Some(
            deferred(
                div()
                    .absolute()
                    .left(x)
                    .top(y)
                    .max_w(width)
                    .bg(cx.theme().popover)
                    .text_color(cx.theme().foreground)
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .shadow_md()
                    .px_2()
                    .py_1()
                    .text_sm()
                    .flex()
                    .gap_2()
                    .debug_selector(|| "signature-help".into())
                    .when(sig.count > 1, |d| {
                        d.child(format!("{}/{}", sig.index + 1, sig.count))
                    })
                    .child(div().truncate().child(label)),
            )
            .into_any_element(),
        )
    }
}

// Trim only complete, identical scalars. A shared UTF-8 continuation byte
// alone must never shorten either replacement endpoint.
fn format_change<'a>(old: &str, text: &'a str) -> (std::ops::Range<usize>, &'a str) {
    let minimal = || {
        let prefix = old
            .bytes()
            .zip(text.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let start = old
            .floor_char_boundary(prefix)
            .min(text.floor_char_boundary(prefix));
        let suffix = old
            .get(start..)?
            .chars()
            .rev()
            .zip(text.get(start..)?.chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum::<usize>();
        let range = start..old.len().checked_sub(suffix)?;
        let replacement = text.get(start..text.len().checked_sub(suffix)?)?;
        old.get(range.clone())?;
        Some((range, replacement))
    };
    minimal().unwrap_or((0..old.len(), text))
}

#[cfg(test)]
mod tests {
    use super::format_change;
    #[test]
    fn unicode_format_change_is_reversible() {
        // U+4E2D and U+4E6D share a final continuation byte.
        let values = [
            "",
            "x",
            "中",
            "乭",
            "🙂",
            "🚀",
            "😀",
            "中a🙂",
            "a🧑‍💻中",
            "e\u{301}",
            "\r\n",
        ];
        for old in values {
            for new in values {
                for (left, right) in [("", ""), ("开🚀", "尾\r\n")] {
                    let mut original = format!("{left}{old}{right}");
                    let formatted = format!("{left}{new}{right}");
                    let (range, insert) = format_change(&original, &formatted);
                    assert!(original.get(range.clone()).is_some());
                    original.replace_range(range, insert);
                    assert_eq!(original, formatted);
                }
            }
        }
    }
}
