//! Component-local bindings take precedence over explicit mixins and plugins.
//! A different component's same-named method is unrelated.
use super::*;
use crate::vue::{Component, Link, Site};
pub(super) mod instance;
pub(super) mod relations;
pub(super) mod store;

pub(super) fn targets<'a>(
    search: &mut Search<'_>,
    component: &Component<'a>,
    site: &Site<'a>,
    smart: bool,
) -> Result<Vec<Target>> {
    let source = search.q.source;
    let link = component.link(site);
    if let Link::Instance(name, None) = link
        && search.q.intent == Intent::Declaration
        && let Some(&assigned) = component.assigned.get(name)
    {
        let explicit = instance::mixins(search, source, component.script.root_node(), name, None)?;
        if !explicit.is_empty() {
            return Ok(explicit);
        }
        if assigned != site.at {
            return Ok(search.docs[source]
                .at_offset(source.clone(), assigned, Evidence::Document)
                .into_iter()
                .collect());
        }
        if !smart {
            return Ok(vec![]);
        }
        search.q.intent = Intent::References;
    }
    let local = |at| search.docs[source].at_offset(source.clone(), at, Evidence::Document);
    if search.q.intent == Intent::References {
        let mut targets = vec![];
        for at in component.references(link).filter(|&at| at != site.at) {
            check_cancel(search.q.cancel)?;
            if targets.len() == LIMIT {
                search.truncated = true;
                break;
            }
            targets.extend(local(at));
        }
        return Ok(targets);
    }
    match link {
        Link::Local(at) => {
            let resolved = values::bound_value(search, component, at)?;
            if !resolved.is_empty()
                || (search.q.intent == Intent::Implementations && !component.callable(at))
            {
                return Ok(resolved);
            }
            Ok(search.docs[source]
                .at_offset(source.clone(), at, Evidence::Document)
                .filter(|_| at != site.at)
                .into_iter()
                .collect())
        }
        Link::Store(key) => store::targets(search, key),
        Link::Import(name) => ecma::imported(search, component.script.root_node(), name),
        Link::Instance("$parent", Some(name)) => relations::parents(search, None, name),
        Link::Instance(name, member) => instance::targets(search, component, name, member),
        Link::Member(at, member) => values::member(search, component, at, member),
        Link::File(spec) => file(search, spec),
        Link::Emit(event) => relations::parents(search, Some(event), ""),
        Link::Listener(name, _) | Link::Prop(name, _) => {
            relations::children(search, component, [Link::Import(name)], link)
        }
        Link::Child(name, _) | Link::NestedChild(name, _, _) => {
            relations::children(search, component, component.children(name), link)
        }
        Link::Missing => Ok(vec![]),
    }
}

fn file(search: &mut Search<'_>, spec: &str) -> Result<Vec<Target>> {
    let source = search.q.source;
    for path in ecma::paths(source.path(), spec) {
        if !ecma::module_path(&path) {
            continue;
        }
        let id = source.at(source.origin().clone(), &path)?;
        if let Some(doc) = search.load(&id)? {
            let at = doc.text.len() - doc.text.trim_start().len();
            return Ok(doc
                .at_offset(id, at, Evidence::Package)
                .into_iter()
                .collect());
        }
    }
    Ok(vec![])
}

pub(super) fn from_import(search: &mut Search<'_>) -> Result<Option<Vec<Target>>> {
    let text = search.q.text;
    if search.q.intent == Intent::References || !text.contains(".vue") {
        return Ok(None);
    }
    let tree = crate::syntax::parse_source(search.q.source.path(), text, search.q.cancel)?;
    let Some(path) = tree
        .root_node()
        .named_descendant_for_byte_range(search.start, search.start + search.name.len())
        .and_then(|n| n.parent())
        .and_then(crate::vue::module_source)
    else {
        return Ok(None);
    };
    let spec = &text[path.byte_range()];
    if LanguageId::detect(Path::new(spec)) != LanguageId::Vue {
        return Ok(None);
    }
    file(search, spec).map(Some)
}
