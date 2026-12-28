//! Resolve a property within its receiver before considering inherited members.
//! A class field outranks a constructor write, which outranks later writes.
use super::*;
use crate::vue::{access, visit};

pub(in crate::navigation) fn is_static(node: Node<'_>) -> bool {
    node.children(&mut node.walk())
        .any(|c| c.kind() == "static")
}

// Arrow functions capture this. An ordinary function (including an object
// method inside a class method) introduces a different receiver.
pub(in crate::navigation) fn receiver(node: Node<'_>) -> Option<(Node<'_>, bool)> {
    for scope in std::iter::successors(node.parent(), |n| n.parent()) {
        match scope.kind() {
            "method_definition"
            | "field_definition"
            | "public_field_definition"
            | "class_static_block" => {
                let body = scope.parent()?;
                return Some((
                    body,
                    scope.kind() == "class_static_block" || is_static(scope),
                ));
            }
            "function_expression" | "generator_function" => {
                let pair = scope.parent()?;
                return (pair.kind() == "pair").then(|| pair.parent().map(|n| (n, false)))?;
            }
            "function_declaration" | "generator_function_declaration" | "class_body" => {
                return None;
            }
            _ => {}
        }
    }
    None
}

pub(in crate::navigation) fn base(class: Node<'_>) -> Option<Node<'_>> {
    let heritage = class
        .named_children(&mut class.walk())
        .find(|c| c.kind() == "class_heritage")?;
    let node = heritage.named_child(0)?;
    match node.kind() {
        "extends_clause" => node
            .child_by_field_name("value")
            .or_else(|| node.named_child(0)),
        "implements_clause" => None,
        _ => Some(node),
    }
}

pub(in crate::navigation) fn class_entry<'a>(
    body: Node<'a>,
    text: &str,
    name: &str,
    static_only: bool,
    cancel: &AtomicBool,
) -> Result<Option<(Node<'a>, Node<'a>)>> {
    let mut constructor = None;
    for item in body.named_children(&mut body.walk()) {
        check_cancel(cancel)?;
        let Some(label) = crate::vue::key(item) else {
            continue;
        };
        if is_static(item) != static_only {
            continue;
        }
        if &text[label.byte_range()] == name {
            return Ok(Some((
                label,
                item.child_by_field_name("value").unwrap_or(item),
            )));
        }
        if &text[label.byte_range()] == "constructor" {
            constructor = Some(item);
        }
    }
    if let Some(params) = constructor.and_then(|n| n.child_by_field_name("parameters")) {
        for p in params.named_children(&mut params.walk()) {
            if p.children(&mut p.walk())
                .any(|v| matches!(v.kind(), "accessibility_modifier" | "readonly"))
                && let Some(label) = p.child_by_field_name("pattern")
                && &text[label.byte_range()] == name
            {
                return Ok(Some((label, p)));
            }
        }
    }
    let mut write = None;
    for part in constructor.into_iter().chain(std::iter::once(body)) {
        visit(part, cancel, |n| {
            if write.is_some() || n.kind() != "assignment_expression" {
                return;
            }
            if let Some((object, prop)) = n.child_by_field_name("left").and_then(access)
                && &text[prop.byte_range()] == name
                && object.kind() == "this"
                && receiver(object) == Some((body, static_only))
                && let Some(value) = n.child_by_field_name("right")
            {
                write = Some((prop, value));
            }
        })?;
        if write.is_some() {
            break;
        }
    }
    Ok(write)
}

pub(super) fn property(leaf: Node<'_>) -> Option<Node<'_>> {
    let mut parent = leaf.parent()?;
    if leaf.kind() == "string_fragment" {
        parent = parent.parent()?;
    }
    let (object, label) = access(parent)?;
    (label == leaf).then_some(object)
}

pub(super) fn in_class(node: Node<'_>) -> bool {
    std::iter::successors(node.parent(), |n| n.parent()).any(|n| n.kind() == "class_body")
}

pub(super) fn declaration(leaf: Node<'_>, text: &str, cancel: &AtomicBool) -> Result<bool> {
    if let Some(parent) = leaf.parent()
        && crate::vue::key(parent) == Some(leaf)
        && parent.parent().is_some_and(|n| n.kind() == "class_body")
    {
        return Ok(true);
    }
    if let Some(obj) = property(leaf)
        && obj.kind() == "this"
        && let Some((body, static_only)) = receiver(obj)
        && body.kind() == "class_body"
        && let Some((label, _)) =
            class_entry(body, text, &text[leaf.byte_range()], static_only, cancel)?
    {
        return Ok(label == leaf);
    }
    Ok(false)
}

pub(in crate::navigation) fn offset(label: Node<'_>) -> usize {
    label.start_byte() + usize::from(label.kind() == "private_property_identifier")
}

// In an exported mixin, methods and computed properties use the component
// receiver, not just the object under the methods/computed key.
pub(in crate::navigation) fn options<'a>(object: Node<'a>, text: &str) -> Option<Node<'a>> {
    let mut options = object;
    if let Some(pair) = object.parent()
        && let Some(key) = crate::vue::key(pair)
        && matches!(&text[key.byte_range()], "methods" | "computed" | "watch")
    {
        options = pair.parent()?;
    }
    options
        .named_children(&mut options.walk())
        .any(|n| {
            crate::vue::key(n).is_some_and(|k| {
                matches!(
                    &text[k.byte_range()],
                    "data" | "methods" | "computed" | "mixins" | "props" | "watch"
                )
            })
        })
        .then_some(options)
}

