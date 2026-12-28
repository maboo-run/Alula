//! Settings and discovery only inspect local installations.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
mod installations;
mod panels;
mod servers;
use installations::SdkLocation;
use navigation::{
    GoPaths,
    config::LanguageConfig,
    lsp,
    sdk::{KINDS, Kind},
};

const OTHER: usize = GO.len() + lsp::SERVERS.len();
const PATH_HINT: &str = "自动识别";
const GO: [&str; 3] = ["GOROOT", "GOPATH", "GOMODCACHE"];

#[derive(Default)]
struct ServerField {
    automatic: String,
    program: String,
    problem: Option<String>,
}
impl ServerField {
    fn detect(
        lang: &str,
        roots: &std::collections::BTreeMap<String, PathBuf>,
        custom: Option<&String>,
        default: &str,
        paths: &GoPaths,
        root: Option<&Path>,
    ) -> Self {
        let command = custom.map(String::as_str).unwrap_or(default);
        let result = lsp::inspect(lang, command, paths, roots, root).and_then(|launch| {
            let bin = launch.bin;
            let program = bin
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let automatic = if custom.is_some() {
                String::new()
            } else {
                lsp::with_executable("", default, &bin)?
            };
            Ok(Self {
                program,
                automatic,
                problem: None,
            })
        });
        result.unwrap_or_else(|e| Self {
            problem: Some(e.to_string()),
            ..Self::default()
        })
    }
}

fn picker_label(i: usize) -> &'static str {
    if (GO.len()..OTHER).contains(&i) {
        tr("选择可执行文件")
    } else if (1..GO.len()).contains(&i) {
        tr("选择目录")
    } else if i >= OTHER && KINDS[i - OTHER] == Kind::Python {
        tr("选择目录或解释器")
    } else {
        tr("选择目录或程序")
    }
}

pub(super) struct Tools {
    pub inputs: Vec<Entity<InputState>>,
    pub detected: Option<GoPaths>,
    programs: [ServerField; lsp::SERVERS.len()],
    expanded_language: Option<usize>,
    advanced: bool,
    custom: bool,
    pub(super) language_scroll: ScrollHandle,
    window: AsyncWindowContext,
    pub(super) installations: std::collections::BTreeMap<usize, SdkLocation>,
    pub(super) error: Option<(usize, String)>,
    request: u64,
    extensions: Extensions,
}
pub(super) fn overrides(p: &Settings) -> [Option<PathBuf>; 3] {
    [p.go_root.clone(), p.go_path.clone(), p.go_mod_cache.clone()]
}
#[derive(Default)]
struct Extensions {
    path: Option<PathBuf>,
    exists: bool,
    config: LanguageConfig,
    error: Option<String>,
}

impl Extensions {
    fn reload(&mut self) {
        let Some(path) = &self.path else { return };
        self.exists = path.exists();
        match LanguageConfig::load(path) {
            Ok(config) => {
                self.config = config;
                self.error = None;
            }
            Err(e) => {
                self.config = LanguageConfig::default();
                self.error = Some(tf!(
                    "自定义语言已停用 · {e}",
                    "Custom languages disabled · {e}"
                ));
            }
        }
    }
}

impl Tools {
    pub(super) fn server(&self, p: &Settings) -> Option<Arc<lsp::Client>> {
        p.lsp_enabled.then(|| {
            Arc::new(
                lsp::Client::new(p.lsp_commands.clone(), p.lsp_timeout)
                    .with_deferred_java_implementations()
                    .with_languages(p.lsp_languages.clone())
                    .with_memory_limit(p.lsp_memory_mib)
                    .with_file_limit(p.lsp_file_mib)
                    .with_config(self.extensions.config.clone()),
            )
        })
    }

