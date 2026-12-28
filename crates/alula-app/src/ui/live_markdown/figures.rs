//! Figure rendering shared by TextView and the editable source layout.
use alula_platform::i18n::tr;
use alula_platform::tf;
pub(super) mod grid;
pub(super) mod html_table;
mod imports;
mod mermaid;
pub(in crate::ui) mod remote;
use super::*;
use anyhow::{Result, ensure};
use gpui_component::input::LineProjection;
use resvg::{tiny_skia, usvg};
use std::{
    collections::VecDeque,
    sync::{LazyLock, OnceLock},
};

pub(super) const MAX_IMPORTED: u8 = 32;
const MAX_DIAGRAM_BYTES: usize = 32_768;
const MAX_DIAGRAM_LINES: usize = 400;
const RASTER_SCALE: f32 = 2.;

#[derive(Clone, Copy, Hash, PartialEq, Eq, Debug)]
enum Kind {
    Image(embeds::Dimensions),
    Mermaid(mermaid::Diagram),
    PlantUml,
    Graphviz,
    HtmlTable,
    Flow,
    Vega,
    Math,
}

impl Kind {
    fn imported(self) -> bool {
        matches!(self, Self::PlantUml | Self::Graphviz | Self::HtmlTable)
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct Source {
    kind: Kind,
    base: Option<embeds::Base>,
    code: Arc<str>,
    dark: bool,
}
impl Source {
    fn new(lang: &str, code: &str, dark: bool) -> Option<Self> {
        let code = code.trim();
        let kind = match lang.to_ascii_lowercase().as_str() {
            "mermaid" | "mmd" => Kind::Mermaid(mermaid::Diagram::from_header(code)),
            "plantuml" | "puml" => Kind::PlantUml,
            "dot" | "graphviz" => Kind::Graphviz,
            "alula-html-table" => Kind::HtmlTable,
            "flowchart" | "flow" => Kind::Flow,
            "vega-lite" | "vegalite" => Kind::Vega,
            "math" | "katex" | "tex" | "latex" => Kind::Math,
            _ => return None,
        };
        Some(Self {
            kind,
            base: None,
            code: code.into(),
            dark,
        })
    }

    fn picture(pic: &embeds::Picture) -> Self {
        Self {
            kind: Kind::Image(pic.dimensions),
            code: pic.url.clone(),
            dark: false,
            base: None,
        }
    }

    fn rasterize(&self) -> Result<Bitmap> {
        let text = &*self.code;
        if matches!(self.kind, Kind::Image(_)) {
            return embeds::decode(text, self.base.as_ref());
        }
        ensure!(
            !text.is_empty()
                && text.len() <= MAX_DIAGRAM_BYTES
                && text.lines().count() <= MAX_DIAGRAM_LINES,
            tr("图表为空或超出限制")
        );
        let svg = match self.kind {
            Kind::Image(_) => unreachable!(),
            Kind::HtmlTable => html_table::svg(text, self.dark)?,
            Kind::Vega => charts::vega(text, self.dark)?,
            Kind::Mermaid(_) | Kind::Flow | Kind::PlantUml | Kind::Graphviz => {
                use mermaid_rs_renderer::{RenderOptions, Theme, render_with_options};
                let mut theme = if self.dark {
                    Theme::dark()
                } else {
                    Theme::modern()
                };
                theme.font_family =
                    "Helvetica, Arial, 'PingFang SC', 'DejaVu Sans', sans-serif".into();
                let mut options = RenderOptions {
                    theme,
                    ..Default::default()
                };
                if let Kind::Mermaid(diagram) = self.kind {
                    diagram.configure(&mut options, self.dark)?;
                }
                if matches!(self.kind, Kind::PlantUml | Kind::Graphviz) {
                    let graph = if self.kind == Kind::PlantUml {
                        imports::plantuml(text)?
                    } else {
                        imports::dot_graph(text)?
                    };
                    let layout = mermaid_rs_renderer::compute_layout(
                        &graph,
                        &options.theme,
                        &options.layout,
                    );
                    mermaid_rs_renderer::render_svg(&layout, &options.theme, &options.layout)
                } else if self.kind == Kind::Flow {
                    render_with_options(&charts::flowchart(text)?, options)?
                } else {
                    render_with_options(text, options)?
                }
            }
            Kind::Math => {
                let opts = mathra::Options {
                    strict: true,
                    ..Default::default()
                };
                mathra::convert(text, &opts)
                    .map_err(|err| anyhow::anyhow!("{err}"))?
                    .svg
            }
        };
        Ok(Bitmap {
            render: raster_limited(
                &svg,
                self.kind == Kind::Math,
                self.dark,
                RASTER_SCALE,
                self.kind.imported(),
            )?,
            original: None,
        })
    }
}

pub(super) fn raster_svg(
    svg: &str,
    math: bool,
    dark: bool,
    scale_limit: f32,
) -> Result<Arc<RenderImage>> {
    raster_limited(svg, math, dark, scale_limit, false)
}

// mathra writes SVG dimensions in em. Keep the raster density explicit so
// both viewers can recover its natural size, including numerator and limits.
// The 2048 px texture cap also bounds exceptionally large equations.
const MATH_EM: f32 = 12.;
const MATH_SCALE: f32 = 4.;

pub(super) fn inline_size(image: &RenderImage, em: Pixels) -> Size<Pixels> {
    let s = image.size(0);
    let unit = em / (MATH_EM * MATH_SCALE);
    size(unit * s.width.0 as f32, unit * s.height.0 as f32)
}

fn raster_limited(
    svg: &str,
    math: bool,
    dark: bool,
    scale_limit: f32,
    imported: bool,
) -> Result<Arc<RenderImage>> {
    let mut options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    if math {
        options.font_size = MATH_EM;
    } else {
        static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
            let mut fonts = usvg::fontdb::Database::new();
            fonts.load_system_fonts();
            #[cfg(target_os = "macos")]
            fonts.set_sans_serif_family("Helvetica");
            Arc::new(fonts)
        });
        options.fontdb = FONTS.clone();
    }
    let tree = usvg::Tree::from_str(svg, &options)?;
    let (width, height) = (tree.size().width(), tree.size().height());
    // Imported blocks are eagerly prepared. Limit each raster to roughly
    // one megapixel, including the temporary pixmap used during conversion.
    let scale_limit = if imported {
        scale_limit.min((1_000_000. / (width * height)).sqrt())
    } else {
        scale_limit
    };
    let scale = (2048. / width.max(height)).min(if math { MATH_SCALE } else { scale_limit });
    let mut pix = tiny_skia::Pixmap::new(
        (width * scale).ceil() as u32,
        (height * scale).ceil() as u32,
    )
    .ok_or_else(|| anyhow::anyhow!(tr("图表尺寸无效")))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pix.as_mut(),
    );
    let mut pixels = image::RgbaImage::new(pix.width(), pix.height());
    for (dst, src) in pixels.pixels_mut().zip(pix.pixels()) {
        let c = src.demultiply();
        *dst = if math && dark {
            image::Rgba([246, 241, 238, c.alpha()])
        } else {
            image::Rgba([c.blue(), c.green(), c.red(), c.alpha()])
        };
    }
    ensure!(pixels.pixels().any(|p| p[3] > 0), tr("图表没有可见内容"));
    Ok(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

// The bounded display texture can be smaller than the file. Keep the same
// validated bytes for Copy, including remote images, without a second fetch.
#[derive(Clone, Debug)]
pub(super) struct Bitmap {
    pub render: Arc<RenderImage>,
    pub original: Option<Arc<gpui::Image>>,
}

impl std::ops::Deref for Bitmap {
    type Target = RenderImage;
    fn deref(&self) -> &Self::Target {
        &self.render
    }
}

pub(super) type Output = Result<Bitmap, SharedString>;
struct Raster;
impl Asset for Raster {
    type Source = Source;
    type Output = Output;
    fn load(
        source: Source,
        _: &mut App,
    ) -> impl std::future::Future<Output = Output> + Send + 'static {
        // Only owned source data crosses to the worker. App is UI-thread only.
        Self::render(source)
    }
}
impl Raster {
    async fn render(source: Source) -> Output {
        let downloaded = if matches!(source.kind, Kind::Image(_)) && remote::is_web(&source.code) {
            if !source.base.as_ref().is_some_and(|b| b.remote) {
                return Err(tr("网络图片预览已关闭或当前视图不支持联网").into());
            }
            Some(remote::fetch(source.code.clone()).await)
        } else {
            None
        };
        std::panic::catch_unwind(|| match downloaded {
            Some(result) => {
                let (path, bytes) = result?;
                embeds::bitmap(&path, bytes)
            }
            None => source.rasterize(),
        })
        .unwrap_or_else(|_| Err(anyhow::anyhow!(tr("解析失败"))))
        .map_err(|err| err.to_string().chars().take(120).collect::<String>().into())
    }
}

