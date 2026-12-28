//! Resolve Vue's public instance surface after component-local lookup.
//! Project-wide matches require a syntactically confirmed Vue installation.
use super::{
    values::{self, Goal, field},
    *,
};
use crate::vue::{access, key, visit};
use std::collections::BTreeSet;
use tree_sitter::Node;

fn vue_constructor(root: Node<'_>, text: &str, owner: &str) -> bool {
    owner == "Vue"
        || root.named_children(&mut root.walk()).any(|n| {
            n.kind() == "import_statement"
                && n.child_by_field_name("source")
                    .is_some_and(|s| matches!(&text[s.byte_range()], "'vue'" | "\"vue\""))
                && n.named_children(&mut n.walk())
                    .find(|n| n.kind() == "import_clause")
                    .and_then(|c| c.named_child(0))
                    .is_some_and(|n| &text[n.byte_range()] == owner)
        })
}

pub(in crate::navigation) fn global(root: Node<'_>, node: Node<'_>, text: &str) -> bool {
    let Some((owner, key)) = access(node) else {
        return false;
    };
    match &text[key.byte_range()] {
        "prototype" => vue_constructor(root, text, &text[owner.byte_range()]),
        "globalProperties" => {
            access(owner).is_some_and(|(_, config)| &text[config.byte_range()] == "config")
        }
        _ => false,
    }
}

fn assignment<'t>(root: Node<'t>, node: Node<'t>, text: &str) -> Option<(Node<'t>, Node<'t>)> {
    if node.kind() != "assignment_expression" {
        return None;
    }
    let (obj, name) = access(node.child_by_field_name("left")?)?;
    global(root, obj, text).then_some((name, node.child_by_field_name("right")?))
}

pub(super) fn mixins(
    search: &mut Search<'_>,
    source: &SourceId,
    root: Node<'_>,
    name: &str,
    member: Option<&str>,
) -> Result<Vec<Target>> {
    for item in root
        .named_children(&mut root.walk())
        .filter(|n| n.kind() == "export_statement")
    {
        if let Some(options) = item.child_by_field_name("value") {
            let hits = values::follow(search, source, root, options, Goal::Mixin(name, member), 0)?;
            if !hits.is_empty() {
                return Ok(hits);
            }
        }
    }
    Ok(vec![])
}

fn registrations(
    search: &mut Search<'_>,
    source: &SourceId,
    root: Node<'_>,
    name: &str,
    member: Option<&str>,
) -> Result<Vec<Target>> {
    let text = &search.docs[source].text;
    let mut properties = vec![];
    let mut mixins = vec![];
    visit(root, search.q.cancel, |n| {
        if let Some((label, value)) = assignment(root, n, text)
            && &text[label.byte_range()] == name
        {
            properties.push((label, value));
        }
        if n.kind() != "call_expression" {
            return;
        }
        let Some((owner, method)) = n.child_by_field_name("function").and_then(access) else {
            return;
        };
        let Some(args) = n.child_by_field_name("arguments") else {
            return;
        };
        let Some(first) = args.named_child(0) else {
            return;
        };
        let owner = &text[owner.byte_range()];
        match &text[method.byte_range()] {
            "mixin" if owner == "app" || vue_constructor(root, text, owner) => mixins.push(first),
            "assign" if owner == "Object" && global(root, first, text) => {
                for obj in args.named_children(&mut args.walk()).skip(1) {
                    if let Some(entry) = field(obj, text, name)
                        && let Some(label) = key(entry)
                    {
                        properties
                            .push((label, entry.child_by_field_name("value").unwrap_or(entry)));
                    }
                }
            }
            _ => {}
        }
    })?;
    let mut targets = vec![];
    for (key, value) in properties {
        targets.extend(values::property(search, source, root, key, value, member)?);
    }
    for value in mixins {
        targets.extend(values::follow(
            search,
            source,
            root,
            value,
            Goal::Mixin(name, member),
            0,
        )?);
    }
    Ok(targets)
}

fn plausible(text: &str, name: &str) -> bool {
    text.contains("mixin")
        || (text.contains(name)
            && (text.contains("prototype") || text.contains("globalProperties")))
}

