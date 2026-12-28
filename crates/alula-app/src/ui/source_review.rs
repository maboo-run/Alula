//! Read-only comparison of the editor snapshot, independent of the index
//! and the workbench's staged/unstaged review session.
use super::*;
use alula_code::DiffKind;
use alula_platform::i18n::tr;
use alula_platform::tf;
use gpui_component::menu::PopupMenu;
use std::ops::Range;

pub(super) struct Review {
    title: String,
    pub cancel: Arc<AtomicBool>,
    preview: Option<Preview>,
    pub message: String,
    revisions: Vec<Revision>,
    index: usize,
    list: UniformListScrollHandle,
    neighbors: Sender<usize>,
}
#[cfg(test)]
impl Review {
    pub fn offsets(&self) -> (f32, f32) {
        let p = self.preview.as_ref().unwrap();
        (
            p.display.offset.get(),
            p.scroll.0.borrow().base_handle.offset().y.into(),
        )
    }
    pub fn selected_commit(&self) -> &Commit {
        &self.revisions[self.index].commit
    }
    pub fn compared(&self) -> Option<&[DiffRow]> {
        self.preview.as_ref().map(|p| p.rows.as_slice())
    }
}
impl Drop for Review {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
pub(super) struct Revision {
    commit: Commit,
    path: PathBuf,
    rows: Arc<Vec<DiffRow>>,
    context: Option<ContextRequest>,
}

impl Revision {
    fn anchor(&self) -> alula_core::BlameLine {
        // A range may include unchanged lines before the edit. Skip these
        // and any context loaded after selection. Merges can lack a patch.
        let line = self
            .rows
            .iter()
            .skip_while(|row| row.kind == DiffKind::Equal)
            .find_map(|row| row.new.as_ref().map(|line| line.number))
            .unwrap_or_default();
        alula_core::BlameLine {
            id: self.commit.id.clone(),
            author: self.commit.author.clone(),
            date: self.commit.date.clone(),
            summary: self.commit.subject.clone(),
            original_path: Some(self.path.clone()),
            original_line: line,
            line,
            uncommitted: false,
        }
    }
}

struct Preview {
    has_changes: bool,
    labels: [String; 2],
    rows: Arc<Vec<DiffRow>>,
    display: diff::Display,
    scroll: UniformListScrollHandle,
}
pub(super) enum Outcome {
    History(String, String),
    Disk(disk::Snapshot, Arc<Vec<DiffRow>>),
    Lines(Vec<Revision>),
    Context(usize, Arc<Vec<DiffRow>>),
}

impl Preview {
    fn new(labels: [String; 2], rows: Arc<Vec<DiffRow>>) -> Self {
        let scroll = UniformListScrollHandle::new();
        let change = rows.iter().position(|r| r.kind != DiffKind::Equal);
        if let Some(first) = change {
            scroll.scroll_to_item(first.saturating_sub(3), ScrollStrategy::Top);
        }
        Self {
            has_changes: change.is_some(),
            labels,
            display: diff::Display::new(&rows, &[], false),
            rows,
            scroll,
        }
    }
}

impl Review {
    pub fn selected_text(&self) -> Option<String> {
        let p = self.preview.as_ref()?;
        if let Some(text) = p.display.selected_text(&p.rows) {
            return Some(text);
        }
        let (left, number) = p.display.selected_line.get()?;
        p.rows
            .iter()
            .filter_map(|r| if left { r.old.as_ref() } else { r.new.as_ref() })
            .find(|line| line.number == number)
            .map(|l| l.text.clone())
    }

    fn pick(&mut self, i: usize) {
        let Some(rev) = self.revisions.get(i) else {
            return;
        };
        self.index = i;
        let _ = self.neighbors.send(i);
        let parent = rev.commit.parents.first().map_or_else(
            || tr("新增").into(),
            |id| tf!("修改前 · {id:.8}", "Before · {id:.8}"),
        );
        self.preview = Some(Preview::new(
            [
                parent,
                tf!("修改后 · {:.8}", "After · {:.8}", rev.commit.id),
            ],
            rev.rows.clone(),
        ));
    }

