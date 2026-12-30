mod confirmations;
mod controls;
mod documents;
mod inputs;
mod menu;
mod sidebar;
#[cfg(unix)]
mod terminal;

use super::{Browser, Modal, Prompt, PromptKind, Reply, Request, join};
use crate::ui::{
    Overlay, Workspace,
    virtual_tests::{click, poll_until, workspace},
};
use gpui::{
    AppContext, Entity, Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext, TouchPhase,
    VisualTestContext, point, px, size,
};
use gpui_component::input::InputState;
use std::fs;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

fn wait(ssh: &Entity<Browser>, win: &mut VisualTestContext) {
    let start = Instant::now();
    loop {
        win.run_until_parked();
        if win.update(|w, cx| {
            ssh.update(cx, |s, cx| {
                s.poll(w, cx);
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "{:?} {}",
                    s.busy,
                    s.error
                );
                s.busy.is_none()
            })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    win.run_until_parked()
}

fn new_tab(view: &Entity<Workspace>, win: &mut VisualTestContext) -> Entity<Browser> {
    let index = win.update(|_, cx| view.read(cx).ssh.len());
    click(win, "add-project");
    let picker = win.debug_bounds("project-picker").unwrap();
    let local = win.debug_bounds("add-repository").unwrap();
    let remote = win.debug_bounds("open-ssh").unwrap();
    assert!(picker.contains(&remote.center()));
    assert!(local.right() <= remote.left());
    assert!(remote.top() <= local.center().y && remote.bottom() >= local.center().y);
    click(win, "open-ssh");
    win.run_until_parked();
    let toolbar = win.debug_bounds("workspace-toolbar").unwrap();
    let plus = win.debug_bounds("add-project").unwrap();
    let strip = win.update(|_, cx| view.read(cx).ssh_tabs_scroll.bounds());
    let left = win.update(|_, cx| {
        let s = view.read(cx);
        (!s.projects.is_empty()).then(|| s.project_tabs_scroll.bounds())
    });
    let local = left.unwrap_or_else(|| win.debug_bounds("ssh-local").unwrap());
    assert!(local.right() <= strip.left());
    assert!(strip.right() <= plus.left() && plus.left() - strip.right() <= px(8.));
    assert!(toolbar.contains(&plus.center()) && toolbar.right() >= plus.right());
    assert!(strip.top() <= plus.center().y && plus.center().y <= strip.bottom());
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::None);
        assert_eq!(s.ssh.len(), index + 1);
        assert_eq!(s.active_ssh, Some(index));
        s.ssh[index].clone()
    })
}

const FIXTURE_HOST: &str = "HostName example.invalid\nUser developer\nPort 2207";
const FIXTURE_ENDPOINT: &str = "developer@example.invalid:2207";

fn assert_footer(view: &Entity<Workspace>, win: &mut VisualTestContext, expected: &str) {
    win.run_until_parked();
    let (viewport, online, has_file, sidebar, error) = win.update(|w, cx| {
        let browser = view.read(cx).current_ssh().unwrap().read(cx);
        assert_eq!(browser.state.endpoint().as_deref(), Some(expected));
        (
            w.viewport_size(),
            browser.online(),
            !browser.documents.is_empty(),
            !browser.sidebar_hidden,
            !browser.error.is_empty(),
        )
    });
    let footer = win.debug_bounds("ssh-footer").unwrap();
    assert_eq!(footer.left(), px(0.));
    assert_eq!(footer.right(), viewport.width);
    assert_eq!(footer.bottom(), viewport.height);
    if !error {
        assert_eq!(footer.size.height, px(28.));
    }
    // GPUI can retain bounds of hidden elements from previous frames.
    // Check only the controls expected in the active session.
    for (id, visible) in [("ssh-sidebar", sidebar), ("ssh-editor", has_file)] {
        if visible {
            let content = win.debug_bounds(id).unwrap();
            assert!(content.bottom() <= footer.top(), "{id} overlaps footer");
        }
    }

    let connection = win.debug_bounds("ssh-connection-status").unwrap();
    let endpoint = win.debug_bounds("ssh-endpoint").unwrap();
    let status = win.debug_bounds("ssh-status").unwrap();
    let mut right = footer.left();
    for item in [connection, endpoint, status] {
        assert!(item.size.width > px(0.) && item.left() >= right, "{item:?}");
        assert!(item.top() <= footer.center().y && item.bottom() >= footer.center().y);
        right = item.right();
    }
    for (id, visible) in [
        ("ssh-toggle-edit", has_file),
        ("ssh-reload", has_file),
        ("ssh-download", has_file),
        ("ssh-save", has_file),
        ("terminal", online),
        ("ssh-upload", online),
        ("ssh-reconnect", !online),
        ("ssh-end", true),
    ] {
        if visible {
            let icon = win
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("{id} missing"));
            assert!(
                icon.left() >= right && icon.right() <= footer.right(),
                "{id}: {icon:?}"
            );
            assert!(
                icon.top() >= footer.top() && icon.bottom() <= footer.bottom(),
                "{id}: {icon:?}"
            );
            assert!(icon.top() <= footer.center().y && icon.bottom() >= footer.center().y);
            assert!(
                icon.size.width >= px(16.) && icon.size.width <= px(44.),
                "{id}: {icon:?}"
            );
            right = icon.right();
        }
    }
}

fn local_server() -> Option<PathBuf> {
    [
        "/usr/libexec/sftp-server",
        "/usr/lib/openssh/sftp-server",
        "/usr/lib/ssh/sftp-server",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

fn connect_fixture(
    view: &Entity<Workspace>,
    win: &mut VisualTestContext,
    server: &Path,
    root: &Path,
    host_config: &str,
) -> (Entity<Browser>, tempfile::TempDir) {
    let ssh = new_tab(view, win);
    let config_dir = tempfile::tempdir().unwrap();
    let config = config_dir.path().join("config");
    fs::write(&config, format!("Host fixture\n{host_config}\n")).unwrap();
    win.update(|_, cx| {
        ssh.update(cx, |s, cx| {
            s.config = Some(config);
            s.test_server = Some((server.to_owned(), root.to_string_lossy().into_owned()));
            s.load_hosts(cx);
        })
    });
    wait(&ssh, win);
    let row = win.debug_bounds("ssh-host-0").unwrap();
    let sidebar = win.debug_bounds("ssh-sidebar").unwrap();
    assert!(
        row.left() >= sidebar.left() && row.right() <= sidebar.right(),
        "{row:?} / {sidebar:?}"
    );
    click(win, "ssh-host-0");
    wait(&ssh, win);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(s.online(), "{}", s.error);
        assert_eq!(s.state.dir, root.to_string_lossy());
    });
    (ssh, config_dir)
}

