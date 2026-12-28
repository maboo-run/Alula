use super::*;
use gpui::{Entity, Pixels, Point, VisualTestContext};
use gpui_component::input::RopeExt;
use std::time::Duration;

pub(super) fn hit(
    view: &Entity<Workspace>,
    cx: &mut VisualTestContext,
    needle: &str,
) -> Point<Pixels> {
    cx.update(|_, cx| {
        let s = view.read(cx);
        let preview = s.secondary_reader();
        let input = if preview { &s.preview } else { &s.reader }.read(cx);
        let i = usize::from(preview);
        let p = input
            .text()
            .offset_to_point(input.value().find(needle).unwrap());
        let b = input.code_match_bounds(p.row, p.column..p.column + needle.len())[0];
        s.reading.bounds[i].get().origin
            + point(
                px(-s.viewport.x[i].get()),
                px(s.viewport.row_y(preview, p.row)),
            )
            + b.center()
    })
}

fn visible(view: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<(String, String)> {
    cx.update(|_, cx| {
        let h = view.read(cx).reading.hover.as_ref()?.preview.as_ref()?;
        Some((h.signature.clone(), h.location.clone()))
    })
}

fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(270));
    cx.run_until_parked();
}

#[gpui::test]
fn java_annotation_prefix_hover_menu_and_search_preview(cx: &mut TestAppContext) {
    use super::compare::git;
    use gpui::MouseButton;
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path().canonicalize().unwrap();
    git(&root, &["init", "-q"]);
    let caller = "package app;\n\n@Track(\"收货\")\nclass Action {}\n".to_owned()
        + &"// padding\n".repeat(80);
    let annotation = "package app;\npublic @interface Track { String value(); }\n";
    std::fs::write(root.join("Action.java"), &caller).unwrap();
    std::fs::write(root.join("Track.java"), annotation).unwrap();
    git(&root, &["add", "."]);
    let status = || git(&root, &["status", "--porcelain"]);
    let before = status();
    let (view, cx) = workspace(cx);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root.clone(), cx)));
    poll_until(&view, cx, |s| s.snapshot.is_some() && !s.busy);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == caller);
    let cmd = Modifiers {
        platform: true,
        ..Default::default()
    };
    // Use the left half of the glyph. The right half rounds to the first letter.
    let prefix = |cx: &mut VisualTestContext| {
        let p = hit(&view, cx, "@") - point(px(2.), px(0.));
        cx.update(|_, cx| {
            let s = view.read(cx);
            let input = if s.secondary_reader() {
                &s.preview
            } else {
                &s.reader
            }
            .read(cx);
            assert_eq!(input.index_for_mouse_position(p), caller.find('@').unwrap());
        });
        cx.simulate_mouse_move(p, None, cmd);
        settle(cx);
        assert_eq!(visible(&view, cx).unwrap().1, "Track.java:2");
        let underline = cx.debug_bounds("symbol-underline").unwrap();
        assert!(underline.left() <= p.x && underline.right() > hit(&view, cx, "Track").x);
        p
    };
    let p = prefix(cx);
    for delta in [-140., 140.] {
        cx.simulate_event(ScrollWheelEvent {
            position: p,
            delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
            touch_phase: TouchPhase::Started,
            ..Default::default()
        });
        settle(cx);
        assert!(visible(&view, cx).is_none());
    }
    let blank = p + point(px(210.), px(0.));
    cx.simulate_click(blank, Modifiers::default());
    cx.simulate_mouse_down(p, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(p, MouseButton::Right, Modifiers::default());
    click(cx, "menu-declaration");
    poll_until(&view, cx, |s| s.content_loaded && s.content == annotation);
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).reader.read(cx).cursor(),
            annotation.find("Track").unwrap()
        )
    });
    cx.simulate_keystrokes("shift-cmd-f");
    cx.simulate_input("Action.java");
    settle(cx);
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    let p = prefix(cx);
    cx.simulate_click(p, cmd);
    poll_until(&view, cx, |s| {
        s.reading
            .preview
            .as_ref()
            .is_some_and(|t| t.source.path().ends_with("Track.java"))
            && s.lookup.pending_preview.is_none()
    });
    cx.update(|_, cx| {
        let preview = view.read(cx).preview.read(cx);
        assert_eq!(preview.value().as_ref(), annotation);
        assert_eq!(preview.cursor(), annotation.find("Track").unwrap());
    });
    cx.simulate_keystrokes("escape");
    click(cx, "git");
    click(cx, "read-change-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == caller);
    let p = point(
        cx.debug_bounds("text-1").unwrap().left() + px(2.),
        cx.debug_bounds("cell-1-3").unwrap().center().y,
    );
    cx.simulate_mouse_move(p, None, cmd);
    settle(cx);
    assert_eq!(visible(&view, cx).unwrap().1, "Track.java:2");
    cx.simulate_click(p, cmd);
    poll_until(&view, cx, |s| {
        s.page == Page::Code && s.content_loaded && s.content == annotation
    });
    assert_eq!(status(), before);
}

