//! Parse only the first line of a real blockquote. Keep unknown markers and
//! ordinary inline examples literal. Both the preview and exports use this.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Alert {
    light: u32,
    dark: u32,
    pub(super) icon: &'static str,
    pub(super) open: Option<bool>,
}

impl Alert {
    pub(super) fn parse(raw: &str) -> Option<Self> {
        let tag = raw.lines().next()?.trim_start().strip_prefix('>')?.trim();
        let (name, tail) = tag.strip_prefix("[!")?.split_once(']')?;
        let open = match tail.as_bytes().first() {
            Some(b'+') => Some(true),
            Some(b'-') => Some(false),
            _ => None,
        };
        let name = name.to_ascii_uppercase();
        if !tail.is_empty()
            && open.is_none()
            && (matches!(
                name.as_str(),
                "NOTE" | "TIP" | "IMPORTANT" | "WARNING" | "CAUTION"
            ) || !tail.starts_with(char::is_whitespace))
        {
            // GitHub's title is a standalone marker. A fold sign explicitly
            // opts into the Obsidian syntax even for shared type names.
            return None;
        }
        let (icon, light, dark) = match name.as_str() {
            "NOTE" | "INFO" => ("ⓘ", 0x1164bc, 0x78b7ff),
            "TIP" | "HINT" => ("💡", 0x19723b, 0x68d391),
            "IMPORTANT" => ("❖", 0x7544bc, 0xc8a1ff),
            "WARNING" | "ATTENTION" => ("⚠︎", 0x926000, 0xf0bf67),
            "CAUTION" | "DANGER" | "ERROR" => ("⊘", 0xbd343d, 0xff878e),
            "EXAMPLE" => ("▤", 0x7544bc, 0xc8a1ff),
            "ABSTRACT" | "SUMMARY" | "TLDR" => ("≡", 0x087480, 0x71d0dc),
            "SUCCESS" | "CHECK" | "DONE" => ("✓", 0x19723b, 0x68d391),
            "TODO" => ("☐", 0x1164bc, 0x78b7ff),
            "QUESTION" | "HELP" | "FAQ" => ("?", 0x926000, 0xf0bf67),
            "FAILURE" | "FAIL" | "MISSING" => ("✕", 0xbd343d, 0xff878e),
            "BUG" => ("🐞", 0xbd343d, 0xff878e),
            "QUOTE" | "CITE" => ("❝", 0x586778, 0xb5c4d4),
            _ => return None,
        };
        Some(Self {
            light,
            dark,
            icon,
            open,
        })
    }

    pub(super) fn color(self, dark: bool) -> Hsla {
        rgb(if dark { self.dark } else { self.light }).into()
    }

    // The title is already shaped, including inline styles. Keep original
    // UTF-8 positions for both the default type label and a custom title.
    fn title(self, line: &str) -> Option<Range<usize>> {
        let (_, tag) = line.split_once("[!")?;
        let (name, tail) = tag.split_once(']')?;
        let title = tail.get(usize::from(self.open.is_some())..)?.trim_start();
        Some(if title.is_empty() {
            let start = line.len() - tag.len();
            start..start + name.len()
        } else {
            line.len() - title.len()..line.len()
        })
    }

    pub(super) fn arrange(self, line: &mut ShapedLine, left: Pixels) {
        let Some(span) = self.title(&line.text) else {
            return;
        };
        let dx = left + line.font_size * 1.5 - line.x_for_index(span.start);
        let right = line.x_for_index(span.end) + dx;
        let layout = private_layout(line);
        for run in &mut layout.runs {
            run.glyphs.retain_mut(|g| {
                g.position.x += dx;
                span.contains(&g.index)
            });
        }
        layout.width = right;
    }

    pub(super) fn paint(
        self,
        b: Bounds<Pixels>,
        depth: usize,
        line: &ShapedLine,
        accent: Hsla,
        w: &mut Window,
        cx: &mut App,
    ) {
        let mut run = w.text_style().to_run(self.icon.len());
        run.color = accent;
        run.font.weight = FontWeight::BOLD;
        let icon = w
            .text_system()
            .shape_line(self.icon.into(), line.font_size, &[run], None);
        let gap = if self.open.is_some() {
            details::inset(line.font_size)
        } else {
            px(0.)
        };
        let origin = b.origin + point(quote_inset(depth) + gap, px(0.));
        let _ = icon.paint(origin, b.size.height.min(w.line_height()), w, cx);
        #[cfg(test)]
        FRAME.with_borrow_mut(|f| {
            f.alert_icons
                .push((self.icon, origin.x, b.left() + line.x_for_index(0)))
        });
    }
}

// Preserve the custom title's original inline syntax in both exporters.
pub(in crate::ui) fn export_callout_title(line: &str) -> Option<(usize, String)> {
    let alert = Alert::parse(line)?;
    let span = alert.title(line)?;
    let title = &line[span.clone()];
    let icon = alert.icon;
    let text = if span.end == line.len() {
        format!("**{icon}** {title}  ")
    } else {
        format!("**{icon} {title}**  ")
    };
    Some((line.find("[!")?, text))
}

#[cfg(test)]
mod tests {
    use super::Alert;

    #[test]
    fn markdown_ux_alert_types_icons_and_titles() {
        let mut icons = std::collections::HashSet::new();
        for kind in ["NOTE", "TIP", "IMPORTANT", "WARNING", "CAUTION"] {
            let alert = Alert::parse(&format!("> [!{kind}]")).unwrap();
            assert!(icons.insert(alert.icon));
            assert!(alert.open.is_none());
            assert_ne!(alert.color(true), alert.color(false));
        }
        for kind in [
            "info", "eXample", "ABSTRACT", "SUCCESS", "QUESTION", "FAILURE", "BUG", "QUOTE", "TIP",
        ] {
            for (marker, open) in [("+", true), ("-", false)] {
                let alert =
                    Alert::parse(&format!("> [!{kind}]{marker} 自定义标题\n> 正文")).unwrap();
                assert_eq!(alert.open, Some(open));
            }
        }
        for text in [
            "> [!OTHER]-",
            "> [!INFO]字面",
            "> [!TIP] 普通",
            "> [!NOTE",
            "> 普通\n> [!TIP]",
        ] {
            assert!(Alert::parse(text).is_none());
        }
    }
}