    pub fn key(&mut self, key: &str) -> bool {
        let Some(last) = self.revisions.len().checked_sub(1) else {
            return false;
        };
        let i = match key {
            "up" => self.index.saturating_sub(1),
            "down" => (self.index + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        self.pick(i);
        self.list.scroll_to_item(i, ScrollStrategy::Center);
        true
    }
}

// Git log -L ignores -U. Keep its exact tracked rows and read only the
// selected revision's neighboring lines from each pinned Git object.
const CONTEXT: usize = 3;

struct ContextRequest {
    old: Option<(String, PathBuf)>,
    insertion: Option<usize>,
    new: (String, PathBuf),
    rows: Arc<Vec<DiffRow>>,
}

impl ContextRequest {
    fn new(commit: &Commit, patch: &str, rows: Arc<Vec<DiffRow>>) -> Option<Self> {
        if rows.is_empty() || commit.parents.len() > 1 {
            return None;
        }
        let header = patch.split_once("\n@@ ")?.0;
        let path = |prefix: &str| {
            let name = header.lines().find_map(|l| l.strip_prefix(prefix))?;
            (!name.contains(char::REPLACEMENT_CHARACTER)).then(|| PathBuf::from(name))
        };
        // Use the two paths in this patch, not the path of today's file.
        // Opaque or quoted names fall back to the original tracked rows.
        let old = if header.lines().any(|l| l == "--- /dev/null") {
            None
        } else {
            Some((commit.parents.first()?.clone(), path("--- a/")?))
        };
        let insertion = if old.is_some() && rows.iter().all(|r| r.old.is_none()) {
            // For an insertion git log -L uses the old line immediately after
            // the inserted span, except at the start of the file where it uses 0.
            Some(
                alula_core::patch_ranges(patch.as_bytes())
                    .first()?
                    .old
                    .start
                    .max(1),
            )
        } else {
            None
        };
        Some(Self {
            old,
            insertion,
            new: (commit.id.clone(), path("+++ b/")?),
            rows,
        })
    }

    fn load(self, repo: &Repository) -> Arc<Vec<DiffRow>> {
        let neighbors = |source: &(String, PathBuf), left: bool| {
            let mut tracked = self
                .rows
                .iter()
                .filter_map(|row| {
                    if left {
                        row.old.as_ref()
                    } else {
                        row.new.as_ref()
                    }
                })
                .peekable();
            let (first, last) = if left && let Some(line) = self.insertion {
                (line, line - 1)
            } else {
                (tracked.peek()?.number, tracked.clone().next_back()?.number)
            };
            let text = String::from_utf8(repo.read_revision(&source.0, &source.1).ok()?).ok()?;
            let mut before = Vec::new();
            let mut after = Vec::new();
            for (i, line) in text
                .lines()
                .enumerate()
                .take(last + CONTEXT)
                .skip(first.saturating_sub(CONTEXT + 1))
            {
                let number = i + 1;
                if number >= first && number <= last {
                    if tracked.peek().is_some_and(|r| r.number == number)
                        && tracked.next()?.text != line
                    {
                        return None;
                    }
                    continue;
                }
                let dest = if number < first {
                    &mut before
                } else {
                    &mut after
                };
                dest.push(alula_code::DiffLine {
                    number,
                    text: line.into(),
                    changed: Vec::new(),
                    highlights: Vec::new(),
                });
            }
            tracked.next().is_none().then_some((before, after))
        };
        let Some((new_before, new_after)) = neighbors(&self.new, false) else {
            return self.rows;
        };
        let (old_before, old_after) = if let Some(old) = &self.old {
            let Some(lines) = neighbors(old, true) else {
                return self.rows;
            };
            lines
        } else {
            Default::default()
        };
        let mut output = Vec::with_capacity(self.rows.len() + 2 * CONTEXT);
        // Align preceding rows at the hunk, and following rows at their start.
        // Context stays neutral, including the untracked part of an initial add.
        let context =
            |old: Vec<alula_code::DiffLine>, new: Vec<alula_code::DiffLine>, before: bool| {
                let len = old.len().max(new.len());
                let mut old = old.into_iter();
                let mut new = new.into_iter();
                (0..len).map(move |i| DiffRow {
                    kind: DiffKind::Equal,
                    old: if before && old.len() < len - i {
                        None
                    } else {
                        old.next()
                    },
                    new: if before && new.len() < len - i {
                        None
                    } else {
                        new.next()
                    },
                })
            };
        output.extend(context(old_before, new_before, true));
        output.extend(Arc::unwrap_or_clone(self.rows));
        output.extend(context(old_after, new_after, false));
        Arc::new(output)
    }
}

// Git -L returns only the tracked hunks. Keep each side's own line numbers,
// even when edits above the selection have moved it to a different location.
fn historical_rows(patch: &str) -> Vec<DiffRow> {
    let mut rows = Vec::new();
    for (range, hunk) in alula_core::patch_ranges(patch.as_bytes())
        .into_iter()
        .zip(patch.split("\n@@ ").skip(1))
    {
        let (mut old, mut new) = (String::new(), String::new());
        for line in hunk.split_inclusive('\n').skip(1) {
            match line.as_bytes().first() {
                Some(b' ') => {
                    old.push_str(&line[1..]);
                    new.push_str(&line[1..])
                }
                Some(b'-') => old.push_str(&line[1..]),
                Some(b'+') => new.push_str(&line[1..]),
                Some(b'\\') => continue,
                _ => break,
            }
        }
        for mut row in alula_code::diff(&old, &new) {
            if let Some(l) = &mut row.old {
                l.number += range.old.start.saturating_sub(1);
            }
            if let Some(l) = &mut row.new {
                l.number += range.new.start.saturating_sub(1);
            }
            rows.push(row);
        }
    }
    rows
}

fn load(
    repo: &Repository,
    path: &Path,
    text: &str,
    range: Option<Range<usize>>,
    cancel: &AtomicBool,
) -> anyhow::Result<Outcome> {
    let head = repo
        .history(0, 1)?
        .pop()
        .ok_or_else(|| anyhow::anyhow!(tr("当前仓库尚无提交")))?
        .id;
    let Some(range) = range else {
        return Ok(Outcome::History(head, format!("path:{}", path.display())));
    };
    let old = String::from_utf8(repo.read_revision(&head, path)?)?;
    anyhow::ensure!(!old.contains('\0'), tr("HEAD 中的文件不是文本"));
    let rows = alula_code::diff(&old, text);
    let mut lines = rows
        .iter()
        .filter(|row| {
            row.new
                .as_ref()
                .is_some_and(|l| range.contains(&(l.number - 1)))
        })
        .filter_map(|row| row.old.as_ref().map(|l| l.number));
    let first = lines
        .next()
        .ok_or_else(|| anyhow::anyhow!(tr("所选行都是新增内容，尚无提交历史")))?;
    let last = lines.next_back().unwrap_or(first);
    line_history(repo, &head, path, first, last, cancel)
}

fn line_history(
    repo: &Repository,
    head: &str,
    path: &Path,
    first: usize,
    last: usize,
    cancel: &AtomicBool,
) -> anyhow::Result<Outcome> {
    let mut revisions = Vec::new();
    for (commit, patch) in repo.line_changes(head, path, first, last)? {
        anyhow::ensure!(!cancel.load(Ordering::Relaxed), tr("已取消"));
        let mut rows = Arc::new(historical_rows(&patch));
        let mut context = ContextRequest::new(&commit, &patch, rows.clone());
        // Keep the path from this revision even after the worker takes the
        // context request. The same file can have several historical names.
        let historical_path = context
            .as_ref()
            .map_or_else(|| path.to_owned(), |request| request.new.1.clone());
        if revisions.is_empty()
            && let Some(request) = context.take()
        {
            drop(rows);
            rows = request.load(repo);
        }
        revisions.push(Revision {
            commit,
            path: historical_path,
            rows,
            context,
        });
    }
    anyhow::ensure!(!revisions.is_empty(), tr("所选行尚无提交历史"));
    Ok(Outcome::Lines(revisions))
}

impl Workspace {
    pub(super) fn open_line_commit(
        &mut self,
        index: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(review) = &self.tools.review else {
            return false;
        };
        let Some(revision) = review.revisions.get(index.unwrap_or(review.index)) else {
            return false;
        };
        let record = revision.anchor();
        if self.park_source(cx) {
            self.jump_to_commit(record, w, cx);
            self.history_focus.focus(w);
        }
        true
    }

    pub(super) fn line_commit_menu(
        &self,
        menu: PopupMenu,
        index: usize,
        cx: &Context<Self>,
    ) -> PopupMenu {
        let Some(review) = &self.tools.review else {
            return menu;
        };
        let Some(revision) = review.revisions.get(index) else {
            return menu;
        };
        let id = revision.commit.id.clone();
        let cancel = review.cancel.clone();
        let open =
            source_tools::command("menu-line-commit", tr("跳转到提交历史"), format!("{id:.8}"))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if !cancel.load(Ordering::Relaxed) {
                        s.open_line_commit(Some(index), w, cx);
                    }
                }));
        source_tools::copy_item(menu.item(open), tr("复制提交号"), id, &cx.weak_entity())
    }