// The asset loader keeps all keys by default. Bound snapshots across edits.
#[derive(Default)]
struct Recent(VecDeque<Source>);
impl Global for Recent {}
fn load(source: &Source, w: &mut Window, cx: &mut App) -> Option<Output> {
    let cache = &mut cx.default_global::<Recent>().0;
    if let Some(i) = cache.iter().position(|s| s == source) {
        cache.remove(i);
    }
    cache.push_back(source.clone());
    // A long document may request many assets in one frame. Never evict
    // an in-flight request before a view has had a chance to consume it.
    if cache.len() > 32
        && let Some(old) = cache.front().cloned()
        && let Some(output) = w.get_asset::<Raster>(&old, cx)
    {
        cx.default_global::<Recent>().0.pop_front();
        if let Ok(image) = output {
            cx.drop_image(image.render, Some(w));
        }
        cx.remove_asset::<Raster>(&old);
    }
    w.use_asset::<Raster>(source, cx)
}

fn height(kind: Kind, image: &RenderImage) -> Pixels {
    let s = image.size(0);
    let ratio = s.height.0 as f32 / s.width.0 as f32;
    if let Kind::Image(dim) = kind {
        dim.fit(image, 480.).height
    } else if kind == Kind::Math {
        px((ratio * 440.).clamp(36., 105.))
    } else if matches!(
        kind,
        Kind::Mermaid(mermaid::Diagram::Mindmap | mermaid::Diagram::GitGraph)
    ) {
        // A small branch graph must not grow to fill the page. Cap its
        // 14px labels at 16.8px and still fit large graphs into the column.
        px((s.height.0 as f32 / RASTER_SCALE * 1.2)
            .min(ratio * 640.)
            .min(480.))
    } else {
        px((ratio * 640.).clamp(100., 480.))
    }
}

