use alula_platform::i18n::tr;
use alula_platform::tf;
mod actions;
mod assistance;
mod attribution;
mod bookmarks;
mod branches;
mod breadcrumbs;
mod candidates;
mod changelog;
mod code_tokens;
mod colors;
mod commit_branches;
mod comparison;
mod content;
mod diff;
mod disk;
mod documents;
mod drawers;
mod git_sidebar;
mod gutter;
mod motion;
mod navigation_cache;
mod navigation_feedback;
mod open_paths;
mod operation_banner;
mod panels;
mod project_review;
mod project_source;
mod reading;
mod remote;
mod rename;
mod repository;
mod responses;
mod review;
mod review_code;
mod source_changes;
mod source_review;
mod source_tools;
mod symbol_hover;

mod theme_picker;
mod timeline;
mod updates;
mod viewport;
#[cfg(test)]
mod virtual_tests;
mod words;
use alula_core::Direction;
mod file_tree;
mod find;
mod folding;
mod preferences;
mod prompt;
mod quick_open;
mod sdk;
mod search;
mod settings;
mod ssh;
mod stashes;
mod tabs;
mod workbench;
mod workspace_state;
mod worktrees;
use crate::tabs::Open as TabOpen;
use alula_code::navigation;
use motion::TerminalHost;
use workbench::Overlay;
mod live_markdown;
mod markdown_export;
mod markdown_scroll;
mod markdown_split;
mod markdown_stats;
mod markdown_style;
mod media;
mod merge;
mod shortcut_ui;
use crate::session::{RequestKey, Session};
use crate::terminal_ui::TerminalView;
use alula_code::{DiffRow, SearchHit, SearchOptions};
use alula_core::{CancellationToken, Commit, DiffTarget, Repository, Snapshot};
use alula_platform::{Settings, SettingsStore};
use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::{
    ActiveTheme, Disableable, IconName, Selectable, Sizable, Theme, ThemeMode,
    button::{Button, ButtonRounded, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState, Position},
    menu::{DropdownMenu, PopupMenuItem},
    resizable::{h_resizable, resizable_panel, v_resizable},
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

static HTTP_RUNTIME: std::sync::LazyLock<std::io::Result<tokio::runtime::Runtime>> =
    std::sync::LazyLock::new(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
    });

actions!(
    alula,
    [
        OpenRepository,
        OpenSsh,
        OpenPath,
        Refresh,
        SearchProject,
        QuickOpen,
        NavigateBack,
        NavigateForward,
        GoDeclaration,
        GoImplementation,
        FindReferences,
        GoLine,
        ToggleTerminal,
        ShowSettings,
        Quit,
        Fetch,
        Pull,
        Push,
        ManageBranches,
        ManageStashes,
        NewCommit
    ]
);
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Code,
    Changes,
    History,
    Compare,
    Stashes,
    Settings,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dialog {
    OpenPath,
    NewFile,
    NewFolder,
    RenameFile,
    SaveScheme(colors::Scope),
    Bookmark,
    Commit,
    CommitFile,
    Branch,
    Stash,
    ConfirmStash,
    GoLine,
    None,
}
struct FileContent {
    deleted: bool,
    picture: Option<media::Picture>,
    rendered: Option<media::Rendered>,
    target: Option<DiffTarget>,
    overview: Option<Arc<alula_view::Overview>>,
    source: Option<navigation::SourceId>,
    offset: Option<usize>,
    text: String,
    old_text: String,
    raw_patch: Vec<u8>,
    rows: Arc<Vec<DiffRow>>,
}
#[derive(PartialEq, Eq)]
enum OperationKind {
    Worktree(Option<PathBuf>),
    Standard,
    SaveStash,
    SaveMerge,
    Push(u64),
    CommitDialog(Dialog),
}
enum Response {
    Jump(documents::Jump, anyhow::Result<FileContent>),
    SourceReview(
        RequestKey,
        Arc<AtomicBool>,
        anyhow::Result<source_review::Outcome>,
    ),
    Picture(RequestKey, anyhow::Result<media::Picture>),
    PreviewPicture(u64, u64, anyhow::Result<media::Picture>),
    Outline(
        RequestKey,
        Arc<AtomicBool>,
        anyhow::Result<navigation::OutlineSnapshot>,
    ),
    GoMarkers(
        RequestKey,
        Arc<AtomicBool>,
        std::collections::BTreeMap<usize, navigation::GoMarker>,
    ),
    Authors(RequestKey, [String; 2]),
    VerifiedTarget(
        RequestKey,
        u64,
        Option<usize>,
        anyhow::Result<navigation::Target>,
    ),
    BranchLocation(u64, u64, String, anyhow::Result<Option<PathBuf>>),
    Worktrees(u64, u64, anyhow::Result<worktrees::Report>),
    SnippetColors(RequestKey, u64, Vec<Vec<alula_code::Highlight>>),
    Navigation {
        key: RequestKey,
        seq: u64,
        preview: bool,
        offset: usize,
        cached: Option<(navigation::Intent, Arc<AtomicBool>)>,
        result: anyhow::Result<navigation::Resolution>,
    },
    Preview(
        u64,
        u64,
        anyhow::Result<(navigation::Target, String, Option<media::Rendered>)>,
    ),
    Open(
        u64,
        Option<CancellationToken>,
        anyhow::Result<repository::ProjectFiles>,
    ),
    File(RequestKey, anyhow::Result<FileContent>),
    DiffPreview(RequestKey, FileContent),
    DiffColors(RequestKey, Arc<Vec<DiffRow>>),
    History(u64, u64, anyhow::Result<timeline::PageData>, bool),
    Containing(u64, u64, anyhow::Result<Vec<alula_core::Reference>>),
    Transfer(u64, u64, anyhow::Result<remote::Reply>),
    RemoteCheck(
        u64,
        CancellationToken,
        anyhow::Result<Option<alula_core::Tracking>>,
    ),
    Attribution(RequestKey, alula_core::BlameLine),
    Search(u64, u64, anyhow::Result<alula_code::Lookup>),
    Operation(u64, String, OperationKind, anyhow::Result<()>),
    MergeAuthors(RequestKey, merge::authors::Reply),
    DiffBlame(RequestKey, u64, anyhow::Result<diff::Authors>),
    Blame(RequestKey, u64, anyhow::Result<gutter::AttributionRows>),
    Indexed(u64, u64, bool, anyhow::Result<usize>),
    Files(u64, u64, Page, anyhow::Result<comparison::Listing>),
    StashFiles(u64, u64, String, anyhow::Result<Vec<PathBuf>>),
    Conflict(RequestKey, anyhow::Result<alula_core::ConflictVersions>),
}
#[derive(Clone)]
struct TreeEntry {
    label: Option<String>,
    path: PathBuf,
    depth: usize,
    directory: bool,
}

#[cfg(test)]
type TestPicker = Box<dyn FnOnce(PathPromptOptions) -> anyhow::Result<Option<Vec<PathBuf>>>>;

