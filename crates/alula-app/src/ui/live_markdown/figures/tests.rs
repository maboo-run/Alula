use super::{Document, Kind, Source};
use crate::ui::live_markdown::{SHOWCASE, inline};
use image::{Rgba, RgbaImage, imageops};

#[test]
fn markdown_inline_math_scales_with_font_and_preserves_aspect_ratio() {
    use gpui::px;
    for dark in [false, true] {
        for (formula, tall) in [
            ("x+1", false),
            (r"\frac{-b\pm\sqrt{b^2-4ac}}{2a}", true),
            (r"\sum_{n=1}^{10} n", true),
        ] {
            let bitmap = Source::new("math", formula, dark)
                .unwrap()
                .rasterize()
                .unwrap();
            let raster = bitmap.size(0);
            let body = super::inline_size(&bitmap, px(16.));
            let heading = super::inline_size(&bitmap, px(24.));
            assert_eq!(body.height > px(32.), tall, "{formula} {body:?}");
            assert!((body.width * 1.5 - heading.width).abs() < px(0.01));
            assert!((body.height * 1.5 - heading.height).abs() < px(0.01));
            let ratio = raster.width.0 as f32 / raster.height.0 as f32;
            assert!((ratio - body.width / body.height).abs() < 0.001);
        }
    }
}

#[test]
fn markdown_diagrams_mermaid_palette_and_scale() {
    use gpui::px;
    // Check the actual GPUI raster, including the mindmap section fills and
    // branch labels that Mermaid configures independently of its main palette.
    for (code, limit) in [
        ("%% 图表\nmindmap\n  root((主题))\n    编辑\n    阅读", 460.),
        (
            "gitGraph\n    commit id: \"init\"\n    branch feat-md\n    checkout feat-md\n    commit id: \"tables\"\n    checkout main\n    merge feat-md",
            390.,
        ),
    ] {
        for dark in [false, true] {
            let source = Source::new("mmd", code, dark).unwrap();
            let image = source.rasterize().unwrap();
            let full = super::fitted(source.kind, &image, px(1200.));
            let narrow = super::fitted(source.kind, &image, px(160.));
            assert!(
                full.width <= px(limit) && full.width > px(180.),
                "{code} {dark} {full:?}"
            );
            assert!((narrow.width - px(160.)).abs() < px(0.1));
            assert!((narrow.width / narrow.height - full.width / full.height).abs() < 0.01);
            let pixels = image.as_bytes(0).unwrap().as_chunks::<4>().0;
            let accent = if dark {
                [0xff, 0xbb, 0x90, 0xff]
            } else {
                [0xbe, 0x6a, 0x42, 0xff]
            };
            assert!(
                pixels.iter().filter(|p| **p == accent).count() > 100,
                "{code} {dark}"
            );
            assert!(
                !pixels.iter().any(|&[b, g, r, a]| a == 255
                    && ((b > 215 && r < 20 && g < 20) || (r > 210 && g > 210 && b < 30))),
                "{code} {dark}"
            );
        }
    }
}

