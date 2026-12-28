//! Count the source buffer once per revision, shared by all Markdown views.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use unicode_segmentation::UnicodeSegmentation;

fn counts(source: &str) -> (usize, usize) {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    // Unicode word boundaries keep apostrophes and decimal separators within
    // words. Count CJK graphemes individually, even next to Latin characters.
    let mut words = 0;
    let mut chars = 0;
    let mut start = 0;
    for (at, grapheme) in source.grapheme_indices(true) {
        let c = grapheme.chars().next().unwrap();
        if !c.is_whitespace() {
            chars += 1;
        }
        if matches!(c,
            '\u{3041}'..='\u{3096}' | '\u{30a1}'..='\u{30fa}' |
            '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' |
            '\u{ac00}'..='\u{d7a3}' | '\u{f900}'..='\u{faff}' |
            '\u{ff66}'..='\u{ff9d}' | '\u{20000}'..='\u{2fa1f}' |
            '\u{30000}'..='\u{323af}'
        ) {
            words += 1 + source[start..at].unicode_words().count();
            start = at + grapheme.len();
        }
    }
    (words + source[start..].unicode_words().count(), chars)
}

pub(super) struct Statistics {
    key: (EntityId, u64),
    counts: Option<(usize, usize)>,
    _task: Option<Task<()>>,
}

impl Workspace {
    pub(super) fn markdown_statistics(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.page != Page::Code
            || !self.content_loaded
            || self.editing_conflict
            || !self.selected.as_deref().is_some_and(media::markdown)
        {
            self.tools.statistics = None;
            return None;
        }
        let input = self.reader.read(cx);
        let key = (self.reader.entity_id(), input.code_revision());
        if self.tools.statistics.as_ref().is_none_or(|v| v.key != key) {
            let text = input.text().clone();
            let (value, task) = if text.len() < live_markdown::ASYNC_THRESHOLD {
                (Some(counts(&text.to_string())), None)
            } else {
                // Dropping a pending task on the next edit cancels its timer.
                let task = cx.spawn(async move |view, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(120))
                        .await;
                    let value = cx
                        .background_executor()
                        .spawn(async move { counts(&text.to_string()) })
                        .await;
                    let _ = view.update(cx, |s, cx| {
                        if let Some(stats) = &mut s.tools.statistics
                            && stats.key == key
                        {
                            stats.counts = Some(value);
                            cx.notify();
                        }
                    });
                });
                (None, Some(task))
            };
            self.tools.statistics = Some(Statistics {
                key,
                counts: value,
                _task: task,
            });
        }
        let (words, chars) = self.tools.statistics.as_ref()?.counts?;
        Some(
            div()
                .id("markdown-statistics")
                .debug_selector(move || format!("markdown-count-{words}-{chars}"))
                .flex_shrink_0()
                .mr_2()
                .child(tf!(
                    "{words} 词 · {chars} 字符",
                    "Words: {words} · Characters: {chars}"
                ))
                .tooltip(|w, cx| {
                    gpui_component::tooltip::Tooltip::new(tr(
                        "按 Markdown 源码统计，汉字、假名和韩文逐字计，英文按词计。字符不含空白。",
                    ))
                    .build(w, cx)
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::counts;
    #[test]
    fn markdown_stats_unicode_words_and_visible_graphemes() {
        for (source, words, chars) in [
            ("", 0, 0),
            ("\u{feff}中文Rust 3.14\r\n", 4, 10),
            ("can't  e\u{301} 👩🏽‍💻!", 2, 8),
            ("汉字 かな カナ 한글", 8, 8),
            ("# Hello, 世界！", 3, 10),
            ("𠀀ＡＢＣ", 2, 4),
        ] {
            assert_eq!(counts(source), (words, chars), "{source:?}");
        }
    }
}
