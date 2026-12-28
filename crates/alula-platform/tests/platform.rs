#![cfg(feature = "desktop")]

#[cfg(unix)]
use alula_platform::TerminalSession;
use alula_platform::{SettingsStore, Theme, detect_git, detect_shell};
use std::path::PathBuf;
#[cfg(unix)]
use std::{
    thread,
    time::{Duration, Instant},
};

#[test]
fn search_expiry_defaults_and_limits_survive_settings_updates() {
    let temp = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(temp.path().join("settings.json"));
    std::fs::write(store.path(), "{}").unwrap();
    let mut settings = store.load().unwrap();
    assert_eq!(settings.search_clear_minutes, 5);
    for (input, expected) in [(0, 0), (17, 17), (1441, 1440)] {
        settings.search_clear_minutes = input;
        store.save(&settings).unwrap();
        assert_eq!(store.load().unwrap().search_clear_minutes, expected);
    }
}

#[test]
fn settings_round_trip_and_reject_malformed_files() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("nested/settings.json");
    let store = SettingsStore::new(path.clone());
    let mut settings = store.load().unwrap();
    settings.theme = Theme::Dark;
    assert!(!settings.lsp_enabled);
    settings.lsp_enabled = true;
    settings.lsp_commands.insert("go".into(), "gopls".into());
    settings.go_root = Some("/opt/go".into());
    settings.go_path = Some("/dev/work".into());
    settings.go_mod_cache = Some("/dev/cache".into());
    settings.case_sensitive = false;
    settings.file_case_sensitive = false;
    settings.active_project = Some("/first".into());
    settings.sdk_roots.insert("java".into(), "/opt/jdk".into());
    settings.unified_diff = true;
    settings.whole_word = true;
    settings.preview_on_click = false;
    settings.wrap_tabs = true;
    settings.tree_auto_reveal = false;
    settings.full_tab_names = true;
    settings.close_tab_on_double_click = true;
    settings.markdown_preview = false;
    settings.markdown_size = 18;
    settings.markdown_wide = true;
    settings.markdown_numbered = true;
    settings.markdown_font = Some("Test".into());
    settings.tree_modified = true;
    settings.tree_details = true;
    settings.compact_folders = true;
    settings.ui_size = 18;
    settings.accent = 2;
    settings.auto_save_seconds = 5;
    settings.refresh_seconds = 0;
    settings.confirm_close = true;
    settings.git_all_branches = false;
    settings.git_staged_first = true;
    settings.record_project(PathBuf::from("/first"));
    settings.record_project(PathBuf::from("/second"));
    settings.record_project(PathBuf::from("/first"));
    store.save(&settings).unwrap();
    let loaded = store.load().unwrap();
    assert_eq!(loaded, settings);
    settings.recent_limit = 1;
    settings.record_project("/third".into());
    settings.record_recent = false;
    settings.record_project("/fourth".into());
    assert_eq!(settings.recent_projects, vec![PathBuf::from("/third")]);
    assert_eq!(
        loaded.recent_projects,
        [PathBuf::from("/first"), PathBuf::from("/second")]
    );
    std::fs::write(&path, b"{broken").unwrap();
    assert!(store.load().is_err());
    assert!(store.save(&settings).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
}

#[test]
fn discovers_executables() {
    assert!(detect_git().unwrap().is_file());
    assert!(detect_shell().unwrap().is_file());
}

#[cfg(unix)]
#[test]
fn real_pty_accepts_input_resizes_and_exits() {
    let temp = tempfile::tempdir().unwrap();
    let mut terminal =
        TerminalSession::spawn_with_shell(temp.path(), std::path::Path::new("/bin/sh"), 16, 80)
            .unwrap();
    terminal.resize(12, 64).unwrap();
    terminal
        .write(b"stty size; printf '\\033[31mPTY-%s\\033[0m\\n' worked\n")
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let screen = terminal.snapshot();
        let text = screen
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        if text.contains("12 64") && text.contains("PTY-worked") {
            assert_eq!(screen.rows.len(), 12);
            assert_ne!(
                screen
                    .rows
                    .iter()
                    .flatten()
                    .find(|cell| cell.text == "P"
                        && cell.foreground != alula_platform::TerminalColor::DefaultForeground)
                    .unwrap()
                    .foreground,
                alula_platform::TerminalColor::DefaultForeground
            );
            break;
        }
        assert!(Instant::now() < deadline, "PTY output: {text}");
        thread::sleep(Duration::from_millis(20));
    }
    terminal.close();
    assert!(terminal.snapshot().exited);
}