pub(super) fn resolve(
    search: &mut Search<'_>,
    root: Node<'_>,
    leaf: Node<'_>,
) -> Result<Option<Vec<Target>>> {
    let Some(obj) = property(leaf) else {
        return Ok(None);
    };
    let name = &search.q.text[leaf.byte_range()];
    let store = vue::store::explicit(search, root, leaf, obj)?;
    if !store.is_empty() {
        return Ok(Some(store));
    }
    let hits = values::follow(
        search,
        search.q.source,
        root,
        obj,
        values::Goal::Path(&[name]),
        0,
    )?;
    Ok(Some(hits))
}

// A same-spelled property is a reference only if looking it up from its
// receiver leads back to the selected declaration.
pub(super) fn references(
    search: &mut Search<'_>,
    root: Node<'_>,
    leaf: Node<'_>,
) -> Result<Option<Vec<Target>>> {
    if !declaration(leaf, search.q.text, search.q.cancel)? {
        return Ok(None);
    }
    let source = search.q.source;
    let name = &search.q.text[leaf.byte_range()];
    let mut hits = vec![];
    references_in(search, root, source, name, offset(leaf), &mut hits)?;
    if source.git_path().is_none() || !search.q.text.contains("export") || name.starts_with('#') {
        return Ok(Some(hits));
    }
    let cancel = search.q.cancel;
    let index = search.index;
    let mut files = BTreeSet::new();
    for lang in [LanguageId::JavaScript, LanguageId::Vue] {
        files.extend(
            search
                .symbols_for(lang, name, SymbolKind::Reference)?
                .into_iter()
                .map(|s| s.path),
        );
    }
    for file in files {
        if file == source.path() {
            continue;
        }
        if hits.len() >= LIMIT || search.exhausted() {
            search.truncated = true;
            break;
        }
        let id = source.at(Origin::Project, &file)?;
        let Some(doc) = search.load(&id)? else {
            continue;
        };
        if let Some(index) = index
            && !index.matches_digest(&file, doc.revision.bytes())?
        {
            search.truncated = true;
            continue;
        }
        if !doc.text.contains("import") {
            continue;
        }
        let tree = if LanguageId::detect(&file) == LanguageId::Vue {
            crate::vue::script(&doc.text, cancel)?
        } else {
            crate::syntax::parse_source(&file, &doc.text, cancel)?
        };
        references_in(search, tree.root_node(), &id, name, offset(leaf), &mut hits)?;
    }
    Ok(Some(hits))
}

fn references_in(
    search: &mut Search<'_>,
    root: Node<'_>,
    id: &SourceId,
    name: &str,
    decl: usize,
    hits: &mut Vec<Target>,
) -> Result<()> {
    let source = search.q.source;
    let text = &search.docs[id].text;
    let mut uses = vec![];
    visit(root, search.q.cancel, |n| {
        if uses.len() <= LIMIT
            && (source != id || offset(n) != decl)
            && &text[n.byte_range()] == name
            && let Some(object) = property(n)
        {
            uses.push((object, offset(n)));
        }
    })?;
    for (object, at) in uses {
        if hits.len() >= LIMIT || search.value_steps >= 1024 {
            search.truncated = true;
            break;
        }
        let targets = values::follow(search, id, root, object, values::Goal::Path(&[name]), 0)?;
        if targets
            .iter()
            .any(|t| t.source == *source && t.position.offset(search.q.text) == Some(decl))
        {
            hits.extend(search.docs[id].at_offset(
                id.clone(),
                at,
                if id == source {
                    Evidence::Document
                } else {
                    Evidence::Package
                },
            ));
        }
    }
    Ok(())
}