// GPUI's virtual platform has no open-files picker and cannot construct
// nonempty ExternalPaths. Inject just the OS payload into each test App.
enum UploadInput {
    Pick(Option<Vec<PathBuf>>),
    Drop(Vec<PathBuf>),
}
impl gpui::Global for UploadInput {}

pub(super) fn pick_files(
    options: gpui::PathPromptOptions,
    cx: &mut gpui::App,
) -> impl Future<Output = Result<anyhow::Result<Option<Vec<PathBuf>>>, ()>> + use<> {
    assert!(options.files && options.multiple && !options.directories);
    let UploadInput::Pick(paths) = cx.remove_global::<UploadInput>() else {
        panic!("unexpected file picker");
    };
    std::future::ready(Ok(Ok(paths)))
}

pub(super) fn dropped_paths(paths: &[PathBuf], cx: &mut gpui::App) -> Vec<PathBuf> {
    if paths.is_empty() && cx.has_global::<UploadInput>() {
        let UploadInput::Drop(files) = cx.remove_global::<UploadInput>() else {
            panic!("unexpected drop");
        };
        return files;
    }
    paths.to_vec()
}

fn choose_upload(win: &mut VisualTestContext, files: Option<&[PathBuf]>) {
    win.update(|_, cx| cx.set_global(UploadInput::Pick(files.map(ToOwned::to_owned))));
    click(win, "ssh-pick-files");
    win.run_until_parked();
    win.update(|_, cx| assert!(!cx.has_global::<UploadInput>()));
}

fn drop_files(win: &mut VisualTestContext, target: &'static str, files: &[PathBuf]) {
    use gpui::FileDropEvent;

    let position = win.debug_bounds(target).unwrap().center();
    win.update(|_, cx| cx.set_global(UploadInput::Drop(files.to_vec())));
    win.simulate_event(FileDropEvent::Entered {
        position,
        paths: Default::default(),
    });
    win.simulate_event(FileDropEvent::Pending { position });
    win.simulate_event(FileDropEvent::Submit { position });
    win.update(|_, cx| assert!(!cx.has_global::<UploadInput>(), "drop missed {target}"));
}

fn assert_upload(
    ssh: &Entity<Browser>,
    win: &mut VisualTestContext,
    destination: &Path,
    files: &[PathBuf],
) {
    win.run_until_parked();
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(s.busy.is_none());
        let Some(Modal::Upload { dir, paths, .. }) = &s.modal else {
            panic!("expected upload confirmation: {}", s.error);
        };
        assert_eq!(Path::new(dir), destination);
        assert_eq!(paths.as_slice(), files);
    });
    let modal = win.debug_bounds("ssh-modal").unwrap();
    for id in ["ssh-pick-files", "ssh-cancel", "ssh-submit"] {
        assert!(
            modal.contains(&win.debug_bounds(id).unwrap().center()),
            "{id}"
        );
    }
}

#[gpui::test]
fn ssh_lock_cancel_discard_save_and_conflict(cx: &mut TestAppContext) {
    use crate::ui::virtual_tests::answer_dialog;
    let Some(server) = local_server() else { return };
    let root = tempfile::tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let file = base.join("source.txt");
    let original = b"\xef\xbb\xbfirst\r\nsecond\r\n";
    fs::write(&file, original).unwrap();
    let (view, win) = workspace(cx);
    let (ssh, _config) = connect_fixture(&view, win, &server, &base, FIXTURE_HOST);
    click(win, "ssh-open-0");
    wait(&ssh, win);
    click(win, "ssh-toggle-edit");
    win.simulate_input("draft");
    win.run_until_parked();
    click(win, "ssh-toggle-edit");
    answer_dialog(win, "取消");
    win.update(|_, cx| {
        let d = &ssh.read(cx).documents[0];
        assert!(d.dirty && d.editing);
    });
    click(win, "ssh-toggle-edit");
    answer_dialog(win, "放弃修改");
    win.update(|_, cx| {
        let d = &ssh.read(cx).documents[0];
        assert!(!d.dirty && !d.editing);
        assert_eq!(d.bytes(cx), original);
    });
    click(win, "ssh-toggle-edit");
    win.simulate_input("saved");
    win.run_until_parked();
    let expected = win.update(|_, cx| ssh.read(cx).documents[0].bytes(cx));
    click(win, "ssh-toggle-edit");
    answer_dialog(win, "保存并锁定");
    wait(&ssh, win);
    assert_eq!(fs::read(&file).unwrap(), expected);
    win.update(|_, cx| {
        let d = &ssh.read(cx).documents[0];
        assert!(!d.dirty && !d.editing);
    });
    click(win, "ssh-toggle-edit");
    win.simulate_input("keep me");
    win.run_until_parked();
    fs::write(&file, "external").unwrap();
    click(win, "ssh-toggle-edit");
    answer_dialog(win, "保存并锁定");
    wait(&ssh, win);
    win.update(|_, cx| {
        let d = &ssh.read(cx).documents[0];
        assert!(d.dirty && d.editing);
        assert!(d.editor.read(cx).value().contains("keep me"));
    });
    assert_eq!(fs::read(&file).unwrap(), b"external");
}

