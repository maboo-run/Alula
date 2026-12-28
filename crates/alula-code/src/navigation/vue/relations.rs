//! Component-to-component navigation requires a matching import and template
//! binding. The index only narrows the set of possible parents.
use super::*;

fn importers(search: &mut Search<'_>) -> Result<Vec<PathBuf>> {
    let source = search.q.source;
    let Some(path) = source.git_path() else {
        return Ok(vec![]);
    };
    let index = search.index;

    let mut files = vec![];
    if let Some(index) = index {
        files = index.vue_importers(path, LIMIT + 1)?;
        search.truncated |= files.len() > LIMIT;
        files.truncate(LIMIT);
    } else {
        search.visit_cold(LanguageId::Vue, |file, text| {
            // Directory imports omit "index.vue". Narrow by module path before
            // spending the document budget, then verify the import in the AST.
            if text.contains("import")
                && text.split(['\'', '"']).any(|spec| {
                    ecma::paths(file, spec)
                        .iter()
                        .any(|candidate| candidate == path)
                })
            {
                files.push(file.to_owned());
            }
            Ok(files.len() < LIMIT)
        })?;
    }
    Ok(files)
}

pub(super) fn parents(
    search: &mut Search<'_>,
    event: Option<&str>,
    name: &str,
) -> Result<Vec<Target>> {
    related(search, Relation::Parent(event), name)
}

pub(in crate::navigation) fn mixin_users(
    search: &mut Search<'_>,
    name: &str,
) -> Result<Vec<Target>> {
    related(search, Relation::Mixin, name)
}

enum Relation<'a> {
    Parent(Option<&'a str>),
    Mixin,
}

fn related(search: &mut Search<'_>, relation: Relation<'_>, name: &str) -> Result<Vec<Target>> {
    let source = search.q.source;
    let index = search.index;
    let cancel = search.q.cancel;
    let mut result = vec![];
    for path in importers(search)? {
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
        let parent = Component::parse(&doc.text, cancel)?;
        let aliases = ecma::component_aliases(parent.script.root_node(), &doc.text, &id, source);
        if aliases.is_empty() {
            continue;
        }
        if let Relation::Parent(event) = relation {
            for at in parent.parent_positions(&aliases, event, name) {
                result.extend(doc.at_offset(id.clone(), at, Evidence::Package));
                if result.len() >= LIMIT {
                    break;
                }
            }
        } else {
            let root = parent.script.root_node();
            let used = crate::vue::mixin_names(root, &doc.text);
            if !aliases.iter().any(|local| used.contains(local.as_str())) {
                continue;
            }
            if let Some(pos) = parent.public_member(name) {
                result.extend(doc.at_offset(id, pos, Evidence::Package));
            } else {
                let assigned = parent.assigned.get(name).copied();
                let inherited = instance::mixins(search, &id, root, name, None)?;
                if inherited.is_empty()
                    && let Some(at) = assigned
                {
                    result.extend(search.docs[&id].at_offset(id, at, Evidence::Package));
                } else {
                    result.extend(inherited);
                }
            }
        }
        if result.len() >= LIMIT {
            search.truncated = true;
            result.truncate(LIMIT);
            return Ok(result);
        }
    }
    Ok(result)
}

pub(super) fn children<'a>(
    search: &mut Search<'_>,
    component: &Component<'_>,
    links: impl IntoIterator<Item = Link<'a>>,
    query: Link<'_>,
) -> Result<Vec<Target>> {
    let mut hits = vec![];
    for link in links {
        let files = match link {
            Link::Import(name) => ecma::imported(search, component.script.root_node(), name)?,
            Link::File(spec) => file(search, spec)?,
            _ => continue,
        };
        for target in files {
            let id = target.source;
            if LanguageId::detect(id.path()) != LanguageId::Vue {
                continue;
            }
            let doc = &search.docs[&id];
            let child = Component::parse(&doc.text, search.q.cancel)?;
            match query {
                Link::NestedChild(_, inner, name) => {
                    let imports = child
                        .children(inner)
                        .filter_map(|link| match link {
                            Link::Import(local) => Some(local.to_owned()),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    let tree = child.script;
                    for local in imports {
                        let (_, targets) =
                            ecma::imported_from(search, &id, tree.root_node(), &local, None)?;
                        for next in targets {
                            if LanguageId::detect(next.source.path()) != LanguageId::Vue {
                                continue;
                            }
                            let doc = &search.docs[&next.source];
                            let nested = Component::parse(&doc.text, search.q.cancel)?;
                            if let Some(at) = nested.public_member(name) {
                                hits.extend(doc.at_offset(next.source, at, Evidence::Package));
                            }
                        }
                    }
                }
                Link::Child(_, name) => {
                    if let Some(at) = child.public_member(name) {
                        hits.extend(doc.at_offset(id, at, Evidence::Package));
                    } else if !child.is_setup() {
                        let script = child.script;
                        hits.extend(instance::mixins(
                            search,
                            &id,
                            script.root_node(),
                            name,
                            None,
                        )?);
                    }
                }
                Link::Prop(_, prop) => {
                    if let Some(at) = child.prop(prop) {
                        hits.extend(doc.at_offset(id, at, Evidence::Package));
                    }
                }
                Link::Listener(_, event) => {
                    hits.extend(
                        child
                            .events(event)
                            .filter_map(|at| doc.at_offset(id.clone(), at, Evidence::Package)),
                    );
                }
                _ => {}
            }
        }
    }
    Ok(hits)
}
