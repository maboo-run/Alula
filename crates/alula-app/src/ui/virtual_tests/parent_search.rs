use super::super::Response;
use super::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

const LAST: &str = "z-service/entry.go";
const SOURCE: &str = "package last\n\nfunc sharedHandler() {}\n";

fn parent() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    for (name, content) in [
        ("a-service", "package first\nfunc sharedHandler() {}\n"),
        ("z-service", SOURCE),
    ] {
        let dir = tmp.path().join(name);
        fs::create_dir(&dir).unwrap();
        compare::git(&dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join("entry.go"), content).unwrap();
        compare::git(&dir, &["add", "entry.go"]);
    }
    tmp
}

fn status(root: &Path) -> [Vec<u8>; 2] {
    ["a-service", "z-service"]
        .map(|name| compare::git(&root.join(name), &["status", "--porcelain", "-z"]))
}

// Hold the real Open reply until after typing. Other requests use the normal channel.
fn hold_open(
    view: &gpui::Entity<Workspace>,
    cx: &mut gpui::VisualTestContext,
    root: &Path,
) -> Response {
    let (tx, rx) = mpsc::channel();
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            let sender = std::mem::replace(&mut s.sender, tx);
            s.request_open(root.to_owned(), w, cx);
            s.sender = sender;
        })
    });
    let opened = rx.recv_timeout(Duration::from_secs(8)).unwrap();
    assert!(matches!(opened, Response::Open(..)));
    opened
}

fn debounce(cx: &mut gpui::VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
}

#[gpui::test]
fn search_and_first_preview_wake_the_window_without_polling(cx: &mut TestAppContext) {
    let tmp = parent();
    let root = tmp.path().canonicalize().unwrap();
    let before = status(&root);
    let (view, cx) = workspace(cx);
    cx.update(|w, cx| view.update(cx, |s, cx| s.request_open(root.clone(), w, cx)));
    poll_until(&view, cx, |s| !s.busy);
    cx.simulate_keystrokes("shift-cmd-f");
    cx.simulate_input("last");
    // The toggle submits immediately. Keep the maintenance timer frozen.
    let search = hold_worker_wake(&view, cx, |cx| click(cx, "search-case"));
    let preview = hold_worker_wake(&view, cx, |_| search.try_send(()).unwrap());
    preview.try_send(()).unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("result-title-0").is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.search_hits[0].path, Path::new(LAST));
        assert!(s.reading.preview.is_some());
        assert_eq!(s.preview.read(cx).cursor(), SOURCE.find("last").unwrap());
    });
    assert_eq!(status(&root), before);
}

#[gpui::test]
fn longer_literals_start_earlier_and_late_queries_cannot_replace_them(cx: &mut TestAppContext) {
    let tmp = parent();
    let root = tmp.path().canonicalize().unwrap();
    let before = status(&root);
    let (view, cx) = workspace(cx);
    cx.update(|w, cx| view.update(cx, |s, cx| s.request_open(root.clone(), w, cx)));
    poll_until(&view, cx, |s| !s.busy);
    let advance = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
    };
    cx.simulate_keystrokes("shift-cmd-f");
    cx.simulate_input("函数");
    advance(cx);
    cx.update(|_, cx| assert!(view.read(cx).lookup.highlight.is_none()));

    // Delay a completed response until its successor has a visible preview.
    let (tx, rx) = mpsc::channel();
    let sender = cx.update(|_, cx| view.update(cx, |s, _| std::mem::replace(&mut s.sender, tx)));
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("sharedHandler");
    advance(cx);
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.sender = sender;
            assert!(s.lookup.loading);
        })
    });
    let old = rx.recv_timeout(Duration::from_secs(8)).unwrap();
    assert!(matches!(old, Response::Search(..)));
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("package last");
    advance(cx);
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        s.sender.send(old).unwrap();
        let _ = s.diff_ready.try_send(());
    });
    cx.run_until_parked();
    cx.update(|w, cx| {
        let s = view.read(cx);
        assert_eq!(s.search_hits.len(), 1);
        assert_eq!(s.search_hits[0].path, Path::new(LAST));
        assert_eq!(s.preview.read(cx).value().as_str(), SOURCE);
        assert!(s.query.read(cx).focus_handle(cx).is_focused(w));
    });
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.overlay == Overlay::None && s.content_loaded
    });
    cx.update(|_, cx| assert_eq!(view.read(cx).selected.as_deref(), Some(Path::new(LAST))));

    cx.simulate_keystrokes("shift-cmd-f");
    click(cx, "search-regex");
    click(cx, "project-query");
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("sharedH.*");
    advance(cx);
    cx.update(|_, cx| assert!(view.read(cx).lookup.highlight.is_none()));
    advance(cx);
    poll_until(&view, cx, |s| s.search_hits.len() == 2);
    assert_eq!(status(&root), before);
}