// Use the same preferred size as the reader, fitting narrow columns
// without scaling either dimension independently.
fn fitted(kind: Kind, image: &RenderImage, width: Pixels) -> Size<Pixels> {
    let s = image.size(0);
    let aspect = s.width.0 as f32 / s.height.0 as f32;
    let h = height(kind, image).min(width.max(px(1.)) / aspect);
    size(h * aspect, h)
}

fn card(kind: Kind, result: Option<&Output>, active: bool, cx: &App) -> AnyElement {
    let panel = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .justify_center()
        .items_center()
        .py_2()
        .when(active, |d| d.border_t_1().border_color(cx.theme().border))
        .text_sm()
        .text_color(cx.theme().muted_foreground);
    match result {
        Some(Ok(image)) => {
            let h = height(kind, image);
            panel
                .debug_selector(move || {
                    match kind {
                        Kind::Image(_) => unreachable!("images are painted with their source line"),
                        Kind::Mermaid(_) => "markdown-mermaid",
                        Kind::PlantUml => "markdown-plantuml",
                        Kind::Graphviz => "markdown-graphviz",
                        Kind::HtmlTable => "markdown-html-table",
                        Kind::Math => "markdown-math",
                        Kind::Flow => "markdown-flowchart",
                        Kind::Vega => "markdown-vega-lite",
                    }
                    .into()
                })
                // Keep most of the editor available for the chart's source
                // even in short windows. The reader has no source pane.
                .when(active, |d| d.h(relative(0.45)).max_h(h + px(17.)))
                .child(
                    img(image.render.clone())
                        .object_fit(ObjectFit::Contain)
                        .w_full()
                        .h(h)
                        .when(active, |i| i.h_full()),
                )
                .into_any_element()
        }
        Some(Err(e)) => panel
            .debug_selector(|| "markdown-diagram-error".into())
            .child(tf!("暂时无法渲染 · {e}", "Can’t render · {e}"))
            .into_any_element(),
        None => panel.child(tr("正在排版…")).into_any_element(),
    }
}

// Requested display dimensions do not change decoded pixels. Keep inline,
// block and reader renditions of the same file on one cache entry.
pub(super) fn picture(
    url: &Arc<str>,
    base: Option<&embeds::Base>,
    w: &mut Window,
    cx: &mut App,
) -> Option<Output> {
    load(
        &Source {
            kind: Kind::Image(Default::default()),
            code: url.clone(),
            base: base.cloned(),
            dark: false,
        },
        w,
        cx,
    )
}

