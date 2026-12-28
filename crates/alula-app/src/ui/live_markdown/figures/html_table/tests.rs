use super::svg;

#[test]
fn markdown_grid_html_rich_linked_image() {
    let raw = r#"<table><tr><td colspan=2><a href="./guide?a=1&amp;b=2"><strong>指南</strong><img src="./logo.png" alt="" width=120 height="64"></a></td></tr></table>"#;
    let layout = super::layout(raw).unwrap();
    let cell = &layout.cells[0];
    assert_eq!(cell.text, "指南\u{fffc}");
    assert_eq!(cell.lines, ["指南", "\u{fffc}"]);
    assert_eq!(cell.line_start(1), "指南".len());
    assert_eq!(cell.line_units(1), 64);
    assert_eq!(cell.rich.len(), 2);
    assert!(cell.rich[0].style.bold);
    assert_eq!(cell.rich[0].link.as_deref(), Some("./guide?a=1&b=2"));
    assert_eq!(cell.rich[0].link, cell.rich[1].link);
    let img = cell.rich[1].image.as_ref().unwrap();
    assert_eq!(&*img.url, "./logo.png");
    assert!(img.alt.is_empty());
    assert_eq!(img.dimensions.width, Some(120));
    assert_eq!(
        &raw[cell.runs[1].source.clone()],
        r#"<img src="./logo.png" alt="" width=120 height="64">"#
    );
    let (edited, _) = layout.edit(0, "指南\u{fffc}图").unwrap();
    assert!(
        edited
            .raw()
            .contains(r#"<img src="./logo.png" alt="" width=120 height="64">"#)
    );
}

#[test]
fn markdown_grid_html_rich_legacy() {
    let raw = r#"<table><tr><td colspan=2>[说明](doc.md?a=1&amp;b=2)<br>![](./p.png)<code>[原文](no)</code></td></tr></table>"#;
    let layout = super::layout(raw).unwrap();
    let cell = &layout.cells[0];
    assert_eq!(cell.text, "说明\n\u{fffc}[原文](no)");
    assert_eq!(cell.rich[0].link.as_deref(), Some("doc.md?a=1&b=2"));
    assert_eq!(cell.rich[1].image.as_ref().unwrap().url.as_ref(), "./p.png");
    assert_eq!(&raw[cell.runs[2].source.clone()], "![](./p.png)");
    assert!(cell.rich[2].style.code && cell.rich[2].link.is_none());
    let (edited, _) = layout.edit(0, "新说明\n\u{fffc}[原文](no)").unwrap();
    assert_eq!(edited.raw(), raw.replace("说明", "新说明"));
}

#[test]
fn markdown_grid_html_rich_legacy_entities_and_refs() {
    let raw = r#"<table><tr><td colspan=2>文&nbsp;[**A &amp; B**](guide.md "标题") ![画](./图(2).png "图") [详情][REF] ![例][] &lt;尾&gt;</td></tr></table>"#;
    let grid = super::layout(raw).unwrap();
    let cell = &grid.cells[0];
    assert_eq!(cell.text, "文\u{a0}A & B \u{fffc} 详情 \u{fffc} <尾>");
    assert!(cell.rich[0].style.bold);
    assert_eq!(&cell.text[cell.rich[0].text.clone()], "A & B");
    assert_eq!(cell.rich[0].link.as_deref(), Some("guide.md"));
    assert_eq!(
        &raw[cell.runs[3].source.clone()],
        r#"![画](./图(2).png "图")"#
    );
    assert_eq!(
        cell.rich[1].image.as_ref().unwrap().title.as_deref(),
        Some("图")
    );
    assert_eq!(cell.rich[2].reference.as_deref(), Some("ref"));
    assert_eq!(cell.rich[3].reference.as_deref(), Some("例"));
    let (edited, _) = grid.edit(0, &cell.text.replace('尾', "新尾")).unwrap();
    assert_eq!(edited.raw(), raw.replace('尾', "新尾"));
    let (edited, _) = grid.edit(0, &cell.text.replace('B', "C")).unwrap();
    assert_eq!(edited.raw(), raw.replace('B', "C"));
}

#[test]
fn markdown_grid_html_rich_literal_syntax() {
    let raw = "<table><tr><td colspan=2>[字&#93;(file) [危险](javascript:bad) <code>![x](./no)</code></td></tr></table>";
    let grid = super::layout(raw).unwrap();
    let cell = &grid.cells[0];
    assert_eq!(cell.text, "[字](file) [危险](javascript:bad) ![x](./no)");
    assert!(
        cell.rich
            .iter()
            .all(|r| r.link.is_none() && r.image.is_none())
    );
    let (changed, _) = grid.edit(0, "[说明](./link)").unwrap();
    assert_eq!(changed.cells[0].text, "[说明](./link)");
    assert!(
        changed.cells[0]
            .rich
            .iter()
            .all(|r| r.link.is_none() && r.image.is_none())
    );
}

#[test]
fn markdown_grid_html_rich_edit_between_pictures_and_split() {
    let first = r#"<img src='./一.png?a=1&b=2' alt='' height=9999>"#;
    let second = r#"<img src="二.png" alt="B" title="C &amp; D" />"#;
    let head = r#"<a href="doc#说明" title="参考"><b>文</b>档</a>"#;
    let raw = format!("<table><tr><td colspan=2>{first}{second}</td><td>{head}</td></tr></table>");
    let grid = super::layout(&raw).unwrap();
    assert_eq!(grid.cells[0].text, "\u{fffc}\u{fffc}");
    assert_eq!(grid.cells[0].line_units(0), 160);
    assert_eq!(grid.cells[0].line_units(1), 80);
    let (one, _) = grid.edit_at(0, "\u{fffc}", 0).unwrap();
    assert_eq!(one.raw(), raw.replace(first, ""));
    let (two, _) = grid.edit_at(0, "\u{fffc}", 3).unwrap();
    assert_eq!(two.raw(), raw.replace(second, ""));
    let (changed, _) = grid.edit_at(0, "\u{fffc}间\u{fffc}", 6).unwrap();
    assert_eq!(changed.raw(), raw.replace(first, &format!("{first}间")));
    let (merged, _) = changed.merge(0, 1).unwrap();
    let (split, i) = merged.split(0).unwrap();
    let cell = &split.cells[i];
    assert_eq!(cell.lines, ["\u{fffc}", "间", "\u{fffc}", "文档"]);
    assert_eq!(cell.line_start(3), 10);
    assert_eq!(
        cell.rich[0].image.as_ref().unwrap().url.as_ref(),
        "./一.png?a=1&b=2"
    );
    assert_eq!(
        cell.rich[1].image.as_ref().unwrap().title.as_deref(),
        Some("C & D")
    );
    assert_eq!(cell.rich[2].link, cell.rich[3].link);
    assert!(
        split
            .raw()
            .contains(&format!("{first}间{second}<br>{head}"))
    );
}

#[test]
fn markdown_grid_html_rich_style_and_untrusted_svg() {
    let raw = r#"<table><tr><th colspan="2"><strong><em><del><u><mark>A</mark></u></del></em></strong><sub>B</sub><sup>C</sup><a href="javascript:bad">D</a><img src="logo.png" alt="&lt;unsafe&gt;" onerror="danger()"></th></tr></table>"#;
    let grid = super::layout(raw).unwrap();
    let cell = &grid.cells[0];
    assert_eq!(cell.rich.len(), 4);
    let style = cell.rich[0].style;
    assert!(style.bold && style.italic && style.strike && style.underline && style.marked);
    assert_eq!(cell.rich[1].style.script, -1);
    assert_eq!(cell.rich[2].style.script, 1);
    assert!(cell.rich.iter().all(|r| r.link.is_none()));
    let image = svg(raw, false).unwrap();
    assert!(image.contains("&lt;unsafe&gt;"));
    assert!(
        !["<unsafe>", "logo.png", "javascript:", "danger()", "onerror"]
            .iter()
            .any(|s| image.contains(s))
    );
}

#[test]
fn markdown_grid_html_rich_wrap_offsets() {
    let raw = format!(
        "<table><tr><td colspan=1>{}甲<img src='./a.png'>\u{301}乙<br><br>末</td></tr></table>",
        "中".repeat(12)
    );
    let grid = super::layout(&raw).unwrap();
    let cell = &grid.cells[0];
    assert_eq!(cell.lines[1..], ["甲", "\u{fffc}", "\u{301}乙", "", "末"]);
    for (i, label) in cell.lines.iter().enumerate() {
        let start = cell.line_start(i);
        assert_eq!(&cell.text[start..start + label.len()], label);
    }
}

#[test]
fn markdown_grid_html_rich_legacy_removal() {
    for old in ["[说明](ref)", "[![图](img)](ref)", "[**标题**](ref)"] {
        let raw = format!("<table><tr><td colspan=2>{old}<br>正文</td></tr></table>");
        let grid = super::layout(&raw).unwrap();
        let (edited, _) = grid.edit(0, "\n正文").unwrap();
        assert_eq!(edited.raw(), raw.replace(old, ""));
    }
}

#[test]
fn markdown_grid_html_rich_composition_preserves_pictures_and_link_edges() {
    let raw = r#"<table><tr><td colspan=2><img src="a.png"><a href="guide.md"><b>阅读链接</b></a><img src="b.png"></td></tr></table>"#;
    let grid = super::layout(raw).unwrap();
    let cell = &grid.cells[0];
    let value = "\u{fffc}阅zhong接\u{fffc}";
    let temp = cell.composing(value, 6..11).unwrap();
    assert_eq!(temp.text, value);
    assert_eq!(temp.lines, ["\u{fffc}", "阅zhong接", "\u{fffc}"]);
    assert_eq!(temp.line_start(2), 14);
    assert_eq!(temp.line_units(2), 80);
    assert_eq!(temp.rich.len(), 5);
    assert_eq!(temp.rich[1].text, 3..6);
    assert_eq!(temp.rich[2].text, 6..11);
    assert!(temp.rich[2].style.preedit && temp.rich[2].link.is_none());
    assert_eq!(temp.rich[3].text, 11..14);
    assert_eq!(temp.rich[3].link.as_deref(), Some("guide.md"));
    assert!(temp.rich[1].style.bold && temp.rich[3].style.bold);
    assert!(temp.rich[0].image.is_some() && temp.rich[4].image.is_some());
    assert_eq!(grid.raw(), raw);
    assert!(cell.composing(value, 2..8).is_none());
    assert!(cell.composing(value, 0..2).is_none());
    assert!(cell.composing("不相关", 0..3).is_none());
    assert!(
        cell.composing(&"A".repeat(super::MAX_BYTES + 1), 0..1)
            .is_none()
    );
}

#[test]
fn markdown_grid_html_literal_span_text() {
    let raw = "<table><tr><td colspan=2>示例 colspan=3<br>再写 rowspan=7</td></tr></table>";
    let image = svg(raw, false).unwrap();
    assert!(
        image.contains("示例 colspan=3") && image.contains("再写 rowspan=7"),
        "{image}"
    );
}

#[test]
fn markdown_grid_html_alignment_and_defaults() {
    let table = r#"<table><tr><th>默认</th><th align="left">左</th></tr><tr><td align="right">右</td><td align="center">居中</td></tr><tr><td colspan="2" align="unknown">正文</td></tr></table>"#;
    let image = svg(table, false).unwrap();
    let doc = roxmltree::Document::parse(&image).unwrap();
    let anchors = doc
        .descendants()
        .filter(|n| n.has_tag_name("text"))
        .map(|n| n.attribute("text-anchor").unwrap())
        .collect::<Vec<_>>();
    assert_eq!(anchors, ["middle", "start", "end", "middle", "start"]);
}

#[test]
fn markdown_grid_html_spans_and_untrusted_markup() {
    let table = "<table><thead><tr><th rowspan='2'>项目</th><th colspan='2' onclick='x'>A &amp; B</th></tr><tr><td>一<br>二</td><td>&lt;script&gt;</td></tr></thead></table>";
    let light = svg(table, false).unwrap();
    let dark = svg(table, true).unwrap();
    assert_ne!(light, dark);
    assert!(!light.contains("onclick") && !light.contains("<script>"));
    let node = roxmltree::Document::parse(&light).unwrap();
    let cells: Vec<_> = node
        .descendants()
        .filter(|c| c.has_tag_name("rect"))
        .collect();
    assert_eq!(cells.len(), 4);
    let attr = |i: usize, name: &str| cells[i].attribute(name).unwrap().parse::<u32>().unwrap();
    assert_eq!(attr(0, "height"), attr(1, "height") + attr(2, "height"));
    assert_eq!(attr(1, "width"), attr(2, "width") + attr(3, "width"));
    assert_eq!(attr(0, "width") + attr(0, "x"), attr(2, "x"));
    for invalid in [
        "<table><tr><td rowspan='50'>x</td></tr></table>",
        "<table><tr><td colspan='99999999999'>x</td></tr></table>",
        "<table><tr><td><img src='javascript:bad'/></td></tr></table>",
        "<table><tr><td><script>bad()</script></td></tr></table>",
        "<table><tr><td>x</table>",
        "<table><tr><td>x</td><td rowspan='2'>y</td></tr><tr><td colspan='2'>z</td></tr></table>",
    ] {
        assert!(svg(invalid, false).is_err(), "{invalid}");
    }
}
