use alula_platform::i18n::tr;
use anyhow::{Result, ensure};
use gpui::Keystroke;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug)]
pub struct ShortcutAction {
    pub id: &'static str,
    pub title: &'static str,
    pub group: &'static str,
    pub scope: &'static str,
    pub mouse: bool,
    pub available: bool,
}

pub fn catalog() -> Vec<ShortcutAction> {
    [
        ("quickOpen", tr("快速打开文件"), tr("搜索"), tr("全局")),
        ("search", tr("搜索项目代码"), tr("搜索"), tr("全局")),
        ("find", tr("文件内查找"), tr("搜索"), tr("代码视图")),
        ("findNext", tr("下一个匹配"), tr("搜索"), tr("代码视图")),
        ("findPrevious", tr("上一个匹配"), tr("搜索"), tr("代码视图")),
        (
            "declaration",
            tr("跳转声明"),
            tr("代码导航"),
            tr("代码视图"),
        ),
        (
            "implementation",
            tr("跳转实现"),
            tr("代码导航"),
            tr("代码视图"),
        ),
        (
            "references",
            tr("查找候选引用"),
            tr("代码导航"),
            tr("代码视图"),
        ),
        ("softWrap", tr("软换行"), tr("代码导航"), tr("代码视图")),
        ("goLine", tr("跳转行号"), tr("代码导航"), tr("代码视图")),
        ("back", tr("返回上个位置"), tr("代码导航"), tr("代码视图")),
        (
            "forward",
            tr("前进到下个位置"),
            tr("代码导航"),
            tr("代码视图"),
        ),
        (
            "previousDifference",
            tr("上一处差异"),
            tr("Diff 与冲突"),
            tr("代码与差异视图"),
        ),
        (
            "nextDifference",
            tr("下一处差异"),
            tr("Diff 与冲突"),
            tr("代码与差异视图"),
        ),
        (
            "acceptLeft",
            tr("接受左侧"),
            tr("Diff 与冲突"),
            tr("冲突编辑"),
        ),
        (
            "acceptRight",
            tr("接受右侧"),
            tr("Diff 与冲突"),
            tr("冲突编辑"),
        ),
        (
            "oppositePane",
            tr("切换对比侧"),
            tr("Diff 与冲突"),
            tr("差异视图"),
        ),
        (
            "unified",
            tr("切换单栏／双栏 Diff"),
            tr("Diff 与冲突"),
            tr("差异视图"),
        ),
        (
            "whitespace",
            tr("忽略空白差异"),
            tr("Diff 与冲突"),
            tr("差异视图"),
        ),
        (
            "blame",
            tr("显示逐行作者"),
            tr("Diff 与冲突"),
            tr("代码与差异视图"),
        ),
        (
            "preview",
            tr("切换文件预览"),
            tr("Diff 与冲突"),
            tr("差异视图"),
        ),
        ("commit", tr("提交窗口"), tr("Git 操作"), tr("全局")),
        ("push", tr("推送窗口"), tr("Git 操作"), tr("全局")),
        ("pull", tr("更新项目（仅快进）"), tr("Git 操作"), tr("全局")),
        ("fetch", tr("获取远程更新"), tr("Git 操作"), tr("全局")),
        ("stage", tr("暂存选中文件"), tr("Git 操作"), tr("全局")),
        ("unstage", tr("取消暂存"), tr("Git 操作"), tr("全局")),
        ("stash", tr("贮藏更改"), tr("Git 操作"), tr("全局")),
        ("branch", tr("分支管理"), tr("Git 操作"), tr("全局")),
        (
            "addRepository",
            tr("打开文件夹或 Git 仓库"),
            tr("项目与窗口"),
            tr("全局"),
        ),
        ("projects", tr("切换项目"), tr("项目与窗口"), tr("全局")),
        ("refresh", tr("刷新项目"), tr("项目与窗口"), tr("全局")),
        ("settings", tr("设置"), tr("项目与窗口"), tr("全局")),
        (
            "terminal",
            tr("打开／隐藏终端"),
            tr("项目与窗口"),
            tr("全局"),
        ),
        ("sidebar", tr("项目侧栏"), tr("项目与窗口"), tr("全局")),
        (
            "toggleRightTabsPin",
            tr("固定／自动隐藏右侧标签栏"),
            tr("项目与窗口"),
            tr("右侧竖排"),
        ),
        ("focus", tr("专注代码"), tr("项目与窗口"), tr("全局")),
        ("fullscreen", tr("全屏"), tr("项目与窗口"), tr("全局")),
        (
            "close",
            tr("关闭弹窗／退出专注"),
            tr("项目与窗口"),
            tr("全局"),
        ),
        ("quit", tr("退出应用"), tr("项目与窗口"), tr("全局")),
        ("closeFile", tr("关闭当前文件"), tr("编辑"), tr("代码视图")),
        (
            "toggleEdit",
            tr("切换只读与编辑"),
            tr("编辑"),
            tr("代码视图"),
        ),
        ("saveFile", tr("保存当前文件"), tr("编辑"), tr("代码视图")),
        (
            "copyLocation",
            tr("复制位置（路径与行号）"),
            tr("编辑"),
            tr("代码视图"),
        ),
        ("showBookmarks", tr("显示书签"), tr("代码导航"), tr("全局")),
        (
            "rebuildIndex",
            tr("重建符号索引"),
            tr("代码导航"),
            tr("全局"),
        ),
        (
            "toggleBookmark",
            tr("添加或移除书签"),
            tr("代码导航"),
            tr("代码视图"),
        ),
        ("copy", tr("复制"), tr("编辑"), tr("文本区域")),
        ("cut", tr("剪切"), tr("编辑"), tr("文本区域")),
        ("paste", tr("粘贴"), tr("编辑"), tr("文本区域")),
        ("selectAll", tr("全选"), tr("编辑"), tr("文本区域")),
        ("undo", tr("撤销"), tr("编辑"), tr("文本区域")),
        ("redo", tr("重做"), tr("编辑"), tr("文本区域")),
    ]
    .into_iter()
    .map(|(id, title, group, scope)| ShortcutAction {
        id,
        title,
        group,
        scope,
        mouse: matches!(id, "declaration" | "implementation" | "references"),
        available: true,
    })
    .collect()
}