pub(in crate::ui) fn preview_image(
    view: WeakEntity<Workspace>,
    pic: Option<(usize, &embeds::Picture)>,
    base: Option<&embeds::Base>,
    block: bool,
    em: Pixels,
    w: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let Some((index, pic)) = pic else {
        return div().child(tr("⟦图片⟧")).into_any_element();
    };
    let result = picture(&pic.url, base, w, cx);
    #[cfg(test)]
    if let Some(output) = &result {
        PREVIEW_IMAGE.set(Some(output.as_ref().ok().map(|img| img.size(0).width.0)));
    }
    if let Some(Ok(image)) = result {
        let dims = pic.dimensions.fit(
            &image,
            if block || pic.dimensions.width.is_some() || pic.dimensions.height.is_some() {
                480.
            } else {
                f32::from(em) * 1.4
            },
        );
        let display = image.render.clone();
        let mut bitmap = div()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |event, w, cx| {
                if event.click_count == 2 && event.modifiers == Modifiers::default() {
                    let _ = view.update(cx, |s, cx| s.show_image_preview(image.clone(), w, cx));
                    w.prevent_default();
                    cx.stop_propagation();
                }
            })
            .debug_selector(move || {
                if block {
                    format!("markdown-image-{index}")
                } else {
                    "markdown-inline-image".into()
                }
            })
            .w(dims.width)
            .max_w(relative(1.))
            .child(img(display).size_full().object_fit(ObjectFit::Contain));
        bitmap.style().aspect_ratio = Some(dims.width / dims.height);
        return if block || pic.alignment.is_some() {
            div()
                .when(block, |d| d.w_full().py_2())
                .when(!block, |d| {
                    d.flex_grow().min_w(dims.width).max_w(relative(1.))
                })
                .flex()
                .map(|d| match pic.alignment.unwrap_or_default() {
                    embeds::ImageAlign::Left => d.justify_start(),
                    embeds::ImageAlign::Center => d.justify_center(),
                    embeds::ImageAlign::Right => d.justify_end(),
                })
                .child(bitmap)
                .into_any_element()
        } else {
            bitmap.into_any_element()
        };
    }
    let pending = result.is_none();
    let hint = match result {
        Some(Err(e)) => e,
        _ => tr("加载中…").into(),
    };
    div()
        .debug_selector(move || {
            if pending {
                "markdown-image-loading".into()
            } else {
                "markdown-image-error".into()
            }
        })
        .rounded_md()
        .px_2()
        .py_0p5()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .bg(cx.theme().muted.opacity(0.55))
        .when(!pending, |d| {
            d.border_1()
                .border_color(cx.theme().danger.opacity(0.28))
                .child(
                    div()
                        .text_color(cx.theme().danger)
                        .child(tr("⚠ 图片无法加载")),
                )
        })
        .child(if pic.alt.is_empty() {
            hint.to_string()
        } else {
            format!("{} · {hint}", pic.alt)
        })
        .into_any_element()
}

pub(super) fn inline(code: &str, w: &mut Window, cx: &mut App) -> Option<Output> {
    let source = Source::new("math", code, cx.theme().is_dark())?;
    load(&source, w, cx)
}

pub(in crate::ui) fn preview(
    lang: &str,
    code: &str,
    w: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    if lang == "inline-math" {
        if let Some(Ok(image)) = inline(code, w, cx) {
            let em = w.text_style().font_size.to_pixels(w.rem_size());
            let dims = inline_size(&image, em);
            return Some(
                div()
                    .debug_selector(|| "markdown-inline-math".into())
                    .mx_1()
                    .w(dims.width)
                    .max_w_full()
                    .h(dims.height.max(em * 1.4))
                    .child(img(image.render).size_full().object_fit(ObjectFit::Contain))
                    .into_any_element(),
            );
        }
        return Some(div().child(code.to_owned()).into_any_element());
    }
    let source = Source::new(lang, code, cx.theme().is_dark())?;
    let output = load(&source, w, cx);
    let panel = card(source.kind, output.as_ref(), false, cx);
    if matches!(output, Some(Err(_))) {
        return Some(
            div()
                .child(panel)
                .child(
                    div()
                        .p_3()
                        .bg(cx.theme().muted)
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(code.to_owned()),
                )
                .into_any_element(),
        );
    }
    Some(panel)
}

