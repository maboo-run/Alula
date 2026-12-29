use super::*;
use gpui::MouseButton;

pub(super) fn advance(win: &mut VisualTestContext, ms: u64) {
    win.executor().advance_clock(Duration::from_millis(ms));
    win.update(|w, _| w.refresh());
    win.run_until_parked();
}

pub(super) fn drag(win: &mut VisualTestContext, width: f32) {
    let pane = win.debug_bounds("ssh-sidebar").unwrap();
    let start = point(pane.right() + px(3.), pane.center().y);
    let target = point(px(width), start.y);
    let left = MouseButton::Left;
    let mods = Modifiers::default();
    win.simulate_mouse_move(start, None, mods);
    win.simulate_mouse_down(start, left, mods);
    win.simulate_mouse_move(start + point(px(8.), px(0.)), Some(left), mods);
    win.run_until_parked();
    win.simulate_mouse_move(target, Some(left), mods);
    win.run_until_parked();
    win.simulate_mouse_up(target, left, mods);
    win.run_until_parked();
    assert_eq!(
        win.debug_bounds("ssh-sidebar").unwrap().size.width,
        px(width - 6.)
    );
}

#[gpui::test]
fn ssh_sidebar_drag_animation_and_tab_isolation(cx: &mut TestAppContext) {
    let (view, win) = workspace(cx);
    win.simulate_resize(size(px(1000.), px(640.)));
    let local = win.update(|_, cx| {
        view.update(cx, |s, _| {
            s.settings.reduced_motion = false;
            s.settings.sidebar_width
        })
    });
    let first = new_tab(&view, win);
    for width in [230., 480., 367.] {
        drag(win, width);
        win.update(|_, cx| {
            let settings = &view.read(cx).settings;
            assert_eq!(settings.ssh_sidebar_width, width);
            assert_eq!(settings.sidebar_width, local);
        });
    }

    let body_left = |win: &mut VisualTestContext| win.debug_bounds("ssh-body").unwrap().left();
    let open = body_left(win);
    let footer = win.debug_bounds("ssh-footer").unwrap();
    click(win, "sidebar-toggle");
    advance(win, 95);
    let halfway = body_left(win);
    assert!(
        halfway > px(150.) && halfway < open - px(150.),
        "{halfway:?} / {open:?}"
    );
    // Reverse before the panel is fully closed.
    click(win, "sidebar-toggle");
    advance(win, 40);
    assert!(body_left(win) > halfway && body_left(win) < open);
    advance(win, 200);
    assert_eq!(body_left(win), open);
    click(win, "sidebar-toggle");
    advance(win, 200);
    let closed = body_left(win);
    assert!(closed < px(8.));
    assert_eq!(win.debug_bounds("ssh-footer").unwrap(), footer);

    let second = new_tab(&view, win);
    assert_eq!(body_left(win), open);
    click(win, "ssh-project-tab-0");
    assert_eq!(body_left(win), closed);
    win.update(|_, cx| {
        assert!(first.read(cx).sidebar_hidden);
        assert!(!second.read(cx).sidebar_hidden);
    });
    click(win, "sidebar-toggle");
    advance(win, 95);
    assert_eq!(body_left(win), halfway);
    advance(win, 200);
    assert_eq!(body_left(win), open);
    win.update(|_, cx| view.update(cx, |s, _| s.settings.reduced_motion = true));
    click(win, "sidebar-toggle");
    assert_eq!(body_left(win), closed);
    click(win, "sidebar-toggle");
    assert_eq!(body_left(win), open);
}