#[gpui::test]
fn ssh_add_discover_filter_and_verify(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    win.run_until_parked();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(".ssh/config");
    let ssh = new_tab(&view, win);
    win.update(|_, cx| {
        ssh.update(cx, |s, cx| {
            s.config = Some(path.clone());
            s.load_hosts(cx);
        })
    });
    wait(&ssh, win);
    click(win, "ssh-add");
    win.simulate_input("demo");
    win.simulate_keystrokes("tab");
    win.simulate_input("dev.invalid");
    win.simulate_keystrokes("tab");
    win.simulate_input("developer");
    win.simulate_keystrokes("tab");
    win.simulate_input("2222");
    click(win, "ssh-submit");
    wait(&ssh, win);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(s.error.is_empty(), "{}", s.error);
        assert_eq!(s.state.hosts.len(), 1);
        let h = &s.state.hosts[0];
        assert_eq!(h.alias, "demo");
        assert_eq!(h.hostname, "dev.invalid");
        assert_eq!(h.user, "developer");
        assert_eq!(h.port, "2222");
    });
    assert!(fs::read_to_string(&path).unwrap().contains("Host demo"));
    click(win, "ssh-filter");
    win.simulate_input("missing");
    win.run_until_parked();
    win.update(|_, cx| assert!(ssh.read(cx).state.visible.is_empty()));
    for kind in [PromptKind::Confirm, PromptKind::Secret] {
        let (reply, answer) = mpsc::channel();
        win.update(|w, cx| {
            ssh.update(cx, |s, cx| {
                let input = cx.new(|cx| InputState::new(w, cx).masked(true));
                s.modal = Some(Modal::Login(
                    Prompt {
                        kind,
                        message: "Test (yes/no)".into(),
                        reply,
                    },
                    input,
                ));
                s.focus_current(w, cx);
                cx.notify()
            })
        });
        win.run_until_parked();
        if matches!(kind, PromptKind::Secret) {
            win.simulate_input("example");
            win.simulate_keystrokes("enter");
            assert_eq!(answer.try_recv().unwrap().unwrap(), "example");
        } else {
            win.simulate_keystrokes("enter");
            assert!(answer.try_recv().is_err());
            click(win, "ssh-submit");
            assert_eq!(answer.try_recv().unwrap().unwrap(), "yes");
        }
    }
    assert!(!fs::read_to_string(&path).unwrap().contains("example"));
    click(win, "ssh-local");
    win.update(|_, cx| assert!(view.read(cx).active_ssh.is_none()));
    click(win, "ssh-project-tab-0");
    wait(&ssh, win);
    win.update(|_, cx| assert_eq!(view.read(cx).active_ssh, Some(0)));
    click(win, "close-ssh-project-0");
    win.update(|_, cx| assert!(view.read(cx).ssh.is_empty()));
}

#[gpui::test]
fn ssh_project_tab_preserves_local_projects_and_remote_drafts(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let projects = [root.join("one"), root.join("two")];
    for dir in &projects {
        fs::create_dir(dir).unwrap();
        fs::write(dir.join("local.txt"), "local file").unwrap();
        win.update(|_, cx| view.update(cx, |s, cx| s.open(dir.clone(), cx)));
        poll_until(&view, win, |s| s.project_ready() && !s.busy);
    }
    click(win, "file-0");
    poll_until(&view, win, |s| s.content_loaded);
    let reader = win.update(|_, cx| view.read(cx).reader.clone());
    assert!(win.debug_bounds("open-ssh").is_none());
    let local_sidebar_top = win.debug_bounds("sidebar-pane").unwrap().top();
    let ssh = new_tab(&view, win);
    let add = win.debug_bounds("add-project").unwrap();
    let tab = win.debug_bounds("ssh-project-tab-0").unwrap();
    assert!(win.debug_bounds("project-1").unwrap().right() <= tab.left());
    assert!(add.left() >= tab.right());
    assert!(tab.top() <= add.center().y && tab.bottom() >= add.center().y);
    let bar = win.debug_bounds("workspace-toolbar").unwrap();
    assert!(bar.contains(&tab.center()));
    assert!(tab.contains(&win.debug_bounds("ssh-active-label-0").unwrap().center()));
    assert_eq!(
        win.debug_bounds("ssh-sidebar").unwrap().top(),
        local_sidebar_top
    );
    click(win, "sidebar-toggle");
    win.update(|_, cx| assert!(ssh.read(cx).sidebar_hidden));
    click(win, "sidebar-toggle");
    win.update(|_, cx| assert!(!ssh.read(cx).sidebar_hidden));
    win.update(|w, cx| {
        ssh.update(cx, |b, cx| {
            // Model a disconnected host with a draft, without requiring an SSH server.
            b.state.alias = "demo".into();
            b.state.hosts.push(super::Host {
                alias: b.state.alias.clone(),
                hostname: "demo.example.invalid".into(),
                port: "22".into(),
                ..Default::default()
            });
            b.open_buffer("/home/demo/local.txt".into(), Vec::new(), false, w, cx);
        });
    });
    assert_footer(&view, win, "demo.example.invalid:22");
    click(win, "ssh-toggle-edit");
    win.simulate_input("remote draft");
    win.run_until_parked();
    click(win, "project-label-1");
    win.update(|w, cx| {
        let s = view.read(cx);
        assert!(s.active_ssh.is_none() && !s.busy);
        assert_eq!(s.projects, projects);
        assert!(s.reader == reader);
        assert_eq!(s.content, "local file");
        // An earlier SFTP read may complete after switching back to local.
        let focused = w.focused(cx).unwrap();
        ssh.update(cx, |b, cx| {
            b.accept(
                Reply::Opened("/home/demo/late.txt".into(), b"more".to_vec(), false),
                w,
                cx,
            );
            assert_eq!(b.tab_label(), "SSH · demo");
        });
        assert!(focused.is_focused(w));
    });
    click(win, "ssh-project-tab-0");
    assert_footer(&view, win, "demo.example.invalid:22");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.active_ssh == Some(0) && s.ssh[0] == ssh);
        assert_eq!(ssh.read(cx).documents.len(), 2);
        assert!(ssh.read(cx).documents[0].editing);
        assert!(!ssh.read(cx).documents[1].editing);
    });
    click(win, "project-label-0");
    poll_until(&view, win, |s| {
        s.active_ssh.is_none() && !s.busy && s.root.as_ref() == Some(&projects[0])
    });
    click(win, "ssh-project-tab-0");
    click(win, "close-ssh-project-0");
    click(win, "project-label-0");
    win.update(|_, cx| assert!(view.read(cx).ssh_modal_active(cx)));
    click(win, "prompt-choice-0");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.active_ssh == Some(0) && s.ssh[0] == ssh);
        let doc = &ssh.read(cx).documents[0];
        assert!(doc.dirty);
        assert_eq!(doc.editor.read(cx).value().as_ref(), "remote draft");
    });
    click(win, "project-label-0");
    click(win, "close-ssh-project-0");
    win.update(|_, cx| assert!(view.read(cx).ssh_modal_active(cx)));
    click(win, "prompt-choice-1");
    win.run_until_parked();
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.ssh.is_empty() && s.active_ssh.is_none());
        assert_eq!(s.root.as_ref(), Some(&projects[0]));
        assert_eq!(s.projects, projects);
    });
    let reopened = new_tab(&view, win);
    win.update(|_, cx| {
        assert!(reopened != ssh);
        assert!(reopened.read(cx).documents.is_empty());
    });
    for keyboard in [true, false] {
        click(win, "add-project");
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.active_ssh == Some(0) && s.overlay == Overlay::Projects);
        });
        if keyboard {
            win.simulate_keystrokes("escape");
        } else {
            win.simulate_click(point(px(900.), px(540.)), Modifiers::default());
        }
        win.run_until_parked();
        win.update(|_, cx| {
            let s = view.read(cx);
            assert!(s.active_ssh == Some(0) && s.overlay == Overlay::None);
            assert_eq!(s.ssh.len(), 1);
            assert!(s.ssh[0] == reopened);
        });
    }
}

