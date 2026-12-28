//! GFM has no spans. Merge a rectangle by turning the entire table into
//! one editable HTML block. The caller applies it in one undo step.
use super::*;
use crate::ui::live_markdown::figures::html_table;
use alula_platform::i18n::tr;
use std::fmt::Write;

mod content;

const LIMIT: &str = "表格超出合并预览范围，已保留原文";
const INVALID: &str = "表格格式已变化或列数不一致，已取消合并";

impl Selection {
    pub(in crate::ui::live_markdown) fn merge(
        self,
        doc: &Document,
        text: &str,
    ) -> Result<(String, usize), &'static str> {
        let g = self.grid;
        if self.head == self.anchor {
            return Err(tr("请选择至少两个单元格"));
        }
        if [self.head, self.anchor]
            .iter()
            .any(|s| s.row >= g.rows || s.col >= g.cols)
        {
            return Err(tr(INVALID));
        }
        if doc.imported_diagrams >= figures::MAX_IMPORTED {
            return Err(tr("合并表格和图表的预览数量已达上限"));
        }
        let raw = text.get(g.start..g.end).ok_or(tr(INVALID))?;
        if raw.len() > html_table::MAX_BYTES
            || g.rows > html_table::MAX_ROWS
            || g.cols > html_table::MAX_COLS
        {
            return Err(tr(LIMIT));
        }
        let sheet = self.sheet(&doc.blocks, text).ok_or(tr(INVALID))?;
        if !sheet.header.trim().is_empty() || !sheet.continuation.trim().is_empty() {
            return Err(tr("请将表格移出引用或列表标记后再合并"));
        }
        let (source, offset) = content::source(doc, text, g);
        let root = markdown::to_mdast(source, &options()).map_err(|_| tr(INVALID))?;
        let (table, content) = content::Content::parse(&root, source, offset, doc, g)?;
        if table.children.len() != g.rows || table.align.len() != g.cols {
            return Err(tr(INVALID));
        }
        let rows = self.rows();
        let cols = self.cols();
        let next = format!("{}{}", sheet.nl, sheet.continuation);
        let mut out = format!("{}<table>", sheet.header);
        let mut caret = 0;
        for (r, row) in table.children.iter().enumerate() {
            write!(out, "{next}<tr>").unwrap();
            let tag = if r == 0 { "th" } else { "td" };
            for (c, align) in table.align.iter().enumerate() {
                let merged = rows.contains(&r) && cols.contains(&c);
                if merged && (r != rows.start || c != cols.start) {
                    continue;
                }
                write!(out, "<{tag}").unwrap();
                if merged && rows.len() > 1 {
                    write!(out, " rowspan=\"{}\"", rows.len()).unwrap();
                }
                if merged && cols.len() > 1 {
                    write!(out, " colspan=\"{}\"", cols.len()).unwrap();
                }
                out.push_str(match sheet.rows[r][c].align.unwrap_or(*align) {
                    AlignKind::Center => " align=\"center\"",
                    AlignKind::Left => " align=\"left\"",
                    AlignKind::Right => " align=\"right\"",
                    AlignKind::None => "",
                });
                out.push('>');
                if merged {
                    caret = out.len();
                    for other in &table.children[rows.clone()] {
                        for cell in other
                            .children()
                            .ok_or(tr(INVALID))?
                            .iter()
                            .take(cols.end)
                            .skip(cols.start)
                        {
                            let separate = out.len() != caret;
                            content.append_cell(&mut out, cell, separate)?;
                        }
                    }
                } else if let Some(cell) = row.children().ok_or(tr(INVALID))?.get(c) {
                    content.append_cell(&mut out, cell, false)?;
                }
                write!(out, "</{tag}>").unwrap();
            }
            out.push_str("</tr>");
            if out.len() > html_table::MAX_BYTES {
                return Err(tr(LIMIT));
            }
        }
        write!(out, "{next}</table>").unwrap();
        if !html_table::supported(&out) {
            return Err(tr(LIMIT));
        }
        // HTML blocks consume subsequent Markdown until the next blank line.
        if text[g.end..]
            .lines()
            .nth(1)
            .is_some_and(|s| !s.trim().is_empty())
        {
            out.push_str(sheet.nl);
        }
        Ok((out, caret))
    }
}