fn candidates(search: &mut Search<'_>, name: &str) -> Result<Vec<PathBuf>> {
    if let Some(index) = search.index {
        let mut paths = index.vue_paths(name, LIMIT + 1)?;
        search.truncated |= paths.len() > LIMIT;
        paths.truncate(LIMIT);
        paths.retain(|p| LanguageId::JavaScript.compatible(LanguageId::detect(p)));
        return Ok(paths);
    }
    let mut paths = vec![];
    search.visit_cold(LanguageId::JavaScript, |path, text| {
        if plausible(text, name) {
            paths.push(path.to_owned());
        }
        Ok(paths.len() < LIMIT)
    })?;
    Ok(paths)
}

pub(super) fn targets(
    search: &mut Search<'_>,
    component: &Component<'_>,
    name: &str,
    member: Option<&str>,
) -> Result<Vec<Target>> {
    let source = search.q.source;
    let root = component.script.root_node();
    let local = mixins(search, source, root, name, member)?;
    if !local.is_empty() || source.git_path().is_none() {
        return Ok(local);
    }
    globals(search, root, name, member)
}

pub(in crate::navigation) fn globals(
    search: &mut Search<'_>,
    root: Node<'_>,
    name: &str,
    member: Option<&str>,
) -> Result<Vec<Target>> {
    let source = search.q.source;
    let mut targets = vec![];
    let index = search.index;
    let cancel = search.q.cancel;
    if plausible(search.q.text, name) {
        targets.extend(registrations(search, source, root, name, member)?);
    }
    for path in candidates(search, name)? {
        let id = source.at(Origin::Project, &path)?;
        let Some(doc) = search.load(&id)? else {
            continue;
        };
        if let Some(index) = index
            && !index.matches_digest(&path, doc.revision.bytes())?
        {
            search.truncated = true;
            continue;
        }
        if !plausible(&doc.text, name) {
            continue;
        }
        let tree = crate::syntax::parse_source(&path, &doc.text, cancel)?;
        targets.extend(registrations(search, &id, tree.root_node(), name, member)?);
        if targets.len() >= LIMIT {
            targets.truncate(LIMIT);
            search.truncated = true;
            break;
        }
    }
    Ok(targets)
}

// Reverse a direct prototype/globalProperties installation. Re-check the
// receiver in every component; a local method with this name is unrelated.
pub(in crate::navigation) fn references(
    search: &mut Search<'_>,
    root: Node<'_>,
) -> Result<Option<Vec<Target>>> {
    let Some(node) = root
        .named_descendant_for_byte_range(search.start, search.start + search.name.len())
        .and_then(|n| n.parent())
        .and_then(|n| n.parent())
    else {
        return Ok(None);
    };
    let Some((label, _)) = assignment(root, node, search.q.text) else {
        return Ok(None);
    };
    if label.start_byte() != search.start {
        return Ok(None);
    }
    let name = search.name.clone();
    let paths: BTreeSet<_> = search
        .symbols_for(LanguageId::Vue, &name, SymbolKind::Reference)?
        .into_iter()
        .map(|s| s.path)
        .collect();
    let mut targets = vec![];
    let index = search.index;
    let cancel = search.q.cancel;
    for path in paths {
        let id = search.q.source.at(Origin::Project, &path)?;
        let Some(doc) = search.load(&id)? else {
            continue;
        };
        if let Some(index) = index
            && !index.matches_digest(&path, doc.revision.bytes())?
        {
            search.truncated = true;
            continue;
        }
        let component = Component::parse(&doc.text, cancel)?;
        let root = component.script.root_node();
        let positions: Vec<_> = component.references(Link::Instance(&name, None)).collect();
        if positions.is_empty() || !mixins(search, &id, root, &name, None)?.is_empty() {
            continue;
        }
        for pos in positions {
            targets.extend(search.docs[&id].at_offset(id.clone(), pos, Evidence::Package));
            if targets.len() == LIMIT {
                search.truncated = true;
                return Ok(Some(targets));
            }
        }
    }
    Ok(Some(targets))
}
