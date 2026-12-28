//! A passive source preview owns its own task and never drives the navigation
//! session, the caret, history, language server or candidate popover.
use super::*;
use alula_platform::tf;
use gpui_component::input::RopeExt;
use navigation::{Intent, SourceId};

pub(super) struct Hover {
    hit: Hit,
    cancel: Arc<AtomicBool>,
    _task: Task<()>,
    pub(super) preview: Option<Preview>,
}

impl Drop for Hover {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, PartialEq)]
enum Origin {
    Reader {
        source: SourceId,
        secondary: bool,
        offset: usize,
    },
    Diff {
        left: bool,
        position: navigation::Position,
        key: RequestKey,
    },
}

enum Body {
    Reader(gpui_component::Rope, usize),
    Diff(String, navigation::Position),
}

#[derive(PartialEq)]
struct Hit {
    origin: Origin,
    intent: Intent,
    anchor: Bounds<Pixels>,
    segments: Vec<Bounds<Pixels>>,
    pane: Bounds<Pixels>,
    scroll: Point<Pixels>,
}

pub(super) struct Preview {
    pub(super) signature: String,
    pub(super) location: String,
    badge: String,
}

// Use the source snapshot bound to the visible reader. Recheck the destination
// revision on the worker too, just as a committed jump would.
fn preview(
    result: navigation::Resolution,
    source: &SourceId,
    text: &str,
    limit: usize,
) -> Option<Preview> {
    let target = result.targets.first()?;
    let other;
    let body = if target.source == *source {
        text
    } else {
        other = target.source.read(limit).ok()?;
        &other
    };
    if !target.verify(body) {
        return None;
    }
    let label = candidates::result_kind(&result);
    let badge = if result.targets.len() > 1 || result.truncated {
        tf!(
            "{}{} 个{}",
            "{}{} {}",
            result.targets.len(),
            if result.truncated { "+" } else { "" },
            label
        )
    } else {
        label.to_owned()
    };
    let mut signature = target.line.trim();
    // Leave assignments intact, including braces inside string constants.
    if let Some((head, _)) = signature.split_once(" {")
        && !head.contains('=')
        && (head.contains(')')
            || head.contains("interface")
            || head.contains("class ")
            || head.contains("struct"))
    {
        signature = head;
    }
    Some(Preview {
        signature: signature.replace('\t', "    "),
        location: format!(
            "{}:{}",
            tabs::filename(&target.source.display(), 34),
            target.position.row + 1
        ),
        badge,
    })
}

// The search popover occludes the workspace's normal mouse listeners.
// Observe the active reader hitbox in capture without consuming events.
pub(super) fn install(view: WeakEntity<Workspace>, hit: Hitbox, window: &mut Window) {
    fn dismiss<E: MouseEvent>(view: WeakEntity<Workspace>, window: &mut Window) {
        window.on_mouse_event(move |_: &E, phase, _, cx| {
            if phase.capture() {
                let _ = view.update(cx, |s, cx| s.clear_symbol_hover(cx));
            }
        });
    }
    dismiss::<MouseExitEvent>(view.clone(), window);
    dismiss::<MouseDownEvent>(view.clone(), window);
    dismiss::<ScrollWheelEvent>(view.clone(), window);
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
        if !phase.capture() {
            return;
        }
        let eligible =
            e.pressed_button.is_none() && e.modifiers != Modifiers::default() && hit.is_hovered(w);
        if !eligible
            && !view
                .read_with(cx, |s, _| s.reading.hover.is_some())
                .unwrap_or(false)
        {
            return;
        }
        let _ = view.update(cx, |s, cx| {
            if eligible {
                s.update_symbol_hover(e.position, e.modifiers, cx);
            } else {
                s.clear_symbol_hover(cx);
            }
        });
    });
}