#[gpui::test]
fn searches_past_the_first_25000_paths_and_opens_the_scoped_function(cx: &mut TestAppContext) {
    let tmp = parent();
    let root = tmp.path().canonicalize().unwrap();
    let before = status(&root);
    let (view, cx) = workspace(cx);
    cx.update(|w, cx| view.update(cx, |s, cx| s.request_open(root.clone(), w, cx)));
    poll_until(&view, cx, |s| !s.busy);
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            assert!(s.plain_folder);
            assert_eq!(s.files.len(), 2);
            assert_eq!(s.files[1], Path::new(LAST));
            // Keep real repository paths and source bodies without creating 25k files.
            let paths = (0..25_000).map(|i| PathBuf::from(format!("a-service/gen/{i:05}.txt")));
            Arc::make_mut(&mut s.files).splice(1..1, paths);
        })
    });
    cx.simulate_keystrokes("shift-cmd-f");
    cx.simulate_input("sharedHandler");
    debounce(cx);
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    assert!(cx.debug_bounds("result-location-1").is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.search_hits.len(), 2, "{}", s.status);
        assert_eq!(s.search_hits[1].path, Path::new(LAST));
    });

    click(cx, "search-scope");
    cx.simulate_input("z-service/");
    debounce(cx);
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.search_hits.len(), 1);
        assert_eq!(s.search_hits[0].path, Path::new(LAST));
        assert_eq!(
            s.preview.read(cx).cursor(),
            SOURCE.find("sharedHandler").unwrap()
        );
    });
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.overlay == Overlay::None && s.content_loaded
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new(LAST)));
        assert_eq!(s.content, SOURCE);
        assert_eq!(
            s.reader.read(cx).cursor(),
            SOURCE.find("sharedHandler").unwrap()
        );
    });
    assert_eq!(status(&root), before);
}

#[gpui::test]
fn opening_parent_keeps_latest_search_scope_and_queued_enter(cx: &mut TestAppContext) {
    let tmp = parent();
    let root = tmp.path().canonicalize().unwrap();
    let before = status(&root);
    let (view, cx) = workspace(cx);
    let _previous = test_repo(&view, cx);
    cx.simulate_keystrokes("shift-cmd-f");
    cx.simulate_input("previous");
    click(cx, "search-scope");
    cx.simulate_input("a.go");
    click(cx, "search-regex");
    cx.simulate_keystrokes("escape");
    let opened = hold_open(&view, cx, &root);
    cx.simulate_keystrokes("shift-cmd-f");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.query.read(cx).value().is_empty());
        assert!(s.search_scope.read(cx).value().is_empty());
        assert!(!s.search_regex);
    });
    cx.simulate_input("first");
    debounce(cx);
    cx.simulate_keystrokes("enter escape shift-cmd-f cmd-a");
    cx.simulate_input("sharedHandler");
    click(cx, "search-scope");
    cx.simulate_input("z-service/");
    debounce(cx);
    cx.simulate_keystrokes("enter");
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            assert!(s.busy && !s.project_ready());
            assert!(s.recent_search.is_none());
            s.sender.send(opened).unwrap();
            s.poll(w, cx);
            assert_eq!(s.query.read(cx).value().as_str(), "sharedHandler");
            assert_eq!(s.search_scope.read(cx).value().as_str(), "z-service/");
        })
    });
    poll_until(&view, cx, |s| {
        s.overlay == Overlay::None && s.content_loaded
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.selected.as_deref(), Some(Path::new(LAST)));
        assert_eq!(
            s.reader.read(cx).cursor(),
            SOURCE.find("sharedHandler").unwrap()
        );
    });
    click(cx, "project-label-0");
    cx.simulate_keystrokes("shift-cmd-f");
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.query.read(cx).value().as_str(), "previous");
        assert_eq!(s.search_scope.read(cx).value().as_str(), "a.go");
        assert!(s.search_regex);
    });
    assert_eq!(status(&root), before);
}

