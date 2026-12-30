//! Remote files have their own focus, buffers and worker. A remote path must
//! never reach the local index, project history, auto-save, LSP or shell.
use super::*;
use alula_platform::ssh::{
    config::{self, Host},
    session::{Prompt, PromptKind},
    sftp::{Entry, Kind},
};
use worker::{Connection, Reply, Request};
mod files;
mod filter;
mod forms;
mod tree;
mod upload;
mod view;
mod worker;

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
fn parent(path: &str) -> &str {
    path.rsplit_once('/')
        .map_or("/", |(p, _)| if p.is_empty() { "/" } else { p })
}
fn join(dir: &str, name: &str) -> anyhow::Result<String> {
    anyhow::ensure!(
        !matches!(name, "" | "." | "..") && !name.contains(['/', '\0']),
        tf!(
            "请输入单个文件或文件夹的名称",
            "Enter one file or folder name"
        )
    );
    Ok(format!("{}/{name}", dir.trim_end_matches('/')))
}
fn size_label(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut count = bytes as f64 / 1024.;
    let mut i = 0;
    while count >= 1024. && i < units.len() - 1 {
        count /= 1024.;
        i += 1;
    }
    format!("{count:.1} {}", units[i])
}

#[derive(Default)]
struct BrowserState {
    hosts: Vec<Host>,
    alias: String,
    home: String,
    dir: String,
    tree: tree::Tree,
    entries: Vec<tree::Row>,
    resume: Vec<String>,
    visible: Vec<usize>,
    // Index within visible. Browsing matches must not change the upload target.
    filter_cursor: Option<usize>,
    selected: Option<String>,
    show_hidden: bool,
    scroll: UniformListScrollHandle,
}

struct Document {
    path: String,
    original: Arc<[u8]>,
    editor: Entity<InputState>,
    // A symlink can never be unlocked. Ordinary files start in read mode.
    readonly: bool,
    editing: bool,
    crlf: bool,
    dirty: bool,
    revision: u64,
    _changes: Subscription,
}

enum Modal {
    Host([Entity<InputState>; 5]),
    Login(Prompt, Entity<InputState>),
    Name(NameAction, Entity<InputState>),
    Upload {
        dir: String,
        paths: Vec<PathBuf>,
        selection: upload::Selection,
    },
    Confirm(Confirm),
}
enum NameAction {
    File,
    Directory,
    Rename(String),
}
enum Confirm {
    Leave,
    CloseWorkspace,
    Close(String),
    Reload(String),
    Delete(String, bool),
}

pub(super) struct Browser {
    focus: FocusHandle,
    local_focus: Option<FocusHandle>,
    pub(super) sidebar_hidden: bool,
    motion: motion::Motion,
    pub(super) terminal: motion::Terminals,
    restore_terminal_focus: bool,
    owner: WeakEntity<Workspace>,
    config: Option<PathBuf>,
    state: BrowserState,
    connection: Option<Connection>,
    #[cfg(test)]
    test_server: Option<(PathBuf, String)>,
    filter: Entity<InputState>,
    location: Entity<InputState>,
    modal: Option<Modal>,
    documents: Vec<Document>,
    file_tabs_scroll: ScrollHandle,
    tab_titles: std::cell::RefCell<tabs::Titles>,
    active: usize,
    reload_revision: Option<u64>,
    activate_on_open: bool,
    busy: Option<String>,
    notice: String,
    error: String,
    progress: u64,
    font_size: f32,
    line_numbers: bool,
    _filter_listener: Subscription,
}

// The selected tab stays highlighted while settings owns keyboard focus.
// Keep its local return handle out of the browser so late replies cannot
// focus a hidden editor or authentication prompt.
pub(super) struct SettingsOrigin {
    local_focus: FocusHandle,
    sidebar_input: Option<FocusHandle>,
    was_settings: bool,
}

impl Workspace {
    pub(super) fn current_ssh(&self) -> Option<&Entity<Browser>> {
        if self.ssh_settings.is_some() || self.changelog.active() {
            return None;
        }
        self.active_ssh.and_then(|i| self.ssh.get(i))
    }