    pub fn new(
        p: &Settings,
        store: Option<&SettingsStore>,
        w: &mut Window,
        cx: &mut Context<Workspace>,
        subscriptions: &mut Vec<Subscription>,
    ) -> Self {
        let fields = overrides(p)
            .into_iter()
            .map(|path| (tr(PATH_HINT), path.map(|p| p.display().to_string())))
            .chain(
                lsp::SERVERS
                    .iter()
                    .map(|(key, _, cmd)| (*cmd, p.lsp_commands.get(*key).cloned())),
            )
            .chain(KINDS.map(|k| {
                (
                    tr(PATH_HINT),
                    p.sdk_roots.get(k.key()).map(|p| p.display().to_string()),
                )
            }));
        let mut inputs = vec![];
        for (i, (placeholder, value)) in fields.enumerate() {
            let field = cx.new(|cx| {
                let mut r = InputState::new(w, cx).placeholder(placeholder);
                if let Some(value) = value {
                    r.set_value(value, w, cx);
                }
                r
            });
            subscriptions.push(cx.subscribe_in(
                &field,
                w,
                move |s, _, event: &InputEvent, w, cx| match event {
                    InputEvent::PressEnter { .. } => s.apply_tool(i, w, cx),
                    InputEvent::Change => {
                        if s.go.error.as_ref().is_some_and(|(ix, _)| *ix == i) {
                            s.go.error = None
                        }
                        cx.notify();
                    }
                    _ => {}
                },
            ));
            inputs.push(field);
        }
        let mut extensions = Extensions {
            path: store.map(|s| s.path().with_file_name("languages.json")),
            ..Default::default()
        };
        extensions.reload();
        Self {
            extensions,
            inputs,
            detected: None,
            programs: std::array::from_fn(|_| ServerField::default()),
            expanded_language: None,
            advanced: false,
            custom: false,
            language_scroll: ScrollHandle::new(),
            window: w.to_async(cx),
            installations: Default::default(),
            error: None,
            request: 0,
        }
    }
}
impl Workspace {
    pub(super) fn refresh_tool_placeholders(&self, w: &mut Window, cx: &mut Context<Self>) {
        for index in (0..GO.len()).chain(OTHER..self.go.inputs.len()) {
            let hint = self
                .go
                .installations
                .get(&index)
                .map(|location| location.path.display().to_string())
                .unwrap_or_else(|| {
                    if self.go.detected.is_some() {
                        tr("未找到")
                    } else {
                        tr(PATH_HINT)
                    }
                    .to_owned()
                });
            self.go.inputs[index].update(cx, |i, cx| i.set_placeholder(hint, w, cx));
        }
    }

