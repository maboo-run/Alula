use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
mod picker;
use picker::Picker;
pub(super) type Report = (Vec<alula_core::Worktree>, Vec<alula_core::Reference>);

pub(super) struct Form {
    path: Entity<InputState>,
    branch: Entity<InputState>,
    base: Entity<InputState>,
    existing: Entity<InputState>,
    new_branch: bool,
    picker: Option<Picker>,
    applied: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Form {
    #[cfg(test)]
    pub(super) fn target_text(&self, cx: &App) -> String {
        self.path.read(cx).value().to_string()
    }

    #[cfg(test)]
    pub(super) fn ref_state(&self, cx: &App) -> (String, bool) {
        (
            self.ref_input().read(cx).value().to_string(),
            self.picker.is_some(),
        )
    }

    fn branch(&self) -> &Entity<InputState> {
        if self.new_branch {
            &self.branch
        } else {
            &self.existing
        }
    }

    fn ref_input(&self) -> &Entity<InputState> {
        if self.new_branch {
            &self.base
        } else {
            &self.existing
        }
    }
}

impl Workspace {
    pub(super) fn reload_worktrees(&mut self) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.worktrees.clear();
        self.tree_refs.clear();
        self.branch_request += 1;
        let seq = self.branch_request;
        let tx = self.sender.clone();
        let g = self.repo_generation;
        let git = self.git_path();
        std::thread::spawn(move || {
            let result = Repository::open_with_git(root, git).and_then(|r| r.worktree_report());
            let _ = tx.send(Response::Worktrees(g, seq, result));
        });
    }