    pub(super) fn open_ssh_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.overlay != Overlay::None || !self.can_switch_project_tab(w, cx) {
            return;
        }
        let Some(origin) = self.suspend_ssh(w, cx) else {
            return;
        };
        self.ssh_settings = Some(origin);
        w.dismiss_tooltips();
        self.focus.focus(w);
        self.nav(Page::Settings, cx);
        cx.notify();
    }

    pub(super) fn suspend_ssh(&self, w: &Window, cx: &mut Context<Self>) -> Option<SettingsOrigin> {
        Some(self.current_ssh()?.update(cx, |b, cx| {
            SettingsOrigin {
                local_focus: b.deactivate(w, cx).unwrap_or_else(|| self.focus.clone()),
                sidebar_input: [&b.filter, &b.location]
                    .into_iter()
                    .map(|field| field.read(cx).focus_handle(cx))
                    .find(|handle| handle.is_focused(w)),
                was_settings: self.page == Page::Settings,
            }
        }))
    }

    pub(super) fn leave_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let origin = self.ssh_settings.take();
        if !origin.as_ref().is_some_and(|o| o.was_settings) {
            self.nav(self.settings_return_page, cx);
        }
        if let Some(origin) = origin {
            self.resume_ssh(origin, w, cx);
        }
    }

    pub(super) fn resume_ssh(
        &self,
        origin: SettingsOrigin,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(browser) = self.current_ssh() {
            // Resume in place. Reloading the host list here would reset its scroll.
            browser.update(cx, |b, cx| {
                b.local_focus = Some(origin.local_focus);
                b.apply_preferences(&self.settings, w, cx);
                if let Some(field) = origin.sidebar_input
                    && b.modal.is_none()
                {
                    field.focus(w);
                } else {
                    b.focus_current(w, cx);
                }
            });
            cx.notify();
        }
    }

    pub(super) fn can_switch_project_tab(&self, w: &Window, cx: &App) -> bool {
        self.dialog == Dialog::None
            && matches!(self.overlay, Overlay::None | Overlay::Projects)
            && self.tools.menu.is_none()
            && self.recording_action.is_none()
            && prompt::active(w, cx).is_none()
            && !self.ssh_modal_active(cx)
    }

    // Only the project picker / File menu allocates a new browser. A tab
    // click always reuses the exact entity, even for identical host aliases.
    pub(super) fn open_ssh(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_switch_project_tab(w, cx) {
            return;
        }
        let owner = cx.weak_entity();
        let browser = cx.new(|cx| Browser::new(owner, &self.settings, w, cx));
        // A connection changes both the tab's width and the available space
        // in the toolbar. Reveal it again on that transition only, so scrolling
        // to other tabs isn't undone by transfer progress notifications.
        let mut last = (String::new(), false);
        cx.observe(&browser, move |s, browser, cx| {
            let b = browser.read(cx);
            if b.state.alias != last.0 || b.online() != last.1 {
                last = (b.state.alias.clone(), b.online());
                if let Some(active) = s.active_ssh
                    && s.ssh[active] == browser
                {
                    s.ssh_tabs_scroll.scroll_to_item(active);
                }
            }
            cx.notify()
        })
        .detach();
        self.ssh.push(browser);
        self.activate_ssh(self.ssh.len() - 1, w, cx);
    }

    pub(super) fn select_ssh(&mut self, id: EntityId, w: &mut Window, cx: &mut Context<Self>) {
        if self.can_switch_project_tab(w, cx)
            && let Some(i) = self.ssh.iter().position(|b| b.entity_id() == id)
        {
            self.activate_ssh(i, w, cx);
        }
    }

    fn activate_ssh(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.overlay == Overlay::Projects {
            self.close_overlay(w, cx);
        }
        let from_log = self.changelog.active();
        self.hide_changelog(true, w, cx);
        if from_log && self.active_ssh == Some(i) && self.ssh_settings.is_none() {
            return;
        }
        if self.ssh_settings.is_some() {
            self.leave_settings(w, cx);
            if self.active_ssh == Some(i) {
                return;
            }
        }
        self.clear_symbol_hover(cx);
        w.dismiss_tooltips();
        // Only the foreground browser owns the handle for returning to local.
        // Pass it on directly instead of capturing another SSH editor's focus.
        let restore = self
            .current_ssh()
            .and_then(|old| old.update(cx, |b, cx| b.deactivate(w, cx)))
            .or_else(|| w.focused(cx))
            .unwrap_or_else(|| self.focus.clone());
        self.active_ssh = Some(i);
        self.ssh_tabs_scroll.scroll_to_item(i);
        self.ssh[i].update(cx, |b, cx| {
            b.local_focus = Some(restore);
            b.activate_on_open = false;
            b.apply_preferences(&self.settings, w, cx);
            b.focus_current(w, cx);
            if b.state.alias.is_empty() && b.modal.is_none() {
                b.load_hosts(cx)
            }
        });
        cx.notify();
    }

    pub(super) fn show_local_project(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.hide_changelog(true, w, cx);
        if self.ssh_settings.is_some() {
            self.leave_settings(w, cx);
        }
        let Some(i) = self.active_ssh.take() else {
            return;
        };
        let restore = self.ssh[i].update(cx, |b, cx| b.deactivate(w, cx));
        restore.as_ref().unwrap_or(&self.focus).focus(w);
        cx.notify();
    }

    pub(super) fn ssh_modal_active(&self, cx: &App) -> bool {
        self.current_ssh()
            .is_some_and(|b| b.read(cx).modal.is_some())
    }

    pub(super) fn close_ssh_project(
        &mut self,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_switch_project_tab(w, cx) {
            return;
        }
        let Some(i) = self.ssh.iter().position(|b| b.entity_id() == id) else {
            return;
        };
        let ssh = self.ssh[i].clone();
        if ssh.read(cx).needs_confirmation(cx) || ssh.read(cx).modal.is_some() {
            self.activate_ssh(i, w, cx);
            if !self.ssh_modal_active(cx) {
                ssh.update(cx, |b, cx| b.confirm(Confirm::CloseWorkspace, w, cx));
            }
        } else {
            self.remove_ssh_project(id, w, cx);
        }
    }

    fn remove_ssh_project(&mut self, id: EntityId, w: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.ssh.iter().position(|b| b.entity_id() == id) else {
            return;
        };
        if self.active_ssh == Some(i) {
            if self.ssh.len() == 1 {
                self.show_local_project(w, cx);
            } else {
                let neighbor = if i + 1 < self.ssh.len() { i + 1 } else { i - 1 };
                self.activate_ssh(neighbor, w, cx);
            }
        }
        self.ssh.remove(i).update(cx, |b, _| b.end_connection());
        if let Some(active) = &mut self.active_ssh {
            if *active > i {
                *active -= 1;
            }
            self.ssh_tabs_scroll.scroll_to_item(*active);
        }
        cx.notify();
    }

    pub(super) fn ssh_key(
        &mut self,
        event: &KeystrokeEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(browser) = self.current_ssh().cloned() else {
            return;
        };
        let k = &event.keystroke;
        if self.overlay == Overlay::Projects {
            if k.key == "escape" {
                self.close_overlay(w, cx);
                w.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        let gesture = crate::shortcuts::capture(k);
        let action = gesture
            .as_deref()
            .and_then(|key| self.shortcut_runtime.resolve(key))
            .map(|a| a.id);
        let handled = if action == Some("quit") {
            self.confirm_quit(w, cx);
            true
        } else if action == Some("settings") {
            self.open_ssh_settings(w, cx);
            true
        } else if action == Some("terminal") && !self.ssh_modal_active(cx) {
            self.toggle_terminal(w, cx);
            true
        } else if !self.ssh_modal_active(cx)
            && (browser.read(cx).terminal.maximized || browser.read(cx).terminal.focused(w, cx))
        {
            // Let the PTY receive editing keys, including shell control sequences.
            false
        } else if action == Some("projects") && !self.ssh_modal_active(cx) {
            self.show_overlay(Overlay::Projects, w, cx);
            true
        } else if action == Some("sidebar") && !self.ssh_modal_active(cx) {
            browser.update(cx, |b, cx| b.toggle_sidebar(cx));
            true
        } else {
            browser.update(cx, |b, cx| b.key(k, action, w, cx))
        };
        if handled {
            w.prevent_default();
            cx.stop_propagation();
        }
    }

    pub(super) fn ssh_view(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let browser = self.current_ssh().expect("active SSH tab");
        let modal = browser.update(cx, |b, cx| b.modal_view(cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .relative()
            .track_focus(&self.focus)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .text_sm()
            .on_action(cx.listener(|s, _: &Quit, w, cx| {
                cx.stop_propagation();
                s.confirm_quit(w, cx)
            }))
            .on_action(cx.listener(|s, _: &Refresh, _, cx| {
                if let Some(b) = s.current_ssh() {
                    b.update(cx, |b, cx| b.refresh(cx))
                }
            }))
            .on_action(cx.listener(|s, _: &ShowSettings, w, cx| s.open_ssh_settings(w, cx)))
            .on_action(cx.listener(|s, _: &ToggleTerminal, w, cx| s.toggle_terminal(w, cx)))
            .on_action(cx.listener(|s, _: &OpenSsh, w, cx| s.open_ssh(w, cx)))
            .on_action(cx.listener(|s, _: &OpenRepository, w, cx| {
                if !s.ssh_modal_active(cx) {
                    s.choose_repository(w, cx);
                }
            }))
            .on_action(cx.listener(|s, _: &OpenPath, w, cx| {
                if !s.ssh_modal_active(cx) {
                    s.show_local_project(w, cx);
                    s.show_path_dialog(w, cx);
                }
            }))
            .child(self.toolbar(w, cx))
            .child(div().flex_1().min_h_0().child(browser.clone()))
            .children(modal)
            .into_any_element()
    }
}

impl Browser {
    fn new(
        owner: WeakEntity<Workspace>,
        settings: &Settings,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(w, cx).placeholder(tr("搜索主机、地址或用户名")));
        let location = cx.new(|cx| InputState::new(w, cx));
        let listener = cx.subscribe(&filter, |s, input, e, cx| {
            match e {
                InputEvent::Change => s.refilter(cx),
                InputEvent::Focus
                    if !s.state.alias.is_empty() && !input.read(cx).value().is_empty() =>
                {
                    s.refilter(cx)
                }
                InputEvent::Focus | InputEvent::Blur => (),
                _ => return,
            }
            cx.notify()
        });
        Self {
            focus: cx.focus_handle(),
            local_focus: None,
            sidebar_hidden: false,
            motion: motion::Motion::new(true),
            terminal: Default::default(),
            restore_terminal_focus: false,
            owner,
            filter,
            location,
            config: if cfg!(test) {
                None
            } else {
                config::default_path().ok()
            },
            state: Default::default(),
            connection: None,
            #[cfg(test)]
            test_server: None,
            modal: None,
            documents: vec![],
            file_tabs_scroll: ScrollHandle::new(),
            tab_titles: Default::default(),
            active: 0,
            reload_revision: None,
            activate_on_open: false,
            busy: None,
            notice: String::new(),
            error: String::new(),
            progress: 0,
            font_size: settings.font_size,
            line_numbers: !settings.hide_line_numbers,
            _filter_listener: listener,
        }
    }

    fn apply_preferences(&mut self, settings: &Settings, w: &mut Window, cx: &mut Context<Self>) {
        self.font_size = settings.font_size;
        let numbers = !settings.hide_line_numbers;
        if self.line_numbers != numbers {
            self.line_numbers = numbers;
            for doc in &self.documents {
                doc.editor
                    .update(cx, |input, cx| input.set_line_number(numbers, w, cx));
            }
        }
    }

    fn deactivate(&mut self, w: &Window, cx: &App) -> Option<FocusHandle> {
        self.remember_focus(w, cx);
        self.local_focus.take()
    }

    pub(super) fn remember_focus(&mut self, w: &Window, cx: &App) {
        self.restore_terminal_focus = self.terminal.visible && self.terminal.focused(w, cx);
    }

    fn has_active_work(&self, cx: &App) -> bool {
        self.documents.iter().any(|d| d.dirty) || self.terminal.running(cx)
    }

    pub(super) fn needs_confirmation(&self, cx: &App) -> bool {
        self.busy.is_some() || self.has_active_work(cx)
    }

    fn can_open_terminal(&self) -> bool {
        self.online() && self.modal.is_none()
    }

    pub(super) fn toggle_terminal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.can_open_terminal() {
            self.toggle_panel(w, cx);
        }
    }

    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_hidden = !self.sidebar_hidden;
        cx.notify();
    }
    pub(super) fn tab_label(&self) -> String {
        if self.state.alias.is_empty() {
            "SSH".into()
        } else {
            format!("SSH · {}", self.state.alias)
        }
    }
    pub(super) fn waiting_for_login(&self) -> bool {
        matches!(self.modal, Some(Modal::Login(..)))
    }
    pub(super) fn focus_current(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // A background transfer or authentication request must not steal
        // focus from the local project while its reply is being processed.
        if self.local_focus.is_none() {
            return;
        }
        if (std::mem::take(&mut self.restore_terminal_focus) || self.terminal.maximized)
            && self.modal.is_none()
            && let Some(t) = self.terminal.as_ref()
        {
            t.read(cx).focus_handle(cx).focus(w);
            return;
        }
        let field = match &self.modal {
            Some(Modal::Login(p, i)) if matches!(p.kind, PromptKind::Secret) => Some(i),
            Some(Modal::Host(inputs)) => Some(&inputs[0]),
            Some(Modal::Name(_, i)) => Some(i),
            None if self.state.alias.is_empty() => Some(&self.filter),
            None => self.documents.get(self.active).map(|d| &d.editor),
            _ => None,
        };
        if let Some(field) = field {
            field.update(cx, |r, cx| r.focus(w, cx));
        } else {
            self.focus.focus(w);
        }
    }
    fn load_hosts(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(config) = self.config.clone() else {
            self.fail(
                tf!("找不到用户主目录", "Cannot locate the home directory"),
                cx,
            );
            return;
        };
        self.begin(tf!("正在读取 SSH 配置…", "Reading SSH configuration…"), cx);
        let task = cx
            .background_executor()
            .spawn(async move { config::hosts(&config) });
        cx.spawn(async move |weak, cx| {
            let list = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = None;
                match list {
                    Ok(hosts) => {
                        let previous = s.state.picked_key();
                        s.state.hosts = hosts;
                        s.refilter(cx);
                        s.state.restore_pick(previous);
                    }
                    Err(e) => s.fail(format!("{e:#}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn refilter(&mut self, cx: &App) {
        let q = self.filter.read(cx).value().trim().to_lowercase();
        let matches = |v: &str| q.is_empty() || v.to_lowercase().contains(&q);
        let s = &mut self.state;
        if s.alias.is_empty() {
            s.visible = s
                .hosts
                .iter()
                .enumerate()
                .filter(|(_, h)| matches(&h.alias) || matches(&h.hostname) || matches(&h.user))
                .map(|(i, _)| i)
                .collect();
            s.filter_cursor = (!s.visible.is_empty()).then_some(0);
        } else {
            s.filter_rows(&q);
        }
        s.scroll
            .scroll_to_item(s.filter_cursor.unwrap_or(0), ScrollStrategy::Top);
    }

    fn rebuild_tree(&mut self, cx: &App) {
        let previous = self.state.picked_key();
        self.state.rebuild();
        self.state
            .filter_rows(&self.filter.read(cx).value().trim().to_lowercase());
        self.state.restore_pick(previous);
    }

    pub(super) fn online(&self) -> bool {
        self.connection.is_some() && !self.state.home.is_empty()
    }
    fn begin(&mut self, text: String, cx: &mut Context<Self>) {
        self.busy = Some(text);
        self.error.clear();
        self.notice.clear();
        self.progress = 0;
        cx.notify();
    }
    fn fail(&mut self, msg: String, cx: &mut Context<Self>) {
        self.error = msg;
        self.notice.clear();
        cx.notify()
    }
    fn reset_filter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |f, cx| {
            f.set_placeholder(
                if self.state.alias.is_empty() {
                    tr("搜索主机、地址或用户名")
                } else {
                    tr("筛选已展开的文件树")
                },
                w,
                cx,
            );
            f.set_value("", w, cx);
        });
        self.refilter(cx);
    }
    fn connect(&mut self, alias: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some()
            || self.connection.is_some()
            || (!self.state.alias.is_empty() && self.state.alias != alias)
        {
            return;
        }
        if let Err(e) = config::validate_alias(&alias) {
            return self.fail(e.to_string(), cx);
        }
        self.state.alias = alias.clone();
        self.state.home.clear();
        self.state.entries.clear();
        self.state.selected = None;
        self.reset_filter(w, cx);
        self.focus.focus(w);
        self.begin(tf!("正在连接 {alias}…", "Connecting to {alias}…"), cx);
        #[cfg(test)]
        if let Some((server, root)) = &self.test_server {
            self.connection = Some(Connection::local(server.clone(), root.clone()));
            return;
        }
        self.connection = Some(Connection::start(alias));
    }
    fn end_connection(&mut self) {
        self.terminal = Default::default();
        self.restore_terminal_focus = false;
        self.connection = None;
    }

    fn disconnected(&mut self, msg: String, cx: &mut Context<Self>) {
        self.end_connection();
        self.activate_on_open = false;
        self.reload_revision = None;
        self.busy = None;
        self.modal = None;
        if !self.state.entries.is_empty() {
            self.state.resume = self.state.expanded_dirs();
        }
        self.state.tree = tree::Tree::default();
        self.state.entries.clear();
        self.state.visible.clear();
        self.state.selected = None;
        self.fail(msg, cx)
    }
    fn leave(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.end_connection();
        self.activate_on_open = false;
        self.reload_revision = None;
        self.state = BrowserState::default();
        self.documents.clear();
        self.active = 0;
        self.modal = None;
        self.busy = None;
        self.reset_filter(w, cx);
        self.focus_current(w, cx);
        self.load_hosts(cx);
    }
    fn request(&mut self, req: Request, text: String, cx: &mut Context<Self>) {
        if self.busy.is_some() || !self.online() {
            return;
        }
        self.activate_on_open = matches!(req, Request::Open(..) | Request::Create(_, false));
        self.reload_revision = match &req {
            Request::Open(path, _) => self
                .documents
                .iter()
                .find(|d| d.path == *path)
                .map(|d| d.revision),
            _ => None,
        };
        if self.connection.as_ref().is_some_and(|c| c.send(req)) {
            self.begin(text, cx)
        } else {
            self.disconnected(tf!("SSH 连接已关闭", "SSH connection closed"), cx)
        }
    }
    fn list(&mut self, path: String, cx: &mut Context<Self>) {
        let expanded = if path == self.state.dir {
            self.state.expanded_dirs()
        } else {
            Vec::new()
        };
        self.request(
            Request::List(path, expanded),
            tf!("正在读取目录…", "Reading folder…"),
            cx,
        )
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.modal.is_some() || self.busy.is_some() {
            return;
        }
        if self.online() {
            self.list(self.state.dir.clone(), cx)
        } else if self.state.alias.is_empty() {
            self.load_hosts(cx)
        }
    }
    pub(super) fn poll(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // Do not let a login challenge replace a pending disconnect decision.
        if matches!(self.modal, Some(Modal::Confirm(_))) {
            return;
        }
        let Some(conn) = &self.connection else { return };
        if let Ok(p) = conn.prompts.try_recv() {
            if matches!(p.kind, PromptKind::Info) {
                self.notice = p.message;
                let _ = p.reply.send(Some(String::new()));
            } else {
                let secret = cx.new(|cx| InputState::new(w, cx).masked(true));
                self.modal = Some(Modal::Login(p, secret));
                self.focus_current(w, cx);
            }
            cx.notify();
        }
        let Some(conn) = &self.connection else { return };
        let bytes = conn.bytes();
        if self.busy.is_some() && self.progress != bytes {
            self.progress = bytes;
            cx.notify();
        }
        match conn.rx.try_recv() {
            Ok(reply) => self.accept(reply, w, cx),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.disconnected(tf!("SSH 连接已关闭", "SSH connection closed"), cx)
            }
            _ => {}
        }
    }
    fn accept(&mut self, reply: Reply, w: &mut Window, cx: &mut Context<Self>) {
        self.busy = None;
        let mut update_dir = None;
        if let Reply::Listing(_, _, skipped, _) | Reply::Branch(_, _, skipped) = &reply
            && *skipped > 0
        {
            self.notice = tf!(
                "已略过 {skipped} 个非 UTF-8 文件名",
                "Skipped {skipped} non-UTF-8 filenames"
            );
        }
        match reply {
            Reply::Closed(msg) => self.disconnected(msg, cx),
            Reply::Failed(msg) => self.fail(msg, cx),
            Reply::Listing(dir, tree, _, error) => {
                let first = self.state.home.is_empty();
                if first {
                    self.state.home = dir.clone();
                }
                let before = std::mem::replace(&mut self.state.dir, dir.clone());
                self.location
                    .update(cx, |r, cx| r.set_value(dir.clone(), w, cx));
                self.state.tree = tree;
                if before != dir {
                    self.state.selected = None;
                    self.reset_filter(w, cx);
                }
                self.rebuild_tree(cx);
                if let Some(error) = error {
                    self.fail(error, cx);
                }
                if first && !before.is_empty() && (before != dir || !self.state.resume.is_empty()) {
                    let expanded = std::mem::take(&mut self.state.resume);
                    self.request(
                        Request::List(before, expanded),
                        tf!("正在读取目录…", "Reading folder…"),
                        cx,
                    );
                }
            }
            Reply::Branch(dir, entries, _) => {
                if self.state.tree.loaded(&dir) {
                    self.state.tree.replace(&dir, entries);
                } else {
                    self.state.tree.expand(dir, entries);
                }
                self.rebuild_tree(cx);
            }
            Reply::Opened(path, bytes, readonly) => {
                update_dir = self.receive_document(path, bytes, readonly, false, w, cx);
            }
            Reply::Created(path) => {
                update_dir = self.receive_document(path, Vec::new(), false, true, w, cx);
            }
            Reply::Saved(path, data, lock_revision) => {
                if let Some(doc) = self.documents.iter_mut().find(|d| d.path == path) {
                    doc.original = data;
                    doc.dirty = doc.bytes(cx).as_slice() != doc.original.as_ref();
                    if lock_revision == Some(doc.revision) && !doc.dirty {
                        doc.editing = false;
                    }
                }
                let name = basename(&path);
                self.notice = tf!("已保存 {name}", "Saved {name}");
                update_dir = Some(parent(&path).to_owned());
            }
            Reply::Changed(dir) => update_dir = Some(dir),
            Reply::Downloaded => self.notice = tf!("下载完成", "Download complete"),
            Reply::Uploaded(dir, done, errors) => {
                if errors.is_empty() {
                    self.notice = tf!("已上传 {done} 个文件", "Uploaded {done} file(s)");
                } else {
                    let count = errors.len();
                    let first = &errors[0];
                    self.fail(
                        tf!(
                            "成功 {done}，失败 {count} · {first}",
                            "Uploaded {done}, failed {count} · {first}"
                        ),
                        cx,
                    );
                }
                update_dir = Some(dir);
            }
        }
        if let Some(dir) = update_dir
            && self.state.tree.loaded(&dir)
        {
            let (notice, error) = (self.notice.clone(), self.error.clone());
            self.request(
                Request::Expand(dir),
                tf!("正在读取目录…", "Reading folder…"),
                cx,
            );
            if self.connection.is_some() {
                self.notice = notice;
                self.error = error;
            }
        }
        cx.notify();
    }
}

impl TerminalHost for Browser {
    fn terminal_layout(&mut self) -> (&mut motion::Terminals, &mut motion::Motion) {
        (&mut self.terminal, &mut self.motion)
    }

    fn focus_content(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.focus_current(w, cx);
    }

    fn change_dock(&mut self, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |s, cx| s.toggle_terminal_dock(cx));
    }

    fn new_terminal_hint() -> &'static str {
        tr("在当前 SSH 主机新建终端")
    }

    fn new_terminal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self
            .connection
            .as_ref()
            .filter(|_| self.can_open_terminal())
        else {
            return;
        };
        match TerminalView::spawn(w, cx, |rows, cols| connection.spawn_terminal(rows, cols)) {
            Ok(view) => {
                self.activate_on_open = false;
                self.terminal.push(view, || {
                    format!("SSH · {}", tabs::filename(&self.state.alias, 16))
                });
                cx.notify();
            }
            Err(e) => self.fail(format!("{e:#}"), cx),
        }
    }
}

#[cfg(test)]
mod tests;