#[cfg(test)]
mod tests {
    use super::Document;

    fn merge(raw: &str, from: &str, to: &str) -> Result<(String, usize), &'static str> {
        let doc = Document::parse(raw);
        let mut sel = doc.blocks.cell(raw.find(from).unwrap()).unwrap();
        sel.head = doc.blocks.cell(raw.find(to).unwrap()).unwrap().anchor;
        let (html, caret) = sel.merge(&doc, raw)?;
        let mut full = raw.to_string();
        full.replace_range(sel.grid.start..sel.grid.end, &html);
        assert_eq!(Document::parse(&full).imported_diagrams, 1, "{full}");
        Ok((full, sel.grid.start + caret))
    }

    #[test]
    fn markdown_merge_table_cell_alignment_is_local() {
        let raw = "| 名 | 值 | 注 |\n| :--- | ---: | :---: |\n| <!--alula:align=right-->**甲** | <!--alula:align=center--> | <!--alula:align=left-->[注释](file.md) |\n| 乙 | 丙 | `<!--alula:align=right-->` |";
        let (html, _) = merge(raw, "甲", "丙").unwrap();
        assert!(
            html.contains(
                r#"<td rowspan="2" colspan="2" align="right"><strong>甲</strong><br>乙<br>丙</td>"#
            ),
            "{html}"
        );
        assert!(
            html.contains(r#"<td align="left"><a href="file.md">注释</a></td>"#),
            "{html}"
        );
        assert!(
            html.contains("<code>&lt;!--alula:align=right--&gt;</code>"),
            "{html}"
        );
        assert_eq!(html.matches("alula:align").count(), 1);
    }

    #[test]
    fn markdown_merge_table_cell_alignment_keeps_escaped_examples() {
        let raw = "| 一 | 二 |\n| :---: | --- |\n| \\<!--alula:align=right-->甲 | &#60;!--alula:align=left--&#62;乙 |";
        let (html, _) = merge(raw, "甲", "乙").unwrap();
        assert!(
            html.contains(
                r#"<td colspan="2" align="center">&lt;!--alula:align=right--&gt;甲<br>&lt;!--alula:align=left--&gt;乙</td>"#
            ),
            "{html}"
        );
    }

    #[test]
    fn markdown_merge_table_rectangles_and_neighbors() {
        let raw = "\u{feff}列一 | 列二 | 列三\r\n--- | ---: | :---:\r\n甲 | 乙 | 丙\r\n丁 | 戊 | 己\r\n## 尾段";
        for (from, to, span, label) in [
            ("列二", "列一", "colspan=\"2\"", "列一<br>列二"),
            ("丁", "甲", "rowspan=\"2\"", "甲<br>丁"),
            (
                "戊",
                "甲",
                "rowspan=\"2\" colspan=\"2\"",
                "甲<br>乙<br>丁<br>戊",
            ),
        ] {
            let (html, caret) = merge(raw, from, to).unwrap();
            assert!(html.starts_with("\u{feff}<table>\r\n<tr><th"));
            assert!(html.contains(span), "{html}");
            assert!(html[caret..].starts_with(label), "{html}");
            assert!(html.contains("align=\"center\">己</td>"));
            assert!(html.contains("align=\"right\""));
            assert!(html.ends_with("</table>\r\n\r\n## 尾段"));
            assert!(!html.replace("\r\n", "").contains('\n'));
        }
    }

    #[test]
    fn markdown_merge_table_full_grid_short_rows_and_escaped_content() {
        let raw = "| 标题 | 值 |\n| --- | --- |\n| A\\|B &amp; C | **重点**<br>下一行 |\n| 末行 |";
        let (html, _) = merge(raw, "标题", "末行").unwrap();
        assert!(html.contains("标题<br>A|B &amp; C<br>末行"), "{html}");
        assert!(html.contains("<strong>重点</strong><br>下一行"));
        assert!(html.contains("<tr><td></td></tr>"));
        let raw = "| 标题 | 值 |\n| --- | --- |\n| `<br>` | <script>危险</script> |";
        let (html, _) = merge(raw, "标题", "危险").unwrap();
        assert!(html.contains("<code>&lt;br&gt;</code>"));
        assert!(html.contains("&lt;script&gt;危险&lt;/script&gt;"));
        assert!(html.contains("<tr></tr>"));
    }

    #[test]
    fn markdown_merge_table_keeps_links_images_and_neighbors() {
        let raw = "| 甲 | 乙 |\n| --- | --- |\n| [**说明**](https://example.test/?x=1&y=2 \"查看 &amp; 编辑\") | ![图片](./图示.png) |\n| [链接][ref] | <img src=\"other.jpg\"> |\n\n[ref]: ./文档.md";
        let (html, _) = merge(raw, "说明", "图片").unwrap();
        assert!(html.contains(r#"<a href="https://example.test/?x=1&amp;y=2" title="查看 &amp; 编辑"><strong>说明</strong></a><br><img src="./图示.png" alt="图片" />"#), "{html}");
        assert!(html.contains(r#"<a href="./文档.md">链接</a>"#), "{html}");
        assert!(html.contains(r#"<img src="other.jpg" alt="" />"#), "{html}");
        assert!(html.ends_with("\n\n[ref]: ./文档.md"));
    }

    #[test]
    fn markdown_merge_table_resolves_reference_titles_and_wrapped_images() {
        let raw = "\u{feff}[图]: ./原图.png '题 &quot;一&quot;'\r\n\r\n甲 | 乙\r\n--- | ---\r\n[![预览][图]][Go] | [别名][]\r\n[Go] | <https://example.test>\r\n\r\n[go]: ../详情.md#示例 \"明细\"\r\n[别名]: #标题\r\n[图]: ./重复.png";
        let (html, _) = merge(raw, "预览", "别名").unwrap();
        assert!(html.contains(r##"<a href="../详情.md#示例" title="明细"><img src="./原图.png" alt="预览" title="题 &quot;一&quot;" /></a><br><a href="#标题">别名</a>"##), "{html}");
        assert!(
            html.contains(r#"<a href="../详情.md#示例" title="明细">Go</a>"#),
            "{html}"
        );
        assert!(
            html.contains(r#"<a href="https://example.test">https://example.test</a>"#),
            "{html}"
        );
    }

    #[test]
    fn markdown_merge_table_sanitizes_html_and_preserves_inline_formatting() {
        let raw = r#"甲 | 乙
--- | ---
<a href='x.md?a=1&amp;b=2' onclick="bad()"><img src='图.png' alt='A &amp; B' width='90px' height=48 align=right onerror='bad()'></a> | ==标记== *斜* ~~删~~ H<sub>2</sub> X<sup>2</sup>
[脚本](javascript:alert) | ![不安全](data:text/plain,hi)
<a href='javascript:bad'>保留</a> | `[代码](x)` \==原样=="#;
        let (html, _) = merge(raw, "图.png", "标记").unwrap();
        assert!(html.contains(r#"<a href="x.md?a=1&amp;b=2"><img src="图.png" alt="A &amp; B" width="90" height="48" align="right" /></a>"#), "{html}");
        assert!(!html.contains("bad()"), "{html}");
        assert!(
            html.contains(
                "<mark>标记</mark> <em>斜</em> <del>删</del> H<sub>2</sub> X<sup>2</sup>"
            ),
            "{html}"
        );
        assert!(html.contains("[脚本](javascript:alert)"), "{html}");
        assert!(html.contains("![不安全](data:text/plain,hi)"), "{html}");
        assert!(
            html.contains("&lt;a href='javascript:bad'&gt;保留&lt;/a&gt;"),
            "{html}"
        );
        assert!(html.contains("<code>[代码](x)</code> ==原样=="), "{html}");
    }

    #[test]
    fn markdown_merge_table_uses_only_selected_grid_and_limits_reference_expansion() {
        let raw = "[图]: ./图片.png\n\n甲 | 乙\n--- | ---\n一 | 二\n\n丙 | 丁\n--- | ---\n![截图][图] | 正文";
        let (html, _) = merge(raw, "截图", "正文").unwrap();
        assert!(html.starts_with("[图]: ./图片.png\n\n甲 | 乙\n--- | ---\n一 | 二\n\n<table>"));
        assert!(
            html.contains(r#"<img src="./图片.png" alt="截图" /><br>正文"#),
            "{html}"
        );
        let raw = format!(
            "甲 | 乙\n--- | ---\n内容 {} | 末尾\n\n[图]: ./图片.png \"{}\"",
            "![图] ".repeat(16),
            "图".repeat(800)
        );
        assert_eq!(merge(&raw, "内容", "末尾"), Err(super::LIMIT));
    }

    #[test]
    fn markdown_merge_table_preserves_wiki_markup_and_escaped_examples() {
        let raw = "甲 | 乙\n--- | ---\n[[入门#章节]] &amp; ==强调 &amp; 符号== | \\[示例](x.md) <sup>未闭合";
        let (html, _) = merge(raw, "入门", "示例").unwrap();
        assert!(
            html.contains(
                r#"<a href="入门.md#章节">入门#章节</a> &amp; <mark>强调 &amp; 符号</mark>"#
            ),
            "{html}"
        );
        assert!(
            html.contains("[示例&#93;(x.md) &lt;sup&gt;未闭合"),
            "{html}"
        );
    }

    #[test]
    fn markdown_merge_table_keeps_auto_links_and_normalizes_anchor_attributes() {
        let raw = r#"甲 | 乙
--- | ---
[[https://other.test/]] | <a href="&#106;avascript&colon;demo">示例</a>
https://example.test/path | <a href="./文档?a=1&#x26;b=2" title='&quot;题&quot;'>文档</a>"#;
        let (html, _) = merge(raw, "other.test", "示例").unwrap();
        assert!(
            html.contains(r#"[[<a href="https://other.test/">https://other.test/</a>]]<br>&lt;a"#),
            "{html}"
        );
        assert!(!html.contains(r#"<a href="javascript:"#), "{html}");
        assert!(
            html.contains(r#"<a href="https://example.test/path">https://example.test/path</a>"#),
            "{html}"
        );
        assert!(
            html.contains(r#"<a href="./文档?a=1&amp;b=2" title="&quot;题&quot;">文档</a>"#),
            "{html}"
        );
    }

    #[test]
    fn markdown_merge_table_checks_input_and_preview_limits() {
        let raw = "甲 | 乙\n--- | ---\n丙 | 丁";
        assert!(merge(raw, "甲", "甲").is_err());
        let mut doc = Document::parse(raw);
        let mut sel = doc.blocks.cell(0).unwrap();
        sel.extend("right");
        sel.head.row = usize::MAX;
        assert!(sel.merge(&doc, raw).is_err());
        sel.head.row = 0;
        doc.imported_diagrams = 32;
        assert!(sel.merge(&doc, raw).is_err());
        let too_tall = format!("{raw}\n{}", "丙 | 丁\n".repeat(122));
        assert!(merge(&too_tall, "甲", "乙").is_err());
        let huge = format!("{raw}{}", "大".repeat(12000));
        assert!(merge(&huge, "甲", "乙").is_err());
        let overflow = "甲 | 乙\n--- | ---\n丙 | 丁 | 多出的单元格";
        assert!(merge(overflow, "甲", "乙").is_err());
        let quote = "> 甲 | 乙\n> --- | ---\n> 丙 | 丁";
        assert!(merge(quote, "甲", "乙").is_err());
        let indent = "- 列表\n\n  | 甲 | 乙 |\n  | --- | --- |\n  | 丙 | 丁 |\n\n- 后项";
        let (html, _) = merge(indent, "甲", "乙").unwrap();
        assert!(html.starts_with("- 列表\n\n  <table>\n  <tr>"));
        assert!(html.ends_with("\n  </table>\n\n- 后项"));
    }
}
