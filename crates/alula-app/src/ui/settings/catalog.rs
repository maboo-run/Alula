//! The page and search results share the same controls, labels and help text.
use super::*;
use alula_platform::Theme as AppearanceMode;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::ui) enum Section {
    General,
    Appearance,
    Editor,
    Files,
    Markdown,
    Search,
    Git,
    Languages,
    Terminal,
    Keys,
    Logs,
    About,
}
use Section::*;
impl Section {
    pub(super) const ALL: [Section; 12] = [
        General, Appearance, Editor, Files, Markdown, Search, Languages, Git, Terminal, Keys, Logs,
        About,
    ];
    pub(super) fn meta(self) -> (&'static str, &'static str, IconName) {
        match self {
            General => ("general", "通用", IconName::Settings2),
            Appearance => ("appearance", "外观", IconName::Palette),
            Editor => ("editor", "编辑器", IconName::ALargeSmall),
            Files => ("files", "文件", IconName::Folder),
            Markdown => ("markdown", "Markdown", IconName::BookOpen),
            Search => ("search", "搜索", IconName::Search),
            Languages => ("languages", "语言与工具链", IconName::Settings),
            Git => ("git", "Git", IconName::SortDescending),
            Terminal => ("terminal", "终端", IconName::SquareTerminal),
            Keys => ("keys", "快捷键", IconName::Frame),
            Logs => ("logs", "日志与诊断", IconName::Inspector),
            About => ("about", "关于", IconName::Info),
        }
    }
}

pub(super) type Set = fn(&mut Settings, usize);
#[derive(Clone, Copy)]
pub(super) enum Control {
    Toggle(bool, Set),
    Choice(usize, &'static [&'static str], Set),
    Step(usize, usize, usize, usize, &'static str, Set),
    Font(preferences::FontTarget),
    ClearRecent,
    ShowConfig,
    MarkdownTheme,
}
pub(super) struct Item(
    pub &'static str,
    pub &'static str,
    pub &'static str,
    pub Control,
);
pub(super) struct Group(pub Section, pub &'static str, pub Vec<Item>);

pub(super) const ADVANCED: &str = "高级设置";

const MODES: [AppearanceMode; 3] = [
    AppearanceMode::System,
    AppearanceMode::Light,
    AppearanceMode::Dark,
];

fn appearance(mode: AppearanceMode, labels: &'static [&'static str; 3], set: Set) -> Control {
    let index = MODES.iter().position(|&m| m == mode).unwrap();
    Control::Choice(index, labels, set)
}