#[gpui::test]
fn ssh_tabs_scroll_in_one_row_and_close_independently(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    win.run_until_parked();
    let tabs: Vec<_> = (0..10).map(|_| new_tab(&view, win)).collect();
    let scroll = win.update(|_, cx| view.read(cx).ssh_tabs_scroll.clone());
    let strip = scroll.bounds();
    let plus = win.debug_bounds("add-project").unwrap();
    let toolbar = win.debug_bounds("workspace-toolbar").unwrap();
    assert!(scroll.max_offset().width > px(0.));
    let gear = win.debug_bounds("settings").unwrap();
    assert!(strip.right() <= plus.left() && plus.right() <= gear.left());
    assert!(gear.right() <= toolbar.right());
    click(win, "settings");
    click(win, "back-workspace");
    win.update(|_, cx| assert_eq!(view.read(cx).current_ssh(), Some(&tabs[9])));
    let last = win.debug_bounds("ssh-active-label-9").unwrap();
    assert!(strip.contains(&last.center()) && toolbar.contains(&last.center()));
    win.simulate_event(ScrollWheelEvent {
        position: strip.center(),
        delta: ScrollDelta::Pixels(point(px(2000.), px(0.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    let first = win.debug_bounds("ssh-project-tab-0").unwrap();
    assert!(strip.contains(&first.center()) && toolbar.contains(&first.center()));
    assert_eq!(win.debug_bounds("add-project").unwrap(), plus);
    click(win, "ssh-project-tab-1");
    win.update(|_, cx| assert_eq!(view.read(cx).active_ssh, Some(1)));
    click(win, "close-ssh-project-0");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.active_ssh, Some(0));
        assert!(s.ssh == tabs[1..]);
    });
    click(win, "close-ssh-project-0");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.active_ssh, Some(0));
        assert!(s.ssh == tabs[2..]);
    });
    click(win, "ssh-local");
    click(win, "close-ssh-project-0");
    win.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.active_ssh.is_none());
        assert!(s.ssh == tabs[3..]);
    });
}

#[gpui::test]
fn ssh_file_tabs_reveal_selected_files_without_undoing_manual_scroll(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for i in 0..8 {
        fs::write(root.join(format!("report-{i}-long-file-name.txt")), "file").unwrap();
    }
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    let scroll = win.update(|_, cx| ssh.read(cx).file_tabs_scroll.clone());
    for row in [
        "ssh-open-0",
        "ssh-open-1",
        "ssh-open-2",
        "ssh-open-3",
        "ssh-open-4",
        "ssh-open-5",
        "ssh-open-6",
        "ssh-open-7",
    ] {
        click(win, row);
        wait(&ssh, win);
    }
    let strip = scroll.bounds();
    let visible = |win: &mut VisualTestContext, id| {
        let tab = win.debug_bounds(id).unwrap();
        assert!(
            strip.left() <= tab.left() && strip.right() >= tab.right(),
            "{strip:?} {tab:?}"
        );
    };
    assert!(scroll.max_offset().width > px(0.));
    visible(win, "ssh-document-7");

    let scroll_left = |win: &mut VisualTestContext| {
        win.simulate_event(ScrollWheelEvent {
            position: strip.center(),
            delta: ScrollDelta::Pixels(point(px(2500.), px(0.))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        win.run_until_parked();
        visible(win, "ssh-document-0");
    };
    scroll_left(win);
    click(win, "ssh-local");
    click(win, "ssh-project-tab-0");
    win.run_until_parked();
    visible(win, "ssh-document-0");
    win.update(|_, cx| assert_eq!(ssh.read(cx).active, 7));
    // Selecting the already open file in the tree should reveal it again.
    click(win, "ssh-open-7");
    win.run_until_parked();
    visible(win, "ssh-document-7");
    scroll_left(win);
    win.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-w"
    } else {
        "ctrl-w"
    });
    win.run_until_parked();
    win.update(|_, cx| assert_eq!(ssh.read(cx).active, 6));
    visible(win, "ssh-document-6");
}

#[gpui::test]
fn ssh_existing_file_requires_explicit_unlock(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    let ssh = new_tab(&view, win);
    wait(&ssh, win);
    win.update(|w, cx| {
        ssh.update(cx, |s, cx| {
            s.state.alias = "demo".into();
            s.open_buffer("/plain.txt".into(), b"original".to_vec(), false, w, cx);
        });
    });
    let check = |win: &mut VisualTestContext, editing: bool| {
        win.run_until_parked();
        win.update(|w, cx| {
            use gpui::Focusable;
            let doc = &ssh.read(cx).documents[0];
            assert!(doc.editor.read(cx).focus_handle(cx).is_focused(w));
            assert_eq!(doc.editing, editing);
            assert!(!doc.readonly && !doc.dirty);
            assert_eq!(doc.editor.read(cx).value().as_ref(), "original");
        });
    };
    check(win, false);
    win.simulate_input("typed");
    check(win, false);
    win.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("pasted".into())));
    win.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-v"
    } else {
        "ctrl-v"
    });
    check(win, false);
    let toggle = &crate::shortcuts::defaults()["toggleEdit"];
    win.simulate_keystrokes(toggle);
    check(win, true);
    click(win, "ssh-toggle-edit");
    check(win, false);
    click(win, "ssh-toggle-edit");
    check(win, true);
    win.simulate_keystrokes(toggle);
    check(win, false);
}