#[gpui::test]
fn command_hover_is_transient_and_does_not_move_the_caret_or_consume_clicks(
    cx: &mut TestAppContext,
) {
    let (view, cx) = workspace(cx);
    let _dir = test_repo(&view, cx);
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded);
    let before = cx.update(|_, cx| {
        let s = view.read(cx);
        (
            s.reader.read(cx).cursor(),
            s.session.offset(),
            s.reading.serial,
            s.status.clone(),
        )
    });
    let word = hit(&view, cx, "makeReport");
    let cmd = Modifiers {
        platform: true,
        ..Default::default()
    };
    cx.simulate_mouse_move(word, None, Modifiers::default());
    settle(cx);
    assert!(cx.debug_bounds("symbol-hover").is_none());
    cx.simulate_modifiers_change(cmd);
    cx.run_until_parked();
    assert!(cx.debug_bounds("symbol-hover").is_none());
    settle(cx);
    assert_eq!(
        visible(&view, cx),
        Some(("func makeReport(n int) (int,error)".into(), "b.go:2".into()))
    );
    let panel = cx
        .debug_bounds("symbol-hover")
        .expect("signature above symbol");
    let underline = cx.debug_bounds("symbol-underline").unwrap();
    assert!(panel.bottom() < word.y && panel.size.height <= px(36.));
    assert!(underline.left() < word.x && underline.right() > word.x && underline.top() > word.y);
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert_eq!(
            before,
            (
                s.reader.read(cx).cursor(),
                s.session.offset(),
                s.reading.serial,
                s.status.clone()
            )
        );
        assert!(s.reading.candidates.is_none());
    });
    cx.simulate_modifiers_change(Modifiers::default());
    cx.run_until_parked();
    assert!(visible(&view, cx).is_none());
    cx.simulate_mouse_move(word, None, cmd);
    settle(cx);
    cx.simulate_event(gpui::MouseExitEvent {
        position: word,
        modifiers: cmd,
        ..Default::default()
    });
    cx.run_until_parked();
    assert!(
        visible(&view, cx).is_none(),
        "leaving the window dismisses a preview"
    );
    cx.simulate_mouse_move(word, None, cmd);
    settle(cx);
    cx.simulate_click(word, cmd);
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func makeReport")
    });
    cx.simulate_keystrokes("alt-cmd-left");
    poll_until(&view, cx, |s| {
        s.content_loaded && s.content.contains("func run")
    });
}