    pub(super) fn review_source(
        &mut self,
        range: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.reader.read(cx).value();
        self.start_review(range.as_ref(), w, cx, {
            let range = range.clone();
            move |repo, path, cancel| load(repo, path, &text, range, cancel)
        });
    }

    pub(super) fn review_attribution(
        &mut self,
        record: alula_core::BlameLine,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = record.line.saturating_sub(1)..record.line;
        let Some(original) = record.original_path else {
            self.review_source(Some(range), w, cx);
            return;
        };
        // The blame result pins the exact version and pre-rename coordinates.
        self.start_review(Some(&range), w, cx, move |repo, _, cancel| {
            line_history(
                repo,
                &record.id,
                &original,
                record.original_line,
                record.original_line,
                cancel,
            )
        });
    }

    pub(super) fn review_disk(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(path), Some(root)) = (self.selected.clone(), self.root.clone()) else {
            return;
        };
        let limit = self.reader_file_limit();
        let title = tf!("磁盘变更 · {}", "Disk changes · {}", path.display());
        let key = self.session.key();
        let draft = self.reader.read(cx).value();
        let tx = self.sender.clone();
        let (cancel, _) = self.begin_review(title, tr("正在对比…"), w);
        cx.background_executor()
            .spawn(async move {
                let disk = disk::read(&root, &path, limit);
                let rows = disk
                    .as_ref()
                    .map(|text| alula_code::diff(text, &draft))
                    .unwrap_or_default();
                let _ = tx.send(Response::SourceReview(
                    key,
                    cancel,
                    Ok(Outcome::Disk(disk, Arc::new(rows))),
                ));
            })
            .detach();
        cx.notify();
    }

    fn begin_review(
        &mut self,
        title: String,
        message: &str,
        w: &mut Window,
    ) -> (Arc<AtomicBool>, Receiver<usize>) {
        let cancel = Arc::new(AtomicBool::new(false));
        let (neighbors, pending) = mpsc::channel();
        self.tools.review = Some(Review {
            neighbors,
            title,
            cancel: cancel.clone(),
            preview: None,
            revisions: Vec::new(),
            index: 0,
            list: UniformListScrollHandle::new(),
            message: message.into(),
        });
        self.overlay = Overlay::SourceReview;
        self.focus.focus(w);
        (cancel, pending)
    }

    fn start_review(
        &mut self,
        range: Option<&Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&Repository, &Path, &AtomicBool) -> anyhow::Result<Outcome> + Send + 'static,
    ) {
        let (Some(root), Some(path)) = (self.root.clone(), self.selected.clone()) else {
            return;
        };
        if !self.can_edit_source() || self.busy || self.tools.saving {
            return;
        }
        let title = format!(
            "{}{}",
            path.display(),
            range.map(source_tools::suffix).unwrap_or_default()
        );
        let key = self.session.key();
        let reader = self.review_reader(&root);
        let tx = self.sender.clone();
        let (cancel, pending) = self.begin_review(title, tr("正在读取 Git 版本…"), w);
        std::thread::spawn(move || {
            let repo = match reader(CancellationToken::from_flag(cancel.clone())) {
                Ok(repo) => repo,
                Err(err) => {
                    let _ = tx.send(Response::SourceReview(key, cancel, Err(err)));
                    return;
                }
            };
            let mut result = run(&repo, &path, &cancel);
            let mut requests: Vec<_> = match &mut result {
                Ok(Outcome::Lines(rows)) => rows.iter_mut().map(|r| r.context.take()).collect(),
                _ => Vec::new(),
            };
            if tx
                .send(Response::SourceReview(key.clone(), cancel.clone(), result))
                .is_err()
            {
                return;
            }
            // One cancellable worker per open review. Skip intervening selections
            // during fast keyboard navigation, and read each version only once.
            while requests.iter().any(Option::is_some)
                && let Ok(first) = pending.recv()
            {
                let index = pending.try_iter().last().unwrap_or(first);
                let Some(request) = requests.get_mut(index).and_then(Option::take) else {
                    continue;
                };
                let rows = request.load(&repo);
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let _ = tx.send(Response::SourceReview(
                    key.clone(),
                    cancel.clone(),
                    Ok(Outcome::Context(index, rows)),
                ));
            }
        });
        cx.notify()
    }

    pub(super) fn finish_source_review(
        &mut self,
        outcome: anyhow::Result<Outcome>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(review) = self.tools.review.as_mut() else {
            return;
        };
        match outcome {
            Err(e) => {
                review.message = tf!("无法读取 Git 记录 · {e}", "Can’t read Git history · {e}")
            }
            Ok(Outcome::Disk(disk, rows)) => {
                if disk.is_ok() {
                    review.message = tr("只读对比").into();
                    review.preview = Some(Preview::new(
                        [tr("磁盘版本").into(), tr("当前编辑内容").into()],
                        rows,
                    ));
                } else {
                    review.message = tr("无法读取磁盘版本，请关闭对比后重新检查").into();
                }
                self.show_disk_notice(disk, cx);
            }
            Ok(Outcome::History(head, query)) => {
                self.tools.review = None;
                self.overlay = Overlay::None;
                self.show_history("HEAD".into(), Some(head), query, w, cx);
            }
            Ok(Outcome::Context(index, rows)) => {
                if let Some(rev) = review.revisions.get_mut(index)
                    && !Arc::ptr_eq(&rev.rows, &rows)
                {
                    rev.rows = rows;
                    if review.index == index {
                        let previous = review.preview.take();
                        review.pick(index);
                        if let (Some(previous), Some(current)) = (previous, &mut review.preview) {
                            current.display.offset = previous.display.offset;
                            current.display.selected_line = previous.display.selected_line;
                        }
                    }
                }
            }
            Ok(Outcome::Lines(revisions)) => {
                review.title.insert_str(0, tr("行历史 · "));
                review.message = tf!("{} 次提交", "Commits: {}", revisions.len());
                review.revisions = revisions;
                review.pick(0);
            }
        }
    }
    pub(super) fn source_review_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(review) = &self.tools.review else {
            return div().into_any_element();
        };
        let card = popover_card(cx)
            .debug_selector(|| "source-comparison".into())
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .p_3()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(review.title.clone()),
                    )
                    .when(review.preview.is_some(), |d| {
                        d.child(
                            div()
                                .text_color(cx.theme().muted_foreground)
                                .child(review.message.clone()),
                        )
                    })
                    .child(
                        Button::new("close-source-review")
                            .ghost()
                            .small()
                            .icon(IconName::Close)
                            .tooltip(tr("关闭 · Esc"))
                            .on_click(cx.listener(|s, _, w, cx| s.close_overlay(w, cx))),
                    ),
            )
            .when(review.preview.is_none(), |d| {
                d.child(div().p_3().child(review.message.clone()))
            })
            .when_some(review.preview.as_ref(), |d, preview| {
                d.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .gap_2()
                        .when(!review.revisions.is_empty(), |d| {
                            d.child(self.revision_list(review, cx))
                        })
                        .child(self.history_preview(preview, cx)),
                )
            });
        self.sheet(card.into_any_element(), cx)
    }

    fn history_preview(&self, preview: &Preview, cx: &mut Context<Self>) -> Div {
        let pane = div()
            .debug_selector(|| "history-preview".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0();
        if !preview.has_changes {
            return pane.items_center().justify_center().child(
                div()
                    .debug_selector(|| "history-no-diff".into())
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("两个版本内容一致")),
            );
        }
        let font = self.settings.font_size;
        pane.gap_2()
            .child(
                div()
                    .flex()
                    .rounded_md()
                    .bg(cx.theme().muted)
                    .py_1()
                    .text_sm()
                    .child(
                        div()
                            .w(relative(0.5))
                            .pl_2()
                            .child(preview.labels[0].clone()),
                    )
                    .child(div().pl_2().child(preview.labels[1].clone())),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .rounded_md()
                    .bg(cx
                        .theme()
                        .highlight_theme
                        .style
                        .editor_background
                        .unwrap_or(cx.theme().background))
                    .child(
                        uniform_list(
                            "source-diff",
                            preview.rows.len(),
                            cx.processor(move |s, range: Range<usize>, _, cx| {
                                let Some(p) =
                                    s.tools.review.as_ref().and_then(|r| r.preview.as_ref())
                                else {
                                    return vec![];
                                };
                                p.display.clear_layouts();
                                range
                                    .map(|i| {
                                        let row = &p.rows[i];
                                        div()
                                            .debug_selector(|| format!("source-diff-{i}"))
                                            .flex()
                                            .w_full()
                                            .h(px(font + 9.))
                                            .children(p.display.cells(
                                                row,
                                                None,
                                                row.kind != DiffKind::Equal,
                                                font,
                                                i,
                                                cx,
                                            ))
                                    })
                                    .collect()
                            }),
                        )
                        .track_scroll(preview.scroll.clone())
                        .size_full(),
                    )
                    .child(preview.display.scroll_layer(font, px(0.), &preview.scroll)),
            )
    }

    fn revision_list(&self, review: &Review, cx: &mut Context<Self>) -> AnyElement {
        div()
            .w(px(264.))
            .max_w(relative(0.32))
            .border_r_1()
            .border_color(cx.theme().border)
            .pr_2()
            .child(
                uniform_list(
                    "line-history",
                    review.revisions.len(),
                    cx.processor(|s, range: Range<usize>, _, cx| {
                        let Some(review) = &s.tools.review else {
                            return vec![];
                        };
                        range
                            .map(|i| {
                                let c = &review.revisions[i].commit;
                                let details =
                                    format!("{:.8} · {:.10} · {}", c.id, c.date, c.author);
                                let tip = tf!("{}\n{} · {}\n{}\n双击或按回车跳转到提交历史", "{}\n{} · {}\n{}\nDouble-click or press Enter for commit history",
                                    c.subject, c.author, c.date, c.id
                                );
                                div()
                                    .id(("line-commit", i))
                                    .tooltip(move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(tip.clone())
                                            .build(w, cx)
                                    })
                                    .debug_selector(|| format!("line-commit-{i}"))
                                    .cursor_pointer()
                                    .rounded_md()
                                    .p_2()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .hover(|d| d.bg(cx.theme().muted))
                                    .when(i == review.index, |d| {
                                        d.bg(cx.theme().primary.opacity(0.13))
                                    })
                                    .child(div().truncate().child(c.subject.clone()))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(details),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |s, _, w, cx| {
                                            s.show_line_menu(
                                                source_tools::MenuTarget::LineCommit(i),
                                                w,
                                                cx,
                                            );
                                        }),
                                    )
                                    .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                        if e.click_count() == 2 {
                                            s.open_line_commit(Some(i), w, cx);
                                        } else if let Some(r) = &mut s.tools.review {
                                            r.pick(i);
                                            cx.notify();
                                        }
                                    }))
                            })
                            .collect()
                    }),
                )
                .map(|list| viewport::scroll_list("line-history-scroll", list, &review.list))
                .size_full(),
            )
            .into_any_element()
    }
}
