use super::*;
use alula_core::RefKind;
use alula_platform::i18n::tr;

pub(super) struct Picker {
    query: Entity<InputState>,
    filtering: bool,
    occupied: BTreeSet<String>,
    entries: Vec<(&'static str, String)>,
    matches: Vec<usize>,
    selected: usize,
    scroll: UniformListScrollHandle,
}

impl Picker {
    fn filter(&mut self, preferred: Option<&str>, cx: &App) {
        let q = if self.filtering {
            self.query.read(cx).value().trim().to_lowercase()
        } else {
            String::new()
        };
        self.matches = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, (_, name))| {
                let label = if q.starts_with("refs/") {
                    name.as_str()
                } else {
                    branches::short(name)
                };
                q.is_empty() || label.to_lowercase().contains(&q)
            })
            .map(|(i, _)| i)
            .collect();
        // Available local branches are sorted ahead of occupied ones.
        self.selected = self
            .matches
            .iter()
            .position(|&i| {
                let name = &self.entries[i].1;
                preferred == Some(name.as_str()) && !self.occupied.contains(branches::short(name))
            })
            .unwrap_or(0);
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Center);
    }

    fn entry(&self, i: usize) -> Option<&(&'static str, String)> {
        self.entries.get(*self.matches.get(i)?)
    }
}

fn choices(
    new_branch: bool,
    refs: &[alula_core::Reference],
    worktrees: &[alula_core::Worktree],
) -> (BTreeSet<String>, Vec<(&'static str, String)>) {
    let occupied: BTreeSet<_> = if new_branch {
        BTreeSet::new()
    } else {
        worktrees.iter().filter_map(|t| t.branch.clone()).collect()
    };
    let mut entries = Vec::new();
    if new_branch {
        entries.push((tr("当前"), "HEAD".to_owned()));
    }
    for r in refs {
        let kind = match r.kind {
            RefKind::Local => tr("本地"),
            _ if !new_branch => continue,
            RefKind::Remote => tr("远程"),
            RefKind::Tag => tr("标签"),
        };
        // Keep qualified starting refs so identically named branches and tags
        // cannot change the commit Git resolves.
        entries.push((kind, r.name.clone()));
    }
    if !new_branch {
        entries.sort_by_key(|(_, name)| occupied.contains(branches::short(name)));
    }

    (occupied, entries)
}

impl Workspace {
    pub(in crate::ui) fn refresh_picker(&mut self, cx: &App) {
        if let Some(f) = &mut self.tree_form
            && let Some(p) = &mut f.picker
        {
            let preferred = p.entry(p.selected).map(|(_, name)| name.clone());
            (p.occupied, p.entries) = choices(f.new_branch, &self.tree_refs, &self.worktrees);
            p.filter(preferred.as_deref(), cx);
        }
    }

    pub(super) fn ref_changed(
        &mut self,
        input: &Entity<InputState>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = &mut self.tree_form else {
            return;
        };
        if input != form.ref_input()
            || form
                .applied
                .take()
                .is_some_and(|v| v == input.read(cx).value().as_ref())
        {
            return;
        }
        if let Some(p) = &mut form.picker {
            p.filtering = true;
            p.filter(None, cx);
        } else if input.read(cx).focus_handle(cx).is_focused(w) {
            self.choose_ref(true, w, cx);
        }
    }

    pub(super) fn choose_ref(&mut self, filtering: bool, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(form), Some(snap)) = (&mut self.tree_form, &self.snapshot) else {
            return;
        };
        if self.busy {
            return;
        }
        let refs = if self.tree_refs.is_empty() {
            &snap.refs
        } else {
            &self.tree_refs
        };
        let (occupied, entries) = choices(form.new_branch, refs, &self.worktrees);
        let query = form.ref_input().clone();
        let current = query.read(cx).value();
        let preferred = if form.new_branch {
            current.to_string()
        } else {
            format!("refs/heads/{current}")
        };
        if !filtering {
            query.update(cx, |r, cx| r.focus(w, cx));
            w.dispatch_action(Box::new(gpui_component::input::SelectAll), cx);
        }
        let mut picker = Picker {
            query,
            occupied,
            filtering,
            matches: vec![],
            entries,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
        };
        picker.filter(Some(&preferred), cx);
        form.picker = Some(picker);
        self.tree_error = None;
        cx.notify();
    }

    fn apply_ref(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.tree_form else {
            return;
        };
        let Some((_, name)) = form.picker.as_ref().and_then(|p| p.entry(index)) else {
            return;
        };
        if !form.new_branch
            && self
                .worktrees
                .iter()
                .any(|t| t.branch.as_deref() == Some(branches::short(name)))
        {
            return;
        }
        let value = if form.new_branch {
            name.as_str()
        } else {
            branches::short(name)
        };
        let value = value.to_owned();
        // set_value emits Change too. A selection must leave the list closed.
        form.applied = Some(value.clone());
        search::replace_input(form.ref_input(), value, w, cx);
        self.back_tree(w, cx);
    }

    pub(super) fn picker_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.tree_form.as_mut().and_then(|f| f.picker.as_mut()) else {
            return false;
        };
        if !matches!(key, "up" | "down" | "enter")
            || p.query
                .update(cx, |r, cx| r.marked_text_range(w, cx).is_some())
        {
            return false;
        }
        let i = p.selected;
        if key == "enter" {
            if p.matches.is_empty() {
                self.back_tree(w, cx);
            } else {
                self.apply_ref(i, w, cx);
            }
        } else {
            p.selected = if key == "up" {
                i.saturating_sub(1)
            } else {
                (i + 1).min(p.matches.len().saturating_sub(1))
            };
            p.scroll.scroll_to_item(p.selected, ScrollStrategy::Center);
            cx.notify();
        }
        true
    }
    pub(super) fn tree_picker(&self, picker: &Picker, cx: &mut Context<Self>) -> Div {
        let list = uniform_list(
            "tree-refs",
            picker.matches.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                let Some(p) = s.tree_form.as_ref().and_then(|f| f.picker.as_ref()) else {
                    return vec![];
                };
                range
                    .filter_map(|i| {
                        let (kind, name) = p.entry(i)?;
                        let disabled = p.occupied.contains(branches::short(name));
                        let tip = if disabled {
                            tr("该分支已在工作树中检出").to_owned()
                        } else {
                            name.clone()
                        };
                        Some(
                            div()
                                .id(("tree-ref", i))
                                .debug_selector(|| format!("tree-ref-{i}"))
                                .h(px(34.))
                                .rounded_md()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .when(disabled, |d| d.opacity(0.45))
                                .when(!disabled, |d| d.cursor_pointer())
                                .when(i == p.selected, |d| d.bg(cx.theme().accent))
                                .hover(|d| d.bg(cx.theme().accent))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .when(disabled, |d| {
                                            d.debug_selector(|| format!("tree-occupied-{i}"))
                                        })
                                        .child(if disabled { tr("已检出") } else { *kind }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(branches::short(name).to_owned()),
                                )
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    s.apply_ref(i, w, cx)
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        );
        popover_card(cx)
            .occlude()
            .p_1()
            .w_full()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_else(
                picker.matches.is_empty(),
                |d| {
                    d.child(
                        div()
                            .debug_selector(|| "tree-no-refs".into())
                            .p_3()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr("没有匹配结果")),
                    )
                },
                |d| {
                    d.child(
                        viewport::scroll_list("tree-ref-scroll", list, &picker.scroll)
                            .h(px(34. * picker.matches.len().min(6) as f32)),
                    )
                },
            )
    }
}