#[cfg(unix)]
#[gpui::test]
fn ssh_file_symlink_stays_read_only(cx: &mut TestAppContext) {
    let Some(server) = local_server() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let link = root.join("alias.txt");
    fs::write(root.join(".target"), "original").unwrap();
    std::os::unix::fs::symlink(".target", &link).unwrap();
    let (view, win) = workspace(cx);
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    click(win, "ssh-open-0");
    wait(&ssh, win);
    let check = |win: &mut VisualTestContext| {
        win.run_until_parked();
        win.update(|_, cx| {
            let doc = &ssh.read(cx).documents[0];
            assert_eq!(doc.path, link.to_string_lossy());
            assert!(doc.readonly && !doc.editing && !doc.dirty);
            assert_eq!(doc.editor.read(cx).value().as_ref(), "original");
        });
    };
    check(win);
    win.simulate_keystrokes(&crate::shortcuts::defaults()["toggleEdit"]);
    check(win);
    click(win, "ssh-toggle-edit");
    check(win);
    win.simulate_input("blocked");
    win.simulate_keystrokes(&crate::shortcuts::defaults()["saveFile"]);
    wait(&ssh, win);
    check(win);
    assert!(link.is_symlink());
    assert_eq!(fs::read_to_string(link).unwrap(), "original");
}

#[gpui::test]
fn ssh_same_host_tabs_isolate_drafts_saves_and_disconnects(cx: &mut TestAppContext) {
    let Some(server) = local_server() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let path = root.join("shared.txt");
    fs::write(&path, "").unwrap();
    let (view, win) = workspace(cx);
    let (a, _first_config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    click(win, "ssh-open-0");
    wait(&a, win);
    click(win, "ssh-toggle-edit");
    win.simulate_input("first draft");
    win.run_until_parked();
    let (b, _second_config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    assert!(a != b);
    click(win, "ssh-open-0");
    wait(&b, win);
    win.update(|_, cx| {
        assert!(a.read(cx).documents[0].editing);
        assert!(!b.read(cx).documents[0].editing);
    });
    win.simulate_keystrokes(&crate::shortcuts::defaults()["toggleEdit"]);
    win.simulate_input("second draft");
    win.run_until_parked();
    win.update(|_, cx| {
        let first = a.read(cx);
        let second = b.read(cx);
        assert!(first.online() && second.online());
        assert_eq!(first.state.alias, second.state.alias);
        assert_eq!(first.documents[0].path, second.documents[0].path);
        assert!(first.documents[0].editor != second.documents[0].editor);
        assert!(first.documents[0].dirty && second.documents[0].dirty);
    });
    click(win, "ssh-project-tab-0");
    win.simulate_keystrokes(&crate::shortcuts::defaults()["saveFile"]);
    wait(&a, win);
    assert_eq!(fs::read_to_string(&path).unwrap(), "first draft");
    assert_footer(&view, win, FIXTURE_ENDPOINT);
    win.update(|_, cx| {
        assert!(a.read(cx).documents[0].editing);
        assert!(!a.read(cx).documents[0].dirty);
        assert!(b.read(cx).documents[0].dirty);
        assert!(view.read(cx).needs_exit_confirmation(cx));
    });
    // Relocking after saving must also block Undo from an existing edit history.
    click(win, "ssh-toggle-edit");
    win.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    win.run_until_parked();
    win.update(|_, cx| {
        let doc = &a.read(cx).documents[0];
        assert!(!doc.editing && !doc.dirty);
        assert_eq!(doc.editor.read(cx).value().as_ref(), "first draft");
        assert!(b.read(cx).documents[0].editing);
    });
    click(win, "ssh-project-tab-1");
    win.update(|w, cx| {
        let focused = w.focused(cx).unwrap();
        a.update(cx, |s, cx| {
            s.open_buffer("/late.txt".into(), b"late reply".to_vec(), false, w, cx);
        });
        assert!(focused.is_focused(w));
    });
    click(win, "ssh-save");
    wait(&b, win);
    assert_eq!(fs::read_to_string(&path).unwrap(), "first draft");
    assert_footer(&view, win, FIXTURE_ENDPOINT);
    win.update(|_, cx| {
        let s = b.read(cx);
        assert!(!s.error.is_empty() && s.documents[0].dirty);
        assert_eq!(
            s.documents[0].editor.read(cx).value().as_ref(),
            "second draft"
        );
    });
    click(win, "ssh-end");
    click(win, "prompt-choice-1");
    wait(&b, win);
    win.update(|_, cx| {
        assert!(a.read(cx).online());
        assert!(!b.read(cx).online() && b.read(cx).documents.is_empty());
        assert!(b.read(cx).state.endpoint().is_none());
        assert_eq!(view.read(cx).active_ssh, Some(1));
        assert!(!view.read(cx).needs_exit_confirmation(cx));
    });
    click(win, "close-ssh-project-1");
    assert_footer(&view, win, FIXTURE_ENDPOINT);
    win.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.active_ssh, Some(0));
        assert!(s.ssh.len() == 1 && s.ssh[0] == a);
        assert_eq!(
            a.read(cx).documents[0].editor.read(cx).value().as_ref(),
            "first draft"
        );
    });
    click(win, "close-ssh-project-0");
    win.update(|_, cx| assert!(!a.read(cx).online()));
}