#[gpui::test]
fn refreshed_parent_retries_empty_search_and_preserves_selected_preview(cx: &mut TestAppContext) {
    let tmp = parent();
    let root = tmp.path().canonicalize().unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|w, cx| view.update(cx, |s, cx| s.request_open(root.clone(), w, cx)));
    poll_until(&view, cx, |s| !s.busy);
    let _other = test_repo(&view, cx);
    for (name, empty) in [("z-service", true), ("a-service", false)] {
        fs::write(
            root.join(name).join("new.go"),
            "package demo\nfunc lateHandler() {}\n",
        )
        .unwrap();
        let before = status(&root);
        let opened = hold_open(&view, cx, &root);
        cx.simulate_keystrokes("shift-cmd-f");
        if empty {
            cx.simulate_input("lateHandler");
            debounce(cx);
            poll_until(&view, cx, |s| s.recent_search.is_some());
        } else {
            poll_until(&view, cx, |s| s.reading.preview.is_some());
        }
        cx.update(|w, cx| {
            view.update(cx, |s, cx| {
                assert_eq!(s.search_hits.is_empty(), empty);
                let seq = s.reading.preview_generation;
                s.sender.send(opened).unwrap();
                s.poll(w, cx);
                if empty {
                    assert!(s.lookup.loading || !s.search_hits.is_empty());
                } else {
                    assert_eq!(s.reading.preview_generation, seq);
                }
                assert_eq!(s.query.read(cx).value().as_str(), "lateHandler");
                assert!(s.query.read(cx).focus_handle(cx).is_focused(w));
            })
        });
        poll_until(&view, cx, |s| s.reading.preview.is_some());
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.search_hits[0].path, Path::new("z-service/new.go"));
        });
        assert_eq!(status(&root), before);
        cx.simulate_keystrokes("escape");
        click(cx, "project-label-1");
        poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    }
}