    pub(super) fn begin_tree(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.overlay != Overlay::Worktrees {
            return;
        }
        let Some(root) = self.root.as_deref() else {
            return;
        };
        let stem = root.file_name().unwrap_or_default().to_string_lossy();
        let mut make = |placeholder: &'static str, value: &str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut input = InputState::new(w, cx).placeholder(placeholder);
                input.set_value(value.to_owned(), w, cx);
                input
            })
        };
        let path = make(
            tr("绝对路径或相对路径，如 ../review"),
            &format!("../{stem}-worktree"),
            cx,
        );
        let branch = make(tr("输入新分支名"), "", cx);
        let existing = make(tr("输入或选择本地分支"), "", cx);
        let base = make(tr("分支、标签或提交号"), "HEAD", cx);
        let subscriptions = [&path, &branch, &existing, &base]
            .into_iter()
            .map(|input| {
                cx.subscribe_in(input, w, |s, input, event, w, cx| {
                    if matches!(event, InputEvent::Change) {
                        s.tree_error = None;
                        s.ref_changed(input, w, cx);
                        cx.notify();
                    }
                })
            })
            .collect();
        branch.update(cx, |r, cx| r.focus(w, cx));
        self.tree_form = Some(Form {
            path,
            branch,
            existing,
            base,
            new_branch: true,
            picker: None,
            applied: None,
            _subscriptions: subscriptions,
        });
        self.tree_error = None;
        cx.notify();
    }

    pub(super) fn back_tree(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.tree_form
            && form.picker.take().is_some()
        {
            form.ref_input().update(cx, |r, cx| r.focus(w, cx));
        } else {
            self.tree_form = None;
            self.focus.focus(w);
        }
        self.tree_error = None;
        cx.notify();
    }

    pub(super) fn tree_key(
        &mut self,
        event: &KeystrokeEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let Some(form) = &mut self.tree_form else {
            return false;
        };
        if key == "tab" {
            form.picker = None;
        }
        if form.picker.is_some() {
            return self.picker_key(key, w, cx);
        }
        let inputs = [form.branch(), &form.path, &form.base];
        let Some(i) = inputs
            .iter()
            .position(|r| r.read(cx).focus_handle(cx).is_focused(w))
        else {
            return false;
        };
        match key {
            "tab" => {
                let count = if form.new_branch { 3 } else { 2 };
                let step = if event.keystroke.modifiers.shift {
                    count - 1
                } else {
                    1
                };
                let next = inputs[(i + step) % count];
                next.update(cx, |r, cx| r.focus(w, cx));
                if next == form.ref_input() {
                    w.dispatch_action(Box::new(gpui_component::input::SelectAll), cx);
                }
            }
            "enter" if inputs[i].update(cx, |r, cx| r.marked_text_range(w, cx).is_none()) => {
                self.create_tree(cx)
            }
            "down"
                if inputs[i] == form.ref_input()
                    && inputs[i].update(cx, |r, cx| r.marked_text_range(w, cx).is_none()) =>
            {
                self.choose_ref(false, w, cx)
            }
            _ => return false,
        }
        true
    }

    fn create_tree(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.tree_form else { return };
        let path = PathBuf::from(form.path.read(cx).value().trim());
        let branch = form.branch().read(cx).value().trim().to_owned();
        let base = form
            .new_branch
            .then(|| form.base.read(cx).value().trim().to_owned());
        self.tree_error = if path.as_os_str().is_empty() {
            Some(tr("请输入目标路径").into())
        } else if branch.is_empty() {
            Some(tr("请输入或选择本地分支").into())
        } else if !form.new_branch
            && self
                .worktrees
                .iter()
                .any(|t| t.branch.as_ref() == Some(&branch))
        {
            Some(tr("该分支已在工作树中检出").into())
        } else if base.as_deref() == Some("") {
            Some(tr("请输入或选择起点").into())
        } else {
            None
        };
        if self.tree_error.is_some() {
            cx.notify();
            return;
        }
        self.run_operation(
            tr("创建工作树"),
            OperationKind::Worktree(None),
            move |repo| repo.create_worktree(&path, &branch, base.as_deref()),
            cx,
        );
    }

    fn remove_tree(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        let request = self.branch_request;
        let generation = self.repo_generation;
        let answer = prompt::ask(
            w,
            PromptLevel::Warning,
            tr("删除此工作树的目录并关闭对应项目？"),
            Some(&tf!(
                "{}\n保留分支。若目录有改动或已锁定，将取消删除。",
                "{}\nThe branch will be kept. Removal will stop if the folder has changes or is locked.",
                path.display()
            )),
            &[tr("取消"), tr("删除工作树")],
            cx,
        );
        cx.spawn_in(w, async move |weak, cx| {
            if answer.await == Ok(1) {
                let _ = weak.update(cx, |s, cx| {
                    if s.repo_generation == generation
                        && s.branch_request == request
                        && s.overlay == Overlay::Worktrees
                    {
                        s.tree_error = None;
                        s.run_operation(
                            tr("删除工作树"),
                            OperationKind::Worktree(Some(path.clone())),
                            move |repo| repo.remove_worktree(&path),
                            cx,
                        );
                    }
                });
            }
        })
        .detach()
    }

    fn tree_fields(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let path = form.path.read(cx).value();
        let target = self
            .root
            .as_deref()
            .and_then(|root| alula_core::worktree_target(root, Path::new(path.trim())).ok());
        let mut field = |id: &'static str, label: &'static str, input: &Entity<InputState>| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(68.)).child(label))
                .child(
                    div()
                        .id(id)
                        .relative()
                        .debug_selector(|| id.into())
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(input).cleanable(true).disabled(self.busy).when(
                            input == form.ref_input(),
                            |d| {
                                d.suffix(
                                    div()
                                        .id("tree-arrow")
                                        .debug_selector(|| "tree-arrow".into())
                                        .cursor_pointer()
                                        .child(
                                            gpui_component::Icon::new(if form.picker.is_some() {
                                                IconName::ChevronUp
                                            } else {
                                                IconName::ChevronDown
                                            })
                                            .small(),
                                        )
                                        .on_click(cx.listener(|s, _, w, cx| {
                                            cx.stop_propagation();
                                            if s.tree_form
                                                .as_ref()
                                                .is_some_and(|f| f.picker.is_some())
                                            {
                                                s.back_tree(w, cx);
                                            } else {
                                                s.choose_ref(false, w, cx);
                                            }
                                        })),
                                )
                            },
                        ))
                        .when(input == form.ref_input(), |d| {
                            d.on_click(cx.listener(|s, _, w, cx| {
                                cx.stop_propagation();
                                if s.tree_form.as_ref().is_some_and(|f| f.picker.is_none()) {
                                    s.choose_ref(false, w, cx);
                                }
                            }))
                            .when_some(
                                form.picker.as_ref(),
                                |d, p| {
                                    d.child(
                                        div().absolute().top(px(36.)).left_0().w_full().child(
                                            deferred(self.tree_picker(p, cx)).with_priority(2),
                                        ),
                                    )
                                },
                            )
                        }),
                )
        };
        let branch = field(
            "tree-branch",
            if form.new_branch {
                tr("新分支名")
            } else {
                tr("本地分支")
            },
            form.branch(),
        );
        let path_field = field("tree-path", tr("目标路径"), &form.path);
        let base = form
            .new_branch
            .then(|| field("tree-base", tr("起点"), &form.base));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .p_1()
                    .rounded_lg()
                    .bg(cx.theme().muted)
                    .children(
                        [
                            (true, tr("新建分支"), "tree-new"),
                            (false, tr("已有分支"), "tree-existing"),
                        ]
                        .map(|(new, label, id)| {
                            Button::new(id)
                                .debug_selector(|| id.into())
                                .flex_1()
                                .small()
                                .when(new != form.new_branch, |b| b.ghost())
                                .selected(new == form.new_branch)
                                .label(label)
                                .disabled(self.busy)
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if let Some(f) = &mut s.tree_form {
                                        f.picker = None;
                                        f.new_branch = new;
                                        f.branch().update(cx, |r, cx| r.focus(w, cx));
                                        s.tree_error = None;
                                        cx.notify();
                                    }
                                }))
                        }),
                    ),
            )
            .child(branch)
            .child(
                div().flex().flex_col().gap_1().child(path_field).child(
                    div()
                        .pl(px(76.))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .flex()
                        .flex_col()
                        .child(tr("可填绝对路径，或相对当前工作树根目录的路径"))
                        .when(target.is_none(), |d| {
                            d.child(div().h(px(18.)).child(tr("例如 ../review")))
                        })
                        .when_some(target, |d, target| {
                            let tip = target.display().to_string();
                            d.child(
                                div()
                                    .id("tree-target")
                                    .debug_selector(|| "tree-target".into())
                                    .truncate()
                                    .line_height(px(18.))
                                    .text_color(cx.theme().foreground)
                                    .child(open_paths::compact_path(&target, 60))
                                    .tooltip(move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(tip.clone())
                                            .build(w, cx)
                                    }),
                            )
                        }),
                ),
            )
            .children(base)
            .when_some(self.tree_error.clone(), |d, error| {
                d.child(tree_error(error, cx))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_3()
                    .gap_2()
                    .child(
                        Button::new("cancel-tree")
                            .debug_selector(|| "cancel-tree".into())
                            .ghost()
                            .label(tr("取消"))
                            .on_click(cx.listener(|s, _, w, cx| s.dismiss_branch_menu(w, cx))),
                    )
                    .child(
                        Button::new("create-tree")
                            .debug_selector(|| "create-tree".into())
                            .primary()
                            .label(tr("创建工作树"))
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, _, cx| s.create_tree(cx))),
                    ),
            )
    }

    pub(super) fn worktrees_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let title = match &self.tree_form {
            None => tr("工作树"),
            Some(_) => tr("创建工作树"),
        };
        let mut card = popover_card(cx)
            .id("tree-card")
            .debug_selector(|| "tree-card".into())
            .w(px(536.))
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("return-refs")
                            .debug_selector(|| "return-refs".into())
                            .small()
                            .ghost()
                            .icon(IconName::ArrowLeft)
                            .tooltip(tr("返回"))
                            .on_click(cx.listener(|s, _, w, cx| s.close_overlay(w, cx))),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_base()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                self.root
                                    .as_deref()
                                    .and_then(Path::file_name)
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned(),
                            ),
                    )
                    .when(self.tree_form.is_none(), |d| {
                        d.child(
                            Button::new("add-tree")
                                .debug_selector(|| "add-tree".into())
                                .small()
                                .icon(IconName::Plus)
                                .label(tr("新建"))
                                .disabled(self.busy)
                                .on_click(cx.listener(|s, _, w, cx| s.begin_tree(w, cx))),
                        )
                    })
                    .child(
                        Button::new("close-worktrees")
                            .debug_selector(|| "close-worktrees".into())
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip(tr("关闭"))
                            .on_click(cx.listener(|s, _, w, cx| s.dismiss_branch_menu(w, cx))),
                    ),
            );
        if let Some(form) = &self.tree_form {
            // Let the clicked control handle the click first. In particular,
            // Back must close just the picker, and inputs must keep focus.
            card = card
                .when(form.picker.is_some(), |d| {
                    d.on_click(cx.listener(|s, _, _, cx| {
                        if let Some(f) = &mut s.tree_form
                            && f.picker.take().is_some()
                        {
                            cx.notify();
                        }
                    }))
                })
                .child(self.tree_fields(form, cx));
        } else {
            card = card.child(
                div()
                    .id("worktrees")
                    .max_h(px(324.))
                    .overflow_y_scroll()
                    .when(
                        self.worktrees.is_empty() && self.tree_error.is_none(),
                        |d| d.child(tr("正在读取工作树…")),
                    )
                    .children(self.worktrees.iter().enumerate().map(|(i, tree)| {
                        let path = tree.path.clone();
                        let active = Some(&path) == self.root.as_ref();
                        let remove = path.clone();
                        let name = tree.branch.clone().unwrap_or_else(|| match &tree.head {
                            Some(head) => tf!("分离 HEAD · {:.10}", "Detached HEAD · {:.10}", head),
                            None => tr("无检出分支").to_owned(),
                        });
                        let width = if i == 0 { 480. } else { 444. };
                        use alula_core::WorktreeRelation;
                        let relation = match &tree.relation {
                            WorktreeRelation::Equal(base) if tree.branch.as_ref() == Some(base) => {
                                None
                            }
                            WorktreeRelation::Equal(base) => Some((
                                tf!("与 {base} 一致", "Same as {base}"),
                                IconName::Check,
                                cx.theme().muted_foreground,
                            )),
                            WorktreeRelation::Merged(base) => Some((
                                tf!("已合入 {base}", "Merged into {base}"),
                                IconName::CircleCheck,
                                cx.theme().success,
                            )),
                            WorktreeRelation::Unknown => Some((
                                tr("待确认").to_owned(),
                                IconName::Info,
                                cx.theme().muted_foreground,
                            )),
                        };
                        let changes = match tree.changes {
                            Some(0) => String::new(),
                            Some(1) => tr("1 个本地改动").to_owned(),
                            Some(n) => tf!("{n} 个本地改动", "{n} local changes"),
                            None => tr("本地状态未知").to_owned(),
                        };
                        let width = width - 156.;
                        let mut remaining = width;
                        let mut title = div().flex().items_center().gap(px(6.));
                        for (show, label, size) in
                            [(i == 0, tr("主工作树"), 62.), (active, tr("当前"), 38.)]
                        {
                            if show {
                                remaining -= size + 6.;
                                title = title.child(
                                    div()
                                        .flex_shrink_0()
                                        .w(px(size))
                                        .text_center()
                                        .rounded_md()
                                        .bg(cx.theme().primary.opacity(0.10))
                                        .text_color(cx.theme().primary)
                                        .text_size(px(12.))
                                        .line_height(px(19.))
                                        .child(label),
                                );
                            }
                        }
                        div()
                            .flex()
                            .h(px(54.))
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id(("worktree", i))
                                    .debug_selector(|| format!("open-tree-{i}"))
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .gap(px(2.))
                                    .h(px(50.))
                                    .px(px(8.))
                                    .flex_1()
                                    .min_w_0()
                                    .rounded_md()
                                    .when(active, |d| d.bg(cx.theme().primary.opacity(0.07)))
                                    .when(!self.busy, |d| {
                                        d.cursor_pointer()
                                            .hover(|d| d.bg(cx.theme().accent))
                                            .on_click(cx.listener(move |s, _, w, cx| {
                                                s.request_open(path.clone(), w, cx)
                                            }))
                                    })
                                    .child(
                                        title
                                            .child(tree_label(i, true, name, remaining, cx))
                                            .when_some(relation, |d, (label, icon, color)| {
                                                let tip = format!(
                                                    "{} · {}",
                                                    label,
                                                    tr("仅比较提交历史，不包含未提交的本地修改。")
                                                );
                                                d.child(
                                                    div()
                                                        .id(("tree-relation", i))
                                                        .debug_selector(|| {
                                                            format!("tree-relation-{i}")
                                                        })
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .items_center()
                                                        .justify_end()
                                                        .gap_1()
                                                        .text_xs()
                                                        .text_color(color)
                                                        .child(
                                                            gpui_component::Icon::new(icon)
                                                                .xsmall(),
                                                        )
                                                        .child(
                                                            div().min_w_0().truncate().child(label),
                                                        )
                                                        .tooltip(move |w, cx| {
                                                            gpui_component::tooltip::Tooltip::new(
                                                                tip.clone(),
                                                            )
                                                            .build(w, cx)
                                                        }),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap_2()
                                            .items_center()
                                            .child(tree_label(
                                                i,
                                                false,
                                                tree.path.display().to_string(),
                                                width,
                                                cx,
                                            ))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .text_right()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(cx.theme().warning)
                                                    .child(changes),
                                            ),
                                    ),
                            )
                            .when(i != 0, |d| {
                                d.child(
                                    Button::new(("remove-tree", i))
                                        .debug_selector(|| format!("remove-tree-{i}"))
                                        .small()
                                        .ghost()
                                        .icon(IconName::Delete)
                                        .disabled(active || self.busy)
                                        .tooltip(if active {
                                            tr("请先切换到其他工作树")
                                        } else {
                                            tr("删除工作树…")
                                        })
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            s.remove_tree(remove.clone(), w, cx)
                                        })),
                                )
                            })
                    })),
            );
        }
        if self.tree_form.is_none() {
            card = card.when_some(self.tree_error.clone(), |d, error| {
                d.child(tree_error(error, cx))
            });
        }
        self.sheet(card.into_any_element(), cx)
    }
}