pub(super) fn groups(p: &Settings) -> Vec<Group> {
    use Control::*;
    macro_rules! flag {
        ($id:literal,$label:literal,$hint:literal,$field:ident) => {
            Item(
                $id,
                $label,
                $hint,
                Toggle(p.$field, |s, v| s.$field = v != 0),
            )
        };
        ($id:literal,$label:literal,$hint:literal,!$field:ident) => {
            Item(
                $id,
                $label,
                $hint,
                Toggle(!p.$field, |s, v| s.$field = v == 0),
            )
        };
    }
    macro_rules! step {
        ($id:literal,$label:literal,$hint:literal,$field:ident,$min:literal,$max:literal,$unit:literal) => {
            Item(
                $id,
                $label,
                $hint,
                Step(p.$field as usize, $min, $max, 1, $unit, |s, v| {
                    s.$field = v as _
                }),
            )
        };
    }
    let motion = alula_platform::prefers_reduced_motion();
    vec![
        Group(
            Languages,
            "启动方式",
            vec![
                flag!(
                    "lsp-enabled",
                    "启用语言服务器 (LSP)",
                    "服务可读取源码并运行构建工具，仅在可信项目中启用。空闲 3 分钟后自动释放。",
                    lsp_enabled
                ),
                flag!(
                    "lsp-preload",
                    "打开或恢复阅读时预加载",
                    "空闲释放后，滚动或点击源码会重新预加载。Vue 和自定义语言始终按需启动。",
                    lsp_preload
                ),
                flag!(
                    "lsp-assistance",
                    "LSP 自动补全与参数提示",
                    "仅编辑时生效。Ctrl+空格调出补全，Esc 关闭提示。",
                    lsp_assistance
                ),
            ],
        ),
        Group(
            Languages,
            ADVANCED,
            vec![
                Item(
                    "lsp-memory",
                    "进程组内存上限",
                    "包括同组子进程。超限后释放服务并使用内置导航，修改上限会重启服务。",
                    Step(
                        p.lsp_memory_mib as usize,
                        navigation::lsp::MIN_MIB as usize,
                        navigation::lsp::MAX_MIB as usize,
                        256,
                        " MiB",
                        |s, v| s.lsp_memory_mib = v as u32,
                    ),
                ),
                step!(
                    "lsp-file",
                    "单文件上限",
                    "适用于当前文件和跳转目标。超过 8 MiB 的文件仅支持 LSP 导航。",
                    lsp_file_mib,
                    1,
                    16,
                    " MiB"
                ),
                step!(
                    "lsp-timeout",
                    "请求超时",
                    "初始化或查询超时后使用内置导航。",
                    lsp_timeout,
                    2,
                    60,
                    " 秒"
                ),
            ],
        ),
        Group(
            Terminal,
            "文字与布局",
            vec![
                step!(
                    "terminal-size",
                    "终端字号",
                    "应用到当前及新开的终端会话",
                    terminal_size,
                    10,
                    24,
                    " pt"
                ),
                Item(
                    "terminal-family",
                    "终端字体",
                    "选用等宽字体，立即应用到已打开的终端",
                    Font(preferences::FontTarget::Terminal),
                ),
                Item(
                    "terminal-appearance",
                    "终端外观",
                    "浅色和深色分别保存配色",
                    appearance(
                        p.terminal_theme,
                        &["跟随应用", "浅色", "深色"],
                        |s, v| s.terminal_theme = MODES[v],
                    ),
                ),
                flag!(
                    "terminal-right-setting",
                    "停靠在右侧",
                    "关闭时，终端面板停靠在工作台底部",
                    terminal_right
                ),
            ],
        ),
        Group(
            General,
            "启动与窗口",
            vec![
                flag!(
                    "restore-reading",
                    "恢复上次工作区",
                    "启动时恢复活动项目、标签、阅读位置和 Git 视图。关闭后清除记录",
                    restore_reading
                ),
                flag!(
                    "restore-window",
                    "记住窗口大小",
                    "下次启动时在主屏幕居中打开",
                    restore_window
                ),
                flag!(
                    "confirm-close",
                    "退出前确认",
                    "关闭窗口或退出时询问。有未保存的修改时始终询问",
                    confirm_close
                ),
            ],
        ),
        Group(
            General,
            "保存",
            vec![Item(
                "auto-save",
                "自动保存",
                "停止输入后保存当前文件。磁盘内容有变化时保留草稿",
                Choice(
                    match p.auto_save_seconds {
                        2 => 1,
                        5 => 2,
                        15 => 3,
                        _ => 0,
                    },
                    &["手动", "2 秒", "5 秒", "15 秒"],
                    |s, v| s.auto_save_seconds = [0, 2, 5, 15][v],
                ),
            )],
        ),
        Group(
            General,
            "最近打开",
            vec![
                flag!(
                    "record-recent",
                    "记录最近项目",
                    "关闭后停止更新最近列表，工作区恢复单独控制",
                    record_recent
                ),
                step!(
                    "recent-limit",
                    "最近项目数量",
                    "降低上限会移除最早的记录",
                    recent_limit,
                    1,
                    100,
                    ""
                ),
                Item(
                    "clear-recent",
                    "清空最近项目",
                    "保留已打开的项目和收藏",
                    ClearRecent,
                ),
            ],
        ),
        Group(
            General,
            "设置文件",
            vec![Item(
                "show-config",
                "本机设置",
                "在文件管理器中显示 settings.json",
                ShowConfig,
            )],
        ),
        Group(
            Appearance,
            "主题",
            vec![
                Item(
                    "theme",
                    "外观模式",
                    "跟随系统或固定使用一种外观",
                    appearance(p.theme, &["跟随系统", "浅色", "深色"], |s, v| {
                        s.theme = MODES[v]
                    }),
                ),
                Item(
                    "accent",
                    "强调色",
                    "用于选中项、按钮和修改标记",
                    Choice(
                        if p.custom_accent.is_some() {
                            usize::MAX
                        } else {
                            p.accent as usize
                        },
                        &["默认", "蓝", "青", "紫", "橙"],
                        |s, v| {
                            s.accent = v as u8;
                            s.custom_accent = None;
                        },
                    ),
                ),
            ],
        ),
        Group(
            Appearance,
            "界面",
            vec![
                Item(
                    "ui-font",
                    "界面字体",
                    "代码、Markdown 和终端可单独设置",
                    Font(preferences::FontTarget::Interface),
                ),
                step!(
                    "ui-size",
                    "界面字号",
                    "调整菜单、工具栏和列表的基础字号",
                    ui_size,
                    13,
                    19,
                    " pt"
                ),
                flag!(
                    "compact-rows",
                    "紧凑文件列表",
                    "缩小文件树和历史文件列表的行距",
                    compact_rows
                ),
                flag!(
                    "file-icons",
                    "显示文件图标",
                    "在文件树和标签页展示文件类型",
                    file_icons
                ),
                Item(
                    "reduce-motion",
                    "减少动态效果",
                    if motion {
                        "系统已开启减少动态效果"
                    } else {
                        "减少面板、侧栏和跳转动画"
                    },
                    Toggle(motion || p.reduced_motion, |s, v| s.reduced_motion = v != 0),
                ),
            ],
        ),
        Group(
            Editor,
            "阅读",
            vec![
                step!(
                    "code-size",
                    "代码字号",
                    "用于源码、差异和冲突编辑器",
                    font_size,
                    10,
                    24,
                    " pt"
                ),
                flag!(
                    "numbers",
                    "显示行号",
                    "在源码和搜索预览中显示行号",
                    !hide_line_numbers
                ),
                flag!(
                    "sticky-symbols",
                    "固定当前方法名",
                    "在源码顶部显示所在类型和方法，点击跳到定义",
                    sticky_symbols
                ),
                flag!(
                    "minimap",
                    "显示代码缩略图",
                    "在阅读区右侧查看全文分布并快速定位",
                    !hide_minimap
                ),
            ],
        ),
        Group(
            Files,
            "标签页",
            vec![
                Item(
                    "tab-placement",
                    "文件标签布局",
                    "右侧竖排时，拖动「已打开」栏的左边缘调整宽度，点图钉切换固定和自动隐藏",
                    Choice(
                        if p.right_tabs {
                            2
                        } else {
                            usize::from(p.wrap_tabs)
                        },
                        &["顶部单行", "顶部多行", "右侧竖排"],
                        |s, v| {
                            s.right_tabs = v == 2;
                            if !s.right_tabs {
                                s.wrap_tabs = v == 1;
                            }
                        },
                    ),
                ),
                flag!(
                    "preview-on-click",
                    "预览标签页",
                    "单击文件时复用临时标签，双击文件或开始编辑后保留",
                    preview_on_click
                ),
                flag!(
                    "double-click-close",
                    "双击关闭标签页",
                    "双击标签时关闭它，临时标签也适用",
                    close_tab_on_double_click
                ),
                flag!(
                    "new-file-double",
                    "双击标签栏新建文件",
                    "双击标签栏空白处，输入项目内的文件名",
                    new_file_double
                ),
                flag!(
                    "full-tab-names",
                    "完整显示文件名",
                    "顶部标签显示完整文件名，右侧标签可悬停查看完整路径",
                    full_tab_names
                ),
                step!(
                    "tab-limit",
                    "标签数量上限",
                    "超出后关闭最久未用的标签，保留当前、置顶和未保存的文件",
                    tab_limit,
                    0,
                    256,
                    ""
                ),
            ],
        ),
        Group(
            Files,
            "文件树",
            vec![
                Item(
                    "tree-sort",
                    "排序方式",
                    "目录排在文件前面，修改时间按从新到旧排列",
                    Choice(
                        p.tree_modified as usize,
                        &["名称", "修改时间"],
                        |s, v| s.tree_modified = v != 0,
                    ),
                ),
                flag!(
                    "tree-details",
                    "显示文件详情",
                    "鼠标悬停时显示文件大小和修改时间",
                    tree_details
                ),
                flag!(
                    "tree-auto-reveal",
                    "自动定位文件",
                    "从搜索或导航打开文件时，在文件树中展开并定位",
                    tree_auto_reveal
                ),
                flag!(
                    "tree-guides",
                    "显示缩进引导线",
                    "用竖线标明目录层级",
                    tree_guides
                ),
                step!(
                    "tree-indent",
                    "缩进宽度",
                    "每层目录向右缩进的距离",
                    tree_indent,
                    10,
                    22,
                    " px"
                ),
                Item(
                    "compact-folders",
                    "合并单子目录",
                    "默认合并连续三级及以上的单子目录，筛选时显示完整层级",
                    Choice(
                        if p.compact_folders {
                            2
                        } else {
                            usize::from(p.compact_deep_folders)
                        },
                        &["不合并", "仅长路径", "全部"],
                        |s, v| {
                            s.compact_folders = v == 2;
                            s.compact_deep_folders = v == 1;
                        },
                    ),
                ),
                flag!(
                    "outline",
                    "显示文件大纲",
                    "展开文件树底部的符号列表",
                    outline_open
                ),
            ],
        ),
        Group(
            Files,
            "复制路径",
            vec![
                Item(
                    "relative-path",
                    "相对路径分隔符",
                    "应用于复制相对路径",
                    Choice(p.relative_backslash as usize, &["/", "\\"], |s, v| {
                        s.relative_backslash = v != 0
                    }),
                ),
                Item(
                    "absolute-path",
                    "绝对路径分隔符",
                    "应用于复制绝对路径和所在目录",
                    Choice(p.absolute_backslash as usize, &["/", "\\"], |s, v| {
                        s.absolute_backslash = v != 0
                    }),
                ),
            ],
        ),
        Group(
            Markdown,
            "打开与编辑",
            vec![
                flag!(
                    "markdown-preview",
                    "默认渲染 Markdown",
                    "编辑时实时渲染。Git 快照保持只读，定位具体行时显示源码",
                    markdown_preview
                ),
                flag!(
                    "markdown-numbers",
                    "源码行号",
                    "同时开启编辑器行号后生效",
                    markdown_line_numbers
                ),
            ],
        ),
        Group(
            Markdown,
            "排版",
            vec![
                Item(
                    "markdown-theme",
                    "渲染主题",
                    "编辑和只读模式共用 Markdown 主题。可批量导入，同名主题会更新。",
                    MarkdownTheme,
                ),
                Item(
                    "markdown-font",
                    "正文字体",
                    "独立设置预览中的阅读字体",
                    Font(preferences::FontTarget::Document),
                ),
                step!(
                    "markdown-size",
                    "预览字号",
                    "标题大小随正文等比调整",
                    markdown_size,
                    12,
                    24,
                    " pt"
                ),
                Item(
                    "markdown-width",
                    "正文宽度",
                    "所有主题共用此宽度，切换主题时保持不变",
                    Choice(
                        if p.markdown_wide {
                            2
                        } else {
                            match p.markdown_measure {
                                50 => 0,
                                68 => 1,
                                _ => usize::MAX,
                            }
                        },
                        &["标准", "宽版", "全宽"],
                        |s, v| {
                            s.markdown_wide = v == 2;
                            s.markdown_measure = if v == 1 { 68 } else { 50 }
                        },
                    ),
                ),
                Item(
                    "markdown-leading",
                    "行间距",
                    "调整段落内的行高",
                    Choice(
                        match p.markdown_leading {
                            135 => 0,
                            180 => 2,
                            155 => 1,
                            _ => usize::MAX,
                        },
                        &["紧凑", "标准", "宽松"],
                        |s, v| s.markdown_leading = [135, 155, 180][v],
                    ),
                ),
            ],
        ),
        Group(
            Markdown,
            "渲染",
            vec![
                flag!(
                    "markdown-remote-images",
                    "预览网络图片",
                    "打开 Markdown 文档时，自动向公网 HTTPS 图片地址请求图片",
                    markdown_remote_images
                ),
                flag!(
                    "markdown-numbered",
                    "标题自动编号",
                    "按标题层级添加编号，只影响预览",
                    markdown_numbered
                ),
                flag!(
                    "markdown-breaks",
                    "保留单次换行",
                    "默认与正文一致。关闭后仅搜索和 Git 快照合并段落内的普通换行",
                    markdown_strict_breaks
                ),
            ],
        ),
        Group(
            Search,
            "文件内查找",
            vec![flag!(
                "file-case-sensitive",
                "区分大小写",
                "与文件内查找栏的 Aa 同步，独立于项目搜索",
                file_case_sensitive
            )],
        ),
        Group(
            Search,
            "项目搜索",
            vec![
                step!(
                    "search-clear-minutes",
                    "自动清空搜索词",
                    "关闭项目搜索后开始计时，重新打开会停止计时。保留文件范围和匹配选项。设为 0 可关闭。",
                    search_clear_minutes,
                    0,
                    1440,
                    " 分钟"
                ),
                step!(
                    "scan-file",
                    "索引与搜索单文件上限",
                    "1–8 MiB，内置导航也使用此限制。调高会增加索引时间与内存占用，修改后自动刷新。",
                    scan_file_mib,
                    1,
                    8,
                    " MiB"
                ),
                flag!(
                    "case-sensitive",
                    "区分大小写",
                    "代码和符号搜索区分大小写",
                    case_sensitive
                ),
                flag!(
                    "search-whole-word",
                    "全词匹配",
                    "只匹配完整单词，与搜索栏同步",
                    whole_word
                ),
            ],
        ),
        Group(
            Git,
            "更改与历史",
            vec![
                flag!(
                    "git-tree-status",
                    "文件树显示 Git 状态",
                    "在项目文件旁显示新增、修改和冲突标记",
                    git_tree_status
                ),
                flag!(
                    "git-counts",
                    "显示增删行数",
                    "在变更列表显示每个文件的新增和删除行数",
                    git_line_counts
                ),
                flag!(
                    "git-staged",
                    "已暂存文件优先",
                    "将暂存区条目排在工作区条目前",
                    git_staged_first
                ),
                flag!(
                    "git-all",
                    "默认显示所有分支历史",
                    "关闭时默认查看当前分支，仍可手动选择其他分支",
                    git_all_branches
                ),
            ],
        ),
        Group(
            Git,
            "差异与作者",
            vec![
                flag!(
                    "unified-setting",
                    "单栏 Diff",
                    "将变更前后的代码放在同一栏中",
                    unified_diff
                ),
                flag!(
                    "ignore-whitespace",
                    "忽略空白差异",
                    "过滤空白差异时仅供审阅",
                    ignore_whitespace
                ),
                flag!(
                    "line-author-setting",
                    "显示行尾提交信息",
                    "在当前行末显示作者、日期与提交摘要",
                    !hide_line_author
                ),
                flag!(
                    "branch-tint",
                    "高亮我的提交",
                    "逐行作者视图中突出当前分支里我提交的代码",
                    highlight_branch_author
                ),
            ],
        ),
        Group(
            Git,
            "刷新与远程",
            vec![
                step!(
                    "refresh-seconds",
                    "本地刷新间隔",
                    "空闲时检查本地改动。点击数字输入秒数，输入 0 关闭",
                    refresh_seconds,
                    0,
                    65_535,
                    " 秒"
                ),
                Item(
                    "auto-fetch",
                    "定时检查远端",
                    "用 ls-remote 检查当前分支的上游，有变化才自动 Fetch 并更新领先、落后数。不会自动 Pull",
                    Toggle(p.periodic_fetch_minutes > 0, |s, v| {
                        s.set_periodic_fetch(v != 0)
                    }),
                ),
                step!(
                    "fetch-minutes",
                    "远端检测间隔",
                    "点击数字输入 1–1440 分钟",
                    periodic_fetch_minutes,
                    1,
                    1440,
                    " 分钟"
                ),
            ],
        ),
    ]
}

#[cfg(test)]
mod theme_tests {
    use super::{Group, Item, Settings, groups};
    #[test]
    fn alula_markdown_theme_description() {
        let catalog = groups(&Settings::default());
        let Item(_, label, help, _) = catalog
            .iter()
            .flat_map(|Group(_, _, items)| items)
            .find(|item| item.0 == "markdown-theme")
            .unwrap();
        assert_eq!(*label, "渲染主题");
        assert!(
            help.contains("Markdown") && !help.to_lowercase().contains("typora"),
            "{help}"
        );
    }
}
