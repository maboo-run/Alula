//! Transient source highlights use the live rope. No index or disk query is needed.
use super::*;
use gpui_component::input::RopeExt as _;
use navigation::is_identifier;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Words {
    pub selection: Option<Range<usize>>,
    word: Option<SharedString>,
    pub marks: Arc<[(usize, usize)]>,
    task: Option<Task<()>>,
}

/// Expand a UTF-8 caret in a rope or a review line. Keep the work bounded
/// even when the whole file is a single identifier.
fn identifier_span(
    at: usize,
    before: impl Iterator<Item = char>,
    after: impl Iterator<Item = char>,
    limit: usize,
) -> Option<Range<usize>> {
    let count = |c: &char| is_identifier(*c);
    let left = before
        .take(limit + 1)
        .take_while(count)
        .map(char::len_utf8)
        .sum::<usize>();
    let right = after
        .take(limit + 1)
        .take_while(count)
        .map(char::len_utf8)
        .sum::<usize>();
    (1..=limit)
        .contains(&(left + right))
        .then(|| at - left..at + right)
}

/// The nearest caret can be on either side of the Java annotation's @.
/// Keep it in the hit rectangle without changing word selection or search.
pub(super) fn hover_span(
    path: &Path,
    at: usize,
    mut before: impl Iterator<Item = char> + Clone,
    after: impl Iterator<Item = char> + Clone,
) -> Option<Range<usize>> {
    let lang = alula_code::LanguageId::detect(path);
    if navigation::java_annotation_prefix(lang, after.clone()) {
        let name = identifier_span(at + 1, std::iter::empty(), after.skip(1), 1024)?;
        return Some(at..name.end);
    }
    let mut word = identifier_span(at, before.clone(), after, 1024)?;
    if lang == alula_code::LanguageId::Java && before.find(|&c| !is_identifier(c)) == Some('@') {
        word.start -= 1;
    }
    Some(word)
}

pub(super) fn identifier(input: &InputState, caret: bool) -> Option<SharedString> {
    const LIMIT: usize = 512;
    let mut range = input.code_selection();
    let text = input.text();
    if !text.valid_bytes(&range) {
        return None;
    }
    if range.is_empty() {
        if !caret || input.has_marked_text() {
            return None;
        }
        let at = range.start;
        range = identifier_span(at, text.chars_at(at).reversed(), text.chars_at(at), LIMIT)?;
    }
    if range.is_empty() || range.len() > LIMIT {
        return None;
    }
    let word = text.slice(range).to_string();
    (word.chars().all(is_identifier) && !word.chars().all(char::is_numeric)).then(|| word.into())
}

pub(super) fn whole(line: &str, start: usize, len: usize) -> bool {
    !line[..start].chars().next_back().is_some_and(is_identifier)
        && !line[start + len..]
            .chars()
            .next()
            .is_some_and(is_identifier)
}

impl Workspace {
    pub(super) fn update_words(&mut self, w: &Window, cx: &mut Context<Self>) {
        let input = self.reader.read(cx);
        if self.page != Page::Code
            || self.file_find_visible
            || !self.content_loaded
            || self.rendered.is_some()
            || self.editing_conflict
            || input.has_marked_text()
            || !input.focus_handle(cx).is_focused(w)
        {
            self.words = Words::default();
            return;
        }
        let range = input.code_selection();
        if self.words.selection.as_ref() == Some(&range) {
            return;
        }
        self.words.selection = Some(range);
        let next = identifier(input, true);
        if self.words.word == next {
            return;
        }
        self.words.word = next.clone();
        self.words.task = None;
        self.words.marks = Arc::default();
        let Some(word) = next else { return };
        let text = input.text().clone();
        let timer = cx.background_executor().timer(Duration::from_millis(120));
        self.words.task = Some(cx.spawn(async move |weak, cx| {
            timer.await;
            let query = word.clone();
            let marks = cx
                .background_executor()
                .spawn(async move {
                    let text = text.to_string();
                    text.split('\n')
                        .enumerate()
                        .filter_map(|(row, line)| {
                            line.match_indices(query.as_str())
                                .any(|(i, hit)| whole(line, i, hit.len()))
                                .then_some((row, 0))
                        })
                        .collect::<Arc<[_]>>()
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if s.words.word.as_ref() == Some(&word) {
                    s.words.marks = marks;
                    cx.notify();
                }
            });
        }));
    }
}
