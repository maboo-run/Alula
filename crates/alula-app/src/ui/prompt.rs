//! Application-wide GPUI prompts. Keep the caller's answer indices and
//! GPUI's focus restoration, including for dialogs opened from a menu.
use super::*;
use std::collections::HashMap;

#[derive(Default)]
struct Prompts(HashMap<WindowId, WeakEntity<Confirmation>>);
impl Global for Prompts {}

pub(super) struct Confirmation {
    focus: FocusHandle,
    level: PromptLevel,
    pub(super) title: String,
    detail: Option<String>,
    pub(super) choices: Vec<PromptButton>,
    cancel: usize,
    selected: Option<usize>,
}

pub(super) fn active(w: &Window, cx: &App) -> Option<Entity<Confirmation>> {
    cx.try_global::<Prompts>()?
        .0
        .get(&w.window_handle().window_id())?
        .upgrade()
}

pub(super) fn install(cx: &mut App) {
    if cx.has_global::<Prompts>() {
        return;
    }
    cx.set_global(Prompts::default());
    cx.set_prompt_builder(|level, message, detail, choices, handle, w, cx| {
        let view = cx.new(|cx| Confirmation {
            focus: cx.focus_handle(),
            level,
            title: message.into(),
            detail: detail.map(str::to_owned),
            choices: choices.to_vec(),
            cancel: choices
                .iter()
                .position(|c| matches!(c, PromptButton::Cancel(_)))
                .unwrap_or(0),
            selected: None,
        });
        cx.global_mut::<Prompts>()
            .0
            .insert(w.window_handle().window_id(), view.downgrade());
        handle.with_view(view, w, cx)
    });
}

// A delayed Git or theme response must never replace a pending decision.
// The first choice is always safe. A destructive action is always last.
pub(super) fn ask(
    w: &mut Window,
    level: PromptLevel,
    title: &str,
    detail: Option<&str>,
    choices: &[&str],
    cx: &mut App,
) -> impl Future<Output = Result<usize, ()>> + use<> {
    let answer = active(w, cx)
        .is_none()
        .then(|| w.prompt(level, title, detail, choices, cx));
    async move { answer.ok_or(())?.await.map_err(|_| ()) }
}

pub(super) fn backdrop() -> Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(hsla(0., 0., 0., 0.32))
        .flex()
        .items_center()
        .justify_center()
}

pub(super) fn card(cx: &App, width: Pixels) -> Div {
    popover_card(cx)
        .w(width)
        .max_w_full()
        .flex()
        .flex_col()
        .p_4()
        .gap_4()
}

pub(super) fn heading() -> Div {
    div().text_base().font_weight(FontWeight::SEMIBOLD)
}

impl EventEmitter<PromptResponse> for Confirmation {}

impl Focusable for Confirmation {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Confirmation {
    fn answer(&self, index: usize, w: &Window, cx: &mut Context<Self>) {
        if index < self.choices.len() {
            cx.global_mut::<Prompts>()
                .0
                .remove(&w.window_handle().window_id());
            cx.emit(PromptResponse(index));
        }
    }

    pub(super) fn key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        w.prevent_default();
        cx.stop_propagation();
        let index = self.selected.unwrap_or(self.cancel);
        let n = self.choices.len();
        if n == 0 || k.modifiers.platform || k.modifiers.control || k.modifiers.alt {
            return;
        }
        match k.key.as_str() {
            "escape" => self.answer(self.cancel, w, cx),
            "enter" | "space" => self.answer(index, w, cx),
            "left" | "right" | "tab" => {
                let backwards = k.key == "left" || k.key == "tab" && k.modifiers.shift;
                self.selected = Some((index + if backwards { n - 1 } else { 1 }) % n);
                cx.notify();
            }
            _ => {}
        }
    }
}

impl Render for Confirmation {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let danger = self.level == PromptLevel::Critical;
        let width = if self.choices.len() > 2 { 480. } else { 392. };
        let mut buttons = div()
            .flex()
            .items_center()
            .justify_end()
            .flex_wrap()
            .gap_2();
        for (index, choice) in self.choices.iter().enumerate() {
            let last = index + 1 == self.choices.len();
            let primary = if danger { index == 1 && !last } else { last };
            let button = Button::new(("prompt-choice", index))
                .debug_selector(move || format!("prompt-choice-{index}"))
                .small()
                .label(choice.label().clone())
                .when(danger && last, |b| {
                    b.danger().when(self.choices.len() > 2, |b| b.outline())
                })
                .when(primary, |b| b.primary())
                .when(self.selected == Some(index), |b| b.selected(true))
                .on_click(cx.listener(move |s, _, w, cx| s.answer(index, w, cx)));
            buttons = buttons.child(button);
        }
        let body = div()
            .id("prompt-body")
            .debug_selector(|| "prompt-body".into())
            .max_h(w.viewport_size().height * 0.55)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .child(heading().flex_shrink_0().child(self.title.clone()))
            .when_some(self.detail.clone(), |d, text| {
                d.child(
                    div()
                        .debug_selector(|| "prompt-detail".into())
                        .text_sm()
                        .flex_shrink_0()
                        .text_color(cx.theme().muted_foreground)
                        .child(text),
                )
            });
        backdrop()
            .size_full()
            .cursor_default()
            .track_focus(&self.focus)
            .font_family(cx.theme().font_family.clone())
            .text_sm()
            .on_action(cx.listener(|_, _: &Quit, _, cx| cx.stop_propagation()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                card(cx, px(width).min(w.viewport_size().width - px(24.)))
                    .debug_selector(|| "prompt-card".into())
                    .child(body)
                    .child(buttons),
            )
    }
}