fn tree_error(error: String, cx: &App) -> impl IntoElement {
    div()
        .id("tree-error")
        .debug_selector(|| "tree-error".into())
        .max_h(px(72.))
        .overflow_y_scroll()
        .text_color(cx.theme().danger)
        .child(error)
}

// Give each line a finite measure before the row is laid out. A flex
// parent's clipping alone can otherwise cut a glyph in half.
fn tree_label(i: usize, title: bool, full: String, width: f32, cx: &App) -> impl IntoElement {
    let (id, size, color) = if title {
        ("tree-name", 14., cx.theme().foreground)
    } else {
        ("tree-path", 12., cx.theme().muted_foreground)
    };
    let family = cx.theme().font_family.clone();
    let mut wrapper = cx
        .text_system()
        .line_wrapper(font(family.clone()), px(size));
    let label = wrapper.truncate_line(full.clone().into(), px(width - 4.), "…", &mut vec![]);
    div()
        .id((id, i))
        .debug_selector(|| {
            format!(
                "{id}-{i}-{}",
                if label.ends_with('…') {
                    "short"
                } else {
                    "full"
                }
            )
        })
        .w(px(width))
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_color(color)
        .font_family(family)
        .text_size(px(size))
        .line_height(px(size + 6.))
        .child(label)
        .tooltip(move |w, cx| {
            let value = full.clone();
            gpui_component::tooltip::Tooltip::element(move |_, _| {
                div()
                    .debug_selector(|| format!("{id}-tip-{i}"))
                    .child(value.clone())
            })
            .build(w, cx)
        })
}