pub struct Workspace {
    ssh: Vec<Entity<ssh::Browser>>,
    active_ssh: Option<usize>,
    ssh_settings: Option<ssh::SettingsOrigin>,
    ssh_tabs_scroll: ScrollHandle,
    focus: FocusHandle,
    root: Option<PathBuf>,
    repo_generation: u64,
    plain_folder: bool,
    snapshot: Option<Snapshot>,
    review_repo: Option<Repository>,
    files: Arc<Vec<PathBuf>>,
    tree: Arc<Vec<TreeEntry>>,
    expanded: BTreeSet<PathBuf>,
    page: Page,
    primary_page: Page,
    reading_expanded: bool,
    session: Session,
    selected: Option<PathBuf>,
    staged: bool,
    source_left: Entity<InputState>,
    source_right: Entity<InputState>,
    reader: Entity<InputState>,
    reader_events: Option<[Subscription; 2]>,
    source_tokens: code_tokens::Analysis,
    preview_tokens: code_tokens::Analysis,
    editor: Entity<InputState>,
    query: Entity<InputState>,
    search_scope: Entity<InputState>,
    search_regex: bool,
    filter: Entity<InputState>,
    filter_cursor: Option<usize>,
    quick: quick_open::Picker,
    changes_filter: Entity<InputState>,
    review_filter: Entity<InputState>,
    stash_filter: Entity<InputState>,
    composer: Entity<InputState>,
    sidebar_review: git_sidebar::Review,
    review_scroll: UniformListScrollHandle,
    drawers: drawers::Drawers,
    history_focus: FocusHandle,
    comparison: comparison::State,
    tools: source_tools::Tools,
    viewport: viewport::Viewport,
    last_fetch: Instant,
    remote_check_pending: bool,
    remote_check: Option<CancellationToken>,
    form: Entity<InputState>,
    form_subscription: Option<Subscription>,
    external_opens: Option<Receiver<Vec<String>>>,
    color_input: Entity<InputState>,
    palette: Option<colors::Palette>,
    scheme_draft: Option<colors::SchemeDraft>,
    color_item: [usize; 2],
    color_scope: &'static str,
    applied_scope: &'static str,
    settings_git: Entity<InputState>,
    go: sdk::Tools,
    server: Option<Arc<navigation::lsp::Client>>,
    assistance: Option<Box<assistance::Assistance>>,
    settings_section: settings::Section,
    settings_save_error: Option<String>,
    about_started: Instant,
    updates: updates::State,
    changelog: changelog::State,
    settings_query: Entity<InputState>,
    number_field: Entity<InputState>,
    number_setting: Option<&'static str>,
    tree_info: file_tree::TreeInfo,
    history_preferences_changed: bool,
    git_identity: Option<[String; 3]>,
    identity_request: u64,
    settings_return_page: Page,
    bookmark_previews: Option<bookmarks::Previews>,
    candidate_query: Entity<InputState>,
    outline_query: Entity<InputState>,
    shortcut_query: Entity<InputState>,
    file_find: Entity<InputState>,
    folding: folding::Folding,
    words: words::Words,
    file_find_visible: bool,
    file_regex: bool,
    file_word: bool,
    matches: find::Matches,
    shortcut_changed_only: bool,
    recording_action: Option<String>,
    pending_shortcut: Option<String>,
    content: String,
    original: String,
    old_text: String,
    raw_patch: Vec<u8>,
    rows: Arc<Vec<DiffRow>>,
    diff_scroll: UniformListScrollHandle,
    display: diff::Display,
    review: alula_code::DiffReview,
    change_index: usize,
    unified: bool,
    soft_wrap: bool,
    editing_conflict: bool,
    timeline: timeline::Timeline,
    log_query: Entity<InputState>,
    history: Vec<Commit>,
    history_anchor: Option<alula_core::BlameLine>,
    history_generation: u64,
    remote: remote::Transfer,
    history_more: bool,
    attribution: Option<attribution::Attribution>,
    source_changes: source_changes::Changes,
    selected_commit: Option<String>,
    search_hits: Arc<[SearchHit]>,
    recent_search: Option<search::RecentSearch>,
    search_generation: u64,
    release_memory_at: Option<Instant>,
    search_cancel: Arc<AtomicBool>,
    sender: Sender<Response>,
    receiver: Receiver<Response>,
    diff_ready: tokio::sync::mpsc::Sender<()>,
    pending_reviews: Vec<Response>,
    busy: bool,
    status: String,
    log: Vec<String>,
    toast: Option<(Instant, SharedString, bool)>,
    feedback: Option<operation_banner::Failure>,
    settings: Settings,
    shortcut_runtime: crate::shortcuts::Runtime,
    settings_store: Option<SettingsStore>,
    terminal: motion::Terminals,
    dialog: Dialog,
    _subscriptions: Vec<Subscription>,
    last_refresh: Instant,
    reading: reading::Reading,
    analysis: Arc<navigation::AnalysisCache>,
    preview: Entity<InputState>,
    branch_query: Entity<InputState>,
    overlay: Overlay,
    branch_request: u64,
    branch_index: usize,
    branch_groups: [bool; 3],
    ref_menus: branches::RefMenus,
    branch_scroll: UniformListScrollHandle,
    motion: motion::Motion,
    transfer_motion: motion::Motion,
    caret: usize,
    projects: Vec<PathBuf>,
    tab_move: Option<tabs::drag::Preview>,
    right_tabs: tabs::right::State,
    tab_titles: std::cell::RefCell<tabs::Titles>,
    project_tabs_scroll: ScrollHandle,
    file_tabs_scroll: ScrollHandle,
    #[cfg(test)]
    style_choice: Option<Vec<PathBuf>>,
    style_notice: Option<String>,
    style_warning: Option<String>,
    loaded_theme_fonts: std::collections::BTreeSet<String>,
    theme_scroll: ScrollHandle,
    theme_cursor: Option<(theme_picker::Picker, usize)>,
    #[cfg(test)]
    image_choice: Option<Option<PathBuf>>,
    #[cfg(test)]
    test_picker: Option<TestPicker>,
    pending_files: Vec<PathBuf>,
    pinned_projects: BTreeSet<PathBuf>,
    record_on_open: bool,
    worktrees: Vec<alula_core::Worktree>,
    tree_refs: Vec<alula_core::Reference>,
    tree_form: Option<worktrees::Form>,
    tree_error: Option<String>,
    parked: std::collections::HashMap<PathBuf, workbench::Project>,
    return_page: Page,

