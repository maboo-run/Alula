use super::*;
use alula_core::HistoryScope;
use alula_platform::i18n::tr;
use alula_platform::tf;

pub(super) type PageData = (Arc<HistoryScope>, Vec<Commit>);
#[derive(Default)]
pub(super) struct Timeline {
    pub containing: Option<commit_branches::Lookup>,
    pub scope: Option<Arc<HistoryScope>>,
    pub branch: Option<String>,
    // Pin the first request to the commit used to map editor lines.
    pub next_revision: Option<String>,
    pub query: String,
    pub anchored: bool,
    lanes: Vec<Option<String>>,
    graph: Vec<GraphRow>,
}
#[derive(Clone, Default)]
struct GraphRow {
    node: usize,
    incoming: bool,
    // A lane retains its position until the corresponding parent is visited.
    through: Vec<usize>,
    parents: Vec<usize>,
}
const MAX_LANES: usize = 7;
impl Timeline {
    pub fn source_filter(&self) -> Option<(&str, Option<&str>)> {
        if let Some(path) = self.query.strip_prefix("path:") {
            return Some((path, None));
        }
        let (range, path) = self.query.strip_prefix("lines:")?.split_once(':')?;
        Some((path, Some(range)))
    }
    pub fn title(&self) -> String {
        match self.source_filter() {
            Some((path, Some(range))) => tf!(
                "行历史 · {path} · 第 {range} 行",
                "Line history · {path} · Lines {range}"
            ),
            Some((path, None)) => tf!("文件历史 · {path}", "File history · {path}"),
            None => match self.branch.as_deref() {
                Some(name) if name != "HEAD" => tf!(
                    "提交历史 · {}",
                    "Commit history · {}",
                    branches::short(name)
                ),
                _ => tr("提交历史").into(),
            },
        }
    }

    pub fn reset_pages(&mut self, anchored: bool) {
        self.scope = None;
        self.anchored = anchored;
        self.lanes.clear();
        self.graph.clear();
    }
    pub fn labels(&self, id: &str) -> &[String] {
        self.scope.as_ref().map_or(&[], |scope| scope.labels(id))
    }
    fn free_lane(&mut self) -> usize {
        self.lanes
            .iter()
            .position(Option::is_none)
            .unwrap_or_else(|| {
                self.lanes.push(None);
                self.lanes.len() - 1
            })
    }
    pub fn extend<'a>(&mut self, commits: impl Iterator<Item = &'a Commit>) {
        for commit in commits {
            let current = self
                .lanes
                .iter()
                .position(|id| id.as_ref() == Some(&commit.id));
            let node = current.unwrap_or_else(|| self.free_lane());
            self.lanes[node] = None;
            let mut row = GraphRow {
                node,
                incoming: current.is_some(),
                through: self
                    .lanes
                    .iter()
                    .take(MAX_LANES)
                    .enumerate()
                    .filter_map(|(i, id)| id.as_ref().map(|_| i))
                    .collect(),
                parents: vec![],
            };
            // A filtered history omits intermediate commits, so do not invent edges.
            if self.anchored || self.query.is_empty() {
                for (n, parent) in commit.parents.iter().enumerate() {
                    let lane = self
                        .lanes
                        .iter()
                        .position(|id| id.as_ref() == Some(parent))
                        .unwrap_or_else(|| if n == 0 { node } else { self.free_lane() });
                    self.lanes[lane] = Some(parent.clone());
                    row.parents.push(lane);
                }
            }
            self.graph.push(row);
        }
    }
    fn lane_gap(&self) -> f32 {
        (42. / self.lanes.len().max(1) as f32).clamp(6., 10.)
    }
    pub fn width(&self) -> f32 {
        14. + self.lane_gap() * self.lanes.len().min(MAX_LANES) as f32
    }
    pub fn graph(&self, index: usize) -> impl IntoElement {
        let row = self.graph[index].clone();
        let width = self.width();
        let gap = self.lane_gap();
        canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                let point_at = |i: usize, y: f32| {
                    bounds.origin + point(px(10. + i.min(MAX_LANES - 1) as f32 * gap), px(y))
                };
                let tint = |i: usize| {
                    rgb([
                        0x5786de, 0x23a480, 0xe48957, 0xad72db, 0xe25581, 0x629aac, 0x969696,
                    ][i.min(MAX_LANES - 1)])
                };
                let mut edge = |a, b, y, z| {
                    let mut p = PathBuilder::stroke(px(1.5));
                    p.move_to(point_at(a, y));
                    p.line_to(point_at(b, z));
                    if let Ok(path) = p.build() {
                        w.paint_path(path, tint(b));
                    }
                };
                for i in row.through {
                    edge(i, i, 0., 48.);
                }
                if row.incoming {
                    edge(row.node, row.node, 0., 14.);
                }
                for i in row.parents {
                    if i == row.node {
                        edge(i, i, 14., 48.);
                    } else {
                        edge(row.node, i, 14., 26.);
                        edge(i, i, 26., 48.);
                    }
                }
                w.paint_quad(quad(
                    Bounds::new(
                        point_at(row.node, 14.) - point(px(4.), px(4.)),
                        size(px(8.), px(8.)),
                    ),
                    px(4.),
                    tint(row.node),
                    px(0.),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            },
        )
        .absolute()
        .left_0()
        .top_0()
        .w(px(width))
        .h(px(48.))
    }
}
pub(super) fn ref_badge(name: &str, extra: usize, cx: &App) -> Div {
    let color = if name.starts_with(tr("标签 ")) {
        if cx.theme().is_dark() {
            rgb(0xf4bf73)
        } else {
            rgb(0x925409)
        }
        .into()
    } else {
        cx.theme().primary
    };
    div()
        .flex()
        .items_center()
        .h(px(17.))
        .gap_1()
        .px_1p5()
        .rounded_full()
        .bg(color.opacity(0.12))
        .text_color(color)
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .child(div().min_w_0().truncate().child(name.to_owned()))
        .when(extra > 0, |d| {
            d.child(div().flex_shrink_0().child(format!("+{extra}")))
        })
}

