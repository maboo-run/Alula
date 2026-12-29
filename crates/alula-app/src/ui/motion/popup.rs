//! On dismissal only the previous paint is replayed, so focus, hit testing and
//! cancellation change immediately. Nested dialogs never restart the sheet.
use super::*;

pub(in crate::ui) struct Fade {
    key: &'static str,
    transition: Transition,
    last: Option<Instant>,
    shown: bool,
    pub(in crate::ui) opacity: f32,
}

impl Fade {
    pub(super) fn new(key: &'static str) -> Self {
        Self {
            key,
            transition: Transition::new(false, 130.),
            last: None,
            shown: false,
            opacity: 0.,
        }
    }

    fn layer(
        &mut self,
        content: Option<AnyElement>,
        reduced: bool,
        w: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let shown = content.is_some();
        let now = cx.background_executor().now();
        let elapsed = self
            .last
            .replace(now)
            .filter(|_| self.shown == shown)
            .map_or(0., |last| now.duration_since(last).as_secs_f64() * 1000.);
        self.shown = shown;
        self.opacity =
            self.transition
                .advance(shown, if shown { elapsed } else { elapsed * 1.4 }, reduced);
        if self.transition.running() {
            w.request_animation_frame();
        }
        if reduced {
            return content;
        }
        if !shown && self.opacity == 0. {
            return None;
        }
        let key = self.key;
        let layer = Layer {
            key,
            opacity: self.opacity,
            child: content.unwrap_or_else(|| div().absolute().inset_0().into_any_element()),
            shown,
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .when(self.transition.running(), |d| {
                    d.debug_selector(move || key.into())
                })
                .child(layer)
                .into_any_element(),
        )
    }
}

struct Layer {
    key: &'static str,
    opacity: f32,
    child: AnyElement,
    shown: bool,
}
impl IntoElement for Layer {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for Layer {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(w, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(w, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        w.paint_transient_layer(
            self.key,
            self.opacity,
            self.shown.then_some(&mut self.child),
            cx,
        );
    }
}

impl Workspace {
    pub(in crate::ui) fn git_layers(
        &mut self,
        reduced: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Option<AnyElement>) {
        let sheet = match self.overlay {
            Overlay::Branches | Overlay::Worktrees => Some(self.branches_view(cx)),
            Overlay::Compare => Some(self.compare_picker(w, cx)),
            Overlay::Transfer => Some(self.transfer_view(cx)),
            Overlay::Containing => Some(self.containing_card(cx)),
            Overlay::SourceReview => Some(self.source_review_card(cx)),
            _ => None,
        };
        let dialog = self.dialog.is_git().then(|| self.dialog_view(cx));
        (
            self.motion.git_sheet.layer(
                sheet,
                reduced || (self.overlay != Overlay::None && !self.overlay.is_git()),
                w,
                cx,
            ),
            self.motion.git_dialog.layer(
                dialog,
                reduced || (self.dialog != Dialog::None && !self.dialog.is_git()),
                w,
                cx,
            ),
        )
    }
}
impl Overlay {
    pub(in crate::ui) fn is_git(self) -> bool {
        matches!(
            self,
            Self::Branches
                | Self::Worktrees
                | Self::Compare
                | Self::Transfer
                | Self::Containing
                | Self::SourceReview
        )
    }
}
impl Dialog {
    pub(in crate::ui) fn is_git(self) -> bool {
        self.is_commit() || matches!(self, Self::Branch | Self::Stash | Self::ConfirmStash)
    }
}
