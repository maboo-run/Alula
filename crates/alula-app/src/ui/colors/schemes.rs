//! A saved scheme is immutable. Editing it creates a per-scope custom palette.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;

type Library = BTreeMap<String, Colors>;
const CUSTOM: &str = "自定义";
const DEFAULT: &str = "默认";
const INHERIT: &str = "继承全局";

pub(in crate::ui) enum SchemeDraft {
    Save(Colors),
    Rename(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) struct Scope {
    pub(super) name: &'static str,
    pub(super) light: bool,
}

impl Scope {
    pub(super) fn key(self) -> String {
        scope_key(self.name, self.light)
    }

    fn terminal(self) -> bool {
        self.name == "terminal"
    }

    fn library(self, p: &Settings) -> &Library {
        if self.terminal() {
            &p.color_schemes.terminal
        } else {
            &p.color_schemes.editor
        }
    }

    fn library_mut(self, p: &mut Settings) -> &mut Library {
        if self.terminal() {
            &mut p.color_schemes.terminal
        } else {
            &mut p.color_schemes.editor
        }
    }

    pub(in crate::ui) fn choices(self, p: &Settings) -> theme_picker::Choices<'_> {
        let key = self.key();
        let mut names = vec![if self.terminal() || self.name == "global" {
            DEFAULT
        } else {
            INHERIT
        }];
        let selected = p.color_schemes.selected.get(&key);
        let custom = selected.is_none() && p.colors.contains_key(&key);
        if custom || p.color_schemes.custom.contains_key(&key) {
            names.push(CUSTOM);
        }
        let presets = names.len();
        names.extend(self.library(p).keys().map(String::as_str));
        let current = selected
            .and_then(|s| names.iter().position(|n| *n == s))
            .unwrap_or(usize::from(custom));
        theme_picker::Choices {
            names,
            presets,
            current,
        }
    }

    // Keep the effective map readable by older builds. Replace it in full
    // so missing attributes inherit from the base instead of the last import.
    fn select(self, p: &mut Settings, name: &str) {
        let key = self.key();
        if p.color_schemes.selected.remove(&key).is_none()
            && let Some(items) = p.colors.remove(&key)
        {
            p.color_schemes.custom.insert(key.clone(), items);
        }
        let items = if name == CUSTOM {
            p.color_schemes.custom.remove(&key)
        } else {
            self.library(p).get(name).cloned().inspect(|_| {
                p.color_schemes
                    .selected
                    .insert(key.clone(), name.to_owned());
            })
        };
        if let Some(items) = items {
            p.colors.insert(key, items);
        } else {
            p.colors.remove(&key);
        }
    }

    // A custom palette can be active or parked behind another selection.
    // Naming it should never switch to a different palette.
    fn rename(self, p: &mut Settings, old: &str, new: &str) -> anyhow::Result<()> {
        let colors = if old == CUSTOM {
            let key = self.key();
            if !p.color_schemes.selected.contains_key(&key) && p.colors.contains_key(&key) {
                p.color_schemes.selected.insert(key.clone(), new.into());
                p.color_schemes.custom.remove(&key);
                p.colors.get(&key).cloned()
            } else {
                p.color_schemes.custom.remove(&key)
            }
        } else {
            for (key, active) in &mut p.color_schemes.selected {
                if key.starts_with("terminal-") == self.terminal() && active == old {
                    *active = new.into();
                }
            }
            self.library_mut(p).remove(old)
        };
        let colors = colors.ok_or_else(|| anyhow::anyhow!(tr("配色方案已不存在")))?;
        self.library_mut(p).insert(new.into(), colors);
        Ok(())
    }

    fn remove(self, p: &mut Settings, name: &str) {
        if name == CUSTOM {
            let key = self.key();
            p.color_schemes.custom.remove(&key);
            if !p.color_schemes.selected.contains_key(&key) {
                p.colors.remove(&key);
            }
            return;
        }
        self.library_mut(p).remove(name);
        // Every affected scope retains its actual colors as unnamed edits.
        p.color_schemes.selected.retain(|key, active| {
            key.starts_with("terminal-") != self.terminal() || active != name
        });
    }