pub(super) struct Figure {
    range: Range<usize>,
    pub(super) origin: usize,
    edit: usize,
    source: Source,
    pub(super) merged_layout: Option<Arc<html_table::Layout>>,
    picture: Option<embeds::Picture>,
    rendered: [OnceLock<Output>; 2],
}
impl Figure {
    fn kind(&self, layout: inline::InlineLayout) -> Kind {
        self.picture.as_ref().map_or(self.source.kind, |pic| {
            Kind::Image(layout.dimensions(self.range.start, pic))
        })
    }
    pub(super) fn relocated(
        &self,
        delta: impl FnOnce(&Range<usize>) -> Option<isize>,
    ) -> Option<Self> {
        let shift = delta(&(self.origin..self.range.end))?;
        Some(Self {
            range: self.range.start.checked_add_signed(shift)?
                ..self.range.end.checked_add_signed(shift)?,
            origin: self.origin.checked_add_signed(shift)?,
            edit: self.edit.checked_add_signed(shift)?,
            source: self.source.clone(),
            merged_layout: self.merged_layout.clone(),
            picture: self.picture.clone(),
            rendered: self.rendered.clone(),
        })
    }

    pub fn new(
        lang: &str,
        code: &str,
        range: Range<usize>,
        text: &str,
        prefix: usize,
    ) -> Option<Self> {
        let source = Source::new(lang, code, false)?;
        let start = range.start + prefix;
        // The input reports logical line starts, including indentation
        // and any BOM. A click in the image should open the first body line.
        let origin = text[..range.start]
            .rfind('\n')
            .map_or(0, |i| prefix + i + 1);
        let edit = text[range.clone()]
            .find('\n')
            .map_or(start, |i| start + i + 1);
        Some(Self {
            range: start..range.end + prefix,
            origin,
            edit,
            source,
            merged_layout: None,
            picture: None,
            rendered: Default::default(),
        })
    }

    pub(super) fn picture(pic: &embeds::Picture, range: Range<usize>, origin: usize) -> Self {
        Self {
            edit: range.start,
            range,
            origin,
            source: Source::picture(pic),
            merged_layout: None,
            picture: Some(pic.clone()),
            rendered: Default::default(),
        }
    }

    pub fn prepare(&self, base: Option<&embeds::Base>, w: &mut Window, cx: &mut App) -> bool {
        let dark = cx.theme().is_dark();
        let slot = &self.rendered[dark as usize];
        if self.merged_layout.is_some() || slot.get().is_some() {
            return false;
        }
        let output = match self.source.kind {
            Kind::Image(_) => picture(&self.source.code, base, w, cx),
            _ => load(
                &Source {
                    dark,
                    ..self.source.clone()
                },
                w,
                cx,
            ),
        };
        if let Some(output) = output {
            return slot.set(output).is_ok();
        }
        false
    }

    pub fn active(&self, caret: usize, cx: &App) -> Option<AnyElement> {
        (self.merged_layout.is_none()
            && !matches!(self.source.kind, Kind::Image(_))
            && self.origin <= caret
            && caret <= self.range.end)
            .then(|| {
                card(
                    self.source.kind,
                    self.rendered[cx.theme().is_dark() as usize].get(),
                    true,
                    cx,
                )
            })
    }
}

// Active links keep the text wrapper's normal caret stops and soft wrapping.
// Only the space after their logical line belongs to the attachment.
#[derive(Clone)]
pub(super) struct ImagePreview {
    range: Range<usize>,
    picture: embeds::Picture,
    pub output: Option<Output>,
}

impl ImagePreview {
    pub(super) fn height(&self, width: Pixels) -> Pixels {
        match &self.output {
            Some(Ok(image)) => {
                fitted(Kind::Image(self.picture.dimensions), image, width).height + px(16.)
            }
            _ => px(56.),
        }
    }
    pub(super) fn paint(
        &self,
        area: Bounds<Pixels>,
        marker: &controls::Marker,
        w: &mut Window,
        cx: &mut App,
    ) {
        match &self.output {
            Some(Ok(image)) => {
                let b = self.picture.alignment.unwrap_or_default().place(
                    area,
                    fitted(Kind::Image(self.picture.dimensions), image, area.size.width),
                );
                marker.image(
                    self.range.clone(),
                    &self.picture,
                    b,
                    Some(image),
                    area.size.width,
                );
                let _painted = w.paint_image(b, Default::default(), image.render.clone(), 0, false);
                #[cfg(test)]
                if _painted.is_ok() {
                    ACTIVE_IMAGE.set(Some(b));
                }
            }
            other => {
                marker.image(
                    self.range.clone(),
                    &self.picture,
                    area,
                    None,
                    area.size.width,
                );
                paint_status(
                    area,
                    other.as_ref().and_then(|r| r.as_ref().err()),
                    false,
                    w,
                    cx,
                )
            }
        }
    }
}