impl Workspace {
    fn hover_hit(&self, point_at: Point<Pixels>, modifiers: Modifiers, cx: &App) -> Option<Hit> {
        if modifiers == Modifiers::default()
            || self.dialog != Dialog::None
            || self.tools.menu.is_some()
            || self.reading.picker_open()
            || self.reading.notice.is_some()
            || self.tools.modified
            || self.editing_conflict
            || self.tools.saving
            || !matches!(self.overlay, Overlay::None | Overlay::Search)
        {
            return None;
        }
        let intent = self.click_intent(modifiers, false)?;
        let secondary = self.secondary_reader();
        let review = !secondary && self.is_diff_view();
        if review {
            if self.busy
                || !self.content_loaded
                || self.rendered.is_some()
                || self.picture.is_some()
            {
                return None;
            }
            if self.preview_left.is_none() {
                let list = self.diff_scroll.0.borrow();
                let pane = list.base_handle.bounds();
                let word = self.diff_word(point_at)?;
                return Some(Hit {
                    origin: Origin::Diff {
                        left: word.left,
                        position: word.position,
                        key: self.session.key(),
                    },
                    anchor: word.anchor,
                    segments: word.segments,
                    intent,
                    pane,
                    scroll: point(px(self.display.offset.get()), list.base_handle.offset().y),
                });
            }
        }
        let i = usize::from(secondary);
        let pane = self.reading.bounds[i].get();
        if !pane.contains(&point_at) {
            return None;
        }
        let source = if secondary {
            if self.lookup.pending_preview.is_some()
                || self.lookup.markdown.is_some()
                || self.preview_picture.is_some()
            {
                return None;
            }
            Some(&self.reading.preview.as_ref()?.source)
        } else if review {
            None
        } else {
            if self.page != Page::Code
                || !self.content_loaded
                || self.rendered.is_some()
                || self.picture.is_some()
            {
                return None;
            }
            Some(self.reading.sources.get(self.selected.as_ref()?)?)
        };
        let input = if secondary {
            &self.preview
        } else {
            &self.reader
        }
        .read(cx);
        let text = input.text();
        let at = input.index_for_mouse_position(point_at);
        if at > text.len() || !text.is_char_boundary(at) || text.len() > 8 * 1024 * 1024 {
            return None;
        }
        // The input rounds to the closest caret. Check the actual glyph
        // rectangles below to reject whitespace after the last character.
        let path = source.map(SourceId::path).or(self.selected.as_deref())?;
        let word = words::hover_span(path, at, text.chars_at(at).reversed(), text.chars_at(at))?;
        let start = word.start;
        let pos = text.offset_to_point(start);
        let pan = self.viewport.x[i].get();
        let origin = pane.origin + point(px(-pan), px(self.viewport.row_y(secondary, pos.row)));
        let segments = input
            .code_match_bounds(pos.row, pos.column..pos.column + word.len())
            .into_iter()
            .map(|mut b| {
                b.origin += origin;
                b.intersect(&pane)
            })
            .filter(|b| b.size.width > px(0.) && b.size.height > px(1.))
            .collect::<Vec<_>>();
        let anchor = *segments.iter().find(|b| b.contains(&point_at))?;
        Some(Hit {
            origin: if let Some(source) = source {
                Origin::Reader {
                    source: source.clone(),
                    secondary,
                    offset: start,
                }
            } else {
                Origin::Diff {
                    left: self.preview_left?,
                    position: navigation::Position {
                        row: pos.row,
                        byte: pos.column,
                    },
                    key: self.session.key(),
                }
            },
            intent,
            anchor,
            segments,
            pane,
            scroll: point(px(pan), input.scroll_top()),
        })
    }