pub fn defaults() -> BTreeMap<String, String> {
    platform_defaults(cfg!(target_os = "macos"))
}

fn platform_defaults(mac: bool) -> BTreeMap<String, String> {
    let mut result: BTreeMap<String, String> = catalog()
        .into_iter()
        .map(|action| (action.id.into(), String::new()))
        .collect();
    for (id, gesture) in [
        ("quickOpen", "cmd-p"),
        ("search", "shift-cmd-f"),
        ("closeFile", "cmd-w"),
        ("toggleEdit", "cmd-e"),
        ("saveFile", "cmd-s"),
        ("copyLocation", "shift-cmd-c"),
        ("toggleBookmark", "alt-f3"),
        ("showBookmarks", "cmd-f3"),
        ("find", "cmd-f"),
        ("findNext", "cmd-g"),
        ("findPrevious", "shift-cmd-g"),
        ("declaration", "cmd-b"),
        ("declaration#2", "cmd-mouse-left"),
        ("implementation", "alt-cmd-b"),
        ("implementation#2", "alt-cmd-mouse-left"),
        ("references", "alt-f7"),
        ("softWrap", "alt-z"),
        ("goLine", "cmd-l"),
        ("back", "alt-cmd-left"),
        ("forward", "alt-cmd-right"),
        ("previousDifference", "shift-f7"),
        ("nextDifference", "f7"),
        ("acceptLeft", "ctrl-cmd-right"),
        ("acceptRight", "ctrl-cmd-left"),
        ("oppositePane", "ctrl-shift-tab"),
        ("commit", "cmd-k"),
        ("push", "shift-cmd-k"),
        ("pull", "cmd-t"),
        ("settings", "cmd-,"),
        ("terminal", "alt-f12"),
        ("sidebar", "cmd-1"),
        ("focus", "shift-cmd-f12"),
        ("fullscreen", "ctrl-cmd-f"),
        ("close", "escape"),
        ("quit", "cmd-q"),
        ("copy", "cmd-c"),
        ("cut", "cmd-x"),
        ("paste", "cmd-v"),
        ("selectAll", "cmd-a"),
        ("undo", "cmd-z"),
        ("redo", "shift-cmd-z"),
    ] {
        // Preserve a distinct secondary modifier for macOS Control+Command chords.
        let gesture = if mac {
            gesture.to_string()
        } else {
            gesture
                .replace("ctrl-cmd-", "ctrl-shift-alt-")
                .replace("cmd-", "ctrl-")
        };
        result.insert(
            id.into(),
            normalize(&gesture).expect("valid factory shortcut"),
        );
    }
    result
}

