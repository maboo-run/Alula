//! Complete an opener as a single, undoable edit. Only real typing in the
//! live editor goes through this path. Paste, IME composition and load do not.
use super::*;

pub(super) fn plain_caret(
    r: &mut InputState,
    w: &mut Window,
    cx: &mut Context<InputState>,
) -> bool {
    r.marked_text_range(w, cx).is_none()
        && r.selected_text_range(false, w, cx)
            .is_some_and(|s| s.range.is_empty())
}

impl Document {
    pub(super) fn pair(
        &self,
        reader: &Entity<InputState>,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut App,
    ) {
        let stroke = &event.keystroke;
        if event.is_held
            || stroke.modifiers.control
            || stroke.modifiers.platform
            || stroke.modifiers.alt
        {
            return;
        }
        let (key, fence) = match stroke.key_char.as_deref() {
            Some("`") => ("`", "```"),
            Some("~") => ("~", "~~~"),
            _ => return,
        };
        reader.update(cx, |r, cx| {
            let caret = r.cursor();
            if caret < 2 || self.blocks.in_block(caret) || !plain_caret(r, w, cx) {
                return;
            }
            let value = r.value();
            let (before, after) = value.split_at(caret);
            let line = before.rsplit('\n').next().unwrap_or_default();
            if line != &fence[..2] || !(after.is_empty() || after.starts_with(['\r', '\n'])) {
                return;
            }
            // Reuse a lone closer when repairing an opener, but never
            // borrow the first line of the next complete code block.
            let mut following = after
                .lines()
                .skip(1)
                .filter(|s| s.trim_start().starts_with(fence));
            if following.next().is_some_and(|s| s.trim() == fence) && following.next().is_none() {
                return;
            }
            let nl = if value.contains("\r\n") { "\r\n" } else { "\n" };
            r.start_undo_step();
            r.replace_text_in_range(None, &format!("{key}{nl}{nl}{fence}"), w, cx);
            r.set_cursor_position(reading::cursor(&r.value(), caret + 1), w, cx);
            cx.stop_propagation();
        });
    }
}

// The blank body already exists. Enter should move into it without
// inserting a second empty row. Backspace reverses an empty pair.
pub(super) fn empty_pair(
    doc: &Document,
    reader: &Entity<InputState>,
    delete: bool,
    w: &mut Window,
    cx: &mut App,
) {
    reader.update(cx, |r, cx| {
        let pos = r.cursor();
        if !doc.blocks.opener_at(pos) || !plain_caret(r, w, cx) {
            return;
        }
        let text = r.value();
        let (before, after) = text.split_at(pos);
        let line = before.rsplit('\n').next().unwrap_or_default();
        let Some(fence) = line.get(..3).filter(|s| matches!(*s, "```" | "~~~")) else {
            return;
        };
        let nl = if after.starts_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let rest = format!("{nl}{nl}{fence}");
        if !after
            .strip_prefix(&rest)
            .is_some_and(|tail| tail.is_empty() || tail.starts_with(['\r', '\n']))
        {
            return;
        }
        if delete {
            if line != fence {
                return;
            }
            let at = before.encode_utf16().count();
            r.start_undo_step();
            r.replace_text_in_range(Some(at - 1..at + rest.len()), "", w, cx);
        } else {
            r.set_cursor_position(reading::cursor(&text, pos + nl.len()), w, cx);
        }
        cx.stop_propagation();
    });
}
