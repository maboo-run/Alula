use super::*;

impl NameAction {
    fn directory<'a>(&'a self, state: &'a BrowserState) -> &'a str {
        match self {
            Self::Rename(path) => parent(path),
            Self::File | Self::Directory => state.target_dir(),
        }
    }
}

impl Browser {
    pub(super) fn key(
        &mut self,
        k: &Keystroke,
        action: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = k.key.as_str();
        if let Some(modal) = &self.modal {
            let active = match modal {
                Modal::Host(inputs) => {
                    let at = inputs
                        .iter()
                        .position(|i| i.read(cx).focus_handle(cx).is_focused(w))
                        .unwrap_or(0);
                    if key == "tab" {
                        let next = (at + if k.modifiers.shift { 4 } else { 1 }) % inputs.len();
                        inputs[next].update(cx, |s, cx| s.focus(w, cx));
                        return true;
                    }
                    Some(&inputs[at])
                }
                Modal::Login(p, i) if matches!(p.kind, PromptKind::Secret) => Some(i),
                Modal::Name(_, i) => Some(i),
                _ => None,
            };
            if matches!(key, "escape" | "enter")
                && active
                    .is_some_and(|i| i.update(cx, |s, cx| s.marked_text_range(w, cx).is_some()))
            {
                return false;
            }
            if key == "escape" {
                self.cancel(w, cx);
                return true;
            }
            if key == "enter" {
                if active.is_some() {
                    self.submit(w, cx);
                }
                return true;
            }
            return false;
        }
        let filter = self.filter.read(cx);
        let location = self.location.read(cx);
        let in_filter = filter.focus_handle(cx).is_focused(w);
        let in_location = location.focus_handle(cx).is_focused(w);
        if (in_filter && filter.has_marked_text()) || (in_location && location.has_marked_text()) {
            return key == "enter";
        }
        let in_code = !in_filter && !in_location && !self.documents.is_empty();
        match action {
            Some("toggleEdit") if in_code => self.toggle_edit(w, cx),
            Some("saveFile") if in_code => self.save(cx),
            Some("refresh") => self.refresh(cx),
            Some("closeFile") if in_code => self.close_tab(self.active, w, cx),
            _ if k.modifiers != Modifiers::default() => return false,
            _ if key == "enter" && in_location => self.go(cx),
            _ if in_filter => return self.filter_key(key, w, cx),
            _ => return false,
        }
        true
    }
    pub(super) fn go(&mut self, cx: &mut Context<Self>) {
        let input = self.location.read(cx).value();
        let path = input.trim();
        let base = if path.starts_with('/') {
            ""
        } else if path == "~" || path.starts_with("~/") {
            &self.state.home
        } else {
            &self.state.dir
        };
        let mut result = base.trim_end_matches('/').to_owned();
        for part in path.strip_prefix("~/").unwrap_or(path).split('/') {
            match part {
                "" | "." => (),
                "~" if path == "~" => (),
                ".." => result = parent(&result).trim_end_matches('/').into(),
                _ => {
                    result.push('/');
                    result.push_str(part)
                }
            }
        }
        if result.is_empty() {
            result.push('/')
        }
        self.list(result, cx);
    }

    pub(super) fn confirm(&mut self, action: Confirm, w: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() || prompt::active(w, cx).is_some() {
            return;
        }
        let host = self.state.endpoint().unwrap_or_else(|| self.tab_label());
        // Put the name first, even when the full path takes several screens.
        let target = |path: &str| format!("{} · {host}\n{path}", basename(path));
        let (title, detail, label) = match &action {
            Confirm::CloseWorkspace | Confirm::Leave => {
                let (title, label) = if matches!(action, Confirm::CloseWorkspace) {
                    (tr("关闭 SSH 标签？"), tr("关闭 SSH 标签"))
                } else {
                    (tr("断开连接并关闭所有远程文件？"), tr("断开连接"))
                };
                let warning = if self.terminal.running(cx) {
                    tr("将关闭此标签的远程终端、中断传输并丢弃未保存的远程编辑。")
                } else {
                    tr("未保存的远程编辑将被丢弃，正在进行的传输会中断。")
                };
                (title, format!("{host}\n{warning}"), label)
            }
            Confirm::Close(path) => (tr("放弃未保存的修改？"), target(path), tr("放弃修改")),
            Confirm::Reload(path) => (
                tr("从远程重新加载并放弃本地修改？"),
                target(path),
                tr("重新加载"),
            ),
            Confirm::Delete(path, dir) => (
                if *dir {
                    tr("永久删除远程空文件夹？")
                } else {
                    tr("永久删除远程文件？")
                },
                target(path),
                tr("删除"),
            ),
        };
        let answer = prompt::ask(
            w,
            PromptLevel::Critical,
            title,
            Some(&detail),
            &[tr("取消"), label],
            cx,
        );
        self.modal = Some(Modal::Confirm(action));
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let choice = answer.await;
            let _ = weak.update_in(cx, |s, w, cx| {
                if !matches!(s.modal, Some(Modal::Confirm(_))) {
                    return;
                }
                if choice == Ok(1) {
                    s.submit(w, cx);
                } else {
                    s.modal = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn begin_name(
        &mut self,
        action: NameAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.online() || self.busy.is_some() {
            return;
        }
        self.error.clear();
        let input = cx.new(|cx| InputState::new(w, cx).placeholder(tr("名称")));
        if let NameAction::Rename(path) = &action {
            input.update(cx, |s, cx| s.set_value(basename(path).to_owned(), w, cx));
        }
        self.modal = Some(Modal::Name(action, input));
        self.focus_current(w, cx);
        cx.notify()
    }
    pub(super) fn add_host(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.error.clear();
        let fields = [
            "dev",
            "dev.example.com",
            tr("使用系统默认用户名"),
            "22",
            tr("可选，使用 SSH 默认密钥或代理"),
        ]
        .map(|hint| cx.new(|cx| InputState::new(w, cx).placeholder(hint)));
        self.modal = Some(Modal::Host(fields));
        self.focus_current(w, cx);
        cx.notify();
    }

    fn pick_identity(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::Host(values)) = &self.modal else {
            return;
        };
        let input = values[4].clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择密钥文件").into()),
        });
        cx.spawn_in(w, async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = picker.await
                && let Some(file) = paths.first().and_then(|p| p.to_str())
            {
                let _ = weak.update_in(cx, |_, w, cx| {
                    input.update(cx, |s, cx| s.set_value(file.to_owned(), w, cx))
                });
            }
        })
        .detach();
    }