    annotations: Option<Arc<gutter::AttributionRows>>,
    file_cancel: CancellationToken,
    operation_cancel: CancellationToken,
    automatic_refresh: Option<CancellationToken>,
    index_cancel: Arc<AtomicBool>,
    text_index: Option<repository::SearchIndex>,
    index_path: Option<PathBuf>,
    listing_generation: u64,
    compared_files: Vec<PathBuf>,
    lookup: search::LookupState,
    merge: Option<merge::MergeDraft>,
    parked_merge: Option<merge::Parked>,
    saved_merges: std::collections::HashMap<PathBuf, merge::MergeDraft>,
    active_compare: Option<DiffTarget>,
    history_loading: bool,
    selected_hunks: BTreeSet<usize>,
    preview_left: Option<bool>,
    refresh_selected: bool,
    picture: Option<media::Picture>,
    preview_picture: Option<media::Picture>,
    retired_images: Vec<Arc<RenderImage>>,
    rendered: Option<media::Rendered>,
    content_loaded: bool,
    load_error: Option<String>,
    allow_close: bool,
    selected_stash: Option<String>,
    stash_prompt: Option<stashes::Confirmation>,
    reveal_stash: bool,
    index_ready: bool,
    indexing: bool,
    index_generation: u64,
    last_index: Instant,
}
impl Workspace {
    pub(crate) fn settings_store() -> Option<SettingsStore> {
        #[cfg(test)]
        let settings_store: Option<SettingsStore> = None;
        #[cfg(not(test))]
        let settings_store =
            if cfg!(debug_assertions) || std::env::args_os().any(|s| s == "--isolated-settings") {
                std::env::var_os("ALULA_TEST_SETTINGS").map(|p| SettingsStore::new(p.into()))
            } else {
                None
            }
            .or_else(|| SettingsStore::standard().ok());
        settings_store
    }
    pub fn new(initial: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_store(initial, Self::settings_store(), window, cx)
    }
    fn with_store(
        initial: Option<PathBuf>,
        settings_store: Option<SettingsStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        prompt::install(cx);
        viewport::install_scroll_filter(window, cx);
        let (sender, receiver) = mpsc::channel();
        let (diff_ready, mut wake) = tokio::sync::mpsc::channel(1);
        let (mut settings, error) = match settings_store.as_ref().map(|s| s.load()) {
            Some(Ok(v)) => (v, None),
            Some(Err(e)) => (Settings::default(), Some(e.to_string())),
            None => (Settings::default(), Some(tr("设置目录不可用").into())),
        };
        #[cfg(test)]
        {
            settings.reduced_motion = true;
        }
        let mut loaded_theme_fonts = std::collections::BTreeSet::new();
        let style_warning = settings_store.as_ref().and_then(|store| {
            markdown_style::restore_fonts(&settings, store, window, &mut loaded_theme_fonts)
        });
        let input = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        crate::shortcuts::migrate(&mut settings.shortcuts);
        let shortcut_runtime = crate::shortcuts::Runtime::new(&settings.shortcuts);
        crate::install_menus(&shortcut_runtime, cx);
        let log_query = input("", window, cx);
        let branch_query = input("", window, cx);
        let search_scope = input("", window, cx);
        let query = input("", window, cx);
        let filter = input("", window, cx);
        let changes_filter = input("", window, cx);
        let review_filter = input("", window, cx);
        let stash_filter = input("", window, cx);
        let composer = cx.new(|cx| InputState::new(window, cx).multi_line(true).rows(2));
        let form = input("", window, cx);
        let reader = Self::new_reader(window, cx);
        let reader_events = Some(Self::watch_reader(&reader, window, cx));
        let source_left = cx.new(|cx| {
            InputState::new(window, cx)
                .code_editor("text")
                .soft_wrap(false)
        });
        let source_right = cx.new(|cx| {
            InputState::new(window, cx)
                .code_editor("text")
                .soft_wrap(false)
        });
        let editor = cx.new(|cx| {
            InputState::new(window, cx)
                .code_editor("rust")
                .line_number(!settings.hide_line_numbers)
                .soft_wrap(false)
        });
        let settings_git = input("Git executable (empty = automatic)", window, cx);
        let file_find = input("", window, cx);
        let number_field = input("", window, cx);
        let settings_query = input("", window, cx);
        let candidate_query = input("", window, cx);
        let outline_query = input("", window, cx);
        let shortcut_query = input("", window, cx);
        settings_git.update(cx, |s, cx| {
            s.set_value(
                settings
                    .git_executable
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                window,
                cx,
            )
        });

        let mut subscriptions = vec![
            cx.subscribe(&candidate_query, |s, q, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) && s.reading.candidates.is_some() {
                    s.reading.filter_candidates(q.read(cx).value().as_str());
                    cx.notify();
                }
            }),
            cx.subscribe(&outline_query, |s, q, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    let query = q.read(cx).value();
                    if s.drawers.outline_filter == query {
                        return;
                    }
                    s.drawers.outline_filter = query.clone();
                    s.drawers.filter_outline(&query);
                    s.drawers
                        .outline_scroll
                        .scroll_to_item(0, ScrollStrategy::Top);
                    if query.trim().is_empty() {
                        s.drawers
                            .follow(s.reader.read(cx).cursor_position().line as usize);
                    }
                    cx.notify();
                }
            }),
            cx.subscribe_in(&number_field, window, |s, _, e, w, cx| {
                if matches!(e, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    s.finish_number(w, cx);
                }
            }),
            cx.subscribe(&settings_query, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe_in(&branch_query, window, |s, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    s.branch_request += 1;
                    s.branch_index = 0;
                    s.branch_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify()
                }
            }),
            cx.subscribe_in(&editor, window, |s, input, event: &InputEvent, _, cx| {
                if s.editing_conflict {
                    if matches!(event, InputEvent::Change) {
                        if let Some(d) = s.merge.as_mut() {
                            d.update(cx, |m, _| m.edit_document(&input.read(cx).value()));
                            if let Some(path) = &s.selected {
                                d.tokens[1].vue_snapshot(input, path, true, cx);
                            }
                        }
                        s.matches.invalidate();
                    }
                    cx.notify()
                }
            }),
            cx.subscribe_in(&shortcut_query, window, |_, _, _: &InputEvent, _, cx| {
                cx.notify()
            }),
            cx.subscribe_in(&file_find, window, |s, _, event, w, cx| match event {
                InputEvent::Change if s.file_find_visible => {
                    s.scan_matches(cx);
                    s.matches.first();
                    if s.file_find
                        .update(cx, |r, cx| r.marked_text_range(w, cx).is_none())
                    {
                        s.show_match(w, cx);
                    } else {
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { secondary } => s.find_in_file(!secondary, w, cx),
                _ => {}
            }),
            cx.subscribe_in(&query, window, |s, _, event, _, cx| {
                s.schedule_search(event, cx)
            }),
            cx.subscribe_in(&search_scope, window, |s, _, event, _, cx| {
                s.schedule_search(event, cx)
            }),
            cx.subscribe_in(&composer, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&log_query, window, |s, field, event, _, cx| {
                let text = field.read(cx).value().to_string();
                if s.history_visible()
                    && (matches!(event, InputEvent::PressEnter { .. })
                        || (matches!(event, InputEvent::Change)
                            && text.is_empty()
                            && !s.timeline.query.is_empty()))
                {
                    s.timeline.query = text.trim().to_owned();
                    s.history_anchor = None;
                    s.load_history(false, cx);
                }
            }),
            cx.subscribe_in(&changes_filter, window, |s, field, event, _, cx| {
                if matches!(event, InputEvent::Change)
                    && s.sidebar_review.query != field.read(cx).value()
                {
                    s.sidebar_review.query = field.read(cx).value();
                    s.review_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&stash_filter, window, |s, _, event, _, cx| {
                if s.page == Page::Stashes && matches!(event, InputEvent::Change) {
                    s.rebuild_review_tree(cx);
                    s.drawers
                        .stash_files_scroll
                        .scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&review_filter, window, |s, field, event, _, cx| {
                // Setting the field during a project switch also emits Change.
                // Only a new filter should scroll this project's files to the top.
                if matches!(event, InputEvent::Change)
                    && s.comparison.filter != field.read(cx).value()
                {
                    s.comparison.filter = field.read(cx).value();
                    s.rebuild_review_tree(cx);
                    s.review_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&filter, window, |this, field, event, _, cx| {
                // Restoring the filter must not scroll the tree back to its first match.
                if matches!(event, InputEvent::Change)
                    && this.reading.tree_filter != field.read(cx).value()
                {
                    this.reading.tree_filter = field.read(cx).value();
                    this.filter_cursor = None;
                    this.rebuild_tree(cx);
                    if let Some(i) = this.filter_cursor {
                        this.reading
                            .tree_scroll
                            .scroll_to_item(i, ScrollStrategy::Top);
                    }
                }
                if matches!(
                    event,
                    InputEvent::Change | InputEvent::Focus | InputEvent::Blur
                ) {
                    cx.notify();
                }
            }),
        ];
        let go = sdk::Tools::new(
            &settings,
            settings_store.as_ref(),
            window,
            cx,
            &mut subscriptions,
        );
        let server = go.server(&settings);
        let mut this = Self {
            ssh: Vec::new(),
            active_ssh: None,
            ssh_settings: None,
            ssh_tabs_scroll: ScrollHandle::new(),
            go,
            server,
            assistance: None,
            focus: cx.focus_handle(),
            root: None,
            repo_generation: 0,
            plain_folder: false,
            snapshot: None,
            review_repo: None,
            files: Arc::new(vec![]),
            tree: Arc::new(vec![]),
            expanded: BTreeSet::new(),
            page: Page::Code,
            primary_page: Page::Code,
            reading_expanded: false,
            session: Session::default(),
            selected: None,
            staged: false,
            source_left,
            source_right,
            reader,
            reader_events,
            source_tokens: Default::default(),
            preview_tokens: Default::default(),
            editor,
            query,
            search_scope,
            search_regex: false,
            filter,
            filter_cursor: None,
            quick: quick_open::Picker::new(window, cx),
            changes_filter,
            review_filter,
            stash_filter,
            composer,
            sidebar_review: Default::default(),
            review_scroll: UniformListScrollHandle::new(),
            drawers: Default::default(),
            history_focus: cx.focus_handle(),
            comparison: Default::default(),
            tools: Default::default(),
            viewport: Default::default(),
            last_fetch: Instant::now(),
            remote_check_pending: false,
            remote_check: None,
            form,
            form_subscription: None,
            external_opens: None,
            palette: None,
            color_input: input("#RRGGBB", window, cx),
            scheme_draft: Default::default(),
            color_scope: "global",
            applied_scope: "global",
            color_item: [0, 1],
            settings_git,
            settings_section: settings::Section::General,
            settings_save_error: None,
            about_started: cx.background_executor().now(),
            updates: Default::default(),
            changelog: Default::default(),
            settings_query,
            number_field,
            number_setting: None,
            tree_info: Default::default(),
            history_preferences_changed: false,
            git_identity: None,
            identity_request: 0,
            settings_return_page: Page::Code,
            bookmark_previews: None,
            candidate_query,
            outline_query,
            shortcut_query,
            file_find,
            folding: Default::default(),
            words: Default::default(),
            file_find_visible: false,
            file_regex: false,
            file_word: false,
            matches: Default::default(),
            shortcut_changed_only: false,
            recording_action: None,
            pending_shortcut: None,
            content: String::new(),
            original: String::new(),
            old_text: String::new(),
            raw_patch: vec![],
            rows: Arc::new(vec![]),
            diff_scroll: UniformListScrollHandle::new(),
            display: Default::default(),
            review: Default::default(),
            change_index: 0,
            unified: settings.unified_diff,
            soft_wrap: false,
            editing_conflict: false,
            log_query,
            timeline: Default::default(),
            history: vec![],
            history_anchor: None,
            history_generation: 0,
            remote: Default::default(),
            history_more: false,
            attribution: None,
            source_changes: Default::default(),
            selected_commit: None,
            search_hits: Arc::default(),
            recent_search: None,
            search_generation: 0,
            release_memory_at: None,
            search_cancel: Arc::new(AtomicBool::new(false)),
            sender,
            receiver,
            diff_ready,
            pending_reviews: vec![],
            busy: false,
            status: error.unwrap_or_else(|| tr("未打开项目").into()),
            log: vec![],
            toast: None,
            feedback: None,
            shortcut_runtime,
            motion: motion::Motion::new(!settings.sidebar_collapsed),
            transfer_motion: motion::Motion::new(!settings.transfer_sidebar_collapsed),
            caret: 0,
            settings,
            settings_store,
            terminal: Default::default(),
            dialog: Dialog::None,
            _subscriptions: subscriptions,
            last_refresh: Instant::now(),
            reading: Default::default(),
            analysis: Default::default(),
            preview: Self::new_preview(window, cx),
            branch_query,
            overlay: Overlay::None,
            branch_request: 0,
            branch_index: 0,
            branch_groups: [true; 3],
            ref_menus: Default::default(),
            branch_scroll: UniformListScrollHandle::new(),
            projects: vec![],
            tab_move: None,
            right_tabs: Default::default(),
            tab_titles: Default::default(),
            project_tabs_scroll: ScrollHandle::new(),
            file_tabs_scroll: ScrollHandle::new(),
            #[cfg(test)]
            style_choice: None,
            style_notice: None,
            style_warning,
            loaded_theme_fonts,
            theme_scroll: ScrollHandle::new(),
            theme_cursor: None,
            #[cfg(test)]
            image_choice: None,
            #[cfg(test)]
            test_picker: None,
            pending_files: vec![],
            pinned_projects: BTreeSet::new(),
            record_on_open: false,
            worktrees: vec![],
            tree_refs: vec![],
            tree_form: None,
            tree_error: None,
            parked: Default::default(),
            return_page: Page::Code,
            annotations: None,
            file_cancel: CancellationToken::default(),
            operation_cancel: CancellationToken::default(),
            automatic_refresh: None,
            index_cancel: Arc::new(AtomicBool::new(false)),
            text_index: None,
            index_path: None,
            listing_generation: 0,
            compared_files: vec![],
            lookup: Default::default(),
            merge: None,
            parked_merge: None,
            saved_merges: Default::default(),
            active_compare: None,
            history_loading: false,
            selected_hunks: BTreeSet::new(),
            preview_left: None,
            refresh_selected: false,
            picture: None,
            preview_picture: None,
            retired_images: vec![],
            rendered: None,
            content_loaded: false,
            load_error: None,
            allow_close: false,
            selected_stash: None,
            stash_prompt: None,
            reveal_stash: false,
            index_ready: false,
            indexing: false,
            index_generation: 0,
            last_index: Instant::now(),
        };
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            if prompt::active(window, cx).is_some() {
                return false;
            }
            weak.update(cx, |s, cx| {
                if s.allow_close || (!s.settings.confirm_close && !s.needs_exit_confirmation(cx)) {
                    s.stop_tasks(window, cx);
                    s.allow_close = true;
                    true
                } else {
                    s.confirm_quit(window, cx);
                    false
                }
            })
            .unwrap_or(true)
        });
        // System/application quit can bypass the window close callback.
        this._subscriptions.push(cx.on_app_quit(|s, cx| {
            if !s.allow_close {
                s.checkpoint(cx);
            }
            async {}
        }));
        let weak_keys = cx.weak_entity();
        this._subscriptions
            .push(cx.intercept_keystrokes(move |event, window, cx| {
                if let Some(dialog) = prompt::active(window, cx) {
                    dialog.update(cx, |s, cx| s.key(&event.keystroke, window, cx));
                } else {
                    let _ = weak_keys.update(cx, |s, cx| {
                        s.clear_symbol_hover(cx);
                        if s.changelog.active() {
                            s.changelog_key(event, window, cx)
                        } else if s.current_ssh().is_some() {
                            s.ssh_key(event, window, cx)
                        } else {
                            s.shortcut_key(event, window, cx)
                        }
                    });
                }
            }));
        this._subscriptions
            .push(cx.observe_window_activation(window, |s, w, cx| {
                if !w.is_window_active() {
                    s.clear_symbol_hover(cx);
                    s.reset_right_tabs(cx);
                }
            }));
        this._subscriptions
            .push(cx.observe_window_appearance(window, |s, w, cx| {
                let mode = cx.theme().mode;
                s.apply_theme(w, cx);
                if mode != cx.theme().mode {
                    s.clear_color_input(w, cx);
                }
                cx.notify();
            }));
        this.refresh_placeholders(window, cx);
        this.apply_theme(window, cx);
        if this.settings.restore_reading {
            this.projects = this
                .settings
                .workspace
                .iter()
                .map(|p| p.root.clone())
                .filter(|p| p.is_absolute() && p.is_dir())
                .take(30)
                .collect();
            this.pinned_projects = this
                .settings
                .workspace
                .iter()
                .filter(|p| p.pinned && this.projects.contains(&p.root))
                .map(|p| p.root.clone())
                .collect();
            this.projects
                .sort_by_key(|p| !this.pinned_projects.contains(p));
        }
        let explicit = initial.is_some();
        let path = initial
            .or_else(|| {
                this.settings
                    .active_project
                    .clone()
                    .filter(|p| this.projects.contains(p))
            })
            .or_else(|| {
                this.settings
                    .recent_projects
                    .iter()
                    .find(|p| this.projects.contains(p))
                    .cloned()
            })
            .or_else(|| this.projects.first().cloned());
        if let Some(path) = path {
            if explicit {
                this.open_paths(&[path], window, cx);
            } else {
                this.load_project(path, false, Some(window), cx);
            }
        }
        // Coalesce worker wake-ups while preserving FIFO response order.
        cx.spawn_in(window, async move |weak, cx| {
            while wake.recv().await.is_some() {
                if weak.update_in(cx, |s, w, cx| s.poll(w, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(window, async |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                if weak
                    .update_in(cx, |this, window, cx| this.poll(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        this
    }
    fn apply_theme(&self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = match self.settings.theme {
            alula_platform::Theme::Light => ThemeMode::Light,
            alula_platform::Theme::Dark => ThemeMode::Dark,
            _ => match window.appearance() {
                WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeMode::Light,
                _ => ThemeMode::Dark,
            },
        };
        Theme::change(mode, Some(window), cx);
        let theme = Theme::global_mut(cx);
        crate::palette::apply_settings(theme, &self.settings);
        colors::apply(theme, &self.settings, self.scope());
        theme.font_size = px(self.settings.ui_size.clamp(13, 19) as f32);
        theme.font_family = self
            .settings
            .ui_font
            .clone()
            .unwrap_or_else(|| ".SystemUIFont".into())
            .into();
        theme.mono_font_size = px(self.settings.font_size);
        theme.mono_font_family = self
            .settings
            .font_family
            .clone()
            .filter(|s| !s.is_empty() && s != "monospace")
            .unwrap_or_else(|| {
                if cfg!(target_os = "macos") {
                    "Menlo".into()
                } else {
                    "Consolas".into()
                }
            })
            .into();
        crate::terminal_ui::configure(&self.settings, cx);
    }
    fn refresh_placeholders(&self, w: &mut Window, cx: &mut Context<Self>) {
        for (input, label) in [
            (&self.log_query, tr("作者、内容或提交号")),
            (&self.branch_query, tr("搜索本地分支 / 远程分支 / 标签")),
            (&self.search_scope, tr("文件范围  *.go, !vendor/")),
            (&self.query, tr("文件名、绝对或相对路径:行号、代码或符号…")),
            (&self.filter, tr("按文件名或路径查找")),
            (&self.changes_filter, tr("搜索文件路径")),
            (&self.stash_filter, tr("搜索文件路径")),
            (&self.review_filter, tr("搜索文件路径")),
            (&self.file_find, tr("文件内查找")),
            (&self.number_field, tr("数值")),
            (&self.settings_query, tr("搜索设置")),
            (&self.candidate_query, tr("筛选文件或代码")),
            (&self.outline_query, tr("筛选大纲")),
            (&self.shortcut_query, tr("搜索动作或快捷键")),
            (&self.composer, tr("概括本次提交…")),
        ] {
            input.update(cx, |i, cx| i.set_placeholder(label, w, cx));
        }
    }

    fn save_settings(&mut self) {
        self.shortcut_runtime = crate::shortcuts::Runtime::new(&self.settings.shortcuts);
        self.settings_save_error = self
            .settings_store
            .as_ref()
            .and_then(|store| store.save(&self.settings).err())
            .map(|e| tf!("无法保存设置 · {e}", "Can’t save settings · {e}"));
        if self.page != Page::Settings
            && let Some(error) = &self.settings_save_error
        {
            self.status.clone_from(error);
        }
    }
}
impl Workspace {
    fn nav(&mut self, page: Page, cx: &mut Context<Self>) {
        self.nav_with_review(page, None, cx);
    }

    fn nav_with_review(&mut self, page: Page, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if self.plain_folder && !matches!(page, Page::Code | Page::Settings) {
            return;
        }
        if page == Page::Changes && self.parked_merge.is_some() {
            self.resume_merge(cx);
            return;
        }
        if page == Page::Code && self.editing_conflict && self.page == Page::Changes {
            if let Some(path) = self.session.current().or_else(|| self.selected.clone()) {
                self.open_merge_tab(path, None, cx);
            }
            return;
        }
        if page == self.page {
            return;
        }
        self.close_source_change(cx);
        self.tools.menu = None;
        self.dismiss_search(cx);
        if self.overlay == Overlay::SourceReview {
            self.tools.review = None;
            self.overlay = Overlay::None;
        }
        self.theme_cursor = None;
        self.palette = None;
        if page == Page::Settings {
            self.cancel_navigation(cx);
            self.remember_position(cx);
            if self.page != Page::Settings {
                self.settings_return_page = self.page;
            }
            if self.ssh_settings.is_none() {
                self.terminal.maximized = false;
            }
            if self.settings_section == settings::Section::Languages {
                self.detect_tools(cx);
            }
            if self.settings_section == settings::Section::Git {
                self.read_git_identity(cx);
            }
            self.page = page;
            cx.notify();
            return;
        }
        if self.page == Page::Settings && page == self.settings_return_page {
            self.page = page;
            self.schedule_preload(cx);
            if std::mem::take(&mut self.history_preferences_changed) && self.history_visible() {
                self.load_history(false, cx);
            }
            if page == Page::Code
                && (self.settings.outline_open
                    || (self.sticky_enabled() && self.drawers.outline.is_empty()))
            {
                self.refresh_outline();
            }
            cx.notify();
            return;
        }
        if !self.park_source(cx) {
            cx.notify();
            return;
        }
        self.remember_position(cx);
        if self.page == Page::Code {
            // Any new Git destination supersedes the previous sidebar visit.
            self.drawers.git_return = None;
            self.session.clear_review_origin();
        }
        if self.page == Page::Changes && matches!(page, Page::Code | Page::Stashes) {
            self.remember_working_diff();
        }
        self.remember_comparison();
        let keep_history = self.history_visible()
            && (page == Page::Stashes || self.page == Page::Stashes && page == Page::Changes);
        if page == Page::Stashes && self.page == Page::Changes {
            self.drawers.changes_path = self.selected.clone();
        }
        if page != Page::History && self.history_visible() && !keep_history {
            self.history_generation += 1;
            self.history_loading = false;
        }
        self.drawers.browsing = keep_history;
        if self.page == Page::History {
            self.remember_history();
        }
        self.reading.invalidate();
        self.overlay = Overlay::None;
        if matches!(page, Page::Compare | Page::History | Page::Stashes)
            && matches!(self.page, Page::Code | Page::Changes)
        {
            self.return_page = self.page
        }
        self.file_cancel.cancel();
        self.listing_generation += 1;
        if let Some(p) = self.selected.clone() {
            self.session.request(p);
        }
        if self.page == Page::Stashes {
            // The drawer keeps its own selection. Its read-only file list must
            // not supply a path or loading state to the next Git view.
            self.selected = None;
            self.compared_files.clear();
            self.comparison.tree = Arc::default();
            self.comparison.loading = false;
            self.comparison.error = None;
        }
        if self.page != page {
            self.reading_expanded = false;
        }
        self.page = page;
        self.tools.editing = false;
        self.tools.blame_seq += 1;
        self.drawers.clear_outline();
        self.attribution = None;
        if page != Page::History {
            self.history_anchor = None;
        }
        if matches!(
            page,
            Page::Code | Page::Changes | Page::Compare | Page::History | Page::Stashes
        ) {
            self.primary_page = page;
        }
        self.editing_conflict = false;
        if matches!(page, Page::Stashes | Page::Changes)
            && self.settings.history_open
            && !keep_history
        {
            self.open_drawer(false, true, cx);
        }
        match page {
            Page::Stashes => self.resume_stash(cx),
            Page::History => {
                self.selected = None;
                self.unload_document();
                self.enter_history(window, cx)
            }
            Page::Code => {
                self.selected = self.session.current();
                if let Some(p) = self.selected.clone() {
                    self.load_source(p, cx)
                } else {
                    self.unload_document();
                }
            }
            Page::Compare => {
                if !window.is_some_and(|w| self.resume_ready_review(w, cx)) {
                    self.load_changed_files(cx);
                }
            }
            Page::Changes => {
                if let Some(p) = self.drawers.changes_path.take() {
                    self.selected = Some(p)
                }
                self.select_change(cx)
            }
            _ => {}
        }
        cx.notify();
    }
    fn select_change(&mut self, cx: &mut Context<Self>) {
        let selected = self.snapshot.as_ref().and_then(|snap| {
            snap.changes.iter().min_by_key(|c| {
                (
                    Some(&c.path) != self.selected.as_ref(),
                    !c.in_scope(self.staged),
                )
            })
        });
        if let Some(c) = selected {
            if !c.in_scope(self.staged) {
                self.staged = !self.staged;
            }
            let path = c.path.clone();
            self.load_source(path, cx)
        } else {
            self.session.invalidate();
            self.selected = None;
            self.unload_document();
            self.status = tr("当前范围没有改动").into()
        }
        cx.notify()
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.changelog.active() {
            return self.changelog_view(window, cx);
        }
        if self.current_ssh().is_some() {
            return self.ssh_view(window, cx);
        }
        if self.is_diff_view() && self.preview_left.is_none() {
            self.sync_scrolled_change();
            self.reflow_diff(cx);
        }
        if self.file_find_visible && self.matches.stale && self.page != Page::Settings {
            self.scan_matches(cx);
        }
        self.prepare_assistance(window, cx);
        let live = self.prepare_live_editor(window, cx);
        self.update_words(window, cx);
        let scope = self.scope();
        if scope != self.applied_scope {
            self.applied_scope = scope;
            let theme = Theme::global_mut(cx);
            crate::palette::apply_settings(theme, &self.settings);
            colors::apply(theme, &self.settings, scope);
        }
        let reduced = self.reduced_motion();
        self.tab_drag_frame(reduced, window, cx);
        let now = cx.background_executor().now();
        if self.overlay == Overlay::Transfer {
            self.transfer_motion.sidebar_frame(
                !self.settings.transfer_sidebar_collapsed,
                reduced,
                now,
                window,
            );
        }
        let sidebar_visible = self.sidebar_visible();
        self.update_bookmark_previews(sidebar_visible, cx);
        self.motion
            .tab_frame(self.sidebar_tab(), reduced || !sidebar_visible, now, window);
        self.motion.terminal_frame(
            self.terminal.visible && self.terminal.is_some() && !self.reading_expanded,
            reduced,
            now,
            window,
        );
        self.drawers
            .frame(self.history_visible(), &self.settings, reduced, window, cx);
        self.motion
            .frame(sidebar_visible, self.reading_expanded, reduced, now, window);
        self.right_tabs_frame(reduced, window, cx);
        let (git_sheet, git_dialog) =
            self.git_layers(reduced || self.page == Page::Settings, window, cx);
        if self.page == Page::Settings {
            let settings = self.settings_view(window, cx);
            let content = if self.ssh_settings.is_some() {
                settings
            } else {
                self.with_terminal(settings, window, cx)
            };
            return div()
                .flex()
                .flex_col()
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .font_family(cx.theme().font_family.clone())
                .text_sm()
                .size_full()
                .track_focus(&self.focus)
                .on_action(cx.listener(|s, _: &Quit, w, cx| {
                    cx.stop_propagation();
                    s.confirm_quit(w, cx)
                }))
                .on_drop(
                    cx.listener(|s, paths: &ExternalPaths, w, cx| {
                        s.open_paths(paths.paths(), w, cx)
                    }),
                )
                .on_action(cx.listener(|s, _: &OpenSsh, w, cx| s.open_ssh(w, cx)))
                .on_action(cx.listener(|s, _: &OpenRepository, w, cx| s.choose_repository(w, cx)))
                .on_action(cx.listener(|s, _: &OpenPath, w, cx| s.show_path_dialog(w, cx)))
                .when(self.ssh_settings.is_none(), |d| {
                    d.on_action(cx.listener(|s, _: &QuickOpen, w, cx| s.show_quick_open(w, cx)))
                        .on_action(cx.listener(|s, _: &Refresh, _, cx| s.refresh(cx)))
                })
                .on_action(cx.listener(|_, _: &ShowSettings, _, _| {}))
                .on_action(cx.listener(|s, _: &ToggleTerminal, w, cx| s.toggle_terminal(w, cx)))
                .relative()
                .child(self.toolbar(window, cx))
                .child(div().flex_1().min_h_0().child(content))
                .when(self.toast.is_some(), |d| {
                    d.children(self.feedback_toast(window, cx))
                })
                .when(
                    matches!(self.dialog, Dialog::OpenPath | Dialog::SaveScheme(_)),
                    |d| d.child(self.dialog_view(cx)),
                )
                .when(self.recording_action.is_some(), |d| {
                    d.child(self.shortcut_dialog(cx))
                })
                .into_any_element();
        }
        let body = match self.page {
            Page::Settings => self.settings_view(window, cx),
            _ => div()
                .flex()
                .flex_col()
                .size_full()
                .when(self.page == Page::Compare, |d| {
                    d.child(self.compare_toolbar(cx))
                })
                .child(div().min_h_0().flex_1().child(self.split(
                    self.file_list(cx),
                    self.content_panel(live, cx),
                    cx,
                )))
                .into_any_element(),
        };
        let workspace = self.with_terminal(body, window, cx);
        let document = self.page == Page::Code && self.selected.is_some();
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .on_drop(
                cx.listener(|s, paths: &ExternalPaths, w, cx| s.open_paths(paths.paths(), w, cx)),
            )
            .on_drop(
                cx.listener(|s, file: &tabs::TreeFile, w, cx| s.drop_tree_file(file, false, w, cx)),
            )
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, w, cx| {
                s.update_symbol_hover(w.mouse_position(), e.modifiers, cx);
                w.refresh();
            }))
            .on_any_mouse_down(cx.listener(|s, _, _, cx| {
                if s.reading.notice.take().is_some() {
                    cx.notify()
                }
            }))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .text_sm()
            .track_focus(&self.focus)
            .on_action(cx.listener(|s, _: &Quit, w, cx| {
                cx.stop_propagation();
                s.confirm_quit(w, cx)
            }))
            .on_action(cx.listener(|s, _: &OpenSsh, w, cx| s.open_ssh(w, cx)))
            .on_action(cx.listener(|s, _: &OpenRepository, w, cx| s.choose_repository(w, cx)))
            .on_action(cx.listener(|s, _: &OpenPath, w, cx| s.show_path_dialog(w, cx)))
            .on_action(cx.listener(|s, _: &Refresh, _, cx| s.refresh(cx)))
            .on_action(
                cx.listener(|s, _: &NavigateBack, w, cx| s.navigation_command("back", w, cx)),
            )
            .on_action(
                cx.listener(|s, _: &NavigateForward, w, cx| s.navigation_command("forward", w, cx)),
            )
            .on_action(
                cx.listener(|s, _: &GoDeclaration, w, cx| {
                    s.navigation_command("declaration", w, cx)
                }),
            )
            .on_action(cx.listener(|s, _: &GoImplementation, w, cx| {
                s.navigation_command("implementation", w, cx)
            }))
            .on_action(
                cx.listener(|s, _: &FindReferences, w, cx| {
                    s.navigation_command("references", w, cx)
                }),
            )
            .on_action(cx.listener(|s, _: &GoLine, w, cx| s.navigation_command("goLine", w, cx)))
            .on_action(cx.listener(|s, _: &QuickOpen, w, cx| s.show_quick_open(w, cx)))
            .on_action(cx.listener(|s, _: &SearchProject, w, cx| {
                s.show_overlay(Overlay::Search, w, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &ToggleTerminal, w, cx| s.toggle_terminal(w, cx)))
            .on_action(cx.listener(|s, _: &ShowSettings, _, cx| {
                s.nav(Page::Settings, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|s, _: &Fetch, _, cx| {
                s.operation(tr("获取"), |r| r.fetch().map(|_| ()), cx)
            }))
            .on_action(cx.listener(|s, _: &Pull, w, cx| s.start_transfer(Direction::Pull, w, cx)))
            .on_action(cx.listener(|s, _: &Push, w, cx| s.start_transfer(Direction::Push, w, cx)))
            .on_action(
                cx.listener(|s, _: &ManageBranches, w, cx| {
                    s.show_overlay(Overlay::Branches, w, cx)
                }),
            )
            .on_action(cx.listener(|s, _: &ManageStashes, _, cx| s.show_stashes(cx)))
            .on_action(cx.listener(|s, _: &NewCommit, w, cx| s.open_commit(w, cx)))
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if e.dragging() {
                    s.drag_drawer(e.position.y, false, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, _, cx| s.drag_drawer(e.position.y, true, cx)),
            )
            .when(
                !self.reading_expanded || (cfg!(target_os = "macos") && !window.is_fullscreen()),
                |d| d.child(self.toolbar(window, cx)),
            )
            .children(self.update_notice(false, cx))
            .children(self.failure_banner(cx))
            .children(self.conflict_banner(cx))
            .child(div().flex_1().min_h_0().child(workspace))
            .children(self.signature_bar(window, cx))
            .child(
                content::status_bar(cx)
                    .when(document, |d| d.child(self.breadcrumbs(window, cx)))
                    .child(
                        div()
                            .min_w_0()
                            .when(!document, |d| d.flex_1())
                            .when(document, |d| d.mx_2().max_w(relative(0.30)))
                            .truncate()
                            .child(if self.busy && !self.tools.saving {
                                format!("◌  {}", self.status)
                            } else if document
                                && self.tools.blame_enabled
                                && self.annotations.is_none()
                                && !self.tools.modified
                            {
                                tr("正在读取逐行作者…").into()
                            } else {
                                self.status.clone()
                            }),
                    )
                    .children(self.markdown_statistics(cx))
                    .when(
                        self.page == Page::Code
                            && self.content_loaded
                            && !self.editing_conflict
                            && self.rendered.is_none()
                            && self.picture.is_none(),
                        |d| {
                            let pos = self.reader.read(cx).cursor_position();
                            let lang = self.selected.as_deref().map(language).unwrap_or("text");
                            d.child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .gap_1()
                                    .items_center()
                                    .children(self.server_badge(cx))
                                    .child(
                                        Button::new("status-line")
                                            .debug_selector(|| "status-line".into())
                                            .xsmall()
                                            .ghost()
                                            .tooltip(tr("跳转行号"))
                                            .label(format!(
                                                "{}:{}",
                                                pos.line + 1,
                                                pos.character + 1
                                            ))
                                            .on_click(cx.listener(|s, _, w, cx| {
                                                s.show_dialog(Dialog::GoLine, w, cx)
                                            })),
                                    )
                                    .child(self.wrap_button(cx))
                                    .when(window.viewport_size().width >= px(740.), |d| {
                                        d.child(lang.to_uppercase()).child("UTF-8")
                                    })
                                    .child(
                                        content::state_button(
                                            "toggle-minimap",
                                            !self.settings.hide_minimap,
                                            cx,
                                        )
                                        .small()
                                        .icon(IconName::Map)
                                        .tooltip(if self.settings.hide_minimap {
                                            tr("显示缩略图")
                                        } else {
                                            tr("隐藏缩略图")
                                        })
                                        .on_click(
                                            cx.listener(|s, _, _, cx| {
                                                s.settings.hide_minimap = !s.settings.hide_minimap;
                                                s.save_settings();
                                                cx.notify()
                                            }),
                                        ),
                                    ),
                            )
                        },
                    )
                    .when(document, |d| d.child(self.file_controls(cx))),
            )
            .children(git_sheet)
            .when(self.overlay == Overlay::QuickOpen, |d| {
                d.child(self.quick_open_view(window, cx))
            })
            .when(self.overlay == Overlay::Search, |d| {
                d.child(self.search_view(cx))
            })
            .children(self.symbol_hover_layer(window, cx))
            .children(self.source_change_layer(cx))
            .children(self.feedback_toast(window, cx))
            .children(self.candidates_view(reduced, window, cx))
            .children(self.image_toolbar(window, cx))
            .children(self.image_panel(window, cx))
            .when_some(self.tools.menu.as_ref(), |d, m| d.child(m.layer()))
            .children(git_dialog)
            .when(self.dialog != Dialog::None && !self.dialog.is_git(), |d| {
                d.child(self.dialog_view(cx))
            })
            .into_any_element()
    }
}
impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn language(path: &Path) -> &'static str {
    alula_code::LanguageId::detect(path).editor()
}
impl Drop for Workspace {
    fn drop(&mut self) {
        self.reading.invalidate();
        self.file_cancel.cancel();
        self.stop_automatic_refresh();
        self.operation_cancel.cancel();
        self.search_cancel.store(true, Ordering::Relaxed);
        self.index_cancel.store(true, Ordering::Relaxed);
    }
}

impl Workspace {
    fn stop_tasks(&mut self, window: &Window, cx: &App) {
        self.active_ssh = None;
        self.ssh_settings = None;
        self.ssh.clear();
        if self.settings.restore_window {
            let bounds = window.window_bounds().get_bounds();
            self.settings.window.width = Some(bounds.size.width.into());
            self.settings.window.height = Some(bounds.size.height.into());
            self.save_settings();
        }
        self.remote.cancel();
        self.server = None;
        self.checkpoint(cx);
        self.attribution = None;
        self.parked.clear();
        self.reading.invalidate();
        self.file_cancel.cancel();
        self.stop_automatic_refresh();
        self.operation_cancel.cancel();
        self.search_cancel.store(true, Ordering::Relaxed);
        self.index_cancel.store(true, Ordering::Relaxed);
        self.text_index = None;
        self.terminal = Default::default();
    }
    fn needs_exit_confirmation(&self, cx: &App) -> bool {
        self.has_any_edits(cx) || self.ssh_needs_confirmation(cx)
    }
    fn ssh_needs_confirmation(&self, cx: &App) -> bool {
        self.ssh.iter().any(|b| b.read(cx).needs_confirmation(cx))
    }

    fn confirm_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if prompt::active(window, cx).is_some() {
            return;
        }
        if !self.settings.confirm_close && !self.needs_exit_confirmation(cx) {
            self.stop_tasks(window, cx);
            self.allow_close = true;
            cx.quit();
            return;
        }
        self.tools.save_prompt = true;
        let answer = prompt::ask(
            window,
            PromptLevel::Critical,
            tr("退出 Alula？"),
            if self.ssh_needs_confirmation(cx) {
                Some(tr("退出会中断远程任务并丢弃所有未保存的编辑。"))
            } else {
                self.has_any_edits(cx)
                    .then_some(tr("退出将丢失未保存的文件或合并编辑。"))
            },
            &[tr("取消"), tr("退出")],
            cx,
        );
        cx.spawn_in(window, async move |weak, cx| {
            let quit = answer.await == Ok(1);
            let _ = weak.update_in(cx, |s, window, cx| {
                s.tools.save_prompt = false;
                if quit {
                    s.stop_tasks(window, cx);
                    s.allow_close = true;
                    cx.quit();
                }
            });
        })
        .detach();
    }
}

// Keep label size and padding relative to the UI font. Icon-only buttons
// retain their own hit areas, independent of the text button styles.
fn text_button(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .xsmall()
        .rounded(ButtonRounded::Small)
        .h(rems(1.375))
        .min_h(px(20.))
        .px_2()
}

fn action_button(id: impl Into<ElementId>) -> Button {
    text_button(id).h_6().min_h(px(24.))
}

fn popover_card(cx: &App) -> Div {
    use gpui_component::StyledExt;
    div().popover_style(cx)
}

fn refresh_icon() -> gpui_component::Icon {
    gpui_component::Icon::default().path("icons/alula-refresh.svg")
}

fn compare_icon() -> gpui_component::Icon {
    gpui_component::Icon::default().path("icons/alula-compare.svg")
}

fn ssh_host_icon() -> gpui_component::Icon {
    gpui_component::Icon::default().path("icons/alula-server.svg")
}
impl Workspace {
    fn return_button(&self, cx: &mut Context<Self>) -> Button {
        text_button("return-main")
            .debug_selector(|| "return-main".into())
            .label(if self.return_page == Page::Changes {
                tr("←  返回改动")
            } else {
                tr("←  返回代码")
            })
            .ghost()
            .on_click(cx.listener(|s, _, _, cx| s.nav(s.return_page, cx)))
    }
}
