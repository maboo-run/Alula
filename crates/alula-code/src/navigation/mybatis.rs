//! Mapper XML is keyed by namespace, element kind and id, never the filename.
//! Parse attributes with original byte ranges. Ignore comments and CDATA.
use super::*;
use roxmltree::{Document as Xml, Node, ParsingOptions};

fn mapper(text: &str) -> Option<Xml<'_>> {
    // Permit the external DOCTYPE normally present in MyBatis. roxmltree
    // never fetches it. Internal entity declarations are unnecessary here.
    if !text.contains("<mapper") || text.contains("<!ENTITY") {
        return None;
    }
    let tree = Xml::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: true,
            nodes_limit: 100_000,
        },
    )
    .ok()?;
    let root = tree.root_element();
    (root.has_tag_name("mapper") && root.attribute("namespace").is_some_and(|n| !n.is_empty()))
        .then_some(tree)
}

fn statement(node: Node<'_, '_>) -> bool {
    matches!(
        node.tag_name().name(),
        "select" | "update" | "insert" | "delete"
    )
}
fn definition(node: Node<'_, '_>) -> bool {
    statement(node) || node.has_tag_name("sql") || node.has_tag_name("resultMap")
}
pub(crate) fn index(
    text: &str,
    cancel: &AtomicBool,
    mut insert: impl FnMut(&str, SymbolKind, tree_sitter::Point) -> Result<()>,
) -> Result<()> {
    check_cancel(cancel)?;
    let Some(tree) = mapper(text) else {
        return Ok(());
    };
    let mut row = 0;
    let mut line_start = 0;
    let mut last = 0;
    for node in tree.root_element().children().filter(|n| definition(*n)) {
        check_cancel(cancel)?;
        let Some(id) = node.attribute_node("id") else {
            continue;
        };
        let range = id.range_value();
        if range.is_empty() || range.len() > 1024 {
            continue;
        }
        for (i, _) in text[last..range.start].match_indices('\n') {
            row += 1;
            line_start = last + i + 1;
        }
        last = range.start;
        insert(
            &text[range],
            SymbolKind::Definition,
            tree_sitter::Point::new(row, last - line_start),
        )?;
    }
    Ok(())
}

pub(super) fn lookup(
    search: &mut Search<'_>,
    namespace: &str,
    name: &str,
    kind: &str,
) -> Result<Vec<Target>> {
    let hits = search.symbols_for(LanguageId::Xml, name, SymbolKind::Definition)?;
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for hit in hits {
        if !seen.insert(hit.path.clone()) {
            continue;
        }
        let id = search.q.source.at(Origin::Project, &hit.path)?;
        let Some(doc) = search.load(&id)? else {
            continue;
        };
        let Some(tree) = mapper(&doc.text) else {
            continue;
        };
        let root = tree.root_element();
        if root.attribute("namespace") != Some(namespace) {
            continue;
        }
        for n in root.children().filter(|n| {
            if kind == "statement" {
                statement(*n)
            } else {
                n.has_tag_name(kind)
            }
        }) {
            if let Some(attr) = n.attribute_node("id")
                && attr.value() == name
                && let Some(pos) = Position::at(&doc.text, attr.range_value().start)
                && let Some(t) = doc.target(id.clone(), pos, Evidence::Package)
            {
                out.push(t);
            }
        }
    }
    Ok(out)
}

pub(super) fn from_xml(search: &mut Search<'_>) -> Result<Option<Vec<Target>>> {
    let Some(tree) = mapper(search.q.text) else {
        return Ok(None);
    };
    let root = tree.root_element();
    let ns = root.attribute("namespace").unwrap();
    for n in root.descendants().filter(Node::is_element) {
        let Some(attr) = n
            .attributes()
            .find(|a| a.range_value().contains(&search.start))
        else {
            continue;
        };
        let value = attr.value();
        let hits = match attr.name() {
            "namespace" | "type" | "resultType" | "parameterType" | "ofType" | "javaType" => {
                java::declarations(search, value, None)?
            }
            "id" if n.parent() == Some(root) && statement(n) => {
                java::declarations(search, ns, Some(value))?
            }
            "refid" | "resultMap" | "extends" | "select" => {
                let (namespace, key) = value.rsplit_once('.').unwrap_or((ns, value));
                let tag = match attr.name() {
                    "refid" => "sql",
                    "select" => "statement",
                    _ => "resultMap",
                };
                lookup(search, namespace, key, tag)?
            }
            _ => return Ok(None),
        };
        search.q.intent = Intent::Declaration;
        return Ok(Some(hits));
    }
    Ok(None)
}