impl Workspace {
    pub(super) fn history_row(&self, i: usize, cx: &Context<Self>) -> AnyElement {
        let c = &self.history[i];
        let active = self.page != Page::Stashes && self.selected_commit.as_ref() == Some(&c.id);
        let ahead = self
            .snapshot
            .as_ref()
            .is_some_and(|v| v.review.unpushed(&c.id));
        let refs = self.timeline.labels(&c.id);
        let mut details = format!("{}  ·  {}\n{}", c.author, c.date, c.id);
        if ahead {
            details.push_str(tr("  ·  未推送"));
        }
        if !refs.is_empty() {
            details.push_str(&tf!(
                "\n指向此提交 · {}",
                "\nPoints to this commit · {}",
                refs.join("  ·  ")
            ));
        }
        details.push_str(&format!("\n{}\n{}", c.subject, c.body));
        let title = div()
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .h(px(21.))
            .child(
                div()
                    .debug_selector(|| format!("history-title-{i}"))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(c.subject.clone()),
            )
            .when(ahead, |d| {
                d.child(
                    gpui_component::Icon::new(IconName::ArrowUp)
                        .xsmall()
                        .text_color(rgb(0x209969)),
                )
            })
            .when_some(refs.first(), |d, name| {
                d.child(
                    ref_badge(
                        &tabs::filename(name, (self.settings.sidebar_width / 32.) as usize),
                        refs.len() - 1,
                        cx,
                    )
                    .debug_selector(|| format!("history-badge-{i}"))
                    .max_w(relative(0.30)),
                )
            });
        let metadata = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(18.))
            .gap_1()
            .text_size(px(11.))
            .text_color(cx.theme().muted_foreground)
            .child(
                div()
                    .w(px(49.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .when(ahead, |d| d.text_color(rgb(0x209969)))
                    .child(format!("{:.7}", c.id)),
            )
            .child(
                div()
                    .debug_selector(|| format!("history-author-{i}"))
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .child(c.author.clone()),
            )
            .child(
                div()
                    .debug_selector(|| format!("history-date-{i}"))
                    .whitespace_nowrap()
                    .text_right()
                    .flex_shrink_0()
                    .child(c.date.split('T').next().unwrap_or_default().to_owned()),
            );
        let row = div()
            .debug_selector(|| format!("history-{i}"))
            .id(("commit", i))
            .w_full()
            .h(px(48.))
            .flex()
            .flex_col()
            .justify_center()
            .gap_0p5()
            .rounded_md()
            .relative()
            .pl(px(self.timeline.width()))
            .pr_2()
            .child(self.timeline.graph(i))
            .cursor_pointer()
            .hover(|d| d.bg(cx.theme().accent))
            .when(active, |d| d.bg(cx.theme().primary.opacity(0.13)))
            .child(title)
            .child(metadata)
            .tooltip(move |w, cx| {
                let text = details.clone();
                gpui_component::tooltip::Tooltip::element(move |_, _| {
                    div()
                        .debug_selector(|| format!("history-tip-{i}"))
                        .max_w(px(520.))
                        .child(text.clone())
                })
                .build(w, cx)
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                s.history_focus.focus(w);
                s.pick_commit(i, cx)
            }));
        div()
            .id(("history-menu", i))
            .w_full()
            .child(self.commit_menu(row, c, cx))
            .into_any_element()
    }
    pub(super) fn log_filters(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let selected = self.timeline.branch.clone();
        let anchor = self.history_anchor.is_some();
        let scope = if anchor {
            tr("从当前行的提交开始").to_owned()
        } else {
            self.timeline.title()
        };
        let refs_view = view.clone();
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_1()
            .pb_1()
            .child(
                Button::new("log-scope")
                    .xsmall()
                    .ghost()
                    .icon(IconName::ChevronDown)
                    .label(if anchor {
                        tr("行历史")
                    } else if selected.as_deref() == Some("HEAD") {
                        tr("当前")
                    } else if selected.is_some() {
                        tr("分支")
                    } else {
                        tr("全部")
                    })
                    .tooltip(tf!(
                        "{scope}\n筛选本地分支、远程分支或标签",
                        "{scope}\nFilter local branches, remote branches or tags"
                    ))
                    .dropdown_menu(move |mut menu, _, cx| {
                        menu = menu.scrollable(true).max_h(px(370.));
                        let refs = refs_view
                            .upgrade()
                            .and_then(|v| {
                                v.read(cx).snapshot.as_ref().map(|s| {
                                    s.refs.iter().map(|r| r.name.clone()).collect::<Vec<_>>()
                                })
                            })
                            .unwrap_or_default();
                        for name in [None, Some("HEAD".to_owned())]
                            .into_iter()
                            .chain(refs.into_iter().map(Some))
                        {
                            let view = view.clone();
                            let label = name
                                .as_deref()
                                .map(|n| {
                                    if n == "HEAD" {
                                        return tr("当前分支（HEAD）").into();
                                    }
                                    let kind = if n.starts_with("refs/heads/") {
                                        tr("本地")
                                    } else if n.starts_with("refs/tags/") {
                                        tr("标签")
                                    } else {
                                        tr("远程")
                                    };
                                    format!("{kind}  {}", branches::short(n))
                                })
                                .unwrap_or_else(|| tr("全部分支与标签").into());
                            menu = menu.item(
                                PopupMenuItem::new(label)
                                    .checked(!anchor && name == selected)
                                    .on_click(move |_, _, cx| {
                                        let _ = view.update(cx, |s, cx| {
                                            s.history_anchor = None;
                                            s.timeline.branch = name.clone();
                                            s.load_history(false, cx);
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .debug_selector(|| "log-query".into())
                    .on_action(|_: &gpui_component::input::Enter, _, cx| cx.stop_propagation())
                    .child(Input::new(&self.log_query).small().cleanable(true)),
            )
            .child(
                Button::new("log-filter")
                    .xsmall()
                    .ghost()
                    .icon(IconName::Search)
                    .tooltip(tr("选择搜索条件"))
                    .dropdown_menu({
                        let view = cx.weak_entity();
                        move |mut m, _, _| {
                            for (label, prefix) in [
                                (tr("作者、内容或提交号"), ""),
                                (tr("起始日期 · YYYY-MM-DD"), "since:"),
                                (tr("目录或文件"), "path:"),
                            ] {
                                let v = view.clone();
                                m = m.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                                    let _ = v.update(cx, |s, cx| {
                                        s.log_query.update(cx, |input, cx| {
                                            input.set_value(prefix, w, cx);
                                            input.set_cursor_position(
                                                Position::new(0, prefix.len() as u32),
                                                w,
                                                cx,
                                            );
                                            input.focus(w, cx);
                                        })
                                    });
                                }));
                            }
                            m
                        }
                    }),
            )
    }
}