#[test]
fn alula_diagrams() {
    let doc = Document::parse(SHOWCASE);
    let mut sources: Vec<_> = doc
        .figures
        .iter()
        .map(|f| f.source.clone())
        .filter(|s| !matches!(s.kind, Kind::Image(_)))
        .collect();
    let names: Vec<_> = sources
        .iter()
        .filter(|s| matches!(s.kind, Kind::Mermaid(_)))
        .map(|s| s.code.lines().next().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "flowchart LR",
            "sequenceDiagram",
            "classDiagram",
            "stateDiagram-v2",
            "erDiagram",
            "pie",
            "gantt"
        ]
    );
    for (kind, count) in [(Kind::Flow, 1), (Kind::Math, 2), (Kind::Vega, 3)] {
        assert_eq!(
            sources.iter().filter(|s| s.kind == kind).count(),
            count,
            "{kind:?}"
        );
    }
    let inline = doc
        .inline
        .iter()
        .filter_map(|i| i.test_formula())
        .collect::<Vec<_>>();
    assert_eq!(inline, ["35 + 15 + 5 = 55"]);
    sources.push(Source::new("math", inline[0], false).unwrap());
    let export = std::env::var_os("ALULA_MARKDOWN_GALLERY").is_some();
    for dark in [false, true] {
        let mut frames = Vec::new();
        for source in &sources {
            let source = Source {
                dark,
                ..source.clone()
            };
            let image = source
                .rasterize()
                .unwrap_or_else(|err| panic!("{}: {err}", source.code));
            let size = image.size(0);
            let (width, height) = (size.width.0 as u32, size.height.0 as u32);
            assert!(
                width > 8 && height > 8 && width.max(height) <= 2048,
                "{}",
                source.code
            );
            let bytes = image.as_bytes(0).unwrap();
            // A solid or completely transparent canvas is not a rendered diagram.
            let pixels = bytes.as_chunks::<4>().0;
            assert!(
                pixels
                    .iter()
                    .filter(|p| p[3] > 0 && **p != pixels[0])
                    .nth(32)
                    .is_some(),
                "{}",
                source.code
            );
            if export {
                let mut rgba = RgbaImage::from_raw(width, height, bytes.to_vec()).unwrap();
                for pixel in rgba.pixels_mut() {
                    pixel.0.swap(0, 2); // GPUI stores BGRA
                }
                frames.push(rgba);
            }
        }
        if export {
            gallery(&frames, dark);
        }
    }
}

// Optional visual review of the very same frames passed to GPUI.
fn gallery(frames: &[RgbaImage], dark: bool) {
    let folder =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../build/markdown-review");
    std::fs::create_dir_all(&folder).unwrap();
    let bg = if dark { [31, 34, 40, 255] } else { [255; 4] };
    let mut sheet = RgbaImage::from_pixel(1200, 320 * frames.len().div_ceil(2) as u32, Rgba(bg));
    for (i, frame) in frames.iter().enumerate() {
        let cell = image::DynamicImage::ImageRgba8(frame.clone()).thumbnail(560, 288);
        let x = i as i64 % 2 * 600 + (600 - i64::from(cell.width())) / 2;
        let y = i as i64 / 2 * 320 + (320 - i64::from(cell.height())) / 2;
        imageops::overlay(&mut sheet, &cell, x, y);
    }
    sheet
        .save(folder.join(if dark { "dark.png" } else { "light.png" }))
        .unwrap();
}

#[test]
fn alula_invalid_diagrams() {
    for (lang, code) in [
        ("mermaid", "not a diagram"),
        ("mermaid", ""),
        ("math", r"\frac{"),
        ("flowchart", "node=>invalid: Missing"),
        (
            "vega-lite",
            r#"{"data":{"url":"https://example.invalid/values"}}"#,
        ),
    ] {
        assert!(
            Source::new(lang, code, false).unwrap().rasterize().is_err(),
            "{lang} {code}"
        );
    }
    for text in ["x".repeat(32769), "x\n".repeat(401)] {
        assert!(
            Source::new("mermaid", &text, false)
                .unwrap()
                .rasterize()
                .is_err()
        );
    }
}

#[test]
fn alula_figure_aliases_and_math() {
    for (alias, kind) in [
        ("mmd", Kind::Mermaid(super::mermaid::Diagram::Standard)),
        ("flow", Kind::Flow),
        ("vegalite", Kind::Vega),
        ("TeX", Kind::Math),
        ("latex", Kind::Math),
        ("katex", Kind::Math),
    ] {
        assert_eq!(Source::new(alias, "graph LR", false).unwrap().kind, kind);
    }
    assert!(Source::new("text", "flowchart LR", false).is_none());
    let formula = Source::new("math", r"\frac{a^2}{\sqrt{x}} = \sum_{i=1}^n i", true).unwrap();
    assert!(formula.rasterize().is_ok());
}

