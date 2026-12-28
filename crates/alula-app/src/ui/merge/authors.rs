use super::*;
use alula_core::BlameLine;
use alula_platform::i18n::tr;

type Rows = Arc<gutter::BlameRows>;

#[derive(Default)]
pub(in crate::ui) struct Authors {
    pub(in crate::ui) visible: [bool; 3],
    pub(in crate::ui) rows: [Option<Rows>; 3],
    pub(in crate::ui) errors: [Option<String>; 3],
    pub(super) request: Option<Arc<()>>,
    draft: Option<String>,
}

pub(in crate::ui) struct Reply {
    request: Arc<()>,
    data: Vec<(usize, anyhow::Result<Rows>)>,
    middle: Option<String>,
}

impl Authors {
    pub(super) fn invalidate_changed_rows(&mut self, draft: &str) {
        if self.draft.as_deref().is_some_and(|text| text != draft) {
            self.draft = None;
            self.rows[1] = None;
        }
    }

    pub(in crate::ui) fn accept(&mut self, reply: Reply, draft: &str) -> Option<String> {
        if !self
            .request
            .as_ref()
            .is_some_and(|id| Arc::ptr_eq(id, &reply.request))
        {
            return None;
        }
        self.request = None;
        let mut message = None;
        for (col, result) in reply.data {
            if col == 1 && reply.middle.as_deref() != Some(draft) {
                continue;
            }
            match result {
                Ok(rows) => self.rows[col] = Some(rows),
                Err(e) => {
                    self.errors[col] = Some(e.to_string());
                    if self.visible[col] {
                        message = Some(e.to_string());
                    }
                }
            }
        }
        if let Some(text) = reply.middle
            && text == draft
        {
            self.draft = Some(text);
        }
        message
    }
}

impl Workspace {
    pub(in crate::ui) fn poll_merge_authors(&mut self) {
        if !self.editing_conflict {
            return;
        }
        let Some(d) = &mut self.merge else {
            return;
        };
        let a = &mut d.authors;
        if !a.visible.contains(&true) || a.request.is_some() {
            return;
        }
        let missing = |i: usize| a.rows[i].is_none() && a.errors[i].is_none();
        let project = a.visible[1] && missing(1);
        let load = [0, 2].map(|i| (a.visible[i] || project) && missing(i));
        if !project && !load.contains(&true) {
            return;
        }
        let (Some(root), Some(path)) = (self.root.clone(), self.selected.clone()) else {
            return;
        };
        let request = Arc::new(());
        a.request = Some(request.clone());
        let mut sides = [a.rows[0].clone(), a.rows[2].clone()];
        let sources = [Ours, Theirs].map(|side| {
            MergeDraft::file(&d.versions, side)
                .unwrap_or_default()
                .to_owned()
        });
        let middle = project.then(|| d.session.document().to_owned());
        let reader = self.review_reader(&root);
        let wake = self.diff_ready.clone();
        let token = self.file_cancel.clone();
        let tx = self.sender.clone();
        let key = self.session.key();
        std::thread::spawn(move || {
            let mut data = Vec::new();
            if load.contains(&true) {
                let repo = reader(token);
                for i in 0..2 {
                    if !load[i] {
                        continue;
                    }
                    let result = repo
                        .as_ref()
                        .map_err(|e| anyhow::anyhow!("{e}"))
                        .and_then(|r| r.conflict_blame(&path, i == 1, sources[i].as_bytes()))
                        .map(|lines| Arc::new(gutter::BlameRows::from(lines)));
                    sides[i] = result.as_ref().ok().cloned();
                    data.push((2 * i, result));
                }
            }
            if let Some(text) = middle.as_deref() {
                let maps = sources
                    .each_ref()
                    .map(|s| alula_code::matching_rows(s, text));
                let lines: Vec<_> = (0..text.lines().count())
                    .map(|i| {
                        (0..2)
                            .find_map(|j| sides[j].as_ref()?.line(maps[j][i]?))
                            .unwrap_or_else(|| BlameLine {
                                line: i + 1,
                                original_line: i + 1,
                                uncommitted: true,
                                ..Default::default()
                            })
                    })
                    .collect();
                data.push((1, Ok(Arc::new(lines.into()))));
            }
            let _ = tx.send(Response::MergeAuthors(
                key,
                Reply {
                    request,
                    data,
                    middle,
                },
            ));
            let _ = wake.try_send(());
        });
    }
}

pub(super) fn lane(
    col: usize,
    input: Entity<InputState>,
    rows: Option<Rows>,
    error: bool,
    font_size: f32,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let origin = Rc::new(Cell::new(px(0.)));
    let top_y = origin.clone();
    let hit = input.clone();
    let color = cx.theme().muted_foreground;
    div()
        .w(px(gutter::author_width(font_size)))
        .h_full()
        .flex_shrink_0()
        .overflow_hidden()
        .relative()
        .debug_selector(move || format!("merge-authors-{col}"))
        .bg(cx.theme().muted.opacity(0.4))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                let (scroll, height, _) = hit.read(cx).code_viewport();
                let y = e.position.y - top_y.get() + scroll - px(viewport::READER_INSET);
                let map = wrap::VisualRows::new(hit.read(cx));
                let row = (height > px(0.) && y >= px(0.))
                    .then(|| map.logical((y / height).floor() as usize));
                s.show_line_menu(source_tools::MenuTarget::MergeAuthor { col, row }, w, cx);
            }),
        )
        .when(error, |d| {
            d.text_xs()
                .text_color(color)
                .pt_2()
                .pl_1()
                .child(tr("暂无记录"))
        })
        .child(
            canvas(
                move |bounds, w, cx| {
                    origin.set(bounds.top());
                    let mut labels = Vec::new();
                    let Some(rows) = &rows else { return labels };
                    let (top, h, _) = input.read(cx).code_viewport();
                    if h <= px(0.) {
                        return labels;
                    }
                    let map = wrap::VisualRows::new(input.read(cx));
                    let first =
                        map.logical(((top - px(viewport::READER_INSET)) / h).floor() as usize);
                    for i in first..first + (bounds.size.height / h).ceil() as usize + 1 {
                        let Some(line) = rows.get(i) else { break };
                        let y = bounds.top()
                            + px(viewport::READER_INSET)
                            + wrap::VisualRows::new(input.read(cx)).edge(i) * h
                            - top;
                        if y >= bounds.bottom() {
                            break;
                        }
                        let tips = rows.clone();
                        let mut label = div()
                            .id((
                                [
                                    "merge-ours-author",
                                    "merge-result-author",
                                    "merge-theirs-author",
                                ][col],
                                i,
                            ))
                            .px_1()
                            .w(bounds.size.width)
                            .h(h)
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(font_size))
                            .line_height(h)
                            .text_color(color)
                            .truncate()
                            .child(gutter::author(line).to_owned())
                            .tooltip(move |w, cx| {
                                gutter::commit_tip(tips.get(i), format!("merge-tip-{col}"), w, cx)
                            })
                            .into_any_element();
                        label.prepaint_as_root(
                            point(bounds.left(), y),
                            size(bounds.size.width.into(), h.into()),
                            w,
                            cx,
                        );
                        labels.push(label);
                    }
                    labels
                },
                |_, mut labels, w, cx| {
                    for label in &mut labels {
                        label.paint(w, cx);
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
}
