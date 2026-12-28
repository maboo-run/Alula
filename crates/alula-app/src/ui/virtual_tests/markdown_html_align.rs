use super::{markdown_editing::note, *};
use crate::ui::live_markdown::FRAME;
use gpui::{Bounds, Entity, Pixels, VisualTestContext};

fn cell(win: &mut VisualTestContext, index: usize) -> Bounds<Pixels> {
    win.run_until_parked();
    FRAME.with_borrow(|f| f.merged_cells[index])
}

fn buffer(view: &Entity<Workspace>, win: &mut VisualTestContext) -> String {
    win.update(|_, cx| view.read(cx).reader.read(cx).value().to_string())
}

fn content(view: &Entity<Workspace>, win: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
    win.run_until_parked();
    win.update(|_, cx| {
        let field = view.read(cx).tools.controls.cell_input().unwrap().read(cx);
        field.range_rects(0..field.value().len())
    })
}

fn align(win: &mut VisualTestContext, id: &'static str) {
    click(win, "block-handle");
    win.run_until_parked();
    click(win, id);
    win.run_until_parked();
}

#[gpui::test]
fn grid_html_align_existing_text_and_empty_caret(cx: &mut TestAppContext) {
    let raw = "<table>\n<tr><th colspan=2>表头</th></tr>\n<tr><td align=right>甲乙<br>丙</td><td align=center></td></tr>\n</table>\n\n结尾";
    let (view, win, _repo) = note(cx, raw);
    click(win, "source-lock");
    let first = cell(win, 1);
    win.simulate_click(first.center(), Modifiers::default());
    let lines = content(&view, win);
    assert_eq!(lines.len(), 2);
    for line in &lines {
        assert!(
            (line.right() - first.right()).abs() < px(17.),
            "{first:?}, {line:?}"
        );
    }
    win.simulate_click(
        lines[1].origin + point(px(1.), px(6.)),
        Modifiers::default(),
    );
    win.simulate_input("新");
    assert_eq!(buffer(&view, win), raw.replace("丙", "新丙"));
    win.simulate_keystrokes("tab");
    let blank = cell(win, 2);
    win.update(|_, cx| {
        let field = view.read(cx).tools.controls.cell_input().unwrap().read(cx);
        let caret = field.caret_bounds().unwrap();
        assert!(
            (caret.left() - blank.center().x).abs() < px(7.),
            "{caret:?}, {blank:?}"
        );
    });
    win.simulate_input("填");
    let label = content(&view, win)[0];
    assert!(
        (label.center().x - blank.center().x).abs() < px(7.),
        "{label:?}, {blank:?}"
    );
    win.simulate_keystrokes("tab");
    let header = cell(win, 0);
    let label = content(&view, win)[0];
    assert!(
        (label.center().x - header.center().x).abs() < px(7.),
        "{label:?}, {header:?}"
    );
}

#[gpui::test]
fn grid_html_align_wrapped_and_composing(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let raw = format!(
        "<table><tr><td colspan=2 align=right>{}末行</td></tr></table>",
        "字".repeat(24)
    );
    let (view, win, _repo) = note(cx, &raw);
    click(win, "source-lock");
    let b = cell(win, 0);
    win.simulate_click(b.center(), Modifiers::default());
    let lines = content(&view, win);
    assert_eq!(lines.len(), 2);
    win.simulate_click(
        point(b.left() + px(22.), lines[1].center().y),
        Modifiers::default(),
    );
    let field = win.update(|_, cx| view.read(cx).tools.controls.cell_input().unwrap().clone());
    win.update(|w, cx| {
        field.update(cx, |r, cx| {
            r.replace_and_mark_text_in_range(None, "xin", None, w, cx)
        })
    });
    assert_eq!(buffer(&view, win), raw);
    let lines = content(&view, win);
    assert_eq!(lines.len(), 2);
    for line in lines {
        assert!(
            (line.right() - b.right()).abs() < px(17.),
            "{line:?}, {b:?}"
        );
    }
    win.update(|w, cx| field.update(cx, |r, cx| r.replace_text_in_range(None, "新", w, cx)));
    win.run_until_parked();
    assert_eq!(buffer(&view, win), raw.replace("末行", "新末行"));
}