#[gpui::test]
fn ssh_upload_picker_accumulates_files_and_waits_for_confirmation(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("remote");
    let dest = root.join("assets");
    fs::create_dir_all(&dest).unwrap();
    let files = ["skip.txt", "two words.txt", "图标.bin"].map(|name| base.join(name));
    for (i, file) in files.iter().enumerate() {
        fs::write(file, [i as u8, 0, 255]).unwrap();
    }
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    click(win, "ssh-open-0");
    wait(&ssh, win);
    click(win, "ssh-upload");
    assert_upload(&ssh, win, &dest, &[]);
    click(win, "ssh-submit");
    assert_upload(&ssh, win, &dest, &[]);
    win.simulate_keystrokes("enter");
    assert_upload(&ssh, win, &dest, &[]);
    choose_upload(win, Some(&files[..2]));
    assert_upload(&ssh, win, &dest, &files[..2]);
    // Mixed drops skip directories and de-duplicate files already selected.
    drop_files(win, "ssh-pick-files", &[files[0].clone(), base.clone()]);
    assert_upload(&ssh, win, &dest, &files[..2]);
    win.update(|_, cx| assert!(!ssh.read(cx).error.is_empty()));
    let same_name = base.join("other/skip.txt");
    fs::create_dir(base.join("other")).unwrap();
    fs::write(&same_name, "different content").unwrap();
    choose_upload(win, Some(&[same_name]));
    assert_upload(&ssh, win, &dest, &files[..2]);
    win.update(|_, cx| assert!(!ssh.read(cx).error.is_empty()));
    choose_upload(win, None);
    assert_upload(&ssh, win, &dest, &files[..2]);
    click(win, "ssh-cancel");
    wait(&ssh, win);
    win.update(|_, cx| assert!(ssh.read(cx).modal.is_none()));
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);

    click(win, "ssh-upload");
    assert_upload(&ssh, win, &dest, &[]);
    choose_upload(win, Some(&files[..1]));
    click(win, "ssh-upload-remove-0");
    assert_upload(&ssh, win, &dest, &[]);
    choose_upload(win, Some(&files[..2]));
    choose_upload(win, Some(&files[2..]));
    assert_upload(&ssh, win, &dest, &files);
    click(win, "ssh-upload-remove-0");
    assert_upload(&ssh, win, &dest, &files[1..]);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    click(win, "ssh-submit");
    wait(&ssh, win);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(s.modal.is_none() && s.error.is_empty(), "{}", s.error);
    });
    assert!(!dest.join("skip.txt").exists());
    assert_eq!(fs::read(dest.join("two words.txt")).unwrap(), [1, 0, 255]);
    assert_eq!(fs::read(dest.join("图标.bin")).unwrap(), [2, 0, 255]);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
}

#[gpui::test]
fn ssh_upload_mixed_drop_validates_before_dedup_and_scrolls(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("remote");
    let other = base.join("other");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&other).unwrap();
    let files: Vec<_> = (0..8).map(|i| base.join(format!("{i}.bin"))).collect();
    for file in &files {
        fs::write(file, b"payload").unwrap();
    }

    // A directory and a symlink arriving first cannot reserve remote names.
    let directory = other.join("0.bin");
    fs::create_dir(&directory).unwrap();
    let mut mixed = vec![directory];
    #[cfg(unix)]
    {
        let link = other.join("1.bin");
        std::os::unix::fs::symlink(&files[0], &link).unwrap();
        mixed.push(link);
    }
    mixed.extend_from_slice(&files);
    mixed.push(files[0].clone());
    let duplicate = other.join("2.bin");
    fs::write(&duplicate, b"do not replace").unwrap();
    mixed.push(duplicate);

    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    click(win, "ssh-upload");
    drop_files(win, "ssh-pick-files", &mixed);
    assert_upload(&ssh, win, &root, &files);
    win.update(|_, cx| assert!(!ssh.read(cx).error.is_empty()));
    let viewport = win.debug_bounds("ssh-upload-viewport").unwrap();
    assert_eq!(viewport.size.height, px(150.));
    let first = win.debug_bounds("ssh-upload-remove-0").unwrap();
    assert!(
        viewport.contains(&first.center()),
        "{viewport:?} / {first:?}"
    );
    win.simulate_event(ScrollWheelEvent {
        position: viewport.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-600.))),
        touch_phase: TouchPhase::Started,
        ..Default::default()
    });
    win.run_until_parked();
    let last = win.debug_bounds("ssh-upload-remove-7").unwrap();
    assert!(viewport.contains(&last.center()), "{viewport:?} / {last:?}");
    click(win, "ssh-upload-remove-7");
    assert_upload(&ssh, win, &root, &files[..7]);
    choose_upload(win, Some(&files[7..]));
    assert_upload(&ssh, win, &root, &files);
    click(win, "ssh-cancel");
    click(win, "ssh-upload");
    assert_upload(&ssh, win, &root, &[]);
    choose_upload(win, Some(&files[..1]));
    click(win, "ssh-upload-remove-0");
    assert_upload(&ssh, win, &root, &[]);
    click(win, "ssh-cancel");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}

#[gpui::test]
fn ssh_upload_drops_on_tree_modal_and_editor_preserve_the_destination(cx: &mut TestAppContext) {
    let Some(server) = local_server() else { return };
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("remote");
    let selected = root.join("alpha");
    let other = root.join("beta");
    fs::create_dir_all(&selected).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(selected.join("existing.txt"), "remote").unwrap();
    let files = ["existing.txt", "second.txt", "third.txt"].map(|name| base.join(name));
    for file in &files {
        fs::write(file, "local").unwrap();
    }
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    click(win, "ssh-open-0");
    wait(&ssh, win);
    click(win, "ssh-open-1");
    wait(&ssh, win);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert_eq!(s.state.target_dir(), selected.to_string_lossy());
        assert_eq!(s.state.entries[2].path, other.to_string_lossy());
        assert!(!s.state.entries[2].expanded);
    });

    // Dropping onto a collapsed folder overrides the current editor's directory.
    drop_files(win, "ssh-open-2", &files[..2]);
    assert_upload(&ssh, win, &other, &files[..2]);
    drop_files(win, "ssh-modal", &files[2..]);
    assert_upload(&ssh, win, &other, &files);
    assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
    click(win, "ssh-submit");
    wait(&ssh, win);
    for file in &files {
        let uploaded = other.join(file.file_name().unwrap());
        assert_eq!(fs::read_to_string(uploaded).unwrap(), "local");
    }
    assert_eq!(fs::read_dir(&selected).unwrap().count(), 1);

    click(win, "ssh-tab-0");
    drop_files(win, "ssh-editor", &files[..2]);
    assert_upload(&ssh, win, &selected, &files[..2]);
    assert!(!selected.join("second.txt").exists());
    click(win, "ssh-submit");
    wait(&ssh, win);
    assert_eq!(
        fs::read_to_string(selected.join("existing.txt")).unwrap(),
        "remote"
    );
    assert_eq!(
        fs::read_to_string(selected.join("second.txt")).unwrap(),
        "local"
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(
            s.modal.is_none() && s.error.contains("existing.txt"),
            "{}",
            s.error
        );
        assert_eq!(s.documents.len(), 1);
        assert_eq!(s.documents[0].editor.read(cx).value().as_ref(), "remote");
    });
}