#[test]
fn alula_figure_pending_drops_changed_source_and_moves_neighbors() {
    let text = "前言\n\n```math\nx^2\n```\n\n```mermaid\nflowchart LR\nA --> B\n```\n\n```math\ny^2\n```\n\n$z$";
    let doc = Document::snapshot(text.into(), None);
    assert_eq!(doc.figures.len(), 3);
    let edited = text.replace("A --> B", "开始 --> 结束");
    let pending = doc.pending(&edited.clone().into()).unwrap();
    // A stale diagram must never hide the changed code while parsing.
    assert_eq!(pending.figures.len(), 2);
    let expected = Document::parse(&edited);
    for (preserved, parsed) in pending
        .figures
        .iter()
        .zip([&expected.figures[0], &expected.figures[2]])
    {
        assert_eq!(preserved.range, parsed.range);
        assert_eq!(preserved.origin, parsed.origin);
        assert_eq!(preserved.edit, parsed.edit);
        assert_eq!(preserved.source.code, parsed.source.code);
    }
    let shorter = edited.replace("前言", "A");
    let pending = pending.pending(&shorter.clone().into()).unwrap();
    assert_eq!(
        pending.figures[0].range.start,
        shorter.find("```math").unwrap()
    );
    assert_eq!(pending.inline.len(), 1);
    assert!(
        pending
            .pending(&"新文档".into())
            .unwrap()
            .figures
            .is_empty()
    );
}

#[test]
fn alula_figure_projection_handles_indented_crlf_and_bom() {
    let text = "\u{feff}  ```mermaid\r\n  flowchart LR\r\n  A --> B\r\n  ```\r\n\r\n尾部";
    let doc = Document::parse(text);
    let figure = &doc.figures[0];
    let caret = text.len();
    let project = |start, cursor| {
        doc.figure_projection(
            start,
            cursor,
            inline::InlineLayout {
                dark: false,
                preview: None,
            },
            gpui::px(600.),
            gpui::px(25.),
        )
    };
    // Loading, failed and actively edited blocks keep their source geometry.
    assert!(project(0, caret).is_none());
    assert!(
        figure.rendered[0]
            .set(Ok(figure.source.rasterize().unwrap()))
            .is_ok()
    );
    assert!(project(0, caret).unwrap().0.len() > 1);
    let body = text.find('\n').unwrap() + 1;
    assert_eq!(doc.figure_hit(0, caret, false), Some(body));
    assert!(project(0, body).is_none());
    for offset in [
        body,
        text.find("  A").unwrap(),
        text.rfind("  ```").unwrap(),
    ] {
        assert!(project(offset, caret).unwrap().0.is_empty());
        assert!(project(offset, body).is_none());
    }
    assert!(project(text.find("尾部").unwrap(), caret).is_none());
    assert!(figure.rendered[1].set(Err("invalid".into())).is_ok());
    assert!(!doc.hidden(0, caret, true));
}

#[test]
fn markdown_diagrams_local_formats_and_aliases() {
    let samples = [
        (
            "plantuml",
            "@startuml\nactor \"访客\" as A\nparticipant \"接口\" as B\nautonumber\nA -> B: 请求\nactivate B\nA <-- B: 确认\ndeactivate B\n@enduml",
        ),
        (
            "puml",
            "@startuml\nclass 订单\nclass 商品\n订单 \"1\" *-- \"n\" 商品 : 包含\n实物 --|> 商品\n@enduml",
        ),
        (
            "dot",
            r#"digraph 流程 {
            // 支持中文与标签
            rankdir=LR
            node [shape=box]
            a [label="输入"]
            b [label="x > 0?", shape=diamond]
            a -> b -> c [label="继续", style=dashed]
            b -> "返回"
        }"#,
        ),
        (
            "graphviz",
            r#"graph { "北京" -- "深圳" [label="航班"]; /* 注释 */ "深圳" -- 上海 }"#,
        ),
        (
            "vega-lite",
            r##"{"data":{"values":[{"k":"甲","y":1},{"k":"甲","y":2},{"k":"乙","y":-3}]},
          "encoding":{"x":{"field":"k","sort":"descending"},"y":{"field":"y","aggregate":"sum"}},
          "layer":[{"mark":{"type":"area","color":"#3865cd"}},{"mark":"line"}]}"##,
        ),
    ];
    for (lang, input) in samples {
        for dark in [false, true] {
            let source = Source::new(lang, input, dark).unwrap_or_else(|| panic!("{lang}"));
            let image = source
                .rasterize()
                .unwrap_or_else(|e| panic!("{input}: {e}"));
            let size = image.size(0);
            assert!(size.width.0 > 8 && size.height.0 > 8);
            assert!(size.width.0 * size.height.0 <= 1_048_576);
            let pixels = image.as_bytes(0).unwrap().as_chunks::<4>().0;
            assert!(
                pixels
                    .iter()
                    .filter(|p| p[3] > 0 && **p != pixels[0])
                    .nth(32)
                    .is_some()
            );
        }
    }
}

