//! GitHub returns Markdown via REST and rendered HTML in its Atom feed.
//! Extract only the visible wording; links and embedded resources stay inert.
use roxmltree::Node;

pub(super) struct Section {
    pub title: String,
    pub text: String,
}

fn text(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(Node::is_text)
        .filter_map(|n| n.text())
        .collect::<String>()
        .trim()
        .to_owned()
}

fn section(node: Node<'_, '_>) -> Option<Section> {
    let all = text(node);
    if all.is_empty() || (all.starts_with("Alula 是一款") && all.contains("使用手册")) {
        return None;
    }
    let mut title = String::new();
    let mut description = all.as_str();
    if let Some(lead) = node
        .descendants()
        .find(|n| n.has_tag_name("strong"))
        .map(text)
        && let Some(tail) = all.strip_prefix(&lead)
    {
        title = lead.trim_end_matches(['。', '.', '：', ':']).to_owned();
        description = tail.trim_start_matches(['。', '：', ':']).trim();
    }
    Some(Section {
        title,
        text: description.to_owned(),
    })
}

pub(super) fn sections(body: &str, english: bool) -> Vec<Section> {
    let rendered;
    let html = if body.trim_start().starts_with('<') {
        body
    } else {
        rendered = markdown::to_html(body);
        &rendered
    };
    let xml = format!(
        "<notes>{}</notes>",
        html.replace("<br>", " ").replace("&nbsp;", " ")
    );
    let Ok(doc) = roxmltree::Document::parse(&xml) else {
        return Vec::new();
    };
    let mut notes = Vec::new();
    let mut split = None;
    let mut bilingual = false;
    for block in doc.root_element().children().filter(Node::is_element) {
        match block.tag_name().name() {
            "h1" | "h2" | "h3" | "h4" => {
                let heading = text(block);
                if matches!(heading.as_str(), "下载 · Downloads" | "下载")
                    || heading.eq_ignore_ascii_case("Downloads")
                {
                    break;
                }
                if heading.eq_ignore_ascii_case("English") {
                    split = Some(notes.len());
                }
                bilingual |= heading.contains("更新内容") && heading.contains("What's new");
            }
            "ul" | "ol" => notes.extend(
                block
                    .children()
                    .filter(|n| n.has_tag_name("li"))
                    .filter_map(section),
            ),
            "p" | "pre" => notes.extend(section(block)),
            _ => {}
        }
    }
    // The first bilingual notes (0.4.7) have no explicit English heading.
    if bilingual && split.is_none() {
        split = notes
            .iter()
            .rposition(|s| {
                s.title
                    .chars()
                    .chain(s.text.chars())
                    .any(|c| ('一'..='鿿').contains(&c))
            })
            .map(|i| i + 1);
    }
    if let Some(at) = split
        && at > 0
        && at < notes.len()
    {
        if english {
            return notes.split_off(at);
        }
        notes.truncate(at);
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::sections;

    #[test]
    fn published_notes_select_each_language_even_without_an_english_heading() {
        let old = include_str!("../../../../../docs/releases/0.4.7.md");
        let zh = sections(old, false);
        let en = sections(old, true);
        assert_eq!((zh.len(), en.len()), (3, 3));
        assert!(zh[2].text.starts_with("使用 0.4.6"));
        assert!(en[0].text.starts_with("Line authors"));

        let links = sections(include_str!("../../../../../docs/releases/0.4.8.md"), false);
        assert_eq!(links.len(), 3);
        assert!(links[2].text.starts_with("项目首页新增"));
        assert!(!links[2].text.contains("https://"));

        let notes = include_str!("../../../../../docs/releases/0.4.9.md");
        let zh = sections(notes, false);
        let en = sections(notes, true);
        assert_eq!((zh.len(), en.len()), (5, 5));
        assert_eq!(zh[0].title, "SSH 远程文件");
        assert!(zh[0].text.starts_with("从项目栏"));
        assert_eq!(en[0].title, "SSH tabs");
        assert!(en[0].text.contains("~/.ssh/config"));
    }

    #[test]
    fn rendered_atom_content_omits_boilerplate_and_falls_back_to_available_text() {
        let intro = "<p>Alula 是一款编辑器。<a href='https://example.org'>使用手册</a></p>";
        let footer = "<h2>下载 · Downloads</h2><p>Installation instructions</p>";
        assert!(sections(&format!("{intro}{footer}"), false).is_empty());
        let body = "<ul><li><strong>Git</strong>。<code>fetch</code> &amp; pull</li></ul>";
        let notes = sections(&format!("{intro}{body}{footer}"), true);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].title, "Git");
        assert_eq!(notes[0].text, "fetch & pull");
    }
}