    fn import(self, p: &mut Settings, base: &str, colors: Colors) -> String {
        let library = self.library_mut(p);
        let mut name = base.to_owned();
        let mut i = 2;
        while reserved(&name) || library.get(&name).is_some_and(|old| *old != colors) {
            name = format!("{base} ({i})");
            i += 1;
        }
        library.insert(name.clone(), colors);
        name
    }
}

fn reserved(name: &str) -> bool {
    matches!(name, DEFAULT | CUSTOM | INHERIT)
}

impl Workspace {
    fn commit_colors(
        &mut self,
        p: Settings,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        #[cfg(not(test))]
        anyhow::ensure!(self.settings_store.is_some(), tr("Alula 设置目录不可用"));
        if let Some(store) = &self.settings_store {
            store.save(&p)?;
        }
        self.settings = p;
        self.color_input.update(cx, |i, cx| i.set_value("", w, cx));
        self.apply_theme(w, cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn update_colors(
        &mut self,
        p: Settings,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Err(error) = self.commit_colors(p, w, cx) {
            self.warn_toast(
                tf!("无法保存配色 · {error}", "Couldn’t save colors · {error}"),
                cx,
            );
            return false;
        }
        true
    }

    pub(in crate::ui) fn choose_scheme(
        &mut self,
        scope: Scope,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choices = scope.choices(&self.settings);
        let Some(name) = choices.names.get(i) else {
            return;
        };
        let mut p = self.settings.clone();
        scope.select(&mut p, name);
        let name = if i < choices.presets { tr(name) } else { name };
        let message = tf!("已应用配色「{name}」", "Applied “{name}”");
        if self.update_colors(p, w, cx) {
            self.toast(message, cx);
        }
    }

    // Freeze both the selected scope and the visible colors before the
    // naming dialog opens. System appearance can change while it is open.
    pub(super) fn begin_save_scheme(
        &mut self,
        scope: Scope,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut entries = self.color_entries(scope.terminal(), cx);
        let draft = self.color_input.read(cx).value();
        if !draft.trim().is_empty() {
            let Some(value) = parse_hex(&draft) else {
                self.color_input.update(cx, |i, cx| i.focus(w, cx));
                self.warn_toast(tr(INVALID_HEX), cx);
                return;
            };
            entries[self.color_item[usize::from(scope.terminal())]].2 = rgb(value);
        }
        self.scheme_draft = Some(SchemeDraft::Save(
            entries
                .into_iter()
                .map(|(key, _, c)| (key, hex_value(c)))
                .collect(),
        ));
        self.show_dialog(Dialog::SaveScheme(scope), w, cx);
    }

    pub(in crate::ui) fn begin_rename_scheme(
        &mut self,
        scope: Scope,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scheme_draft = Some(SchemeDraft::Rename(name.into()));
        self.show_dialog(Dialog::SaveScheme(scope), w, cx);
        self.form.update(cx, |r, cx| {
            r.set_value(name.to_owned(), w, cx);
            r.set_cursor_position(reading::cursor(name, name.len()), w, cx);
            r.select_to_start(&gpui_component::input::SelectToStart, w, cx);
        });
    }

    pub(in crate::ui) fn save_scheme(
        &mut self,
        scope: Scope,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = name.trim();
        let Some(draft) = &self.scheme_draft else {
            return;
        };
        if matches!(draft, SchemeDraft::Rename(old) if old == name) {
            self.close_dialog(w, cx);
            return;
        }
        if name.is_empty() || name.chars().count() > 64 || name.contains(char::is_control) {
            self.tools.creation_error = Some(tr("请输入 1 到 64 个字符的方案名").into());
        } else if reserved(name) || scope.library(&self.settings).contains_key(name) {
            self.tools.creation_error = Some(tr("名称已被使用，请换一个名称").into());
        } else {
            let mut p = self.settings.clone();
            let (change, message) = match draft {
                SchemeDraft::Rename(old) => (scope.rename(&mut p, old, name), tr("配色已重命名为")),
                SchemeDraft::Save(colors) => {
                    scope
                        .library_mut(&mut p)
                        .insert(name.to_owned(), colors.clone());
                    // Saving a copy must not replace a previously parked custom palette.
                    p.colors.insert(scope.key(), colors.clone());
                    p.color_schemes
                        .selected
                        .insert(scope.key(), name.to_owned());
                    (Ok(()), tr("已保存配色"))
                }
            };
            match change.and_then(|()| self.commit_colors(p, w, cx)) {
                Ok(()) => {
                    self.close_dialog(w, cx);
                    self.toast(tf!("{message}「{name}」", "{message} “{name}”"), cx);
                    return;
                }
                Err(error) => {
                    self.tools.creation_error = Some(tf!(
                        "无法保存配色 · {error}",
                        "Couldn’t save colors · {error}"
                    ))
                }
            }
        }
        cx.notify();
    }

    pub(in crate::ui) fn remove_scheme(
        &mut self,
        scope: Scope,
        name: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = if name == CUSTOM { tr(CUSTOM) } else { &name };
        let detail = if name == CUSTOM {
            if scope.choices(&self.settings).current == 1 {
                if scope.terminal() || scope.name == "global" {
                    tr("删除后将恢复默认配色。")
                } else {
                    tr("删除后将继承全局配色。")
                }
            } else {
                tr("仅删除这组自定义颜色，当前方案保持不变。")
            }
        } else {
            tr("正在使用的颜色会保留为自定义配色。原始文件会保留。")
        };
        let answer = prompt::ask(
            w,
            PromptLevel::Critical,
            &tf!(
                "删除配色方案「{label}」？",
                "Delete color scheme “{label}”?"
            ),
            Some(detail),
            &[tr("取消"), tr("删除")],
            cx,
        );
        cx.spawn_in(w, async move |weak, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let _ = weak.update_in(cx, |s, w, cx| {
                let mut p = s.settings.clone();
                scope.remove(&mut p, &name);
                if s.update_colors(p, w, cx) {
                    let label = if name == CUSTOM { tr(CUSTOM) } else { &name };
                    s.toast(tf!("已删除配色「{label}」", "Deleted “{label}”"), cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn import_colors(&mut self, scope: Scope, w: &mut Window, cx: &mut Context<Self>) {
        let pick = self.pick_paths(
            PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some(tr("导入 JetBrains 配色").into()),
            },
            cx,
        );
        cx.spawn_in(w, async move |weak, cx| {
            let paths = match pick.await {
                Ok(Some(paths)) => paths,
                Ok(None) => return,
                Err(e) => {
                    let _ = weak.update(cx, |s, cx| {
                        s.warn_toast(
                            tf!(
                                "无法选择配色文件 · {e}",
                                "Couldn’t select scheme file · {e}"
                            ),
                            cx,
                        );
                    });
                    return;
                }
            };
            let results = cx
                .background_executor()
                .spawn(async move {
                    paths
                        .iter()
                        .map(|path| load_scheme(path, scope.terminal()))
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = weak.update_in(cx, |s, w, cx| {
                let mut p = s.settings.clone();
                let mut names = vec![];
                let mut errors = vec![];
                for result in results {
                    match result {
                        Ok((base, colors)) => names.push(scope.import(&mut p, &base, colors)),
                        Err(error) => errors.push(error.to_string()),
                    }
                }
                let count = names.iter().collect::<BTreeSet<_>>().len();
                if let Some(first) = names.first() {
                    scope.select(&mut p, first);
                    if !s.update_colors(p, w, cx) {
                        return;
                    }
                }
                if let Some(error) = errors.first() {
                    s.warn_toast(
                        tf!(
                            "已导入 {count} 个，{} 个导入失败 · {error}",
                            "Imported: {count} · Failed: {} · {error}",
                            errors.len()
                        ),
                        cx,
                    );
                } else if count > 0 {
                    s.toast(
                        tf!(
                            "已导入 {count} 个配色方案",
                            "Color schemes imported: {count}"
                        ),
                        cx,
                    );
                }
            });
        })
        .detach()
    }
}

fn load_scheme(path: &Path, terminal: bool) -> anyhow::Result<(String, Colors)> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    anyhow::ensure!(file.metadata()?.is_file(), tr("请选择普通文件"));
    let mut xml = String::new();
    file.take(4 * 1024 * 1024 + 1).read_to_string(&mut xml)?;
    let (title, colors) = read_scheme(&xml, terminal)?;
    let name = title
        .as_deref()
        .or_else(|| path.file_stem()?.to_str())
        .unwrap_or("JetBrains");
    let name = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect::<String>();
    anyhow::ensure!(!name.is_empty(), tr("配色方案名称为空"));
    Ok((name, colors))
}
