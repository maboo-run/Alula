//! Convert the same Markdown dialect as the reader into selectable, paged text.
//! Images use their descriptions. Code, formulae and diagrams stay literal.
use alula_platform::desktop::{PdfStyle, write_pdf};
use alula_platform::i18n::tr;
use alula_platform::tf;
use anyhow::{Result, ensure};
use markdown::mdast::Node;
use std::fs::File;

pub(super) fn write(text: &str, out: &File) -> Result<()> {
    let root = markdown::to_mdast(text, &alula_code::markdown_options())
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut runs = Runs::default();
    runs.walk(&root, PdfStyle::Body, 0, 0)?;
    drop(root);
    while let Some((_, s)) = runs.items.last_mut() {
        s.truncate(s.trim_end().len());
        if !s.is_empty() {
            break;
        }
        runs.items.pop();
    }
    write_pdf(out, &runs.items)
}

#[derive(Default)]
struct Runs {
    items: Vec<(PdfStyle, String)>,
    bytes: usize,
}

impl Runs {
    fn push(&mut self, style: PdfStyle, text: &str) {
        if text.is_empty() {
            return;
        }
        self.bytes += text.len();
        if let Some((prev, output)) = self.items.last_mut()
            && *prev == style
        {
            output.push_str(text);
        } else {
            self.items.push((style, text.into()));
        }
    }

    fn walk(&mut self, node: &Node, style: PdfStyle, depth: usize, indent: usize) -> Result<()> {
        use PdfStyle::*;
        ensure!(
            depth < 96 && self.bytes <= 4 * 1024 * 1024 && self.items.len() <= 65_536,
            tr("PDF 文档层次过深或内容过多")
        );
        let mut inner = style;
        let mut suffix = "";
        match node {
            Node::Heading(h) => {
                inner = match h.depth {
                    1 => Title,
                    2 => Heading,
                    _ => Subtitle,
                };
                suffix = "\n\n";
            }
            Node::Paragraph(_) => suffix = if indent == 0 { "\n\n" } else { "\n" },
            Node::ThematicBreak(_) => self.push(Body, "───────────────\n\n"),
            Node::Break(_) => self.push(Body, "\n"),
            Node::Text(t) => {
                let expanded = crate::ui::live_markdown::inline::expand_emojis(&t.value);
                self.push(style, expanded.as_deref().unwrap_or(&t.value));
            }
            Node::Strong(_) if style == Body => inner = Strong,
            Node::Emphasis(_) if style == Body => inner = Emphasis,
            Node::Delete(_) => {
                self.push(Body, "~~");
                suffix = "~~";
            }
            Node::Code(_) | Node::Math(_) => {
                self.push(Code, &node.to_string());
                suffix = "\n\n";
            }
            Node::InlineCode(_) | Node::InlineMath(_) => self.push(Code, &node.to_string()),
            Node::Link(link) => {
                for child in &link.children {
                    self.walk(child, style, depth + 1, indent)?;
                }
                if link.children.len() != 1
                    || !matches!(&link.children[0], Node::Text(t) if t.value == link.url)
                {
                    self.push(Body, &format!(" ({})", link.url));
                }
                return Ok(());
            }
            Node::Image(img) => self.push(Emphasis, &tf!("【图片 {}】", "[Image {}]", img.alt)),
            Node::ImageReference(img) => {
                self.push(Emphasis, &tf!("【图片 {}】", "[Image {}]", img.alt))
            }
            Node::FootnoteReference(f) => self.push(Body, &format!("[{}]", f.identifier)),
            Node::FootnoteDefinition(f) => self.push(Strong, &format!("[{}] ", f.identifier)),
            Node::Blockquote(_) => {
                self.push(Strong, "▏ ");
                inner = Emphasis;
            }
            Node::Html(raw) if crate::ui::live_markdown::is_break(&raw.value) => {
                self.push(Body, "\n")
            }
            Node::Html(raw) if raw.value.eq_ignore_ascii_case("<kbd>") => self.push(Code, "["),
            Node::Html(raw) if raw.value.eq_ignore_ascii_case("</kbd>") => self.push(Code, "]"),
            Node::Html(raw) => self.push(Code, &raw.value),
            Node::List(list) => {
                for (index, item) in list.children.iter().enumerate() {
                    self.push(Body, &"    ".repeat(indent));
                    if list.ordered {
                        self.push(
                            Body,
                            &format!("{}. ", list.start.unwrap_or(1) as usize + index),
                        );
                    } else if !matches!(item, Node::ListItem(i) if i.checked.is_some()) {
                        self.push(Body, "• ");
                    }
                    if let Node::ListItem(i) = item
                        && let Some(checked) = i.checked
                    {
                        self.push(Body, if checked { "☑ " } else { "☐ " });
                    }
                    self.walk(item, Body, depth + 1, indent + 1)?;
                }
                if indent == 0 {
                    self.push(Body, "\n");
                }
                return Ok(());
            }
            Node::TableCell(cell) => {
                let (_, content) = crate::ui::live_markdown::aligned_contents(&cell.children);
                for child in content {
                    self.walk(child, style, depth + 1, indent)?;
                }
                return Ok(());
            }
            Node::TableRow(row) => {
                for (i, cell) in row.children.iter().enumerate() {
                    if i != 0 {
                        self.push(Body, "  │  ");
                    }
                    self.walk(cell, style, depth + 1, indent)?;
                }
                self.push(Body, "\n");
                return Ok(());
            }
            Node::Table(table) => {
                for (i, row) in table.children.iter().enumerate() {
                    self.walk(row, if i == 0 { Strong } else { Body }, depth + 1, indent)?;
                }
                self.push(Body, "\n");
                return Ok(());
            }
            _ => {}
        }
        if let Some(children) = node.children() {
            for child in children {
                self.walk(child, inner, depth + 1, indent)?;
            }
        }
        self.push(Body, suffix);
        Ok(())
    }
}

#[test]
fn markdown_export_pdf_only_omits_cell_metadata() {
    let source = "| <!--alula:align=center-->甲 | 乙 |\n| --- | --- |\n| <!--alula:align=right--><!--alula:align=left-->**丙** | 丁<!--alula:align=right--> |";
    let root = markdown::to_mdast(source, &alula_code::markdown_options()).unwrap();
    let mut runs = Runs::default();
    runs.walk(&root, PdfStyle::Body, 0, 0).unwrap();
    let actual: String = runs.items.iter().map(|(_, s)| s.as_str()).collect();
    assert_eq!(
        actual.trim_end(),
        "甲  │  乙\n丙  │  丁<!--alula:align=right-->"
    );
}