#[gpui::test]
fn empty_search_finds_external_edits_on_refinement_and_reopen(cx: &mut TestAppContext) {
    let tmp = parent();
    let root = tmp.path().canonicalize().unwrap();
    let (view, cx) = workspace(cx);
    cx.update(|w, cx| view.update(cx, |s, cx| s.request_open(root.clone(), w, cx)));
    poll_until(&view, cx, |s| !s.busy);
    cx.simulate_keystrokes("shift-cmd-f");
    for (prefix, suffix) in [("newEntry", "Point"), ("finalEntry", "")] {
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input(prefix);
        debounce(cx);
        poll_until(&view, cx, |s| {
            !s.lookup.loading
                && s.search_hits.is_empty()
                && s.recent_search.is_some()
                && s.lookup.highlight.is_some()
        });
        if suffix.is_empty() {
            cx.simulate_keystrokes("escape");
        }
        let text = format!("package last\nfunc {prefix}{suffix}() {{}}\n");
        fs::write(root.join(LAST), &text).unwrap();
        let before = status(&root);
        if suffix.is_empty() {
            cx.simulate_keystrokes("shift-cmd-f");
        } else {
            cx.simulate_input(suffix);
            debounce(cx);
        }
        cx.update(|_, cx| assert!(!view.read(cx).lookup.reused));
        poll_until(&view, cx, |s| s.reading.preview.is_some());
        cx.update(|_, cx| {
            let s = view.read(cx);
            assert_eq!(s.search_hits.len(), 1);
            assert_eq!(s.search_hits[0].path, Path::new(LAST));
            assert_eq!(s.preview.read(cx).cursor(), text.find(prefix).unwrap());
        });
        assert_eq!(status(&root), before);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[gpui::test]
fn opening_a_parent_indexes_in_background_and_search_still_sees_edits(cx: &mut TestAppContext) {
    let tmp = parent();
    let root = tmp.path().canonicalize().unwrap();
    let before = status(&root);
    let (view, cx) = workspace(cx);
    cx.update(|w, cx| view.update(cx, |s, cx| s.request_open(root.clone(), w, cx)));
    poll_until(&view, cx, |s| {
        s.text_index
            .as_ref()
            .is_some_and(|state| state.index.len() == 2)
    });
    let cancel = cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.plain_folder && s.index_path.is_none() && s.query.read(cx).value().is_empty());
        s.text_index.as_ref().unwrap().cancel.clone()
    });
    assert_eq!(status(&root), before);

    // Earlier insertions should neither shift the other files' filters nor
    // trigger another complete read. An unindexed file is still searchable.
    fs::write(
        root.join("a-service/added.go"),
        "package first\nfunc externalHandler() {}\n",
    )
    .unwrap();
    cx.update(|_, cx| view.update(cx, |s, cx| s.read_snapshot(true, cx)));
    poll_until(&view, cx, |s| s.files.len() == 3);
    assert!(!cancel.load(std::sync::atomic::Ordering::Relaxed));
    let updated = SOURCE.replace("sharedHandler", "externalHandler");
    fs::write(root.join(LAST), &updated).unwrap();
    let after = status(&root);
    cx.simulate_keystrokes("shift-cmd-f");
    cx.simulate_input("externalHandler");
    debounce(cx);
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(s.search_hits.len(), 2);
        assert_eq!(s.search_hits[0].path, Path::new("a-service/added.go"));
        assert_eq!(s.search_hits[1].path, Path::new(LAST));
    });
    cx.simulate_keystrokes("down");
    poll_until(&view, cx, |s| {
        s.reading.hit == 1 && s.reading.preview.is_some()
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            s.preview.read(cx).cursor(),
            updated.find("externalHandler").unwrap()
        );
    });
    cx.simulate_keystrokes("enter");
    poll_until(&view, cx, |s| {
        s.overlay == Overlay::None && s.content_loaded
    });
    cx.update(|_, cx| assert_eq!(view.read(cx).content, updated));
    assert_eq!(status(&root), after);
    click(cx, "close-project-0");
    cx.update(|_, cx| assert!(view.read(cx).text_index.is_none()));
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
}