/// Swift treats a modified click as an alternate binding of the same action.
pub fn migrate(custom: &mut BTreeMap<String, String>) {
    for action in ["implementation", "declaration"] {
        let old = custom.remove(&format!("{action}Click"));
        let alternate = custom.remove(&format!("{action}Click#2"));
        if let Some(g) = alternate.filter(|s| !s.is_empty()).or(old) {
            custom.entry(format!("{action}#2")).or_insert(g);
        }
    }
    // Keep any existing primary or secondary assignment of the new default.
    for id in ["toggleEdit", "softWrap", "quickOpen"] {
        if !custom.is_empty()
            && !custom.contains_key(id)
            && !conflicts(custom, id, &defaults()[id]).is_empty()
        {
            custom.insert(id.into(), String::new());
        }
    }
}

pub fn primary(id: &str) -> &str {
    id.strip_suffix("#2").unwrap_or(id)
}

fn action_id(id: &str) -> &str {
    if id == "open" { "addRepository" } else { id }
}

/// A single gesture, with canonical key names and modifier order.
/// Empty strings represent explicitly unassigned actions.
pub fn normalize(value: &str) -> Result<String> {
    let value = value.trim().to_lowercase();
    if value.is_empty() {
        return Ok(String::new());
    }
    ensure!(
        !value.chars().any(char::is_whitespace),
        "Use a single shortcut gesture"
    );
    let mut rest = value.as_str();
    let (mut ctrl, mut alt, mut shift, mut cmd) = (false, false, false, false);
    while let Some((prefix, suffix)) = rest.split_once('-') {
        match prefix {
            "ctrl" | "control" => ctrl = true,
            "alt" | "option" | "opt" => alt = true,
            "shift" => shift = true,
            "cmd" | "command" | "super" | "meta" => cmd = true,
            _ => break,
        }
        rest = suffix;
    }
    let key = match rest {
        "esc" => "escape",
        "return" => "enter",
        "spacebar" => "space",
        "arrowleft" => "left",
        "arrowright" => "right",
        "arrowup" => "up",
        "arrowdown" => "down",
        "mouse1" | "click" | "leftclick" => "mouse-left",
        "forceclick" | "force-click" => "force-click",
        other => other,
    };
    ensure!(
        !key.is_empty()
            && !matches!(
                key,
                "ctrl"
                    | "control"
                    | "alt"
                    | "option"
                    | "shift"
                    | "cmd"
                    | "command"
                    | "super"
                    | "meta"
            ),
        "A shortcut requires a key"
    );
    let mut result = String::new();
    for (enabled, name) in [
        (ctrl, "ctrl-"),
        (alt, "alt-"),
        (shift, "shift-"),
        (cmd, "cmd-"),
    ] {
        if enabled {
            result.push_str(name);
        }
    }
    result.push_str(key);
    if key == "mouse-left" {
        ensure!(
            ctrl || alt || shift || cmd,
            "A mouse shortcut requires a modifier"
        );
    } else if key != "force-click" {
        Keystroke::parse(&result)
            .map_err(|error| anyhow::anyhow!("Invalid shortcut {value}: {error}"))?;
    }
    Ok(result)
}

pub fn capture(key: &Keystroke) -> Option<String> {
    let mut gesture = String::new();
    for (enabled, name) in [
        (key.modifiers.control, "ctrl-"),
        (key.modifiers.alt, "alt-"),
        (key.modifiers.shift, "shift-"),
        (key.modifiers.platform, "cmd-"),
    ] {
        if enabled {
            gesture.push_str(name);
        }
    }
    gesture.push_str(&key.key);
    normalize(&gesture).ok().filter(|value| !value.is_empty())
}