#[gpui::test]
fn implementation_hover_cancels_on_blank_space_scroll_or_tab_change(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let source="import { Store, VERSION } from './model';\nexport function test(store: Store) { return '你好' + store.lookup() + VERSION; }\n".to_owned()+&"// padding\n".repeat(110);
    let model = "export interface Store { lookup(): string; }\nexport class Database implements Store {\n  lookup(): string { return 'db'; }\n}\nexport const VERSION = '1.0';\n";
    std::fs::write(root.join("main.ts"), &source).unwrap();
    std::fs::write(root.join("model.ts"), model).unwrap();
    let db = root.join(".git/symbols.db");
    let mut writer = alula_code::SymbolIndex::open(&db).unwrap();
    writer
        .refresh(
            &root,
            &Default::default(),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
    drop(writer);
    cx.update(|_, cx| view.update(cx, |s, cx| s.open(root, cx)));
    poll_until(&view, cx, |s| {
        s.snapshot.is_some() && !s.busy && s.files.len() == 2
    });
    click(cx, "file-0");
    poll_until(&view, cx, |s| s.content_loaded && s.content == source);
    cx.update(|_, cx| {
        view.update(cx, |s, _| {
            s.index_path = Some(db);
            s.index_ready = true;
        })
    });
    let method = hit(&view, cx, "lookup");
    let cmd = Modifiers {
        platform: true,
        ..Default::default()
    };
    let implementation = Modifiers { alt: true, ..cmd };
    let blank = cx.update(|_, cx| view.read(cx).reading.bounds[0].get().center());
    cx.simulate_mouse_move(method, None, implementation);
    cx.simulate_mouse_move(blank, None, implementation);
    settle(cx);
    assert!(cx.debug_bounds("symbol-hover").is_none());
    cx.simulate_mouse_move(method, None, implementation);
    settle(cx);
    assert_eq!(
        visible(&view, cx),
        Some(("lookup(): string".into(), "model.ts:3".into()))
    );
    cx.simulate_modifiers_change(cmd);
    settle(cx);
    assert_eq!(visible(&view, cx).unwrap().1, "model.ts:1");
    let value = hit(&view, cx, "VERSION;");
    cx.simulate_mouse_move(value, None, cmd);
    settle(cx);
    assert_eq!(
        visible(&view, cx),
        Some(("export const VERSION = '1.0';".into(), "model.ts:5".into()))
    );
    cx.simulate_mouse_move(blank, None, cmd);
    assert!(visible(&view, cx).is_none());
    cx.simulate_mouse_move(method, None, implementation);
    settle(cx);
    assert!(visible(&view, cx).is_some());
    cx.simulate_event(ScrollWheelEvent {
        position: method,
        modifiers: implementation,
        delta: ScrollDelta::Pixels(point(px(0.), px(-70.))),
        touch_phase: TouchPhase::Started,
    });
    settle(cx);
    assert!(visible(&view, cx).is_none());
    cx.simulate_event(ScrollWheelEvent {
        position: method,
        modifiers: implementation,
        delta: ScrollDelta::Pixels(point(px(0.), px(70.))),
        touch_phase: TouchPhase::Started,
    });
    cx.run_until_parked();
    cx.simulate_mouse_move(method, None, implementation);
    cx.run_until_parked();
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content_loaded && s.content == model);
    settle(cx);
    assert!(visible(&view, cx).is_none());
}

#[gpui::test]
fn search_preview_uses_its_own_document_and_ignores_a_stale_source(cx: &mut TestAppContext) {
    let (view, cx) = workspace(cx);
    let dir = test_repo(&view, cx);
    click(cx, "file-1");
    poll_until(&view, cx, |s| s.content_loaded);
    cx.simulate_keystrokes("shift-cmd-f");
    cx.simulate_input("makeReport(42)");
    settle(cx);
    poll_until(&view, cx, |s| s.reading.preview.is_some());
    let word = hit(&view, cx, "makeReport");
    let cmd = Modifiers {
        platform: true,
        ..Default::default()
    };
    cx.simulate_mouse_move(word, None, cmd);
    settle(cx);
    assert_eq!(visible(&view, cx).unwrap().1, "b.go:2");
    cx.simulate_modifiers_change(Modifiers::default());
    cx.run_until_parked();
    std::fs::write(dir.path().join("a.go"), "package demo\nfunc run(){}\n").unwrap();
    cx.simulate_mouse_move(word, None, cmd);
    settle(cx);
    assert!(visible(&view, cx).is_none());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let s = view.read(cx);
        assert!(s.overlay == Overlay::None && s.content.contains("func makeReport"));
    });
}
