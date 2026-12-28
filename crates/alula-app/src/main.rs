use alula_platform::i18n::tr;
use alula_platform::tf;
mod crash;
#[cfg(target_os = "macos")]
#[path = "bin/alula-index.rs"]
mod index_worker;
mod palette;
mod session;
mod shortcuts;
mod tabs;
mod terminal_ui;
mod ui;

use gpui::*;
use gpui_component::{Root, Theme, ThemeMode};
use gpui_component_assets::Assets;
struct AppAssets;
impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        let bytes: &'static [u8] = match path {
            "icons/alula-image.svg" => include_bytes!("image.svg"),
            "icons/alula-table.svg" => include_bytes!("table.svg"),
            "icons/alula-refresh.svg" => include_bytes!("refresh.svg"),
            "icons/alula-compare.svg" => include_bytes!("compare.svg"),
            "icons/alula-edit.svg" => include_bytes!("edit.svg"),
            "icons/alula-pin.svg" => include_bytes!("pin.svg"),
            "icons/alula-left.svg" => include_bytes!("left.svg"),
            "icons/alula-center.svg" => include_bytes!("center.svg"),
            "icons/alula-right.svg" => include_bytes!("right.svg"),
            "icons/alula-trash.svg" => include_bytes!("trash.svg"),
            _ => return Assets.load(path),
        };
        Ok(Some(std::borrow::Cow::Borrowed(bytes)))
    }
    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Assets.list(path)
    }
}
use ui::{OpenRepository, Quit, Refresh, SearchProject, ShowSettings, ToggleTerminal, Workspace};

fn window_options(bounds: Bounds<Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // Keep display moves available in the macOS Window menu and zoom button.
        is_movable: true,
        titlebar: Some(TitlebarOptions {
            title: Some("Alula".into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: cfg!(target_os = "macos").then_some(point(px(13.), px(15.))),
        }),
        window_min_size: Some(size(px(1000.), px(640.))),
        ..Default::default()
    }
}

#[cfg(any(target_os = "macos", not(test)))]
fn window_menu() -> &'static std::ffi::CStr {
    if alula_platform::i18n::english() {
        c"Window"
    } else {
        c"窗口"
    }
}

// Show the live shortcut labels without registering a second set of global
// key bindings that would also intercept editing and terminal shortcuts.
fn install_menus(keys: &shortcuts::Runtime, cx: &App) {
    cx.set_menus(application_menus(keys));
    // GPUI only registers an English "Window" menu with AppKit. Reattach
    // the localized menu whenever changing shortcuts replaces the menu bar.
    #[cfg(not(test))]
    alula_platform::desktop::install_window_menu(window_menu(), keys.resolve("cmd-m").is_none());
}

fn application_menus(keys: &shortcuts::Runtime) -> Vec<Menu> {
    vec![
        Menu {
            name: "Alula".into(),
            items: vec![
                MenuItem::action(tr("设置…"), ShowSettings),
                MenuItem::separator(),
                MenuItem::action(tr("退出 Alula"), Quit),
            ],
        },
        Menu {
            name: tr("文件").into(),
            items: vec![
                MenuItem::action(tr("打开文件夹或文件…"), OpenRepository),
                MenuItem::action(
                    keys.open_path_shortcut().map_or_else(
                        || tr("指定项目或文件路径…").to_string(),
                        |key| {
                            tf!(
                                "指定项目或文件路径…   {}",
                                "Open Project or File by Path…   {}",
                                shortcuts::label(key)
                            )
                        },
                    ),
                    ui::OpenPath,
                ),
                MenuItem::action(keys.hint("quickOpen", tr("快速打开文件…")), ui::QuickOpen),
                MenuItem::action(tr("刷新"), Refresh),
            ],
        },
        Menu {
            name: tr("导航").into(),
            items: vec![
                MenuItem::action(keys.hint("back", tr("后退")), ui::NavigateBack),
                MenuItem::action(keys.hint("forward", tr("前进")), ui::NavigateForward),
                MenuItem::separator(),
                MenuItem::action(
                    keys.hint("declaration", tr("跳转到声明")),
                    ui::GoDeclaration,
                ),
                MenuItem::action(
                    keys.hint("implementation", tr("跳转到实现")),
                    ui::GoImplementation,
                ),
                MenuItem::action(keys.hint("references", tr("查找引用")), ui::FindReferences),
                MenuItem::action(keys.hint("goLine", tr("跳转行号…")), ui::GoLine),
                MenuItem::separator(),
                MenuItem::action(keys.hint("search", tr("搜索项目代码")), SearchProject),
                MenuItem::action(keys.hint("terminal", tr("打开终端")), ToggleTerminal),
            ],
        },
        #[cfg(target_os = "macos")]
        Menu {
            name: window_menu().to_str().unwrap().into(),
            items: vec![], // AppKit supplies and validates the window commands.
        },
    ]
}

fn main() {
    crash::install();
    // The signed bundle has two entry points into the same binary. current_exe()
    // resolves symlinks, so use the invoked name, before touching GPUI or settings.
    #[cfg(target_os = "macos")]
    if std::env::args_os()
        .next()
        .is_some_and(|arg| std::path::Path::new(&arg).ends_with("alula-index"))
    {
        return index_worker::main();
    }
    let initial = std::env::args_os()
        .skip(1)
        .find(|s| !s.to_string_lossy().starts_with("--"))
        .map(std::path::PathBuf::from);
    let smoke = std::env::args().any(|s| s == "--smoke-test");
    // AppKit may deliver openURLs before the first window exists.
    let (send, urls) = std::sync::mpsc::channel();
    let app = Application::new().with_assets(AppAssets);
    app.on_open_urls(move |batch| {
        let _ = send.send(batch);
    });
    app.run(move |cx| {
        let startup_settings = Workspace::settings_store().and_then(|store| store.load().ok());
        let language = startup_settings
            .as_ref()
            .map(|p| p.ui_language)
            .unwrap_or_default();
        gpui_component::init(cx);
        gpui_component::set_locale(language.apply());
        palette::register_languages();
        Theme::change(ThemeMode::Dark, None, cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        let mut dimensions = size(px(1440.), px(920.));
        if let Some(settings) = startup_settings
            && settings.restore_window
            && let (Some(width), Some(height)) = (settings.window.width, settings.window.height)
            && let Some(display) = cx.primary_display()
        {
            let screen = display.bounds().size;
            dimensions = size(
                px(width).min(screen.width).max(px(1000.)),
                px(height).min(screen.height - px(56.)).max(px(640.)),
            );
        }
        let bounds = Bounds::centered(None, dimensions, cx);
        cx.open_window(window_options(bounds), |window, cx| {
            let view = cx.new(|cx| Workspace::new(initial, window, cx).with_external_opens(urls));
            view.read(cx).focus_handle(cx).focus(window);
            cx.new(|cx| Root::new(view, window, cx))
        })
        .expect("Unable to create desktop window");
        cx.activate(true);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        if smoke {
            cx.spawn(async |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(8))
                    .await;
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        }
    });
}