// Opt-in, standalone measurement. A plain folder uses no Git worker,
// persistent settings, LSP, desktop window or workspace writes.
#[cfg(target_os = "macos")]
#[gpui::test]
fn parent_search_memory_sample(cx: &mut TestAppContext) {
    let Some(root) = std::env::var_os("ALULA_BENCH_FOLDER").map(PathBuf::from) else {
        return;
    };
    let root = root.canonicalize().unwrap();
    assert!(root.is_dir() && !root.ancestors().any(|p| p.join(".git").exists()));
    crate::palette::register_languages();
    let (view, cx) = workspace(cx);
    let sample = |stage: &str| {
        let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::uninit();
        // SAFETY: RUSAGE_INFO_V4 fills exactly this buffer on success.
        let info = unsafe {
            assert_eq!(
                libc::proc_pid_rusage(
                    std::process::id() as i32,
                    libc::RUSAGE_INFO_V4,
                    info.as_mut_ptr().cast()
                ),
                0
            );
            info.assume_init()
        };
        let mut stats = std::mem::MaybeUninit::<libc::malloc_statistics_t>::uninit();
        // SAFETY: passing NULL sums all allocator zones into the given struct.
        let stats = unsafe {
            libc::malloc_zone_statistics(std::ptr::null_mut(), stats.as_mut_ptr());
            stats.assume_init()
        };
        eprintln!(
            "{stage} footprint={} rss={} peak={} heap={}",
            info.ri_phys_footprint,
            info.ri_resident_size,
            info.ri_lifetime_max_phys_footprint,
            stats.size_in_use
        );
    };
    let wait = |cx: &mut gpui::VisualTestContext, ready: fn(&Workspace) -> bool| {
        let start = std::time::Instant::now();
        loop {
            cx.run_until_parked();
            if cx.update(|w, cx| {
                view.update(cx, |s, cx| {
                    s.poll(w, cx);
                    ready(s)
                })
            }) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(180));
            std::thread::sleep(Duration::from_millis(25));
        }
        cx.run_until_parked();
    };
    sample("empty");
    cx.update(|w, cx| {
        view.update(cx, |s, cx| {
            s.settings.refresh_seconds = 0;
            s.settings.lsp_enabled = false;
            s.request_open(root, w, cx);
        })
    });
    wait(cx, |s| !s.busy && s.plain_folder);
    sample("tree");
    wait(cx, |s| {
        s.text_index
            .as_ref()
            .is_some_and(|idx| Arc::strong_count(&idx.cancel) == 1)
    });
    cx.update(|_, cx| {
        let s = view.read(cx);
        eprintln!(
            "files={} indexed={}",
            s.files.len(),
            s.text_index.as_ref().unwrap().index.len()
        );
    });
    sample("indexed");
    for _ in 0..2 {
        cx.simulate_keystrokes("shift-cmd-f cmd-a");
        cx.simulate_input("AlulaMemoryProbeMissing");
        debounce(cx);
        wait(cx, |s| s.recent_search.is_some() && !s.lookup.loading);
        sample("searched");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        sample("dismissed");
        cx.update(|_, cx| view.update(cx, |s, cx| s.read_snapshot(true, cx)));
        wait(cx, |s| s.automatic_refresh.is_none());
        sample("refreshed");
    }
    cx.executor().advance_clock(Duration::from_secs(310));
    wait(cx, |s| {
        s.release_memory_at.is_none() && s.lookup.cache.is_none()
    });
    sample("idle");
    if std::env::var_os("ALULA_BENCH_EXPAND").is_some() {
        click(cx, "expand-all");
        cx.update(|_, cx| assert!(view.read(cx).tree.len() >= view.read(cx).files.len()));
        sample("expanded");
        click(cx, "collapse-all");
        cx.executor().advance_clock(Duration::from_secs(6));
        wait(cx, |s| {
            s.release_memory_at.is_none() && s.expanded.is_empty()
        });
        sample("collapsed");
    }
    click(cx, "close-project-0");
    wait(cx, |s| s.root.is_none());
    sample("closed");
}

#[gpui::test]
fn idle_search_releases_scratch_but_keeps_the_preview_and_index(cx: &mut TestAppContext) {
    let tmp = parent();
    let (view, cx) = workspace(cx);
    cx.update(|w, cx| view.update(cx, |s, cx| s.request_open(tmp.path().to_owned(), w, cx)));
    poll_until(&view, cx, |s| s.plain_folder);
    cx.simulate_keystrokes("shift-cmd-f");
    cx.simulate_input("sharedHandler");
    debounce(cx);
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    let hits = cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.lookup.cache.is_some());
        s.search_hits.clone()
    });
    cx.executor().advance_clock(Duration::from_secs(65));
    poll_until(&view, cx, |s| s.lookup.cache.is_none());
    cx.update(|w, cx| {
        let s = view.read(cx);
        assert!(Arc::ptr_eq(&hits, &s.search_hits));
        assert!(s.reading.preview.is_some());
        assert!(s.query.read(cx).focus_handle(cx).is_focused(w));
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        assert_eq!(s.text_index.as_ref().unwrap().index.len(), 2);
    });
    cx.simulate_keystrokes("down enter");
    poll_until(&view, cx, |s| {
        s.overlay == Overlay::None && s.content_loaded
    });
    cx.update(|_, cx| assert_eq!(view.read(cx).content, SOURCE));
}