#[test]
fn markdown_diagrams_fail_closed_when_ambiguous_or_oversized() {
    for (lang, input) in [
        (
            "plantuml",
            "@startuml\n!include example.puml\nA->B: x\n@enduml",
        ),
        ("plantuml", "@startuml\nA -> B: x"),
        ("plantuml", "Alice -> Bob: x\na syntax error"),
        ("plantuml", "participant Alice\nAlice <|-- Bob"),
        ("dot", "graph { A -> B; }"),
        ("dot", "digraph { a -> b -> }"),
        ("dot", "digraph { a -> b; subgraph C { c } }"),
        ("dot", "digraph { a [image=\"pic.png\"]; }"),
        ("dot", "digraph { a -> b } trailing"),
        (
            "vegalite",
            r#"{"data":{"values":[{"k":1}]},"mark":"bar","encoding":{"x":{"field":"k"},"y":{"aggregate":"script"}}}"#,
        ),
    ] {
        assert!(
            Source::new(lang, input, false)
                .unwrap()
                .rasterize()
                .is_err(),
            "{input}"
        );
    }
    let large = format!(
        "digraph {{ {} }}",
        (0..160)
            .map(|n| format!("a{n}"))
            .collect::<Vec<_>>()
            .join(" -> ")
    );
    assert!(
        Source::new("dot", &large, false)
            .unwrap()
            .rasterize()
            .is_err()
    );
    let flood = "```dot\ndigraph { a -> b }\n```\n\n".repeat(100);
    let doc = Document::parse(&format!("{flood}```math\nx^2\n```\n"));
    assert!(doc.figures.len() <= 33);
    assert_eq!(doc.figures.last().unwrap().source.kind, Kind::Math);
    assert!(!doc.hidden(flood.rfind("```dot").unwrap(), 0, false));
}

#[test]
fn markdown_diagrams_preserve_shape_labels_and_arrows() {
    use super::imports::{dot_graph, plantuml};
    use mermaid_rs_renderer::{DiagramKind, Direction, EdgeDecoration, EdgeStyle, NodeShape};
    let graph = dot_graph(
        r#"digraph { rankdir=RL; n -> "a b" -> m [label="文;字"]; n[shape=diamond,label="选择"] }"#,
    )
    .unwrap();
    assert_eq!(graph.direction, Direction::RightLeft);
    assert_eq!(graph.nodes.len(), 3);
    assert!(
        graph
            .nodes
            .values()
            .any(|n| n.shape == NodeShape::Diamond && n.label == "选择")
    );
    assert_eq!(graph.edges.len(), 2);
    assert!(
        graph
            .edges
            .iter()
            .all(|e| e.directed && e.arrow_end && e.label.as_deref() == Some("文;字"))
    );
    let quotes = dot_graph(r#"graph { a [label="说 \"你好\""] }"#).unwrap();
    assert_eq!(quotes.nodes.values().next().unwrap().label, "说 \"你好\"");
    let undirected = dot_graph("graph { a -- b }").unwrap();
    assert!(!undirected.edges[0].directed && !undirected.edges[0].arrow_end);
    let graph = plantuml("@startuml\nA -> B: 请求\nA <-- B: 返回\n@enduml").unwrap();
    assert_eq!(graph.kind, DiagramKind::Sequence);
    assert_eq!(graph.edges[0].from, graph.edges[1].to);
    assert_eq!(graph.edges[0].to, graph.edges[1].from);
    assert_eq!(graph.edges[1].style, EdgeStyle::Dotted);
    assert_eq!(graph.edges[1].label.as_deref(), Some("返回"));
    let graph = plantuml("A \"1\" *-- \"n\" B : 拥有").unwrap();
    assert_eq!(graph.kind, DiagramKind::Class);
    assert_eq!(
        graph.edges[0].start_decoration,
        Some(EdgeDecoration::DiamondFilled)
    );
    assert_eq!(graph.edges[0].end_label.as_deref(), Some("n"));
}