#[gpui::test]
fn ssh_folders_expand_in_place_and_use_the_selected_subtree(cx: &mut TestAppContext) {
    let Some(server) = local_server() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("remote");
    let nested = root.join("src/inner");
    fs::create_dir_all(&nested).unwrap();
    fs::write(root.join("name.txt"), "top").unwrap();
    fs::write(nested.join("name.txt"), "nested").unwrap();
    fs::write(nested.join(".private"), "hidden").unwrap();
    let (view, win) = workspace(cx);
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, FIXTURE_HOST);
    assert_footer(&view, win, FIXTURE_ENDPOINT);
    click(win, "ssh-open-0");
    wait(&ssh, win);
    click(win, "ssh-open-1");
    wait(&ssh, win);
    win.update(|_, cx| {
        let b = ssh.read(cx);
        assert_eq!(b.location.read(cx).value().as_ref(), root.to_string_lossy());
        assert_eq!(b.state.target_dir(), nested.to_string_lossy());
        let entries = &b.state.entries;
        assert_eq!(
            entries.iter().map(|e| e.depth).collect::<Vec<_>>(),
            [0, 1, 2, 0]
        );
        assert!(entries[0].expanded && entries[1].expanded);
        assert_eq!(entries[2].path, nested.join("name.txt").to_string_lossy());
        assert_eq!(entries[3].path, root.join("name.txt").to_string_lossy());
    });
    click(win, "ssh-hidden");
    win.update(|_, cx| assert_eq!(ssh.read(cx).state.visible.len(), 5));
    click(win, "ssh-hidden");
    click(win, "ssh-open-2");
    wait(&ssh, win);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert_eq!(s.documents[0].editor.read(cx).value().as_ref(), "nested");
        assert_eq!(s.state.target_dir(), nested.to_string_lossy());
    });
    // The same alias can point to another fixture with the same relative
    // names. Its expanded paths and current upload directory stay separate.
    let other_root = base.join("second");
    fs::create_dir_all(other_root.join("src/inner")).unwrap();
    let (other, _other_config) =
        connect_fixture(&view, win, &server, &other_root, "HostName 2001:db8::12");
    assert_footer(&view, win, "[2001:db8::12]:22");
    win.update(|_, cx| {
        let state = &other.read(cx).state;
        assert_eq!(state.visible.len(), 1);
        assert!(!state.entries[0].expanded);
    });
    click(win, "ssh-project-tab-0");
    assert_footer(&view, win, FIXTURE_ENDPOINT);
    win.update(|_, cx| {
        let state = &ssh.read(cx).state;
        assert!(state.entries[0].expanded && state.entries[1].expanded);
        assert_eq!(state.target_dir(), nested.to_string_lossy());
    });
    let from = base.join("payload.bin");
    fs::write(&from, [0, 255]).unwrap();
    win.update(|_, cx| {
        ssh.update(cx, |s, cx| {
            s.upload(s.state.target_dir().to_owned(), vec![from], cx)
        })
    });
    wait(&ssh, win);
    assert_eq!(fs::read(nested.join("payload.bin")).unwrap(), [0, 255]);
    assert!(!root.join("payload.bin").exists());
    assert!(!other_root.join("payload.bin").exists());
    click(win, "ssh-new-file");
    win.simulate_input("notes.md");
    win.simulate_keystrokes("enter");
    wait(&ssh, win);
    assert!(nested.join("notes.md").is_file());
    assert!(!root.join("notes.md").exists());
    fs::write(nested.join("added.txt"), "outside").unwrap();
    click(win, "ssh-refresh");
    wait(&ssh, win);
    win.update(|_, cx| {
        let state = &ssh.read(cx).state;
        assert_eq!(state.dir, root.to_string_lossy());
        assert!(state.entries[0].expanded && state.entries[1].expanded);
        assert!(
            state
                .entries
                .iter()
                .any(|row| row.path.ends_with("/inner/added.txt"))
        );
    });
    click(win, "ssh-path");
    win.run_until_parked();
    win.update(|w, cx| {
        use gpui::Focusable;
        assert!(
            ssh.read(cx)
                .location
                .read(cx)
                .focus_handle(cx)
                .is_focused(w)
        );
    });
    click(win, "ssh-filter");
    win.run_until_parked();
    win.update(|w, cx| {
        use gpui::Focusable;
        assert!(ssh.read(cx).filter.read(cx).focus_handle(cx).is_focused(w));
    });
    win.simulate_input("notes.md");
    win.run_until_parked();
    win.update(|_, cx| {
        let b = ssh.read(cx);
        assert_eq!(b.filter.read(cx).value().as_ref(), "notes.md");
        let matches: Vec<_> = b
            .state
            .visible
            .iter()
            .map(|&i| super::basename(&b.state.entries[i].path))
            .collect();
        assert_eq!(matches, ["src", "inner", "notes.md"]);
    });
    click(win, "ssh-editor");
    win.run_until_parked();
    win.update(|w, cx| {
        use gpui::Focusable;
        let b = ssh.read(cx);
        assert!(
            b.documents[b.active]
                .editor
                .read(cx)
                .focus_handle(cx)
                .is_focused(w)
        );
    });
    win.update(|w, cx| {
        ssh.read(cx)
            .filter
            .clone()
            .update(cx, |f, cx| f.set_value("", w, cx));
    });
    win.run_until_parked();
    click(win, "ssh-open-0");
    wait(&ssh, win);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert_eq!(s.state.dir, root.to_string_lossy());
        assert_eq!(s.state.target_dir(), root.to_string_lossy());
        assert_eq!(s.state.visible.len(), 2);
        assert!(!s.state.entries[0].expanded);
    });
    click(win, "ssh-open-1");
    wait(&ssh, win);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert_eq!(
            s.documents[s.active].editor.read(cx).value().as_ref(),
            "top"
        );
    });
}

