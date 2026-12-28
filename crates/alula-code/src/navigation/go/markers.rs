//! Check every gutter hint against a shared, cancellable package snapshot.
//! The symbol index only identifies candidate files. Read the current method
//! sets before displaying an arrow, just as we do on an explicit jump.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
pub struct GoMarker {
    pub position: Position,
    pub interface: bool,
    pub hint: String,
}

pub fn go_markers(
    index: Option<&SymbolIndex>,
    source: &SourceId,
    text: &str,
    files: &[PathBuf],
    overrides: [Option<PathBuf>; 3],
    scan_mib: u32,
    cancel: &AtomicBool,
) -> Result<BTreeMap<usize, GoMarker>> {
    check_cancel(cancel)?;
    if let Some(db) = index {
        db.check_root(source.project_root())?;
    }
    let mut search = Search::document(
        Query {
            source,
            text,
            offset: 0,
            intent: Intent::Implementations,
            cancel,
        },
        index,
        files,
        scan_mib,
    );
    let here = Facts::read(source, &search.docs[source], None, cancel)?;
    let names = here
        .declarations
        .iter()
        .filter(|d| !d.receiver.is_empty())
        .map(|d| d.name.clone())
        .take(LIMIT)
        .collect::<BTreeSet<_>>();
    if names.is_empty() && here.embedded.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut cache = Packages {
        paths: GoPaths::detect(Some(source), overrides),
        ..Default::default()
    };
    let local = Package::of(source);
    cache.files.insert(source.clone(), here);
    cache.scan(&mut search, &local)?;
    // An embedded interface may define no methods in this file.
    let mut names = names;
    let declared = cache.files[source]
        .declarations
        .iter()
        .filter(|d| d.is_type && d.interface)
        .map(|d| d.name.clone())
        .collect::<Vec<_>>();
    for name in declared {
        if let Ok(methods) = cache.required_methods(&mut search, &local, &name) {
            names.extend(methods.into_keys());
        }
    }
    if names.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut paths = BTreeSet::new();
    if index.is_some() {
        for name in names.iter().take(LIMIT) {
            check_cancel(cancel)?;
            paths.extend(
                search
                    .symbols(name, SymbolKind::Definition)?
                    .into_iter()
                    .map(|s| s.path),
            );
            if paths.len() >= MAX_FILES {
                break;
            }
        }
    } else {
        // One bounded pass before indexing, never a workspace scan per method.
        let mut remaining = 16 * 1024 * 1024;
        for &path in search.cold_files(LanguageId::Go)?.iter() {
            check_cancel(cancel)?;
            if remaining == 0 || paths.len() >= MAX_FILES {
                break;
            }
            let id = source.at(Origin::Project, path)?;
            if cache.files.contains_key(&id) {
                continue;
            }
            let Ok(text) = id.read(remaining.min(search.scan_bytes)) else {
                continue;
            };
            remaining -= text.len();
            if text
                .split(|c| !is_identifier(c))
                .any(|name| names.contains(name))
            {
                paths.insert(path.clone());
            }
        }
    }
    for path in paths {
        check_cancel(cancel)?;
        if search.exhausted() {
            break;
        }
        cache.scan(
            &mut search,
            &Package::of(&source.at(Origin::Project, &path)?),
        )?;
    }
    let interfaces = cache
        .files
        .iter()
        .flat_map(|(id, f)| {
            f.declarations
                .iter()
                .filter(|d| d.interface && d.is_type)
                .map(move |d| (id.clone(), d.name.clone(), d.pos))
        })
        .collect::<Vec<_>>();
    let mut contracts = Vec::new();
    for (id, name, pos) in interfaces {
        check_cancel(cancel)?;
        if let Ok(methods) = cache.required_methods(&mut search, &Package::of(&id), &name)
            && methods.keys().any(|m| names.contains(m))
        {
            contracts.push((id, name, pos, methods));
        }
    }
    let graph = promotion::Promotions::build(&cache);
    let mut locations = BTreeMap::new();
    let mut add = |position: Position, interface: bool, label: String| {
        let (at, _, labels) = locations
            .entry(position.row)
            .or_insert_with(|| (position, interface, BTreeSet::new()));
        if *at == position {
            labels.insert(label);
        }
    };
    for (id, interface, pos, methods) in contracts {
        for (owner, facts) in &cache.files {
            check_cancel(cancel)?;
            let package = Package::of(owner);
            if id != *source && package != local {
                continue;
            }
            for ty in facts
                .declarations
                .iter()
                .filter(|d| d.is_type && !d.interface)
            {
                if !interfaces::satisfies(&graph, &package, &ty.name, &methods) {
                    continue;
                }
                if id == *source {
                    add(pos, true, ty.name.clone());
                }
                for (method, required) in &methods {
                    let Some(actual) = graph.find(&package, &ty.name, method) else {
                        continue;
                    };
                    if actual.decl.interface {
                        continue;
                    }
                    if actual.id == source {
                        add(actual.decl.pos, false, format!("{interface}.{method}"));
                    }
                    if id == *source {
                        for (decl, p) in &required.locations {
                            if decl == source {
                                add(*p, true, format!("{}.{method}", ty.name));
                            }
                        }
                    }
                }
            }
        }
    }
    check_cancel(cancel)?;
    Ok(locations
        .into_iter()
        .map(|(row, (position, interface, labels))| {
            let action = if interface {
                tr("查看实现")
            } else {
                tr("实现")
            };
            let count = labels.len();
            let mut list = labels.into_iter().take(3).collect::<Vec<_>>().join("、");
            if count > 3 {
                list.push_str(&tf!(" 等 {count} 项", " and others ({count} total)"))
            }
            (
                row,
                GoMarker {
                    position,
                    interface,
                    hint: format!("{action} {list}"),
                },
            )
        })
        .collect())
}