pub(super) fn paint_status(
    area: Bounds<Pixels>,
    err: Option<&SharedString>,
    inline: bool,
    w: &mut Window,
    cx: &mut App,
) {
    let theme = cx.theme();
    let color = if err.is_some() {
        theme.danger
    } else {
        theme.muted_foreground
    };
    let label = match (err, inline) {
        (Some(_), true) => tr("⚠ 图片失效").to_owned(),
        (Some(reason), false) => tf!(
            "⚠  图片无法加载  ·  {reason}",
            "⚠  Image failed to load  ·  {reason}"
        ),
        _ => tr("加载图片中…").to_owned(),
    };
    let mut run = w.text_style().to_run(label.len());
    run.color = color;
    let text = w.text_system().shape_line(
        label.into(),
        px(if inline { 12. } else { 13. }),
        &[run],
        None,
    );
    let h = if inline {
        area.size.height.min(px(22.))
    } else {
        px(38.)
    };
    let b = Bounds::centered_at(
        area.center(),
        size((text.width + px(28.)).min(area.size.width), h),
    );
    w.with_content_mask(Some(ContentMask { bounds: b }), |w| {
        w.paint_quad(quad(
            b,
            px(6.),
            color.opacity(0.07),
            px(1.),
            color.opacity(0.24),
            Default::default(),
        ));
        let pos = b.origin + point(((b.size.width - text.width) * 0.5).max(px(5.)), px(0.));
        let _ = text.paint(pos, h, w, cx);
    });
    #[cfg(test)]
    if err.is_some() {
        IMAGE_ERRORS.with_borrow_mut(|v| v.push((b, inline)));
    }
}

impl Document {
    pub(super) fn add_diagram(&mut self, figure: Figure) {
        // Keep source visible beyond the per-document raster budget. Images
        // and the existing diagram formats have independent rendering paths.
        if figure.source.kind.imported() {
            if self.imported_diagrams >= MAX_IMPORTED {
                return;
            }
            self.imported_diagrams += 1;
        }
        self.figures.push(figure);
    }

    pub(super) fn editing_image(
        &self,
        caret: usize,
        layout: inline::InlineLayout,
    ) -> Option<ImagePreview> {
        self.figures.iter().find_map(|f| {
            let picture = f.picture.as_ref()?;
            (f.origin..f.range.end)
                .contains(&caret)
                .then(|| ImagePreview {
                    range: f.range.clone(),
                    picture: embeds::Picture {
                        dimensions: layout.dimensions(f.range.start, picture),
                        ..picture.clone()
                    },
                    output: f.rendered[layout.dark as usize].get().cloned(),
                })
        })
    }

    fn figure_before(&self, start: usize) -> Option<&Figure> {
        let i = self
            .figures
            .partition_point(|f| f.origin <= start)
            .checked_sub(1)?;
        Some(&self.figures[i])
    }

    fn figure(&self, start: usize, caret: usize, dark: bool) -> Option<(&Figure, Option<&Output>)> {
        let f = self.figure_before(start)?;
        if start >= f.range.end {
            return None;
        }
        // A native grid stays projected even when the caret is in a cell.
        if f.merged_layout.is_some() {
            return Some((f, None));
        }
        if (f.origin..f.range.end).contains(&caret) || (f.picture.is_none() && caret == f.range.end)
        {
            return None;
        }
        let output = f.rendered[dark as usize].get();
        (matches!(f.source.kind, Kind::Image(_)) || matches!(output, Some(Ok(_))))
            .then_some((f, output))
    }