    fn save_host(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::Host(values)) = &self.modal else {
            return;
        };
        let [alias, hostname, user, port, identity_file] = values
            .each_ref()
            .map(|v| v.read(cx).value().trim().to_owned());
        let host = Host {
            alias,
            hostname,
            user,
            port,
            identity_file,
        };
        let Some(path) = self.config.clone() else {
            return self.fail(
                tf!("找不到用户主目录", "Cannot locate the home directory"),
                cx,
            );
        };
        self.begin(tf!("正在保存主机…", "Saving host…"), cx);
        let task = cx
            .background_executor()
            .spawn(async move { config::add_host(&path, &host) });
        cx.spawn_in(w, async move |weak, cx| {
            let result = task.await;
            let _ = weak.update_in(cx, |s, w, cx| {
                s.busy = None;
                match result {
                    Ok(()) => {
                        s.modal = None;
                        s.reset_filter(w, cx);
                        s.focus_current(w, cx);
                        s.load_hosts(cx);
                        s.notice = tf!("已保存到 ~/.ssh/config", "Saved to ~/.ssh/config");
                    }
                    Err(e) => s.fail(format!("{e:#}"), cx),
                }
            });
        })
        .detach();
    }

    fn cancel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.modal, Some(Modal::Host(_))) && self.busy.is_some() {
            return;
        }
        self.error.clear();
        if let Some(Modal::Login(p, _)) = self.modal.take() {
            let _ = p.reply.send(None);
            self.disconnected(tf!("已取消连接", "Connection cancelled"), cx);
        }
        self.focus_current(w, cx);
        cx.notify();
    }
    fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.modal, Some(Modal::Upload { .. })) && !self.upload_ready() {
            return;
        }
        if matches!(self.modal, Some(Modal::Host(_))) {
            if self.busy.is_none() {
                self.save_host(w, cx)
            }
            return;
        }
        if let Some(Modal::Name(action, input)) = &self.modal
            && let Err(e) = join(action.directory(&self.state), &input.read(cx).value())
        {
            self.fail(e.to_string(), cx);
            return;
        }
        if let Some(Modal::Name(action, input)) = &self.modal
            && let Ok(path) = join(action.directory(&self.state), &input.read(cx).value())
            && self
                .documents
                .iter()
                .any(|d| d.path == path || d.path.starts_with(&format!("{path}/")))
        {
            self.fail(
                tf!(
                    "请先关闭该路径下的远程文件",
                    "Close open files at this path first"
                ),
                cx,
            );
            return;
        }
        let Some(modal) = self.modal.take() else {
            return;
        };
        self.focus.focus(w);
        match modal {
            Modal::Host(_) => unreachable!(),
            Modal::Upload { dir, paths, .. } => self.upload(dir, paths, cx),
            Modal::Login(p, input) => {
                let value = if matches!(p.kind, PromptKind::Confirm) {
                    "yes".to_owned()
                } else {
                    input.read(cx).value().to_string()
                };
                let _ = p.reply.send(Some(value));
            }
            Modal::Name(action, input) => {
                let Ok(path) = join(action.directory(&self.state), &input.read(cx).value()) else {
                    return;
                };
                let req = match action {
                    NameAction::Rename(from) => Request::Rename(from, path),
                    NameAction::File => Request::Create(path, false),
                    NameAction::Directory => Request::Create(path, true),
                };
                self.request(req, tf!("正在更新目录…", "Updating folder…"), cx)
            }
            Modal::Confirm(action) => match action {
                Confirm::Leave => self.leave(w, cx),
                Confirm::CloseWorkspace => {
                    let owner = self.owner.clone();
                    let id = cx.entity_id();
                    w.defer(cx, move |w, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            s.remove_ssh_project(id, w, cx);
                        });
                    });
                }
                Confirm::Close(path) => {
                    if let Some(i) = self.documents.iter().position(|d| d.path == path) {
                        self.remove_tab(i, w, cx)
                    }
                }
                Confirm::Reload(path) => self.request(
                    Request::Open(path, false),
                    tf!("正在重新读取…", "Reloading…"),
                    cx,
                ),
                Confirm::Delete(path, is_dir) => self.request(
                    Request::Remove(path, is_dir),
                    tf!("正在删除…", "Deleting…"),
                    cx,
                ),
            },
        }
        cx.notify();
    }

    pub(super) fn modal_view(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let modal = self.modal.as_ref()?;
        let mut body = div().flex().flex_col().gap_3();
        let (title, label) = match modal {
            Modal::Host(inputs) => {
                for (i, field) in inputs.iter().enumerate() {
                    let caption = [
                        tr("别名"),
                        tr("主机地址"),
                        tr("用户名"),
                        tr("端口"),
                        tr("密钥文件"),
                    ][i];
                    body = body.child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(rems(6.25))
                                    .flex_shrink_0()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(caption),
                            )
                            .child(
                                div()
                                    .debug_selector(|| format!("ssh-host-input-{i}"))
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(field).disabled(self.busy.is_some())),
                            )
                            .when(i == 4, |d| {
                                d.child(
                                    Button::new("ssh-identity")
                                        .ghost()
                                        .small()
                                        .icon(IconName::FolderOpen)
                                        .tooltip(tr("选择密钥文件"))
                                        .on_click(
                                            cx.listener(|s, _, w, cx| s.pick_identity(w, cx)),
                                        ),
                                )
                            }),
                    );
                }
                body = body.child(
                    div()
                        .debug_selector(|| "ssh-host-hint".into())
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(
                            "别名和主机地址必填。配置写入 ~/.ssh/config，不保存密码。",
                        )),
                );
                (tr("添加 SSH 主机"), tr("保存主机"))
            }
            Modal::Name(action, input) => {
                body = body
                    .child(
                        div()
                            .text_xs()
                            .truncate()
                            .child(action.directory(&self.state).to_owned()),
                    )
                    .child(
                        div()
                            .debug_selector(|| "ssh-name".into())
                            .child(Input::new(input)),
                    );
                match action {
                    NameAction::File => (tr("新建文件"), tr("创建")),
                    NameAction::Directory => (tr("新建文件夹"), tr("创建")),
                    NameAction::Rename(_) => (tr("重命名"), tr("重命名")),
                }
            }
            Modal::Login(p, input) => {
                body = body
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.state.alias.clone()),
                    )
                    .child(
                        div()
                            .id("ssh-challenge")
                            .max_h(px(230.))
                            .overflow_y_scroll()
                            .child(p.message.clone()),
                    );
                if matches!(p.kind, PromptKind::Confirm) {
                    if p.message.contains("(yes/no") {
                        (tr("确认 SSH 主机指纹"), tr("信任并连接"))
                    } else {
                        (tr("SSH 确认"), tr("允许"))
                    }
                } else {
                    body = body.child(
                        div()
                            .debug_selector(|| "ssh-secret".into())
                            .child(Input::new(input)),
                    );
                    (tr("SSH 身份验证"), tr("继续"))
                }
            }
            Modal::Upload { dir, paths, .. } => {
                body = self.upload_body(dir, paths.len(), cx);
                (tr("上传文件"), tr("上传"))
            }
            // Confirmation uses the same window-level prompt as local files.
            Modal::Confirm(_) => return None,
        };
        let saving = matches!(modal, Modal::Host(_)) && self.busy.is_some();
        let uploading = matches!(modal, Modal::Upload { .. });
        Some(
            prompt::backdrop()
                .when(uploading, |d| {
                    d.on_drop(cx.listener(|s, paths: &ExternalPaths, w, cx| {
                        s.drop_upload(paths, None, w, cx)
                    }))
                })
                .child(
                    prompt::card(cx, px(512.))
                        .debug_selector(|| "ssh-modal".into())
                        .child(
                            prompt::heading()
                                .debug_selector(|| "ssh-modal-title".into())
                                .child(title),
                        )
                        .child(body)
                        .when(!self.error.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_color(cx.theme().danger)
                                    .line_clamp(3)
                                    .child(self.error.clone()),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    action_button("ssh-cancel")
                                        .debug_selector(|| "ssh-cancel".into())
                                        .ghost()
                                        .label(tr("取消"))
                                        .disabled(saving)
                                        .on_click(cx.listener(|s, _, w, cx| s.cancel(w, cx))),
                                )
                                .child(
                                    action_button("ssh-submit")
                                        .debug_selector(|| "ssh-submit".into())
                                        .primary()
                                        .label(label)
                                        .disabled(saving || (uploading && !self.upload_ready()))
                                        .on_click(cx.listener(|s, _, w, cx| s.submit(w, cx))),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}