pub fn effective(custom: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut result = defaults();
    for (id, value) in custom {
        let canonical = action_id(id);
        if id == "open" && custom.contains_key(canonical) {
            continue;
        }
        if result.contains_key(primary(canonical))
            && let Ok(value) = normalize(value)
        {
            result.insert(canonical.into(), value);
        }
    }
    result
}

pub fn conflicts(custom: &BTreeMap<String, String>, id: &str, gesture: &str) -> Vec<String> {
    let Ok(gesture) = normalize(gesture) else {
        return Vec::new();
    };
    if gesture.is_empty() {
        return Vec::new();
    }
    effective(custom)
        .into_iter()
        .filter_map(|(other, value)| (other != action_id(id) && value == gesture).then_some(other))
        .collect()
}

pub fn validate(custom: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>> {
    let known = defaults();
    for (id, value) in custom {
        let id = action_id(id);
        ensure!(known.contains_key(primary(id)), "Unknown action: {id}");
        let gesture = normalize(value)?;
        let action = catalog()
            .into_iter()
            .find(|action| action.id == primary(id))
            .unwrap();
        ensure!(
            !(gesture.ends_with("mouse-left") || gesture.ends_with("force-click")) || action.mouse,
            "Shortcut kind does not match action: {id}"
        );
    }
    let result = effective(custom);
    let mut used = BTreeMap::new();
    for (id, gesture) in &result {
        if gesture.is_empty() {
            continue;
        }
        if let Some(other) = used.insert(gesture, id) {
            anyhow::bail!("Shortcut {gesture} conflicts between {other} and {id}");
        }
    }
    Ok(result)
}

pub fn set_binding(
    custom: &mut BTreeMap<String, String>,
    id: &str,
    gesture: Option<String>,
    replace: bool,
) -> Result<()> {
    let id = action_id(id);
    ensure!(defaults().contains_key(primary(id)), "Unknown action: {id}");
    let gesture = normalize(gesture.as_deref().unwrap_or_default())?;
    let collisions = conflicts(custom, id, &gesture);
    ensure!(
        replace || collisions.is_empty(),
        "Shortcut already assigned to: {}",
        collisions.join(", ")
    );
    let mut next = custom.clone();
    if let Some(legacy) = next.remove("open") {
        next.entry("addRepository".into()).or_insert(legacy);
    }
    for collision in collisions {
        next.insert(collision, String::new());
    }
    next.insert(id.into(), gesture);
    validate(&next)?;
    *custom = next;
    Ok(())
}

pub fn reset_action(custom: &mut BTreeMap<String, String>, id: &str) -> Result<()> {
    let id = action_id(id);
    ensure!(defaults().contains_key(primary(id)), "Unknown action: {id}");
    let mut next = custom.clone();
    if id == "addRepository" {
        next.remove("open");
    }
    next.remove(id);
    if primary(id) == id {
        next.remove(&format!("{id}#2"));
    }
    validate(&next)?;
    *custom = next;
    Ok(())
}

pub fn label(gesture: &str) -> String {
    let Ok(gesture) = normalize(gesture) else {
        return gesture.into();
    };
    if gesture.is_empty() {
        return tr("未分配").into();
    }
    let mut rest = gesture.as_str();
    let mut result = String::new();
    for (prefix, glyph, text) in [
        ("ctrl-", "⌃", "Ctrl+"),
        ("alt-", "⌥", "Alt+"),
        ("shift-", "⇧", "Shift+"),
        ("cmd-", "⌘", "Super+"),
    ] {
        if let Some(key) = rest.strip_prefix(prefix) {
            result.push_str(if cfg!(target_os = "macos") {
                glyph
            } else {
                text
            });
            rest = key;
        }
    }
    result.push_str(&match rest {
        "mouse-left" => tr("鼠标左键").into(),
        "force-click" => tr("触控板重按").into(),
        "escape" => "Esc".into(),
        "enter" => "↩".into(),
        "backspace" => "⌫".into(),
        "tab" => "Tab".into(),
        "space" => "Space".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        other => other.to_uppercase(),
    });
    result
}

/// Compiled once per settings change, avoiding rebuilding the catalog on every typed key.
pub struct Runtime {
    bindings: Vec<(ShortcutAction, String)>,
    suppressed_defaults: Vec<String>,
}
impl Runtime {
    pub fn new(custom: &BTreeMap<String, String>) -> Self {
        let effective = effective(custom);
        let defaults = defaults();
        let suppressed_defaults = ["copy", "cut", "paste", "selectAll", "undo", "redo", "find"]
            .into_iter()
            .filter(|id| effective[*id] != defaults[*id])
            .map(|id| defaults[id].clone())
            .collect();
        let mut bindings: Vec<_> = catalog()
            .into_iter()
            .filter(|action| action.available)
            .flat_map(|action| {
                let primary = (action, effective[action.id].clone());
                let secondary = effective
                    .get(&format!("{}#2", action.id))
                    .map(|gesture| (action, gesture.clone()));
                std::iter::once(primary).chain(secondary)
            })
            .collect();
        // Swift retains both built-in mouse gestures even if both visible
        // slots are keyboard bindings. Explicit pointer remaps win first.
        for a in catalog().into_iter().filter(|a| a.mouse) {
            if let Some(g) = defaults.get(&format!("{}#2", a.id)) {
                bindings.push((a, g.clone()));
            }
        }
        Self {
            bindings,
            suppressed_defaults,
        }
    }
    pub fn hint(&self, id: &str, text: &str) -> String {
        match self
            .bindings
            .iter()
            .find(|(action, key)| action.id == id && !key.is_empty())
        {
            Some((_, key)) => format!("{text}   {}", label(key)),
            None => text.to_owned(),
        }
    }
    /// An explicit remap can shadow the retained factory mouse gesture.
    pub fn pointer_hint(&self, id: &str) -> Option<String> {
        self.bindings
            .iter()
            .find(|(action, key)| {
                action.id == id
                    && (key.ends_with("mouse-left") || key.ends_with("force-click"))
                    && self.resolve(key).is_some_and(|active| active.id == id)
            })
            .map(|(_, key)| label(key))
    }
    pub fn resolve(&self, gesture: &str) -> Option<ShortcutAction> {
        self.bindings
            .iter()
            .find(|(_, key)| !key.is_empty() && key == gesture)
            .map(|(action, _)| *action)
    }
    // Only share Find Previous's factory chord when the search bar is closed.
    pub fn open_path_shortcut(&self) -> Option<&'static str> {
        let key = if cfg!(target_os = "macos") {
            "shift-cmd-g"
        } else {
            "ctrl-shift-g"
        };
        self.resolve(key)
            .is_some_and(|a| a.id == "findPrevious")
            .then_some(key)
    }
    pub fn suppresses(&self, gesture: &str) -> bool {
        self.suppressed_defaults.iter().any(|key| key == gesture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_hints_follow_active_remaps_instead_of_shadowed_defaults() {
        let click = defaults()["implementation#2"].clone();
        let custom = BTreeMap::from([
            ("implementation#2".into(), "alt-9".into()),
            ("declaration#2".into(), click.clone()),
        ]);
        let runtime = Runtime::new(&custom);
        assert_eq!(runtime.pointer_hint("declaration"), Some(label(&click)));
        assert_eq!(runtime.pointer_hint("implementation"), None);
        assert_eq!(runtime.pointer_hint("quickOpen"), None);
    }

    #[test]
    fn wrap_default_never_overwrites_an_existing_alt_z_binding() {
        let mut old = BTreeMap::from([("declaration#2".to_owned(), "alt-z".to_owned())]);
        migrate(&mut old);
        let keys = validate(&old).unwrap();
        assert_eq!(keys["declaration#2"], "alt-z");
        assert!(keys["softWrap"].is_empty());
    }

    #[test]
    fn quick_open_preserves_custom_assignments() {
        let key = defaults()["quickOpen"].clone();
        let mut old = BTreeMap::from([("references#2".to_owned(), key.clone())]);
        migrate(&mut old);
        let keys = validate(&old).unwrap();
        assert_eq!(keys["references#2"], key);
        assert!(keys["quickOpen"].is_empty());
    }

    #[test]
    fn catalog_and_factory_defaults_match_swift() {
        assert_eq!(catalog().len(), 53);
        let mut mac = platform_defaults(true);
        assert_eq!(mac.remove("toggleRightTabsPin").unwrap(), "");
        assert_eq!(platform_defaults(false)["toggleRightTabsPin"], "");
        assert_eq!(mac.remove("closeFile").unwrap(), "cmd-w");
        assert_eq!(mac.remove("toggleEdit").unwrap(), "cmd-e");
        assert_eq!(platform_defaults(false)["toggleEdit"], "ctrl-e");
        assert_eq!(mac.remove("softWrap").unwrap(), "alt-z");
        assert_eq!(mac.remove("quickOpen").unwrap(), "cmd-p");
        assert_eq!(platform_defaults(false)["quickOpen"], "ctrl-p");
        assert_eq!(mac.len(), 50);
        // Compatibility fixture for every KeyAction / KeymapStore.standard in
        // the original Swift Keymap.swift, including unassigned actions.
        let swift_defaults = BTreeMap::from([
            ("search", "shift-cmd-f"),
            ("find", "cmd-f"),
            ("findNext", "cmd-g"),
            ("findPrevious", "shift-cmd-g"),
            ("declaration", "cmd-b"),
            ("declaration#2", "cmd-mouse-left"),
            ("implementation", "alt-cmd-b"),
            ("implementation#2", "alt-cmd-mouse-left"),
            ("references", "alt-f7"),
            ("goLine", "cmd-l"),
            ("back", "alt-cmd-left"),
            ("forward", "alt-cmd-right"),
            ("previousDifference", "shift-f7"),
            ("nextDifference", "f7"),
            ("acceptLeft", "ctrl-cmd-right"),
            ("acceptRight", "ctrl-cmd-left"),
            ("oppositePane", "ctrl-shift-tab"),
            ("unified", ""),
            ("whitespace", ""),
            ("blame", ""),
            ("preview", ""),
            ("commit", "cmd-k"),
            ("push", "shift-cmd-k"),
            ("pull", "cmd-t"),
            ("fetch", ""),
            ("stage", ""),
            ("unstage", ""),
            ("stash", ""),
            ("branch", ""),
            ("addRepository", ""),
            ("projects", ""),
            ("refresh", ""),
            ("rebuildIndex", ""),
            ("settings", "cmd-,"),
            ("terminal", "alt-f12"),
            ("sidebar", "cmd-1"),
            ("focus", "shift-cmd-f12"),
            ("fullscreen", "ctrl-cmd-f"),
            ("close", "escape"),
            ("quit", "cmd-q"),
            ("saveFile", "cmd-s"),
            ("copyLocation", "shift-cmd-c"),
            ("toggleBookmark", "alt-f3"),
            ("showBookmarks", "cmd-f3"),
            ("copy", "cmd-c"),
            ("cut", "cmd-x"),
            ("paste", "cmd-v"),
            ("selectAll", "cmd-a"),
            ("undo", "cmd-z"),
            ("redo", "shift-cmd-z"),
        ]);
        assert_eq!(swift_defaults.len(), mac.len());
        for (id, gesture) in swift_defaults {
            assert_eq!(mac[id], gesture, "{id} differs from the Swift default");
        }
        for platform in [true, false] {
            let bindings = platform_defaults(platform);
            let gestures: Vec<_> = bindings
                .values()
                .filter(|value| !value.is_empty())
                .collect();
            let distinct: std::collections::BTreeSet<_> = gestures.iter().collect();
            assert_eq!(gestures.len(), distinct.len());
        }
        assert!(validate(&BTreeMap::new()).is_ok());
    }

    #[test]
    fn runtime_replacement_suppresses_component_default_and_unbinding_removes_action() {
        let mut custom = BTreeMap::new();
        let factory = defaults();
        let copy = &factory["copy"];
        set_binding(&mut custom, "find", Some(copy.clone()), true).unwrap();
        let runtime = Runtime::new(&custom);
        assert_eq!(runtime.resolve(copy).unwrap().id, "find");
        assert!(runtime.suppresses(copy));
        assert!(runtime.suppresses(&factory["find"]));
        assert!(runtime.resolve(&factory["find"]).is_none());
        assert_eq!(effective(&custom)["copy"], "");

        set_binding(&mut custom, "find", None, false).unwrap();
        let runtime = Runtime::new(&custom);
        assert!(runtime.resolve(copy).is_none());
        assert!(runtime.resolve(&factory["find"]).is_none());
        assert!(runtime.resolve("").is_none());
        assert!(runtime.suppresses(copy));

        // Unsupported actions remain visible in the catalog, but cannot dispatch.
        for action in catalog().into_iter().filter(|action| !action.available) {
            assert!(
                runtime.resolve(&factory[action.id]).is_none(),
                "{}",
                action.id
            );
        }
    }

    #[test]
    fn rebuilding_runtime_applies_changes_and_both_reset_paths_immediately() {
        let mut custom = BTreeMap::new();
        let factory = defaults();
        let copy = &factory["copy"];
        let find = &factory["find"];
        let runtime = Runtime::new(&custom);
        assert_eq!(runtime.resolve(copy).unwrap().id, "copy");
        assert_eq!(runtime.resolve(find).unwrap().id, "find");
        assert!(!runtime.suppresses(copy));

        set_binding(&mut custom, "find", Some(copy.clone()), true).unwrap();
        assert_eq!(Runtime::new(&custom).resolve(copy).unwrap().id, "find");
        reset_action(&mut custom, "find").unwrap();
        let runtime = Runtime::new(&custom);
        assert_eq!(runtime.resolve(find).unwrap().id, "find");
        assert!(!runtime.suppresses(find));
        assert!(runtime.resolve(copy).is_none());
        reset_action(&mut custom, "copy").unwrap();
        let runtime = Runtime::new(&custom);
        assert_eq!(runtime.resolve(copy).unwrap().id, "copy");
        assert!(!runtime.suppresses(copy));

        set_binding(&mut custom, "find", Some(copy.clone()), true).unwrap();
        custom.clear();
        let runtime = Runtime::new(&custom);
        for action in catalog().into_iter().filter(|action| action.available) {
            let gesture = &factory[action.id];
            if !gesture.is_empty() {
                assert_eq!(runtime.resolve(gesture).unwrap().id, action.id);
                assert!(!runtime.suppresses(gesture));
            }
        }
    }

    #[test]
    fn toggle_edit_respects_existing_shortcuts() {
        let gesture = defaults()["toggleEdit"].clone();
        let mut custom = BTreeMap::from([("refresh#2".into(), gesture.clone())]);
        migrate(&mut custom);
        assert_eq!(validate(&custom).unwrap()["toggleEdit"], "");
        assert_eq!(
            Runtime::new(&custom).resolve(&gesture).unwrap().id,
            "refresh"
        );
        assert!(reset_action(&mut custom, "toggleEdit").is_err());
        set_binding(&mut custom, "toggleEdit", Some(gesture.clone()), true).unwrap();
        assert_eq!(
            Runtime::new(&custom).resolve(&gesture).unwrap().id,
            "toggleEdit"
        );
    }

    #[test]
    fn legacy_open_migrates_and_explicit_new_id_wins() {
        let mut custom = BTreeMap::from([("open".into(), "ctrl-alt-o".into())]);
        let result = validate(&custom).unwrap();
        assert_eq!(result["addRepository"], "ctrl-alt-o");
        assert!(!result.contains_key("open"));
        custom.insert("addRepository".into(), "ctrl-alt-p".into());
        assert_eq!(effective(&custom)["addRepository"], "ctrl-alt-p");
    }

    #[test]
    fn normalization_detects_semantic_collisions() {
        assert_eq!(normalize("SHIFT-control-F").unwrap(), "ctrl-shift-f");
        assert_eq!(normalize("command-option-B").unwrap(), "alt-cmd-b");
        let mut custom = BTreeMap::new();
        set_binding(
            &mut custom,
            "addRepository",
            Some("shift-control-o".into()),
            false,
        )
        .unwrap();
        assert_eq!(
            conflicts(&custom, "refresh", "CTRL-SHIFT-O"),
            vec!["addRepository"]
        );
        let before = custom.clone();
        assert!(set_binding(&mut custom, "refresh", Some("ctrl-shift-o".into()), false).is_err());
        assert_eq!(custom, before);
        assert!(normalize("ctrl-k ctrl-c").is_err());
        assert!(normalize("shift").is_err());
    }

    #[test]
    fn disable_replace_and_reset_are_atomic() {
        let mut custom = BTreeMap::new();
        let find = defaults()["find"].clone();
        set_binding(&mut custom, "search", Some(find.clone()), true).unwrap();
        assert_eq!(effective(&custom)["find"], "");
        assert_eq!(effective(&custom)["search"], find);
        let before = custom.clone();
        assert!(reset_action(&mut custom, "find").is_err());
        assert_eq!(custom, before);
        reset_action(&mut custom, "search").unwrap();
        reset_action(&mut custom, "find").unwrap();
        assert_eq!(effective(&custom), defaults());
        set_binding(&mut custom, "search", None, false).unwrap();
        assert_eq!(validate(&custom).unwrap()["search"], "");
    }

    #[test]
    fn captures_keyboard_and_checks_gesture_kind() {
        let key = Keystroke::parse("ctrl-alt-o").unwrap();
        assert_eq!(capture(&key).as_deref(), Some("ctrl-alt-o"));
        let mut custom = BTreeMap::new();
        assert!(
            set_binding(
                &mut custom,
                "declarationClick",
                Some("ctrl-o".into()),
                false
            )
            .is_err()
        );
        assert!(
            set_binding(
                &mut custom,
                "refresh",
                Some("ctrl-mouse-left".into()),
                false
            )
            .is_err()
        );
        assert!(validate(&BTreeMap::from([("unknown".into(), "ctrl-a".into())])).is_err());
    }
}

#[test]
fn second_binding_is_independent() {
    let mut custom = BTreeMap::new();
    set_binding(
        &mut custom,
        "declaration#2",
        Some("ctrl-alt-9".into()),
        false,
    )
    .unwrap();
    assert_eq!(
        Runtime::new(&custom)
            .resolve(&defaults()["declaration#2"])
            .unwrap()
            .id,
        "declaration"
    );
    let primary = defaults()["declaration"].clone();
    assert_eq!(
        Runtime::new(&custom).resolve(&primary).unwrap().id,
        "declaration"
    );
    assert_eq!(
        Runtime::new(&custom).resolve("ctrl-alt-9").unwrap().id,
        "declaration"
    );
    assert_eq!(
        conflicts(&custom, "search", "ctrl-alt-9"),
        ["declaration#2"]
    );
    set_binding(&mut custom, "search#2", Some("ctrl-alt-9".into()), true).unwrap();
    assert_eq!(
        Runtime::new(&custom).resolve(&primary).unwrap().id,
        "declaration"
    );
    assert_eq!(
        Runtime::new(&custom).resolve("ctrl-alt-9").unwrap().id,
        "search"
    );
    reset_action(&mut custom, "search#2").unwrap();
    assert!(Runtime::new(&custom).resolve("ctrl-alt-9").is_none());
}

#[test]
fn swift_mouse_migration_and_restore_keep_keyboard_binding() {
    let mut c = BTreeMap::from([("implementationClick".into(), "shift-alt-mouse-left".into())]);
    migrate(&mut c);
    assert_eq!(
        Runtime::new(&c).resolve("alt-shift-mouse-left").unwrap().id,
        "implementation"
    );
    reset_action(&mut c, "implementation").unwrap();
    let r = Runtime::new(&c);
    for id in ["implementation", "implementation#2"] {
        assert_eq!(r.resolve(&defaults()[id]).unwrap().id, "implementation");
    }
}

#[test]
fn force_click_bindings_are_distinct_and_respect_conflicts() {
    let mut custom = BTreeMap::new();
    assert!(set_binding(&mut custom, "refresh", Some("force-click".into()), false).is_err());
    set_binding(
        &mut custom,
        "references#2",
        Some("force-click".into()),
        false,
    )
    .unwrap();
    assert!(
        set_binding(
            &mut custom,
            "implementation#2",
            Some("force-click".into()),
            false
        )
        .is_err()
    );
    set_binding(
        &mut custom,
        "implementation#2",
        Some("command-forceclick".into()),
        false,
    )
    .unwrap();
    let r = Runtime::new(&custom);
    assert_eq!(r.resolve("force-click").unwrap().id, "references");
    assert_eq!(r.resolve("cmd-force-click").unwrap().id, "implementation");
    assert_eq!(
        r.resolve(&defaults()["declaration#2"]).unwrap().id,
        "declaration"
    );
    assert_eq!(label("force-click"), "触控板重按");
}