#[cfg(unix)]
#[test]
fn closing_pty_terminates_background_shell_jobs() {
    let temp = tempfile::tempdir().unwrap();
    let pid_path = temp.path().join("job.pid");
    let terminal =
        TerminalSession::spawn_with_shell(temp.path(), std::path::Path::new("/bin/sh"), 12, 64)
            .unwrap();
    terminal.write(b"sleep 60 & echo $! > job.pid\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let pid: libc::pid_t = loop {
        if let Some(pid) = std::fs::read_to_string(&pid_path)
            .ok()
            .and_then(|text| text.trim().parse().ok())
        {
            break pid;
        }
        assert!(
            Instant::now() < deadline,
            "shell never recorded background job"
        );
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    drop(terminal);
    let deadline = Instant::now() + Duration::from_secs(5);
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(
            Instant::now() < deadline,
            "background job {pid} survived drop"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn legacy_settings_keep_search_defaults() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("settings.json");
    std::fs::write(&path, r#"{"font_size":15.0}"#).unwrap();
    let settings = SettingsStore::new(path).load().unwrap();
    assert!(settings.case_sensitive);
    assert!(!settings.unified_diff);
    assert!(settings.preview_on_click && settings.tree_auto_reveal && settings.markdown_preview);
    assert_eq!(settings.markdown_size, 16);
    assert!(!settings.lsp_enabled);
    assert_eq!(settings.auto_save_seconds, 0);
    assert!(settings.git_all_branches && settings.record_recent);
    assert!(!settings.tree_modified && !settings.compact_folders && !settings.markdown_numbered);
    assert!(!settings.whole_word && !settings.close_tab_on_double_click);
    assert_eq!(settings.font_size, 15.0);
}

#[test]
fn old_tab_layout_starts_single_row_until_the_user_opts_in() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("settings.json");
    std::fs::write(&path, r#"{"wrap_tabs":true,"full_tab_names":true}"#).unwrap();
    let store = SettingsStore::new(path);
    let mut settings = store.load().unwrap();
    assert!(!settings.wrap_tabs);
    assert!(!settings.right_tabs);
    assert!(settings.full_tab_names);
    settings.wrap_tabs = true;
    store.save(&settings).unwrap();
    assert!(store.load().unwrap().wrap_tabs);
    settings.right_tabs = true;
    store.save(&settings).unwrap();
    let saved = store.load().unwrap();
    assert!(saved.right_tabs && saved.wrap_tabs);
}

#[test]
fn right_tabs_preferences_load_legacy_settings_and_limit_width() {
    let temp = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(temp.path().join("settings.json"));
    std::fs::write(store.path(), r#"{"right_tabs":true,"sidebar_width":380}"#).unwrap();
    let mut settings = store.load().unwrap();
    assert!(!settings.right_tabs_auto_hide);
    assert_eq!(settings.right_tabs_width, 213.);
    settings.right_tabs_auto_hide = true;
    for (width, expected) in [(0., 180.), (276.5, 276.5), (900., 520.)] {
        settings.right_tabs_width = width;
        store.save(&settings).unwrap();
        let saved = store.load().unwrap();
        assert_eq!(saved.right_tabs_width, expected);
        assert!(saved.right_tabs_auto_hide && saved.right_tabs);
        assert_eq!(saved.sidebar_width, 380.);
    }
}

#[test]
fn legacy_colors_keep_project_preferences_and_separate_markdown_source() {
    let dir = tempfile::tempdir().unwrap();
    let store = SettingsStore::new(dir.path().join("settings.json"));
    std::fs::write(
        store.path(),
        r#"{
        "theme":"dark", "recent_projects":["/example"], "shortcuts":{"goLine":"cmd-l"},
        "workspace":[{"root":"/example","tabs":[{"path":"main.go","pinned":true}]}],
        "markdown_theme":3, "markdown_theme_name":"Paper",
        "colors":{"global-dark":{"variable":111},"terminal-light":{"ansi3":222},
                  "go-dark":{"function":333},"markdown-light":{"keyword":444,"text":555},
                  "markdown-dark":{"keyword":444,"string":777,"background":123},
                  "code-markdown-dark":{"keyword":666}}
    }"#,
    )
    .unwrap();
    let mut p = store.load().unwrap();
    assert_eq!(p.colors["code-markdown-light"]["keyword"], 444);
    assert!(!p.colors["markdown-light"].contains_key("keyword"));
    assert_eq!(p.colors["code-markdown-dark"]["string"], 777);
    assert_eq!(p.colors["code-markdown-dark"]["keyword"], 666);
    assert_eq!(p.colors["markdown-dark"]["background"], 123);
    assert_eq!(p.colors["markdown-light"]["text"], 555);
    p.select_markdown_theme(0, None);
    store.save(&p).unwrap();
    let p = store.load().unwrap();
    assert_eq!(p.colors["code-markdown-light"]["keyword"], 444);
    assert_eq!(p.colors["global-dark"]["variable"], 111);
    assert_eq!(p.colors["terminal-light"]["ansi3"], 222);
    assert_eq!(p.colors["go-dark"]["function"], 333);
    assert_eq!(p.markdown_themes["Paper"].light["text"], 555);
    assert_eq!(p.recent_projects, vec![PathBuf::from("/example")]);
    assert_eq!(p.shortcuts["goLine"], "cmd-l");
    assert!(p.workspace[0].tabs[0].pinned);
}
