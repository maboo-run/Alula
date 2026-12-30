use super::*;
use crate::shortcuts;
use alula_platform::i18n::tr;
use alula_platform::tf;

impl Workspace {
    pub(super) fn shortcut_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.shortcut_query.read(cx).value().trim().to_lowercase();
        let list = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .debug_selector(|| "shortcut-query".into())
                            .flex_1()
                            .child(Input::new(&self.shortcut_query)),
                    )
                    .child(
                        gpui_component::checkbox::Checkbox::new("changed-shortcuts")
                            .debug_selector(|| "changed-shortcuts".into())
                            .label(tr("只看已修改"))
                            .checked(self.shortcut_changed_only)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.shortcut_changed_only = !s.shortcut_changed_only;
                                cx.notify();
                            })),
                    )
                    .child(
                        text_button("reset-shortcuts")
                            .label(tr("恢复全部默认"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.settings.shortcuts.clear();
                                s.save_settings();
                                if s.settings_save_error.is_none() {
                                    s.toast(tr("已恢复默认快捷键"), cx);
                                }
                                crate::install_menus(&s.shortcut_runtime, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr("点击快捷键进行录制，保存后立即生效。同一动作可绑定两组快捷键，声明、实现和引用支持修饰键加单击，Mac 还可录制触控板重按。")),
            );
        let rows = self
            .shortcut_rows(&query, self.shortcut_changed_only, cx)
            .unwrap_or_else(|| div().py_4().child(tr("没有匹配的快捷键")));
        list.child(rows).into_any_element()
    }

    pub(super) fn shortcut_rows(
        &self,
        query: &str,
        changed_only: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let effective = shortcuts::effective(&self.settings.shortcuts);
        let defaults = shortcuts::defaults();
        // Match typed chords (Ctrl+Alt+9) as well as the rendered symbols.
        let query = query
            .split_whitespace()
            .map(|word| {
                if word.contains(['+', '-']) {
                    shortcuts::normalize(&word.replace('+', "-"))
                        .unwrap_or_else(|_| word.to_owned())
                } else {
                    word.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let mut list = div().flex().flex_col();
        let mut group = "";
        for (index, action) in shortcuts::catalog().into_iter().enumerate() {
            let gesture = &effective[action.id];
            let secondary = format!("{}#2", action.id);
            let alternate = effective.get(&secondary).map_or("", String::as_str);
            let changed = gesture != &defaults[action.id]
                || alternate != defaults.get(&secondary).map_or("", String::as_str);
            if changed_only && !changed {
                continue;
            }
            let second = shortcuts::label(alternate);
            let label = shortcuts::label(gesture);
            if !query.is_empty()
                && !settings::matches_query(
                    &query,
                    &tf!(
                        "快捷键 {} {} {} {} {label} {gesture} {second} {alternate} {}",
                        "Shortcuts {} {} {} {} {label} {gesture} {second} {alternate} {}",
                        action.title,
                        action.group,
                        action.scope,
                        action.id,
                        if changed { tr("已修改") } else { "" },
                    ),
                )
            {
                continue;
            }
            if group != action.group {
                group = action.group;
                list = list.child(
                    div()
                        .mt_3()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(group),
                );
            }
            let id = action.id;
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().flex_1().child(format!(
                        "{}{}{}",
                        action.title,
                        if changed { tr(" · 已修改") } else { "" },
                        if action.available {
                            ""
                        } else {
                            tr(" · 尚未支持")
                        }
                    )))
                    .child(
                        div()
                            .w(px(75.))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(action.scope),
                    )
                    .child(
                        text_button(("shortcut", index))
                            .debug_selector(|| format!("shortcut-{id}"))
                            .w(px(155.))
                            .label(label)
                            .disabled(!action.available)
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.begin_shortcut(id, None, w, cx)),
                            ),
                    )
                    .child(
                        text_button(("secondary-shortcut", index))
                            .debug_selector(|| format!("secondary-{id}"))
                            .w(px(140.))
                            .label(second)
                            .disabled(!action.available)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.begin_shortcut(&format!("{id}#2"), None, w, cx)
                            })),
                    )
                    .child(
                        text_button(("reset-shortcut", index))
                            .debug_selector(|| format!("reset-shortcut-{id}"))
                            .label(tr("恢复默认"))
                            .disabled(!changed)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if shortcuts::reset_action(&mut s.settings.shortcuts, id).is_ok() {
                                    s.save_settings();
                                    crate::install_menus(&s.shortcut_runtime, cx);
                                    cx.notify();
                                } else {
                                    s.begin_shortcut(
                                        id,
                                        Some(shortcuts::defaults()[id].clone()),
                                        w,
                                        cx,
                                    );
                                }
                            })),
                    ),
            );
        }
        (!group.is_empty()).then_some(list)
    }

    fn begin_shortcut(
        &mut self,
        id: &str,
        value: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recording_action = Some(id.into());
        self.pending_shortcut = value.or_else(|| {
            shortcuts::effective(&self.settings.shortcuts)
                .get(id)
                .cloned()
        });
        self.focus.focus(window);
        cx.notify();
    }

    fn save_shortcut(&mut self, clear: bool, cx: &mut Context<Self>) {
        let Some(id) = self.recording_action.clone() else {
            return;
        };
        let gesture = if clear {
            None
        } else {
            self.pending_shortcut.clone()
        };
        match shortcuts::set_binding(&mut self.settings.shortcuts, &id, gesture, true) {
            Ok(()) => {
                self.recording_action = None;
                self.save_settings();
                if self.settings_save_error.is_none() {
                    self.toast(tr("快捷键已保存，立即生效"), cx);
                }
                crate::install_menus(&self.shortcut_runtime, cx);
            }
            Err(error) => self.warn_toast(error.to_string(), cx),
        }
        cx.notify();
    }

    pub(super) fn shortcut_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let id = self.recording_action.as_deref().unwrap_or_default();
        let catalog = shortcuts::catalog();
        let pointer = catalog
            .iter()
            .any(|a| a.id == shortcuts::primary(id) && a.mouse);
        let title = catalog
            .iter()
            .find(|a| a.id == shortcuts::primary(id))
            .map(|a| a.title)
            .unwrap_or_default();
        let gesture = self.pending_shortcut.as_deref().unwrap_or_default();
        let collisions = shortcuts::conflicts(&self.settings.shortcuts, id, gesture);
        let names = collisions
            .iter()
            .filter_map(|id| {
                catalog
                    .iter()
                    .find(|a| a.id == shortcuts::primary(id))
                    .map(|a| a.title)
            })
            .collect::<Vec<_>>()
            .join("、");
        prompt::backdrop()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                prompt::card(cx, px(560.))
                    .child(prompt::heading().child(tf!("修改 · {title}", "Edit · {title}")))
                    .child(if pointer && cfg!(target_os = "macos") {
                        tr("按下组合键，或在下方按住修饰键单击，也可以直接重按触控板。")
                    } else if pointer {
                        tr("按下组合键，或在录制框内按住修饰键单击。录制时不会执行动作。")
                    } else {
                        tr("按下新的组合键。录制时不会执行动作。")
                    })
                    .child(
                        div()
                            .id("shortcut-recorder")
                            .debug_selector(|| "shortcut-recorder".into())
                            .px_4()
                            .py_2()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().primary)
                            .text_lg()
                            .child(shortcuts::label(gesture))
                            .when(pointer, |d| {
                                d.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|s, _: &MouseDownEvent, w, _| {
                                        reading::arm_pressure();
                                        s.focus.focus(w);
                                    }),
                                )
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|s, e: &MouseUpEvent, _, cx| {
                                        if let Some(g) = reading::pointer_gesture(
                                            e.modifiers,
                                            reading::take_pressure(),
                                        ) {
                                            s.pending_shortcut = Some(g);
                                            cx.notify();
                                        }
                                    }),
                                )
                            }),
                    )
                    .child(if names.is_empty() {
                        tr("未发现应用内冲突").into()
                    } else {
                        tf!(
                            "已用于：{names}。替换后这些动作将取消绑定。",
                            "Used by {names}. Replacing will unbind these actions."
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                text_button("unbind-shortcut")
                                    .debug_selector(|| "unbind-shortcut".into())
                                    .label(tr("取消绑定"))
                                    .on_click(cx.listener(|s, _, _, cx| s.save_shortcut(true, cx))),
                            )
                            .child(div().flex_1())
                            .child(
                                text_button("cancel-shortcut")
                                    .debug_selector(|| "cancel-shortcut".into())
                                    .label(tr("取消"))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.recording_action = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                text_button("save-shortcut")
                                    .debug_selector(|| "save-shortcut".into())
                                    .primary()
                                    .label(if names.is_empty() {
                                        tr("保存")
                                    } else {
                                        tr("替换冲突并保存")
                                    })
                                    .on_click(
                                        cx.listener(|s, _, _, cx| s.save_shortcut(false, cx)),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn navigation_command(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.dialog != Dialog::None || self.reading.picker_open() || self.tools.menu.is_some() {
            return;
        }
        if self.secondary_reader() {
            match id {
                "back" | "forward" => self.preview_travel(id == "back", cx),
                "goLine" => (),
                _ => {
                    self.dispatch_shortcut(id, w, cx);
                }
            }
        } else if self.overlay == Overlay::None && self.page == Page::Code && self.content_loaded {
            self.dispatch_shortcut(id, w, cx);
        }
    }

    pub(super) fn shortcut_key(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let in_scope_picker = self
            .timeline
            .picker
            .as_ref()
            .is_some_and(|p| p.query.read(cx).focus_handle(cx).is_focused(window));
        if in_scope_picker && self.scope_picker_key(&event.keystroke, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let gesture = shortcuts::capture(&event.keystroke);
        if self.source_changes.hovered_mark().is_some() {
            self.clear_mark_hover(cx);
            if event.keystroke.key == "escape" {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
        }
        if self.source_changes.selected().is_some()
            && !gesture
                .as_deref()
                .and_then(|key| self.shortcut_runtime.resolve(key))
                .is_some_and(|a| matches!(a.id, "previousDifference" | "nextDifference"))
        {
            self.close_source_change(cx);
            if event.keystroke.key == "escape" {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
        }
        if self.page == Page::Settings
            && (self.palette_key(&event.keystroke, window, cx)
                || self.theme_picker_key(&event.keystroke, window, cx))
        {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "escape"
            && (self.cancel_right_tabs_resize(cx) || self.cancel_column_drag(cx))
        {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let in_picker = self.overlay == Overlay::QuickOpen;
        let in_filter = self.filter.read(cx).focus_handle(cx).is_focused(window);
        if (in_picker && self.quick.input.read(cx).has_marked_text())
            || (in_filter && self.filter.read(cx).has_marked_text())
        {
            // An IME confirmation is neither a file choice nor a newline in this single-line input.
            if event.keystroke.key == "enter" {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if !in_picker && !in_filter && self.image_key(&event.keystroke, window, cx) {
            return;
        }
        if event.keystroke.key == "escape" && self.tab_move.take().is_some() {
            cx.stop_active_drag(window);
            cx.stop_propagation();
            window.prevent_default();
            cx.notify();
            return;
        }
        if self.tools.menu.is_some() {
            return;
        }
        if event.keystroke.key == "escape"
            && self.dialog == Dialog::None
            && self.cancel_navigation(cx)
        {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.reading.notice.take().is_some() {
            cx.notify();
            if event.keystroke.key == "escape" {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
        }
        if self.overlay_key(event, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.tools.editing && self.assistance_key(&event.keystroke, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if !in_picker && !in_filter && self.markdown_key(&event.keystroke, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.recording_action.is_some() {
            if let Some(gesture) = gesture {
                self.pending_shortcut = Some(gesture);
            }
            window.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.file_find_visible
            && event.keystroke.key == "enter"
            && self.file_find.read(cx).focus_handle(cx).is_focused(window)
            && self
                .file_find
                .update(cx, |r, cx| r.marked_text_range(window, cx).is_none())
        {
            self.find_in_file(!event.keystroke.modifiers.shift, window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let Some(gesture) = gesture else {
            return;
        };
        let action = self.shortcut_runtime.resolve(&gesture);
        if action.is_none() {
            self.track_cursor_key(&event.keystroke, window, cx);
        }
        if self.terminal.focused(window, cx)
            && !action.is_some_and(|a| {
                matches!(a.id, "terminal" | "quit" | "settings" | "fullscreen")
                    || (cfg!(target_os = "macos") && a.id == "quickOpen")
            })
        {
            return;
        }
        if self.shortcut_runtime.open_path_shortcut() == Some(gesture.as_str())
            && (!self.file_find_visible || self.overlay == Overlay::Projects)
            && matches!(self.overlay, Overlay::None | Overlay::Projects)
            && self.dialog == Dialog::None
        {
            self.show_path_dialog(window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if let Some(action) = action {
            if self.overlay == Overlay::Transfer && action.id == "sidebar" {
                self.toggle_sidebar(cx);
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if self.lookup.review.is_some()
                && matches!(action.id, "undo" | "redo" | "paste" | "cut")
                && !self.composer.read(cx).focus_handle(cx).is_focused(window)
                && !self
                    .active_path_filter()
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if self.secondary_reader() && matches!(action.id, "back" | "forward") {
                if !self.reading.picker_open() {
                    self.preview_travel(action.id == "back", cx);
                }
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if (self.overlay != Overlay::None || self.lookup.review.is_some())
                && !matches!(
                    action.id,
                    "copy"
                        | "cut"
                        | "paste"
                        | "selectAll"
                        | "undo"
                        | "redo"
                        | "quit"
                        | "declaration"
                        | "implementation"
                        | "references"
                )
            {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            let plain_input = in_scope_picker
                || self
                    .go
                    .inputs
                    .iter()
                    .any(|r| r.read(cx).focus_handle(cx).is_focused(window))
                || [
                    &self.query,
                    &self.quick.input,
                    &self.search_scope,
                    &self.branch_query,
                    &self.filter,
                    &self.changes_filter,
                    &self.review_filter,
                    &self.log_query,
                    &self.composer,
                    &self.form,
                    &self.settings_git,
                    &self.settings_query,
                    &self.number_field,
                    &self.color_input,
                    &self.candidate_query,
                    &self.outline_query,
                    &self.shortcut_query,
                ]
                .iter()
                .any(|input| input.read(cx).focus_handle(cx).is_focused(window));
            let in_find = self.file_find.read(cx).focus_handle(cx).is_focused(window);
            let scoped = action.scope != tr("全局") && action.scope != tr("文本区域");
            let in_code = matches!(
                self.page,
                Page::Code | Page::Changes | Page::History | Page::Compare | Page::Stashes
            );
            let allowed = !scoped
                || (self.page == Page::Settings
                    && action.id == "find"
                    && self.overlay == Overlay::None)
                || (self.secondary_reader()
                    && self.reading.preview.is_some()
                    && matches!(action.id, "implementation" | "references" | "declaration"))
                || (in_code
                    && (self.selected.is_some()
                        || action.id == "toggleRightTabsPin"
                        || (self.secondary_reader() && self.reading.preview.is_some()))
                    && self.dialog == Dialog::None
                    && !plain_input
                    && (!in_find || matches!(action.id, "find" | "findNext" | "findPrevious")));
            // Even when an action is out of scope, continue to suppress reassigned component defaults.
            if allowed && self.dispatch_shortcut(action.id, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
        }
        // Suppress component defaults when the user has reassigned/disabled them.
        if self.shortcut_runtime.suppresses(&gesture) {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    pub(super) fn is_diff_view(&self) -> bool {
        matches!(
            self.page,
            Page::Changes | Page::Compare | Page::History | Page::Stashes
        ) && !self.conflict_source(self.page)
            && !self.editing_conflict
            && self.annotations.is_none()
    }

    pub(super) fn dispatch_shortcut(
        &mut self,
        id: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use gpui_component::input;
        let git_action = matches!(
            id,
            "commit" | "stash" | "branch" | "push" | "pull" | "fetch" | "stage" | "unstage"
        );
        if self.plain_folder && (git_action || matches!(id, "rebuildIndex" | "blame")) {
            self.status = tr("普通文件夹未启用 Git 和符号索引").into();
            cx.notify();
            return true;
        }
        if git_action && (self.dialog != Dialog::None || self.busy) {
            return true;
        }
        let input_or_window_action = matches!(
            id,
            "copy"
                | "cut"
                | "paste"
                | "selectAll"
                | "undo"
                | "redo"
                | "close"
                | "quit"
                | "fullscreen"
        );
        if self.dialog != Dialog::None && !input_or_window_action {
            return true;
        }
        // Settings over an SSH tab must not dispatch to the hidden local repository.
        if self.ssh_settings.is_some()
            && !input_or_window_action
            && !matches!(
                id,
                "find" | "settings" | "sidebar" | "projects" | "addRepository" | "terminal"
            )
        {
            return true;
        }
        if self.page == Page::Settings
            && self.ssh_settings.is_none()
            && matches!(id, "commit" | "stash" | "terminal")
        {
            self.nav(self.primary_page, cx);
        }
        if self.page == Page::Settings && id == "find" {
            if self.settings.sidebar_collapsed {
                self.toggle_sidebar(cx);
            }
            self.settings_query.read(cx).focus_handle(cx).focus(w);
            cx.notify();
            return true;
        }
        if matches!(id, "goLine" | "find" | "toggleBookmark" | "copyLocation") {
            if self.picture.is_some() {
                return true;
            }
            self.rendered = None;
        }
        match id {
            "closeFile" if self.page == Page::Code => {
                if let Some(path) = self.selected.clone() {
                    self.close_tab(&path, w, cx);
                }
            }
            "toggleEdit" => self.toggle_lock(w, cx),
            "saveFile" => self.save_source(false, cx),
            "copyLocation" => self.copy_location(w, cx),
            "showBookmarks" => {
                if self.page != Page::Code {
                    self.nav(Page::Code, cx);
                }
                if self.page == Page::Code {
                    self.reading.bookmarks = true;
                    self.settings.sidebar_collapsed = false;
                    self.reading_expanded = false;
                    self.save_settings();
                    cx.notify();
                }
            }
            "rebuildIndex" => {
                if self.snapshot.is_some() {
                    self.start_index();
                    self.status = tr("正在更新符号索引…").into();
                    cx.notify()
                }
            }
            "toggleBookmark" => self.toggle_bookmark(cx),
            "copy" if self.copy_diff_line(w, cx) => (),
            "copy" => w.dispatch_action(Box::new(input::Copy), cx),
            "cut" => w.dispatch_action(Box::new(input::Cut), cx),
            "paste" => w.dispatch_action(Box::new(input::Paste), cx),
            "selectAll" => w.dispatch_action(Box::new(input::SelectAll), cx),
            "undo" | "redo"
                if self.editing_conflict
                    && self.page != Page::Settings
                    && self.lookup.review.is_none()
                    && self.overlay == Overlay::None
                    && self.dialog == Dialog::None
                    && !self.file_find.read(cx).focus_handle(cx).is_focused(w)
                    && !self
                        .active_path_filter()
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(w)
                    && !self.composer.read(cx).focus_handle(cx).is_focused(w) =>
            {
                self.merge_action(
                    if id == "undo" {
                        merge::MergeAction::Undo
                    } else {
                        merge::MergeAction::Redo
                    },
                    w,
                    cx,
                )
            }
            "undo" => {
                self.merged_history(w, cx);
                w.dispatch_action(Box::new(input::Undo), cx)
            }
            "redo" => {
                self.merged_history(w, cx);
                w.dispatch_action(Box::new(input::Redo), cx)
            }
            "find" => self.open_find(w, cx),
            "findNext" => self.find_in_file(true, w, cx),
            "findPrevious" => self.find_in_file(false, w, cx),
            "softWrap" => self.toggle_wrap(w, cx),
            "goLine" => self.show_dialog(Dialog::GoLine, w, cx),
            "declaration" | "implementation" | "references" => self.navigate_symbol(
                match id {
                    "declaration" => navigation::Intent::Declaration,
                    "implementation" => navigation::Intent::Implementations,
                    _ => navigation::Intent::References,
                },
                cx,
            ),
            "quickOpen" => self.show_quick_open(w, cx),
            "search" => self.show_overlay(Overlay::Search, w, cx),
            "addRepository" => self.choose_repository(w, cx),
            "refresh" => self.refresh(cx),
            "settings" => self.nav(Page::Settings, cx),
            "terminal" => self.toggle_terminal(w, cx),
            "quit" => self.confirm_quit(w, cx),
            "back" => self.travel(true, w, cx),
            "forward" => self.travel(false, w, cx),
            "previousDifference" | "nextDifference" if self.editing_conflict => {
                self.merge_action(merge::MergeAction::Move(id == "nextDifference"), w, cx)
            }
            "whitespace" if self.is_diff_view() => {
                self.set_whitespace(!self.settings.ignore_whitespace, cx)
            }
            "oppositePane" | "preview" if self.is_diff_view() => {
                let side = if id == "preview" && self.preview_left.is_some() {
                    None
                } else {
                    Some(!self.preview_left.unwrap_or(true))
                };
                self.preview_diff(side, w, cx)
            }
            "previousDifference" if self.is_diff_view() => self.jump_change(false, cx),
            "nextDifference" if self.is_diff_view() => self.jump_change(true, cx),
            "previousDifference" | "nextDifference" if self.page == Page::Code => {
                self.move_source_change(id == "nextDifference", w, cx);
            }
            "unified"
                if matches!(
                    self.page,
                    Page::Changes | Page::History | Page::Stashes | Page::Compare
                ) && !self.editing_conflict
                    && !self.conflict_source(self.page) =>
            {
                self.set_unified(!self.unified, w, cx);
            }
            "blame" => self.load_blame(w, cx),
            "commit" => self.open_commit(w, cx),
            "push" => self.start_transfer(Direction::Push, w, cx),
            "pull" => self.start_transfer(Direction::Pull, w, cx),
            "fetch" => self.operation(tr("获取"), |r| r.fetch().map(|_| ()), cx),
            "stage" | "unstage"
                if self.page == Page::Changes && !self.sidebar_review.checked.is_empty() =>
            {
                self.stage_checked(id == "unstage", cx);
            }
            "stage"
                if self.can_resolve()
                    && self.selected_conflict()
                    && self
                        .selected
                        .as_deref()
                        .is_some_and(|path| self.saved_resolution(path).is_some()) =>
            {
                self.stage_current_resolution(cx)
            }
            "stage" | "unstage" => {
                if !self.can_stage_file() {
                    return false;
                }
                self.set_staged(id == "stage", cx)
            }
            "stash" => self.show_dialog(Dialog::Stash, w, cx),
            "branch" => self.show_overlay(Overlay::Branches, w, cx),
            "projects" => self.show_overlay(Overlay::Projects, w, cx),
            "sidebar" => {
                self.toggle_sidebar(cx);
            }
            "toggleRightTabsPin" => return self.toggle_right_tabs_pin(w, cx),
            "focus" => self.reading_expanded = !self.reading_expanded,
            "fullscreen" => w.toggle_fullscreen(),
            "close" => {
                if self.dialog != Dialog::None {
                    self.dialog = Dialog::None;
                } else if self.page == Page::Settings {
                    if self.number_setting.take().is_some() {
                        self.focus.focus(w);
                        cx.notify();
                        return true;
                    }
                    if !self.settings_query.read(cx).value().is_empty() {
                        self.settings_query
                            .update(cx, |i, cx| i.set_value("", w, cx));
                    } else {
                        self.focus.focus(w);
                        self.leave_settings(w, cx);
                        return true;
                    }
                } else if self.file_find_visible {
                    self.close_find(w, cx);
                    return true;
                } else if self.reading_expanded {
                    self.reading_expanded = false;
                } else {
                    return false;
                }
                self.focus.focus(w);
            }
            "acceptLeft" | "acceptRight" => {
                if !self.editing_conflict || self.busy {
                    return false;
                }
                self.merge_action(
                    merge::MergeAction::Accept(if id == "acceptLeft" {
                        alula_code::ConflictChoice::Ours
                    } else {
                        alula_code::ConflictChoice::Theirs
                    }),
                    w,
                    cx,
                );
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}
