//! A rectangle is applied as one source change. The caller keeps ordinary
//! multiline prose pasted at a single caret in that cell.
use super::*;
use alula_platform::i18n::tr;

const TOO_BIG: &str = "表格过大，已取消粘贴。请分批粘贴或在源码中编辑";
const INVALID: &str = "表格列数不一致，已取消粘贴。请在源码中检查";

// Spreadsheet applications double embedded quotes and quote fields that
// contain tabs or line breaks. Keep only actual delimiters in the output.
pub(super) fn decode(value: &str, internal: bool) -> Result<String, &'static str> {
    if value.len() > MAX_BYTES {
        return Err(tr(TOO_BIG));
    }
    let literal = internal || !value.contains(['\t', '\n', '\r']);
    let value = if literal {
        value
    } else {
        value
            .strip_suffix("\r\n")
            .or_else(|| value.strip_suffix(['\r', '\n']))
            .unwrap_or(value)
    };
    let mut chars = value.chars().peekable();
    let mut out = String::with_capacity(value.len());
    let mut first = true;
    let mut quoted = false;
    let mut fields = 1;
    let mut escaped = false;
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            chars.next_if_eq(&'\n');
        }
        if ch == '"' && !literal {
            if first {
                quoted = true;
                first = false;
                continue;
            }
            if quoted && chars.next_if_eq(&'"').is_none() {
                if !matches!(chars.peek(), Some('\r' | '\n' | '\t') | None) {
                    return Err(tr("粘贴内容的引号未正确闭合"));
                }
                quoted = false;
                continue;
            }
        }
        first = false;
        match ch {
            '\n' | '\r' if quoted => out.push_str("<br>"),
            '\t' if quoted => out.push_str("&#9;"),
            '\n' | '\r' | '\t' => {
                fields += 1;
                if fields > MAX_CELLS {
                    return Err(tr(TOO_BIG));
                }
                out.push(if ch == '\t' { '\t' } else { '\n' });
                first = true;
            }
            '|' if !escaped => out.push_str("\\|"),
            _ => out.push(ch),
        }
        escaped = ch == '\\' && !escaped;
        if out.len() > MAX_BYTES {
            return Err(tr(TOO_BIG));
        }
    }
    if quoted {
        return Err(tr("粘贴内容的引号未正确闭合"));
    }
    Ok(out)
}

impl Selection {
    pub(in crate::ui::live_markdown) fn paste(
        self,
        value: &str,
        internal: bool,
        blocks: &blocks::Blocks,
        text: &str,
    ) -> Result<(String, usize), &'static str> {
        let value = decode(value, internal)?;
        let first = Slot {
            row: self.rows().start,
            col: self.cols().start,
        };
        let height = value.split('\n').count();
        let width = value
            .split('\n')
            .map(|line| line.split('\t').count())
            .max()
            .unwrap_or(1);
        if self.anchor != self.head && (height > self.rows().len() || width > self.cols().len()) {
            return Err(tr("粘贴范围超出选区，请扩大选区或单击起始单元格后粘贴"));
        }
        let rows = self.grid.rows.max(first.row + height);
        let cols = self.grid.cols.max(first.col + width);
        if rows.saturating_mul(cols) > MAX_CELLS {
            return Err(tr(TOO_BIG));
        }
        let mut sheet = self.sheet(blocks, text).ok_or(tr(INVALID))?;
        if width == 1 && height == 1 {
            if value
                .len()
                .saturating_mul(self.rows().len() * self.cols().len())
                > MAX_BYTES
            {
                return Err(tr(TOO_BIG));
            }
            for row in &mut sheet.rows[self.rows()] {
                for cell in &mut row[self.cols()] {
                    cell.paste(&value);
                }
            }
        } else {
            sheet.rule.resize(cols, "---");
            sheet.rows.resize_with(rows, Vec::new);
            for row in &mut sheet.rows {
                row.resize(cols, Cell::default());
            }
            for (line, row) in value.split('\n').zip(&mut sheet.rows[first.row..]) {
                // An explicitly empty field clears a cell. Missing fields
                // in ragged input leave neighboring data untouched.
                for (field, cell) in line.split('\t').zip(&mut row[first.col..]) {
                    cell.paste(field);
                }
            }
        }
        sheet.serialize(first).ok_or(tr(TOO_BIG))
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, decode};

    #[test]
    fn markdown_grid_quoted_fields_bom_and_container() {
        let text = "\u{feff}> - | 名 | 数 |\r\n>   | --- | ---: |\r\n>   | 甲 | 乙 |\r\n\r\n后文";
        let doc = Document::parse(text);
        let cell = doc.blocks.cell(text.find("甲").unwrap()).unwrap();
        let (out, caret) = cell
            .paste("\"a\"\"b|\r\nc\"\t10\n尾行\n", false, &doc.blocks, text)
            .unwrap();
        assert_eq!(
            out,
            "> - | 名 | 数 |\r\n>   | --- | ---: |\r\n>   | a\"b\\|<br>c | 10 |\r\n>   | 尾行 |  |"
        );
        assert_eq!(&out[caret..caret + 2], " |");
        assert_eq!(&text[..cell.grid.start], "\u{feff}");
        assert_eq!(&text[cell.grid.end..], "\r\n\r\n后文");
    }

    #[test]
    fn markdown_grid_rejects_incomplete_and_sparse_oversize() {
        let text = "| X | Y |\n| --- | --- |\n| A | B |";
        let doc = Document::parse(text);
        let mut cell = doc.blocks.cell(2).unwrap();
        for raw in [
            "\"broken\tdata",
            &format!("{}\n{}", "\t".repeat(2000), "\n".repeat(2000)),
        ] {
            assert!(cell.paste(raw, false, &doc.blocks, text).is_err());
        }
        cell.extend("right");
        assert!(cell.paste("x\ty\tz", false, &doc.blocks, text).is_err());
        assert_eq!(decode("\"文字\"\n", true).unwrap(), "\"文字\"\n");
    }

    #[test]
    fn markdown_grid_convert_respects_limits_and_quotes() {
        use crate::ui::live_markdown::transform::Format;
        let sparse = format!(
            "~~~tsv\r\n{}\r\n{}\r\n~~~",
            "\t".repeat(512),
            "x\r\n".repeat(512)
        );
        assert_eq!(Format::Table.apply(&sparse, "\r\n").0, sparse);
        let tsv = "列一\t列二\r\n\"A\nB\"\tC";
        let grid = Format::Table.apply(tsv, "\r\n").0;
        assert!(grid.contains("| A<br>B | C |\r\n"));
        let indent = "  | 甲 | 乙 |\n  | --- | --- |\n  | 丙 | 丁 |";
        let doc = Document::parse(indent);
        let selected = doc.blocks.cell(indent.find('甲').unwrap()).unwrap();
        let output = selected
            .paste("X\tY", false, &doc.blocks, indent)
            .unwrap()
            .0;
        assert_eq!(output, indent.replace("甲 | 乙", "X | Y"));
    }
}