    // Give the complete image one box on the opening line. All other
    // source lines have zero height until the caret enters this block.
    pub(super) fn figure_projection(
        &self,
        start: usize,
        caret: usize,
        layout: inline::InlineLayout,
        width: Pixels,
        line_height: Pixels,
    ) -> Option<LineProjection> {
        let (f, image) = self.figure(start, caret, layout.dark)?;
        if start != f.origin {
            return Some(LineProjection::default());
        }
        let h = match (&f.merged_layout, image) {
            (Some(grid), _) => grid.height(line_height),
            (_, Some(Ok(bitmap))) => fitted(f.kind(layout), bitmap, width).height + px(16.),
            _ => px(56.),
        };
        if f.picture.is_some() || f.merged_layout.is_some() {
            let mut projection = LineProjection::new(vec![Vec::new()].into());
            projection.reserve(0, h, line_height);
            return Some(projection);
        }
        let rows = (h / line_height.max(px(1.))).ceil() as usize;
        Some(LineProjection::new(vec![Vec::new(); rows].into()))
    }

    pub(super) fn figure_hit(&self, start: usize, caret: usize, dark: bool) -> Option<usize> {
        self.figure(start, caret, dark).map(|(f, _)| f.edit)
    }

    pub(super) fn hidden(&self, start: usize, caret: usize, dark: bool) -> bool {
        self.figure(start, caret, dark).is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_figure(
        &self,
        start: usize,
        caret: usize,
        b: Bounds<Pixels>,
        marker: &controls::Marker,
        layout: inline::InlineLayout,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some((figure, image)) = self.figure(start, caret, cx.theme().is_dark()) else {
            return false;
        };
        if start != figure.origin {
            return true;
        }
        if let Some(grid) = &figure.merged_layout {
            grid.paint(figure.range.start, b, marker, w, cx);
            marker.merged_table(figure.range.clone(), grid.clone(), b);
            #[cfg(test)]
            {
                FIGURE_BOUNDS.with_borrow_mut(|items| items.push((b, w.content_mask().bounds)));
                DRAWN_FIGURES.with_borrow_mut(|starts| starts.insert(figure.range.start));
            }
            return true;
        }
        #[cfg(test)]
        if figure.picture.is_some()
            && let Some(output) = image
        {
            PREVIEW_IMAGE.set(Some(output.as_ref().ok().map(|img| img.size(0).width.0)));
        }
        let Some(Ok(image)) = image else {
            if let Some(pic) = &figure.picture {
                marker.image(figure.range.clone(), pic, b, None, b.size.width);
            }
            paint_status(b, image.and_then(|r| r.as_ref().err()), false, w, cx);
            return true;
        };
        let alignment = figure
            .picture
            .as_ref()
            .and_then(|p| p.alignment)
            .unwrap_or_default();
        let bounds = alignment.place(b, fitted(figure.kind(layout), image, b.size.width));
        if let Some(pic) = &figure.picture {
            marker.image(figure.range.clone(), pic, bounds, Some(image), b.size.width);
        }
        w.with_content_mask(Some(ContentMask { bounds: b }), |w| {
            let _painted =
                w.paint_image(bounds, Default::default(), image.render.clone(), 0, false);
            #[cfg(test)]
            if _painted.is_ok() {
                FIGURE_BOUNDS
                    .with_borrow_mut(|items| items.push((bounds, w.content_mask().bounds)));
                DRAWN_FIGURES.with_borrow_mut(|starts| starts.insert(figure.range.start));
                PAINTED.set(
                    PAINTED.get()
                        | if figure.source.kind == Kind::Math {
                            2
                        } else {
                            1
                        },
                );
            }
        });
        true
    }
}

#[cfg(test)]
thread_local! {
    pub(in crate::ui) static ACTIVE_IMAGE: std::cell::Cell<Option<Bounds<Pixels>>> = const { std::cell::Cell::new(None) };
    pub(in crate::ui) static IMAGE_ERRORS: std::cell::RefCell<Vec<(Bounds<Pixels>, bool)>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(in crate::ui) static PREVIEW_IMAGE: std::cell::Cell<Option<Option<i32>>> = const { std::cell::Cell::new(None) };
    pub(in crate::ui) static FIGURE_BOUNDS: std::cell::RefCell<Vec<(Bounds<Pixels>, Bounds<Pixels>)>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(in crate::ui) static PAINTED: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    pub(in crate::ui) static DRAWN_FIGURES: std::cell::RefCell<std::collections::BTreeSet<usize>> = const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
}

#[cfg(test)]
mod tests;