#[gpui::test]
fn ssh_edit_transfer_conflict_and_resume(cx: &mut TestAppContext) {
    let Some(server) = local_server() else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let path = root.join("hello.go");
    fs::write(&path, b"\xef\xbb\xbfpackage demo\r\n").unwrap();
    fs::write(root.join(".hidden"), "not listed").unwrap();
    fs::create_dir(root.join("src")).unwrap();
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    win.run_until_parked();
    // A long configured address must leave the controls usable at minimum width.
    let hostname = format!("{}example.invalid", "long-host-name.".repeat(12));
    let config = format!("HostName {hostname}\nUser developer\nPort 2207");
    let endpoint = format!("developer@{hostname}:2207");
    let (ssh, _config) = connect_fixture(&view, win, &server, &root, &config);
    assert_footer(&view, win, &endpoint);
    win.update(|_, cx| assert_eq!(ssh.read(cx).state.visible.len(), 2));
    click(win, "ssh-hidden");
    win.update(|_, cx| assert_eq!(ssh.read(cx).state.visible.len(), 3));
    click(win, "ssh-hidden");
    click(win, "ssh-open-0");
    wait(&ssh, win);
    win.update(|_, cx| {
        let state = &ssh.read(cx).state;
        assert_eq!(state.dir, root.to_string_lossy());
        assert!(state.entries[0].expanded);
        assert_eq!(state.visible.len(), 2);
    });
    click(win, "ssh-open-0");
    wait(&ssh, win);
    win.update(|_, cx| assert!(!ssh.read(cx).state.entries[0].expanded));
    click(win, "ssh-open-1");
    wait(&ssh, win);
    let editor = win.debug_bounds("ssh-editor").unwrap();
    assert!(editor.size.width > px(500.));
    assert_footer(&view, win, &endpoint);
    click(win, "sidebar-toggle");
    sidebar::advance(win, 200);
    assert_footer(&view, win, &endpoint);
    win.update(|_, cx| assert!(ssh.read(cx).sidebar_hidden));
    assert!(win.debug_bounds("ssh-editor").unwrap().size.width > editor.size.width);
    click(win, "ssh-toggle-edit");
    win.simulate_input("// note\n");
    win.run_until_parked();
    win.update(|_, cx| {
        assert!(ssh.read(cx).documents[0].dirty);
        assert!(view.read(cx).needs_exit_confirmation(cx));
        assert!(!view.read(cx).has_any_edits(cx));
    });
    win.simulate_keystrokes(&crate::shortcuts::defaults()["saveFile"]);
    wait(&ssh, win);
    assert_eq!(
        fs::read(&path).unwrap(),
        b"\xef\xbb\xbf// note\r\npackage demo\r\n"
    );
    win.simulate_input("draft");
    fs::write(&path, "changed remotely").unwrap();
    click(win, "ssh-save");
    wait(&ssh, win);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(!s.error.is_empty());
        assert!(s.documents[0].dirty);
        assert!(s.documents[0].editor.read(cx).value().contains("draft"));
    });
    assert_eq!(fs::read_to_string(&path).unwrap(), "changed remotely");
    assert_footer(&view, win, &endpoint);
    click(win, "ssh-local");
    win.update(|_, cx| {
        assert!(view.read(cx).active_ssh.is_none());
        assert!(view.read(cx).needs_exit_confirmation(cx));
    });
    click(win, "ssh-project-tab-0");
    assert_footer(&view, win, &endpoint);
    click(win, "sidebar-toggle");
    sidebar::advance(win, 200);
    assert_footer(&view, win, &endpoint);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(!s.sidebar_hidden);
        assert!(s.online() && s.documents[0].dirty);
        assert!(s.documents[0].editing);
        assert!(s.documents[0].editor.read(cx).value().contains("draft"));
    });
    click(win, "ssh-reload");
    click(win, "prompt-choice-0");
    click(win, "ssh-close-0");
    click(win, "prompt-choice-0");
    click(win, "ssh-new-file");
    win.simulate_input("hello.go");
    click(win, "ssh-submit");
    win.update(|_, cx| assert!(ssh.read(cx).modal.is_some()));
    click(win, "ssh-cancel");
    click(win, "ssh-reload");
    click(win, "prompt-choice-1");
    wait(&ssh, win);
    win.simulate_input("ignored");
    win.run_until_parked();
    win.update(|_, cx| {
        let d = &ssh.read(cx).documents[0];
        assert_eq!(d.editor.read(cx).value().as_ref(), "changed remotely");
        assert!(!d.editing && !d.dirty);
    });
    click(win, "ssh-new-folder");
    win.simulate_input("目录");
    win.simulate_keystrokes("enter");
    wait(&ssh, win);
    assert!(root.join("目录").is_dir());
    let local = tempfile::tempdir().unwrap();
    let bytes = [0, 1, 0xff, 3];
    let from = local.path().join("binary");
    fs::write(&from, bytes).unwrap();
    win.update(|_, cx| {
        ssh.update(cx, |s, cx| {
            s.upload(s.state.target_dir().to_owned(), vec![from], cx)
        })
    });
    wait(&ssh, win);
    assert_eq!(fs::read(root.join("binary")).unwrap(), bytes);
    let to = local.path().join("copy");
    win.update(|_, cx| {
        ssh.update(cx, |s, cx| {
            s.request(
                Request::Download(join(&s.state.dir, "binary").unwrap(), to.clone()),
                "download".into(),
                cx,
            )
        })
    });
    wait(&ssh, win);
    assert_eq!(fs::read(to).unwrap(), bytes);
    click(win, "ssh-new-file");
    win.simulate_input("new.txt");
    win.simulate_keystrokes("enter");
    wait(&ssh, win);
    win.update(|_, cx| {
        let docs = &ssh.read(cx).documents;
        assert_eq!(docs.len(), 2);
        assert!(!docs[0].editing && docs[1].editing);
    });
    // An incoming reload must not replace text typed after the request.
    win.update(|_, cx| ssh.update(cx, |s, _| s.reload_revision = Some(s.documents[1].revision)));
    win.simulate_input("retry");
    win.run_until_parked();
    win.update(|w, cx| {
        ssh.update(cx, |s, cx| {
            let path = s.documents[1].path.clone();
            s.accept(Reply::Opened(path, vec![], false), w, cx);
            assert_eq!(s.documents[1].editor.read(cx).value().as_ref(), "retry");
            assert!(!s.error.is_empty());
            s.accept(Reply::Closed("lost connection".into()), w, cx);
            assert!(!s.online());
            assert!(s.needs_confirmation(cx));
        })
    });
    assert_footer(&view, win, &endpoint);
    click(win, "ssh-reconnect");
    wait(&ssh, win);
    assert_footer(&view, win, &endpoint);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(s.online(), "{}", s.error);
        assert!(s.documents[1].editing && s.documents[1].dirty);
        assert_eq!(s.documents[1].editor.read(cx).value().as_ref(), "retry");
    });
    click(win, "ssh-end");
    click(win, "prompt-choice-0");
    win.update(|_, cx| assert!(ssh.read(cx).documents[1].dirty));
    click(win, "ssh-end");
    click(win, "prompt-choice-1");
    wait(&ssh, win);
    win.update(|_, cx| {
        let s = ssh.read(cx);
        assert!(s.documents.is_empty() && s.connection.is_none());
    });
}