    pub(super) fn go_overrides(&self) -> [Option<PathBuf>; 3] {
        overrides(&self.settings)
    }
    pub(super) fn resume_reader_preload(&mut self, cx: &mut Context<Self>) {
        if self.reading.server_phase == Some(lsp::Phase::Idle)
            && self.overlay == Overlay::None
            && !self.tools.modified
            && self
                .server
                .as_ref()
                .is_some_and(|s| s.report().phase == lsp::Phase::Idle)
        {
            self.schedule_preload(cx);
        }
    }
    pub(super) fn schedule_preload(&mut self, cx: &mut Context<Self>) {
        self.reading.preload = None;
        if self.page != Page::Code
            || !self.content_loaded
            || !self.settings.lsp_preload
            || self.server.is_none()
            || self.editing_conflict
            || self.picture.is_some()
        {
            return;
        }
        let Some(source) = self
            .selected
            .as_ref()
            .and_then(|p| self.reading.sources.get(p))
            .filter(|s| {
                s.git_path().is_some()
                    && self
                        .server
                        .as_ref()
                        .is_some_and(|c| c.enabled_for(s.path()))
            })
            .cloned()
        else {
            return;
        };
        let timer = cx.background_executor().timer(Duration::from_millis(250));
        self.reading.preload = Some(cx.spawn(async move |weak, cx| {
            timer.await;
            let _ = weak.update(cx, |s, _| {
                if s.page != Page::Code
                    || !s.content_loaded
                    || s.selected.as_deref() != source.git_path()
                {
                    return;
                }
                let Some(server) = s.server.clone() else {
                    return;
                };
                let go = s.go_overrides();
                let roots = s.settings.sdk_roots.clone();
                std::thread::spawn(move || server.preload(&source, go, &roots));
            });
        }));
    }
    pub(super) fn reset_server(&mut self) {
        self.clear_navigation_caches();
        self.reading.invalidate();
        self.reading.route = None;
        self.server = self.go.server(&self.settings);
    }
    pub(super) fn detect_tools(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let file = self
            .selected
            .clone()
            .filter(|p| {
                p.is_relative() && alula_code::LanguageId::detect(p) == alula_code::LanguageId::Go
            })
            .unwrap_or_else(|| "go.mod".into());
        self.go.request += 1;
        self.go.detected = None;
        let request = self.go.request;
        let overrides = self.go_overrides();
        let commands = self.settings.lsp_commands.clone();
        let limit = self.settings.lsp_memory_mib;
        let roots = self.settings.sdk_roots.clone();
        let mut window = self.go.window.clone();
        cx.spawn(async move |weak, cx| {
            let (paths, programs, installations) = cx
                .background_executor()
                .spawn(async move {
                    let src = root
                        .as_deref()
                        .and_then(|p| navigation::SourceId::project(p, &file).ok());
                    let paths = GoPaths::detect(src.as_ref(), overrides);
                    let programs = lsp::SERVERS.map(|(key, _, default)| {
                        ServerField::detect(
                            key,
                            &roots,
                            commands.get(key),
                            &lsp::default_command(default, limit),
                            &paths,
                            root.as_deref(),
                        )
                    });
                    let installations = installations::detect(&paths, &roots, root.as_deref());
                    (paths, programs, installations)
                })
                .await;
            let _ = weak.update_in(&mut window, |s, w, cx| {
                if request == s.go.request {
                    // A detection may finish after typing or a file selection.
                    // Replace only the previous automatic value, never a draft.
                    for (idx, field) in programs.iter().enumerate() {
                        let old = &s.go.programs[idx].automatic;
                        let input = &s.go.inputs[GO.len() + idx];
                        if field.automatic != *old && input.read(cx).value().as_ref() == old {
                            input.update(cx, |r, cx| r.set_value(field.automatic.clone(), w, cx));
                        }
                    }
                    // Show detected SDK paths without making them manual overrides.
                    for i in (0..GO.len()).chain(OTHER..s.go.inputs.len()) {
                        let path = installations
                            .get(&i)
                            .map(|location| location.path.display().to_string())
                            .unwrap_or_else(|| tr("未找到").to_owned());
                        s.go.inputs[i].update(cx, |input, cx| input.set_placeholder(path, w, cx));
                    }
                    s.go.detected = Some(paths);
                    s.go.programs = programs;
                    s.go.installations = installations;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn validate_tool(&mut self, i: usize, value: &str) -> anyhow::Result<()> {
        if i < GO.len() || i >= OTHER {
            let path = if value.is_empty() {
                None
            } else {
                let dir = if let Ok(sub) = Path::new(value).strip_prefix("~") {
                    std::env::home_dir()
                        .ok_or_else(|| anyhow::anyhow!(tr("未找到用户目录")))?
                        .join(sub)
                } else {
                    PathBuf::from(value)
                };
                Some(if i >= OTHER {
                    KINDS[i - OTHER].validate_selection(&dir)?
                } else if i == 0 {
                    navigation::sdk::go_root(&dir)?
                } else {
                    anyhow::ensure!(
                        dir.is_absolute() && dir.is_dir(),
                        tr("请选择存在的绝对目录")
                    );
                    if i == 1 {
                        anyhow::ensure!(
                            dir.join("src").is_dir() || dir.join("pkg/mod").is_dir(),
                            tr("工作区中未找到 src 或 pkg/mod")
                        );
                    }
                    dir.canonicalize()?
                })
            };
            match i {
                0 => self.settings.go_root = path,
                1 => self.settings.go_path = path,
                2 => self.settings.go_mod_cache = path,
                _ => {
                    let key = KINDS[i - OTHER].key();
                    if let Some(path) = path {
                        self.settings.sdk_roots.insert(key.into(), path);
                    } else {
                        self.settings.sdk_roots.remove(key);
                    }
                }
            }
        } else {
            let (key, _, _) = lsp::SERVERS[i - GO.len()];
            let automatic = &self.go.programs[i - GO.len()].automatic;
            if value.is_empty() {
                self.settings.lsp_commands.remove(key);
                self.go.programs[i - GO.len()].automatic.clear();
            } else if value != automatic || self.settings.lsp_commands.contains_key(key) {
                self.validate_server(key, value)?;
                self.settings
                    .lsp_commands
                    .insert(key.into(), value.to_owned());
            }
        }
        Ok(())
    }
    fn apply_tool(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let value = self.go.inputs[i].read(cx).value();
        self.apply_tool_value(i, value.trim(), w, cx);
    }

    fn apply_tool_value(&mut self, i: usize, value: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.go.error = self
            .validate_tool(i, value)
            .err()
            .map(|e| (i, e.to_string()));
        if self.go.error.is_none() {
            // Only replace an input after a valid choice. An input change also
            // clears the field error and would hide a rejected selection.
            if self.go.inputs[i].read(cx).value().as_ref() != value {
                self.go.inputs[i].update(cx, |r, cx| r.set_value(value.to_owned(), w, cx));
            }
            self.focus.focus(w);
            self.save_settings();
            self.reset_server();
            self.detect_tools(cx);
            if i < GO.len() {
                self.refresh_code_tokens(false, cx);
            }
        }
        cx.notify()
    }
    fn validate_server(&self, language: &str, command: &str) -> anyhow::Result<()> {
        lsp::program_in(
            language,
            command,
            self.go.detected.as_ref().unwrap_or(&GoPaths::default()),
            &self.settings.sdk_roots,
            self.root.as_deref(),
        )?;
        Ok(())
    }
    fn fill_server(
        &mut self,
        i: usize,
        path: &Path,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let current = self.go.inputs[i].read(cx).value();
        let default =
            lsp::default_command(lsp::SERVERS[i - GO.len()].2, self.settings.lsp_memory_mib);
        let command = lsp::with_executable(&current, &default, path)?;
        self.validate_server(lsp::SERVERS[i - GO.len()].0, &command)?;
        self.go.inputs[i].update(cx, |r, cx| r.set_value(command, w, cx));
        Ok(())
    }
    fn choose_tool(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let server = (GO.len()..OTHER).contains(&i);
        let options = PathPromptOptions {
            // SDKs accept either the installation or one specific tool.
            // GOPATH and GOMODCACHE are directories, LSP commands are files.
            files: !(1..GO.len()).contains(&i),
            directories: !server,
            multiple: false,
            prompt: Some(picker_label(i).into()),
        };
        let selected = self.pick_paths(options, cx);
        cx.spawn_in(w, async move |weak, cx| {
            let result = selected.await;
            let _ = weak.update_in(cx, |s, w, cx| {
                match result {
                    Ok(Some(paths)) => {
                        let [path] = paths.as_slice() else { return };
                        if server {
                            s.go.error = s
                                .fill_server(i, path, w, cx)
                                .err()
                                .map(|e| (i, e.to_string()));
                        } else if let Some(value) = path.to_str() {
                            return s.apply_tool_value(i, value, w, cx);
                        } else {
                            s.go.error = Some((i, tr("请选择 UTF-8 路径").into()));
                        }
                    }
                    Ok(None) => return,
                    Err(e) => {
                        s.go.error =
                            Some((i, tf!("选择路径失败 · {e}", "Couldn’t select path · {e}")))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn extension_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let ext = &self.go.extensions;
        let Some(path) = ext.path.clone() else {
            return div()
                .text_sm()
                .child(tr("设置目录不可用，无法配置自定义语言"))
                .into_any_element();
        };
        let action = if ext.exists {
            Button::new("reveal-language-config")
                .debug_selector(|| "reveal-language-config".into())
                .label(tr("定位配置文件"))
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Err(e) = alula_platform::reveal_in_file_manager(&path) {
                        s.go.extensions.error = Some(e.to_string());
                        cx.notify();
                    }
                }))
        } else {
            Button::new("create-language-config")
                .debug_selector(|| "create-language-config".into())
                .label(tr("创建示例"))
                .on_click(cx.listener(move |s, _, _, cx| {
                    let result = LanguageConfig::create_example(&path);
                    s.go.extensions.reload();
                    if let Err(e) = result {
                        s.go.extensions.error =
                            Some(tf!("创建失败 · {e}", "Creation failed · {e}"));
                    }
                    s.reset_server();
                    cx.notify();
                }))
        };
        let reload = Button::new("reload-language-config")
            .debug_selector(|| "reload-language-config".into())
            .small()
            .label(tr("重新加载"))
            .on_click(cx.listener(|s, _, _, cx| {
                s.go.extensions.reload();
                s.reset_server();
                cx.notify();
            }));
        let mut block = div().flex().flex_col().gap_2().child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::MEDIUM)
                        .child("languages.json"),
                )
                .child(action.small())
                .child(reload),
        );
        if let Some(error) = &ext.error {
            block = block.child(
                div()
                    .debug_selector(|| "language-config-error".into())
                    .text_color(cx.theme().danger)
                    .child(error.clone()),
            );
        }
        for (id, desc) in ext.config.descriptions() {
            block = block.child(
                div()
                    .debug_selector(|| format!("custom-language-{id}"))
                    .child(desc),
            );
        }
        block.into_any_element()
    }

    fn recheck_tools(&self, cx: &mut Context<Self>) -> Button {
        Button::new("recheck-tools")
            .debug_selector(|| "recheck-tools".into())
            .small()
            .label(tr("重新检测"))
            .on_click(cx.listener(|s, _, _, cx| {
                s.detect_tools(cx);
                cx.notify()
            }))
    }

    fn setting_input(&self, i: usize, label: &'static str, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().w(rems(8.)).flex_shrink_0().child(label))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .debug_selector(|| format!("sdk-input-{i}"))
                    // PressEnter applies the command. Do not insert a newline as well.
                    .on_action(|_: &gpui_component::input::Enter, _, cx| cx.stop_propagation())
                    .child(Input::new(&self.go.inputs[i]).small().cleanable(true)),
            )
            .child(
                Button::new(("browse-tool", i))
                    .debug_selector(|| format!("sdk-browse-{i}"))
                    .small()
                    .icon(IconName::Folder)
                    .tooltip(picker_label(i))
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_tool(i, w, cx))),
            )
            .child(
                Button::new(("apply-tool", i))
                    .debug_selector(|| format!("sdk-apply-{i}"))
                    .small()
                    .label(tr("应用"))
                    .on_click(cx.listener(move |s, _, w, cx| s.apply_tool(i, w, cx))),
            )
            .child(
                Button::new(("reset-tool", i))
                    .debug_selector(|| format!("sdk-reset-{i}"))
                    .small()
                    .ghost()
                    .label(tr("恢复自动"))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.go.inputs[i].update(cx, |r, cx| r.set_value("", w, cx));
                        s.apply_tool(i, w, cx)
                    })),
            )
    }

    fn tool_error(&self, i: usize, cx: &App) -> Option<Div> {
        self.go
            .error
            .as_ref()
            .filter(|(idx, _)| *idx == i)
            .map(|(_, message)| {
                div()
                    .debug_selector(|| format!("sdk-error-{i}"))
                    .text_color(cx.theme().danger)
                    .child(message.clone())
            })
    }
}
