//! Pin both sides before listing files. Later file clicks must not follow
//! moving branch names to a different revision.
use super::*;
use alula_core::{Comparison, RefKind};
use alula_platform::i18n::tr;
use alula_platform::tf;
use branches::short;
use branches::{CompareRows, RefRow};

#[derive(Default)]
pub(super) struct State {
    pub filter: SharedString,
    pub expanded: BTreeSet<PathBuf>,
    pub tree: Arc<Vec<TreeEntry>>,
    pub base: String,
    pub reversed: bool,
    pub summary: Option<Comparison>,
    pub trees: Option<Arc<alula_core::DiffTrees>>,
    pub authors: [String; 2],
    pub loading: bool,
    pub error: Option<String>,
    resume: Option<ReviewPosition>,
    working: Option<WorkingPosition>,
    pub preferred: Option<PathBuf>,
}

// The list and diff handles are shared with other Git views. Park the
// comparison's handles while away, including partial rows and pending scrolls.
pub(super) struct ReviewPosition {
    listing: Option<Listing>,
    file: Option<FileContent>,
    authors: [String; 2],
    pub target: DiffTarget,
    pub path: PathBuf,
    pub viewport: ReviewViewport,
    pub tree: ReviewTree,
    pub anchor: Option<alula_core::BlameLine>,
}

struct WorkingPosition {
    path: PathBuf,
    target: DiffTarget,
    revisions: [navigation::Revision; 2],
    viewport: ReviewViewport,
}

pub(super) struct ReviewTree {
    pub scroll: UniformListScrollHandle,
    pub expanded: BTreeSet<PathBuf>,
}

pub(super) struct ReviewViewport {
    block: usize,
    unified: bool,
    wrapped: bool,
    first_row: usize,
    horizontal: f32,
    diff: UniformListScrollHandle,
    selected_line: Option<(bool, usize)>,
    authors: Option<diff::Authors>,
}

impl State {
    pub fn sides<'a>(&'a self, current: &'a str) -> (&'a str, &'a str) {
        let base = short(&self.base);
        if self.reversed {
            (current, base)
        } else {
            (base, current)
        }
    }

    pub fn take_listing(&mut self) -> Option<Listing> {
        self.resume.as_mut()?.listing.take()
    }

    pub fn take_file(&mut self, path: &Path, target: &DiffTarget) -> Option<FileContent> {
        let pos = self.resume.as_mut()?;
        if pos.path != path || &pos.target != target {
            return None;
        }
        let file = pos.file.take()?;
        self.authors = std::mem::take(&mut pos.authors);
        Some(file)
    }

    pub fn prefer_source(&mut self, path: Option<PathBuf>) {
        self.resume = None;
        self.preferred = path;
    }
}
pub(super) struct Listing {
    pub target: DiffTarget,
    pub paths: Vec<PathBuf>,
    pub summary: Option<Comparison>,
    pub trees: Option<Arc<alula_core::DiffTrees>>,
}
impl Listing {
    pub fn load(
        r: &Repository,
        target: DiffTarget,
        previous: Option<Self>,
    ) -> anyhow::Result<Self> {
        let (target, summary) = match target {
            DiffTarget::Between { old, new } => {
                if let Some(listing) = previous
                    && let Some(summary) = &listing.summary
                    && r.comparison_is_current(summary, &old, &new)?
                {
                    return Ok(listing);
                }
                let c = r.compare(&old, &new)?;
                (
                    DiffTarget::Between {
                        old: c.old.clone(),
                        new: c.new.clone(),
                    },
                    Some(c),
                )
            }
            _ => (target, None),
        };
        let (trees, paths) = r.list_diff_trees(&target)?;
        Ok(Self {
            trees: Some(Arc::new(trees)),
            target,
            paths,
            summary,
        })
    }
}
impl Workspace {
    pub(super) fn take_review_viewport(&mut self) -> ReviewViewport {
        ReviewViewport {
            block: self.change_index,
            unified: self.unified,
            wrapped: self.soft_wrap,
            first_row: self.diff_scroll_anchor().0,
            horizontal: self.display.offset.get(),
            diff: std::mem::take(&mut self.diff_scroll),
            selected_line: self.display.selected_line.get(),
            authors: self.display.authors.take(),
        }
    }