#[gpui::test]
fn grid_html_align_selection_preserves_other_rows_and_undo(cx: &mut TestAppContext) {
    let raw = "<table>\n<tr><th colspan=2>标题</th></tr>\n<tr><td>甲</td><td>乙</td></tr>\n<tr><td>丙</td><td>丁</td></tr>\n</table>\n\n结尾";
    let (view, win, repo) = note(cx, raw);
    click(win, "source-lock");
    let header = cell(win, 0);
    win.simulate_click(header.center(), Modifiers::default());
    align(win, "table-cell-left");
    let left = raw.replace("colspan=2", "colspan=2 align=\"left\"");
    assert_eq!(buffer(&view, win), left);
    assert!((content(&view, win)[0].left() - header.left()).abs() < px(12.));
    let pos = cell(win, 2).center();
    win.simulate_click(pos, Modifiers::default());
    win.simulate_keystrokes("shift-left");
    align(win, "table-cell-right");
    let right = left.replacen("<td>", "<td align=\"right\">", 2);
    assert_eq!(buffer(&view, win), right);
    win.simulate_keystrokes("cmd-z");
    assert_eq!(buffer(&view, win), left);
    win.simulate_keystrokes("shift-cmd-z");
    assert_eq!(buffer(&view, win), right);
    let pos = cell(win, 1).center();
    win.simulate_click(pos, Modifiers::default());
    align(win, "table-cell-center");
    let changed = right.replacen("align=\"right\"", "align=\"center\"", 1);
    assert_eq!(buffer(&view, win), changed);
    win.simulate_keystrokes("cmd-s");
    poll_until(&view, win, |s| !s.busy && !s.tools.modified);
    assert_eq!(
        std::fs::read_to_string(repo.path().join("writing.md")).unwrap(),
        changed
    );
    click(win, "close-tab-0");
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    click(win, "source-lock");
    let b = cell(win, 1);
    win.simulate_click(b.center(), Modifiers::default());
    assert!((content(&view, win)[0].center().x - b.center().x).abs() < px(7.));
}

#[gpui::test]
fn grid_html_align_rich_text_and_images(cx: &mut TestAppContext) {
    let raw = r#"<table><tr><td colspan="2" align="right"><a href="https://example.org"><strong>资料</strong></a><br/><img src="z.png"/><br/><img src="z.png" align="left"/></td></tr><tr><td>甲</td><td>乙</td></tr></table>"#;
    let (view, win, repo) = note(cx, "准备");
    click(win, "close-tab-0");
    image::RgbaImage::new(90, 60)
        .save(repo.path().join("z.png"))
        .unwrap();
    std::fs::write(repo.path().join("writing.md"), raw).unwrap();
    click(win, "file-2");
    poll_until(&view, win, |s| s.content_loaded && s.rendered.is_some());
    click(win, "source-lock");
    let check = |win: &mut VisualTestContext| {
        win.run_until_parked();
        poll_until(&view, win, |_| {
            FRAME.with_borrow(|f| f.grid_images.len() == 2)
        });
        let b = cell(win, 0);
        FRAME.with_borrow(|f| {
            let link = f.grid_links[0].1;
            assert!(
                (link.right() - b.right()).abs() < px(17.),
                "{link:?}, {b:?}"
            );
            assert!(f.grid_bold.iter().any(|s| s == "资料"));
            assert!(
                (f.grid_images[0].right() - b.right()).abs() < px(17.),
                "{:?}, {b:?}",
                f.grid_images
            );
            assert!(
                (f.grid_images[1].left() - b.left()).abs() < px(17.),
                "{:?}, {b:?}",
                f.grid_images
            );
            link.center()
        })
    };
    let p = check(win);
    win.simulate_click(p, Modifiers::default());
    let p = check(win);
    win.update(|_, cx| {
        let field = view.read(cx).tools.controls.cell_input().unwrap().read(cx);
        let value = field.value();
        let pictures = FRAME.with_borrow(|f| f.grid_images.clone());
        for ((at, object), pic) in value.match_indices('\u{fffc}').zip(pictures) {
            let delta = point(px(10.), px(0.));
            assert_eq!(field.index_for_mouse_position(pic.center() - delta), at);
            assert_eq!(
                field.index_for_mouse_position(pic.center() + delta),
                at + object.len()
            );
        }
    });
    win.simulate_click(
        p,
        Modifiers {
            platform: true,
            ..Default::default()
        },
    );
    assert_eq!(win.opened_url().as_deref(), Some("https://example.org"));
    assert_eq!(buffer(&view, win), raw);
}
