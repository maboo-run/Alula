use std::{ops::Range, sync::LazyLock};
pub fn emojis(raw: &str) -> impl Iterator<Item = (Range<usize>, &'static str)> + '_ {
    static SHORTCODE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r":([a-zA-Z0-9_+\-]{1,64}):").unwrap());
    SHORTCODE.captures_iter(raw).filter_map(move |cap| {
        let range = cap.get(0)?.range();
        if raw[..range.start].ends_with('\\') {
            return None;
        }
        Some((range, emojis::get_by_shortcode(&cap[1])?.as_str()))
    })
}

pub fn expand_emojis(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut copied = 0;
    for (span, value) in emojis(text) {
        out.push_str(&text[copied..span.start]);
        out.push_str(value);
        copied = span.end;
    }
    if copied == 0 {
        return None;
    }
    out.push_str(&text[copied..]);
    Some(out)
}

// Only text nodes participate in emoji substitution. Keep literal code, math
// and the raw heading slug intact for links in this or another document.
pub fn chapter_label(node: &markdown::mdast::Node, label: String) -> String {
    if !label.contains(':') {
        return label;
    }
    fn expand(node: &mut markdown::mdast::Node) {
        if let markdown::mdast::Node::Text(t) = node {
            if let Some(expanded) = expand_emojis(&t.value) {
                t.value = expanded;
            }
        } else if let Some(children) = node.children_mut() {
            children.iter_mut().for_each(expand);
        }
    }
    let mut heading = node.clone();
    expand(&mut heading);
    crate::navigation::markdown_heading(&heading).map_or(label, |(_, name)| name)
}