    pub(super) fn take_review_tree(&mut self) -> ReviewTree {
        ReviewTree {
            scroll: std::mem::take(&mut self.review_scroll),
            expanded: std::mem::take(&mut self.comparison.expanded),
        }
    }

    pub(super) fn small_review(&self) -> bool {
        !self.display.coloring
            && self.rows.len() <= 20_000
            && self.content.len() + self.old_text.len() + self.raw_patch.len() <= 2 * 1024 * 1024
    }

    fn working_revisions(&self) -> [navigation::Revision; 2] {
        [&self.old_text, &self.content].map(|text| navigation::Revision::of(text))
    }

    // A working or staged diff is mutable. Retain only its position and the
    // identity of both texts, even when the diff exceeds the review cache limit.
    pub(super) fn remember_working_diff(&mut self) {
        if self.content_loaded
            && let Some(path) = self.selected.clone()
            && let Some(target @ (DiffTarget::Working | DiffTarget::Staged)) =
                self.display.target.clone()
        {
            self.comparison.working = Some(WorkingPosition {
                path,
                target,
                revisions: self.working_revisions(),
                viewport: self.take_review_viewport(),
            });
        } else if self.content_loaded {
            self.comparison.working = None;
        }
    }

    pub(super) fn take_diff_file(&mut self) -> FileContent {
        FileContent {
            deleted: self.display.deleted,
            picture: None,
            rendered: None,
            target: self.display.target.clone(),
            overview: None,
            source: None,
            offset: None,
            text: std::mem::take(&mut self.content),
            old_text: std::mem::take(&mut self.old_text),
            raw_patch: std::mem::take(&mut self.raw_patch),
            rows: self.rows.clone(),
        }
    }

    pub(super) fn take_review_position(
        &mut self,
        target: DiffTarget,
        path: PathBuf,
    ) -> ReviewPosition {
        ReviewPosition {
            listing: Some(Listing {
                target: target.clone(),
                paths: std::mem::take(&mut self.compared_files),
                summary: self.comparison.summary.take(),
                trees: self.comparison.trees.take(),
            }),
            file: self.small_review().then(|| self.take_diff_file()),
            authors: std::mem::take(&mut self.comparison.authors),
            target,
            path,
            viewport: self.take_review_viewport(),
            tree: self.take_review_tree(),
            anchor: if matches!(self.display.target, Some(DiffTarget::Commit(_))) {
                self.history_anchor.take()
            } else {
                None
            },
        }
    }

    pub(super) fn remember_comparison(&mut self) {
        if (self.page == Page::Compare
            || (self.page == Page::Settings && self.settings_return_page == Page::Compare))
            && self.active_compare == self.display.target
            && let Some(target @ DiffTarget::Between { .. }) = self.display.target.clone()
            && let Some(path) = self.selected.clone()
        {
            self.comparison.resume = Some(self.take_review_position(target, path));
        }
    }

    // The listing and the highlighted file belong to the same immutable objects.
    // Install both in this event, before any render or asynchronous Git response.
    pub(super) fn resume_ready_review(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let pos = match self.page {
            Page::History => &mut self.drawers.resume,
            Page::Compare => &mut self.comparison.resume,
            _ => return false,
        };
        let Some(pos) = pos.as_mut() else {
            return false;
        };
        if pos.file.is_none() || pos.listing.is_none() {
            return false;
        }
        if self.page == Page::History
            && !matches!(&pos.target, DiffTarget::Commit(id) if self.selected_commit.as_ref() == Some(id))
        {
            return false;
        }
        let path = pos.path.clone();
        let listing = pos.listing.take().unwrap();
        let file = pos.file.take().unwrap();
        let authors = std::mem::take(&mut pos.authors);
        self.review_scroll = pos.tree.scroll.clone();
        self.comparison.expanded = std::mem::take(&mut pos.tree.expanded);
        self.compared_files = listing.paths;
        self.active_compare = Some(listing.target);
        self.comparison.summary = listing.summary;
        self.comparison.trees = listing.trees;
        self.comparison.loading = false;
        self.comparison.error = None;
        self.rebuild_review_tree(cx);
        self.show_cached_diff(path, file, authors, w, cx);
        self.drawers
            .frame(self.history_visible(), self.settings.outline_open, true, w);
        if self.page == Page::Compare {
            self.check_comparison(cx);
        }
        true
    }