    pub(super) fn clear_symbol_hover(&mut self, cx: &mut Context<Self>) {
        if self.reading.hover.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn update_symbol_hover(
        &mut self,
        at: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let Some(hit) = self.hover_hit(at, modifiers, cx) else {
            self.clear_symbol_hover(cx);
            return;
        };
        if self.reading.hover.as_ref().is_some_and(|h| h.hit == hit) {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = cancel.clone();
        let session = self.session.key();
        let origin = hit.origin.clone();
        let intent = hit.intent;
        let db = self.index_path.clone().filter(|_| self.index_ready);
        let files = self.files.clone();
        let go = self.go_overrides();
        let roots = self.settings.sdk_roots.clone();
        let scan = self.settings.scan_file_mib;
        let analysis = self.analysis.clone();
        let limit = self.reader_file_limit();
        let task = cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(170))
                .await;
            // Wait until the pointer settles before copying a review snapshot.
            let Ok(Some((source, body))) = weak.read_with(cx, |s, cx| {
                if !s.session.accepts(&session) || worker.load(Ordering::Relaxed) {
                    return None;
                }
                match origin {
                    Origin::Reader {
                        source,
                        secondary,
                        offset,
                    } => {
                        let input = if secondary { &s.preview } else { &s.reader };
                        Some((source, Body::Reader(input.read(cx).text().clone(), offset)))
                    }
                    Origin::Diff { left, position, .. } => {
                        let source =
                            SourceId::project(s.root.as_deref()?, s.selected.as_deref()?).ok()?;
                        let text = if left { &s.old_text } else { &s.content };
                        (text.len() <= 8 * 1024 * 1024)
                            .then(|| (source, Body::Diff(text.clone(), position)))
                    }
                }
            }) else {
                return;
            };
            let stop = worker.clone();
            let answer = cx
                .background_executor()
                .spawn(async move {
                    if stop.load(Ordering::Relaxed) {
                        return None;
                    }
                    let (text, offset) = match body {
                        Body::Reader(rope, offset) => {
                            let text = rope.to_string();
                            if source.read(limit).ok()? != text {
                                return None;
                            }
                            (text, offset)
                        }
                        Body::Diff(text, position) => {
                            let offset = position.offset(&text)?;
                            (text, offset)
                        }
                    };
                    let index =
                        db.and_then(|p| navigation::open_index(&p, source.project_root()).ok());
                    let result = navigation::resolve_with_analysis(
                        index.as_ref(),
                        navigation::Query {
                            source: &source,
                            text: &text,
                            offset,
                            intent,
                            cancel: &stop,
                        },
                        &files,
                        go,
                        &roots,
                        None,
                        navigation::Scan {
                            mib: scan,
                            cache: &analysis,
                        },
                    )
                    .ok()?;
                    if stop.load(Ordering::Relaxed) {
                        return None;
                    }
                    preview(result, &source, &text, limit)
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if s.session.accepts(&session)
                    && !worker.load(Ordering::Relaxed)
                    && let Some(h) = s.reading.hover.as_mut()
                    && Arc::ptr_eq(&h.cancel, &worker)
                    && answer.is_some()
                {
                    h.preview = answer;
                    cx.notify();
                }
            });
        });
        self.reading.hover = Some(Hover {
            hit,
            cancel,
            _task: task,
            preview: None,
        });
        // Hit testing already knows the glyph bounds. Only the signature card
        // needs to wait for the debounced background lookup.
        cx.notify();
    }

    pub(super) fn symbol_hover_layer(&mut self, w: &Window, cx: &App) -> Option<AnyElement> {
        let hover = self.reading.hover.as_ref()?;
        if self
            .hover_hit(w.mouse_position(), w.modifiers(), cx)
            .as_ref()
            != Some(&hover.hit)
        {
            self.reading.hover = None;
            return None;
        }
        let blue = if cx.theme().is_dark() {
            rgb(0x65b5ff)
        } else {
            rgb(0x146ad6)
        };
        let mut layer = div().absolute().inset_0();
        for segment in &hover.hit.segments {
            layer = layer.child(
                div()
                    .debug_selector(|| "symbol-pointer".into())
                    .absolute()
                    .left(segment.left())
                    .top(segment.top())
                    .w(segment.size.width)
                    .h(segment.size.height)
                    .cursor_pointer()
                    .child(
                        div()
                            .debug_selector(|| "symbol-underline".into())
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom(px(0.5))
                            .h(px(1.5))
                            .bg(blue),
                    ),
            );
        }
        let Some(preview) = hover.preview.as_ref() else {
            return Some(layer.into_any_element());
        };
        let area = hover.hit.anchor;
        let size = w.viewport_size();
        let measure = |s: &str| {
            s.chars()
                .map(|c| if c.is_ascii() { 7.5 } else { 13. })
                .sum::<f32>()
        };
        let desired = measure(&preview.signature)
            + measure(&preview.location)
            + measure(&preview.badge)
            + 42.;
        let width = (size.width - px(16.)).clamp(px(1.), px(desired.min(700.)));
        let left = area
            .left()
            .clamp(px(8.), (size.width - width - px(8.)).max(px(8.)));
        let top = if area.top() >= px(44.) {
            area.top() - px(37.)
        } else {
            area.bottom() + px(6.)
        };
        let card = popover_card(cx)
            .debug_selector(|| "symbol-hover".into())
            .absolute()
            .left(left)
            .top(top)
            .max_w(width)
            .h(px(30.))
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(blue)
                    .child(preview.badge.clone()),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(preview.signature.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(width * 0.42)
                    .truncate()
                    .text_color(cx.theme().muted_foreground)
                    .child(preview.location.clone()),
            );
        Some(layer.child(card).into_any_element())
    }
}
