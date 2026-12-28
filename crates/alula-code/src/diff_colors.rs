//! Parse both snapshots before slicing ranges into visible rows. Parsing each
//! row independently would lose multiline strings, comments and type context.
use crate::{
    DiffLine, DiffRow, Highlight, HighlightProject, diff, files::check_cancel,
    syntax::highlight_cancellable,
};
use anyhow::Result;
use std::{path::Path, sync::atomic::AtomicBool};

const DIFF_COLOR_BYTES: usize = 2 * 1024 * 1024;

/// Coloring is optional. Cancellation stops the whole job, whereas an
/// unsupported language or a parser limit leaves a usable textual diff.
pub fn highlighted_diff(
    path: &Path,
    old: &str,
    new: &str,
    cancel: &AtomicBool,
) -> Result<Vec<DiffRow>> {
    highlighted_project_diff(None, path, old, new, cancel)
}

/// Only the right-hand working file may use project imports.
pub fn highlighted_project_diff(
    worktree: Option<&HighlightProject<'_>>,
    path: &Path,
    old: &str,
    new: &str,
    cancel: &AtomicBool,
) -> Result<Vec<DiffRow>> {
    progressive_project_diff(worktree, path, old, new, cancel, |_| {})
}

/// Deliver the final alignment and word marks before an expensive syntax pass.
/// The callback is skipped for small inputs, plain text and snapshots too
/// large to keep a second set of rows during coloring.
pub fn progressive_project_diff(
    worktree: Option<&HighlightProject<'_>>,
    path: &Path,
    old: &str,
    new: &str,
    cancel: &AtomicBool,
    preview: impl FnOnce(&[DiffRow]),
) -> Result<Vec<DiffRow>> {
    check_cancel(cancel)?;
    let mut rows = diff(old, new);
    check_cancel(cancel)?;
    let color = |source: &str, project| {
        if source.is_empty() || source.len() > DIFF_COLOR_BYTES {
            Vec::new()
        } else {
            highlight_cancellable(project, path, source, cancel).unwrap_or_default()
        }
    };
    // Both parses are independent. Avoid thread startup for small edits,
    // plain text and one-sided diffs. Only the working side may read imports.
    let language = crate::LanguageId::detect(path);
    let large = |s: &str| (8 * 1024..=DIFF_COLOR_BYTES).contains(&s.len());
    let supported = crate::grammars::get(language, false).is_some();
    if supported
        && rows.len() <= 20_000
        && old.len().max(new.len()) <= DIFF_COLOR_BYTES
        && (large(old) || large(new) || (worktree.is_some() && language == crate::LanguageId::Go))
    {
        preview(&rows);
        check_cancel(cancel)?;
    }
    let parallel = supported && large(old) && large(new);
    let (before, after) = if parallel {
        std::thread::scope(|scope| {
            let before = scope.spawn(|| color(old, None));
            let after = color(new, worktree);
            (before.join().expect("diff highlighter panicked"), after)
        })
    } else {
        let before = color(old, None);
        check_cancel(cancel)?;
        (before, color(new, worktree))
    };
    for (source, left, spans) in [(old, true, before), (new, false, after)] {
        check_cancel(cancel)?;
        if spans.is_empty() {
            continue;
        }
        let lines = rows.iter_mut().filter_map(|row| {
            if left {
                row.old.as_mut()
            } else {
                row.new.as_mut()
            }
        });
        annotate(source, lines, spans, cancel)?;
    }
    Ok(rows)
}

fn annotate<'a>(
    source: &str,
    lines: impl Iterator<Item = &'a mut DiffLine>,
    spans: Vec<Highlight>,
    cancel: &AtomicBool,
) -> Result<()> {
    // Captures are ordered by start. Keep active ranges across CRLF boundaries.
    let mut it = spans.iter().filter(|s| !s.range.is_empty()).peekable();
    let mut active = Vec::<&Highlight>::new();
    let mut offset = 0;
    for (raw, line) in source.split_inclusive('\n').zip(lines) {
        check_cancel(cancel)?;
        let end = offset + line.text.len();
        active.retain(|s| s.range.end > offset);
        while it.peek().is_some_and(|s| s.range.start < end) {
            active.push(it.next().unwrap());
        }
        for highlight in &active {
            let start = highlight.range.start.max(offset);
            let stop = highlight.range.end.min(end);
            if start < stop {
                line.highlights.push(Highlight {
                    range: start - offset..stop - offset,
                    kind: highlight.kind,
                });
            }
        }
        if line
            .highlights
            .windows(2)
            .any(|w| w[0].range.end > w[1].range.start)
        {
            line.highlights = disjoint(&line.highlights);
        }
        line.highlights.shrink_to_fit();
        offset += raw.len();
    }
    Ok(())
}

/// Inner captures (for example an escape within a string) temporarily own
/// the foreground. Prefer specific captures to generic variable names on ties.
pub(crate) fn disjoint(spans: &[Highlight]) -> Vec<Highlight> {
    let mut events = Vec::with_capacity(spans.len() * 2);
    for (i, s) in spans.iter().enumerate() {
        events.push((s.range.start, true, i));
        events.push((s.range.end, false, i));
    }
    events.sort_unstable();
    let mut active = std::collections::BTreeSet::new();
    let mut runs = Vec::new();
    let mut cursor = 0;
    for (at, starts, index) in events {
        if at > cursor
            && let Some(&(_, _, owner)) = active.first()
        {
            let style: &Highlight = &spans[owner];
            runs.push(Highlight {
                range: cursor..at,
                kind: style.kind,
            });
        }
        cursor = at;
        let span = &spans[index];
        let fallback = matches!(span.kind, "variable" | "property");
        let key = (span.range.len(), fallback, index);
        if starts {
            active.insert(key);
        } else {
            active.remove(&key);
        }
    }
    runs
}