    pub(super) fn show_cached_diff(
        &mut self,
        path: PathBuf,
        file: FileContent,
        authors: [String; 2],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = self.session.request(path.clone());
        self.selected = Some(path.clone());
        self.prepare_document();
        self.comparison.authors = authors;
        self.accept_file(key.clone(), file, w, cx);
        // A tab can be parked between the file response and its author lookup.
        if self.comparison.authors.iter().any(String::is_empty)
            && let (Some(root), Some(target)) = (self.root.clone(), self.display.target.clone())
        {
            let tx = self.sender.clone();
            let git = self.git_path();
            std::thread::spawn(move || {
                if let Ok(repo) = Repository::open_with_git(root, git)
                    && let Ok(authors) = repo.file_authors(&target, &path)
                {
                    let _ = tx.send(Response::Authors(key, authors));
                }
            });
        }
    }

    // Resolve the symbolic refs off the UI thread. Keep the fixed diff visible
    // unless a comparison endpoint has actually moved.
    fn check_comparison(&self, cx: &mut Context<Self>) {
        let (Some(root), Some(summary)) = (self.root.clone(), self.comparison.summary.clone())
        else {
            return;
        };
        let base = self.comparison.base.clone();
        let reversed = self.comparison.reversed;
        let generation = self.repo_generation;
        let listing = self.listing_generation;
        let git = self.git_path();
        cx.spawn(async move |view, cx| {
            let current = cx
                .background_executor()
                .spawn(async move {
                    let (old, new) = if reversed {
                        ("HEAD", base.as_str())
                    } else {
                        (base.as_str(), "HEAD")
                    };
                    Repository::open_with_git(root, git)?.comparison_is_current(&summary, old, new)
                })
                .await;
            if !matches!(current, Ok(true)) {
                let _ = view.update(cx, |s, cx| {
                    if generation == s.repo_generation
                        && listing == s.listing_generation
                        && s.page == Page::Compare
                    {
                        s.load_changed_files(cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn resume_comparison(&mut self, cx: &App) -> Option<PathBuf> {
        if self.page != Page::Compare {
            return None;
        }
        let pos = self.comparison.resume.as_mut()?;
        if self.active_compare.as_ref() != Some(&pos.target)
            || !self.compared_files.contains(&pos.path)
        {
            self.comparison.resume = None;
            return None;
        }
        let path = pos.path.clone();
        self.comparison.expanded.clone_from(&pos.tree.expanded);
        self.review_scroll = pos.tree.scroll.clone();
        self.rebuild_review_tree(cx);
        Some(path)
    }

    pub(super) fn restore_comparison(&mut self, cx: &mut Context<Self>) {
        let viewport = match self.page {
            Page::Changes => self
                .comparison
                .working
                .take()
                .filter(|pos| {
                    self.selected.as_ref() == Some(&pos.path)
                        && self.display.target.as_ref() == Some(&pos.target)
                        && self.working_revisions() == pos.revisions
                })
                .map(|pos| pos.viewport),
            Page::Compare => self
                .comparison
                .resume
                .take()
                .filter(|pos| {
                    self.selected.as_ref() == Some(&pos.path)
                        && self.display.target.as_ref() == Some(&pos.target)
                })
                .map(|pos| pos.viewport),
            _ => None,
        };
        if let Some(mut viewport) = viewport {
            // The same lines can have different authors after a new commit.
            let refresh_authors = self.page == Page::Changes && viewport.authors.take().is_some();
            self.restore_review_viewport(viewport);
            if refresh_authors {
                self.tools.blame_seq += 1;
                self.load_diff_authors(self.tools.blame_seq, cx);
            }
        }
    }

    pub(super) fn restore_review_viewport(&mut self, pos: ReviewViewport) {
        self.display.selected_line.set(pos.selected_line);
        self.display.authors = pos.authors;
        self.change_index = pos.block.min(self.review.starts.len().saturating_sub(1));
        self.display
            .offset
            .set(if self.soft_wrap { 0. } else { pos.horizontal });
        if pos.unified == self.unified {
            self.diff_scroll = pos.diff;
            if pos.wrapped || self.soft_wrap {
                self.diff_scroll.scroll_to_item_strict(
                    self.display.wrapped_row(pos.first_row),
                    ScrollStrategy::Top,
                );
            }
        } else if let Some(&row) = self.review.starts.get(self.change_index) {
            self.diff_scroll
                .scroll_to_item_strict(self.display.visual(row), ScrollStrategy::Center);
        }
    }

    pub(super) fn open_comparison_source(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        if let Some(left) = self.preview_left {
            let reader = self.reader.read(cx);
            let number = reader.cursor_position().line as usize + 1;
            self.open_diff_line(path, left, number, cx);
            return;
        }
        // A scroll can leave the focused hunk outside the viewport.
        let row = {
            let list = self.diff_scroll.0.borrow();
            let row_height = px(self.settings.font_size + 9.);
            let first = -list.base_handle.offset().y / row_height;
            let height = list.base_handle.bounds().size.height / row_height;
            self.review
                .starts
                .get(self.change_index)
                .copied()
                .filter(|&i| {
                    let visual = self.display.visual(i) as f32;
                    visual + 1. > first && visual < first + height
                })
                .or_else(|| {
                    self.display
                        .rows
                        .get(self.display.unwrapped_row(first as usize))
                        .map(|&(i, _)| i)
                })
                .unwrap_or(0)
        };
        self.open_diff_row(path, row, cx);
    }

    pub(super) fn has_compare_base(&self, name: &str) -> bool {
        !name.is_empty()
            && self.snapshot.as_ref().is_some_and(|s| {
                s.refs.iter().any(|r| {
                    r.name == name && (r.kind != RefKind::Local || short(name) != s.branch)
                })
            })
    }

    pub(super) fn compare_refs(&mut self, cx: &App) -> Arc<Vec<RefRow>> {
        let Some(s) = &self.snapshot else {
            return Arc::default();
        };
        let query = if self.overlay == Overlay::Compare {
            self.branch_query.read(cx).value().to_lowercase()
        } else {
            String::new()
        };
        if let Some(cached) = &self.ref_menus.comparison
            && cached.query == query
            && cached.base == self.comparison.base
        {
            return cached.entries.clone();
        }
        let mut refs = s
            .refs
            .iter()
            .filter(|r| {
                (r.kind != RefKind::Local || short(&r.name) != s.branch)
                    && (query.is_empty() || short(&r.name).to_lowercase().contains(&query))
            })
            .map(RefRow::from)
            .collect::<Vec<_>>();
        refs.sort_by_cached_key(|r| {
            let name = short(&r.name).to_lowercase();
            (
                query.is_empty() && self.comparison.base != r.name,
                name != query,
                !name.starts_with(&query),
                !matches!(
                    name.as_str(),
                    "main" | "master" | "origin/main" | "origin/master"
                ),
                match r.kind {
                    RefKind::Local => 0,
                    RefKind::Remote => 1,
                    RefKind::Tag => 2,
                },
                name,
            )
        });
        let refs = Arc::new(refs);
        self.ref_menus.comparison = Some(CompareRows {
            query,
            base: self.comparison.base.clone(),
            entries: refs.clone(),
        });
        refs
    }
    pub(super) fn compare_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self
            .snapshot
            .as_ref()
            .map(|s| s.branch.as_str())
            .unwrap_or("HEAD");
        let base = short(&self.comparison.base);
        let info = if let Some(c) = &self.comparison.summary {
            tf!(
                "{} 个文件  ·  右侧领先 {}  落后 {}",
                "Files: {}  ·  Right side: {} ahead, {} behind",
                self.compared_files.len(),
                c.ahead,
                c.behind
            )
        } else if self.comparison.loading {
            tr("正在对比…").into()
        } else {
            String::new()
        };
        let other = Button::new("compare-base")
            .debug_selector(|| "compare-base".into())
            .small()
            .label(if base.is_empty() {
                tr("选择分支").to_owned()
            } else {
                workbench::compact(base)
            })
            .icon(IconName::ChevronDown)
            .when(self.overlay == Overlay::None, |b| {
                b.tooltip(tr("搜索并切换对比分支"))
            })
            .on_click(cx.listener(|s, _, w, cx| s.show_overlay(Overlay::Compare, w, cx)))
            .into_any_element();
        let head = div()
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .child(tf!(
                "{}  ·  当前分支",
                "{}  ·  Current branch",
                workbench::compact(current)
            ))
            .into_any_element();
        let (left, right) = if self.comparison.reversed {
            (head, other)
        } else {
            (other, head)
        };
        div()
            .flex()
            .items_center()
            .px_3()
            .py_1()
            .gap_2()
            .text_sm()
            .child(self.return_button(cx))
            .child(tr("基准"))
            .child(left)
            .child("→")
            .child(right)
            .child(
                Button::new("swap-compare")
                    .debug_selector(|| "swap-compare".into())
                    .small()
                    .ghost()
                    .label("⇄")
                    .disabled(self.comparison.loading || self.comparison.summary.is_none())
                    .tooltip(tr("交换对比方向，工作区保持不变"))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.comparison.reversed = !s.comparison.reversed;
                        s.comparison.preferred = s.selected.clone();
                        s.load_changed_files(cx);
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .truncate()
                    .child(info),
            )
            .child(
                Button::new("compare-refresh")
                    .small()
                    .ghost()
                    .icon(refresh_icon())
                    .tooltip(tr("更新对比"))
                    .on_click(cx.listener(|s, _, _, cx| s.load_changed_files(cx))),
            )
            .into_any_element()
    }
    pub(super) fn compare_picker(&mut self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let refs = self.compare_refs(cx);
        let empty = refs.is_empty();
        div()
            .absolute()
            .inset_0()
            .occlude()
            .when(self.page != Page::Compare, |d| {
                d.flex().justify_end().pt(px(46.)).pr(px(44.))
            })
            .when(self.page == Page::Compare, |d| d.pt(px(78.)).pl(px(108.)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    s.close_overlay(w, cx);
                    cx.stop_propagation()
                }),
            )
            .child(
                popover_card(cx)
                    .flex()
                    .flex_col()
                    .occlude()
                    .w(px(470.).min(w.viewport_size().width - px(56.)))
                    .h(px(364.).min(w.viewport_size().height - px(128.)))
                    .p_2()
                    .gap_2()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .when_some(self.snapshot.as_ref(), |d, s| {
                        d.child(
                            div()
                                .px_2()
                                .py_1()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(if self.comparison.reversed {
                                    tf!("{}  →  选择对比分支", "{}  →  Choose branch", s.branch)
                                } else {
                                    tf!("选择对比基准  →  {}", "Choose base  →  {}", s.branch)
                                }),
                        )
                    })
                    .child(Input::new(&self.branch_query))
                    .when(empty, |d| {
                        d.child(div().p_3().text_sm().child(tr("没有匹配的其他分支或标签")))
                    })
                    .child(
                        uniform_list(
                            "compare-options",
                            refs.len(),
                            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .map(|i| {
                                        let r = &refs[i];
                                        let name = r.name.clone();
                                        div()
                                            .id(("compare-ref", i))
                                            .h(px(32.))
                                            .px_2()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .rounded_md()
                                            .cursor_pointer()
                                            .when(i == s.branch_index, |d| {
                                                d.bg(cx.theme().primary.opacity(0.12))
                                            })
                                            .hover(|d| d.bg(cx.theme().accent))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(match r.kind {
                                                        RefKind::Local => tr("本地"),
                                                        RefKind::Remote => tr("远端"),
                                                        RefKind::Tag => tr("标签"),
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .truncate()
                                                    .child(short(&r.name).to_owned()),
                                            )
                                            .when(s.comparison.base == r.name, |d| d.child("✓"))
                                            .on_click(cx.listener(move |s, _, w, cx| {
                                                s.compare_ref(name.clone(), w, cx)
                                            }))
                                    })
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .map(|list| {
                            viewport::scroll_list("compare-refs-scroll", list, &self.branch_scroll)
                        })
                        .flex_1(),
                    ),
            )
            .into_any_element()
    }
}
