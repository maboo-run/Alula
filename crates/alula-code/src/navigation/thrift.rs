//! Thrift names belong to a single IDL document. Only an explicit include
//! gives a qualified reference access to another document's definitions.
use super::*;
use tree_sitter::Node;

pub(super) fn child<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    node.named_children(&mut node.walk())
        .find(|n| n.kind() == kind)
}

pub(super) fn declaration(name: Node<'_>, parent: Node<'_>) -> OutlineKind {
    use OutlineKind::*;
    match parent.kind() {
        "service_definition" | "interaction_definition" => Interface,
        "struct_definition" | "union_definition" | "exception_definition" => Struct,
        "enum_definition" if parent.child_by_field_name("type") != Some(name) => Constant,
        "const_definition" => Constant,
        "function_definition" => Method,
        "field" => Field,
        _ => Type,
    }
}

fn include_range(statement: Node<'_>) -> Option<(usize, usize)> {
    if statement.kind() != "include_statement"
        || statement.child(0)?.kind() != "include"
        || statement.has_error()
    {
        return None;
    }
    let string = child(statement, "string")?;
    let range = string.byte_range();
    (range.len() > 2 && range.len() <= 1026).then_some((range.start + 1, range.end - 1))
}

pub(super) fn include_at(root: Node<'_>, offset: usize) -> Option<(usize, usize)> {
    let node = root.named_descendant_for_byte_range(offset, offset)?;
    let statement = std::iter::successors(Some(node), |n| n.parent())
        .find(|n| n.kind() == "include_statement")?;
    include_range(statement).filter(|&(start, end)| (start..=end).contains(&offset))
}

fn included_path(file: &Path, spec: &str) -> Option<PathBuf> {
    let path = Path::new(spec);
    if LanguageId::detect(path) != LanguageId::Thrift {
        return None;
    }
    relative(file.parent()?, path)
}

#[derive(PartialEq, Eq)]
enum Kind<'a> {
    Module,
    Type,
    Constant,
    Variant(&'a str),
}

struct Scope<'a> {
    file: &'a Path,
    text: &'a str,
    // A collision between two different includes must not pick either file.
    imports: HashMap<&'a str, Option<PathBuf>>,
}

impl<'a> Scope<'a> {
    fn new(file: &'a Path, text: &'a str, root: Node<'_>) -> Self {
        let mut imports = HashMap::new();
        for header in root.named_children(&mut root.walk()) {
            let Some((start, end)) = include_range(header) else {
                continue;
            };
            let spec = &text[start..end];
            let Some(stem) = Path::new(spec).file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let path = included_path(file, spec);
            imports
                .entry(stem)
                .and_modify(|old| {
                    if *old != path {
                        *old = None;
                    }
                })
                .or_insert(path);
        }
        Self {
            file,
            text,
            imports,
        }
    }

    // Both directions compare the owning document and the kind of name.
    // In particular, Status.OK and other.Status.OK are enum values, while
    // other.OK is a constant when 'other' names an included document.
    fn binding(&self, name: Node<'_>, kind: SymbolKind) -> Option<(&Path, Kind<'_>)> {
        let parent = name.parent()?;
        let word = |n: Node<'_>| &self.text[n.byte_range()];
        if kind == SymbolKind::Definition {
            let kind = match declaration(name, parent) {
                OutlineKind::Constant if parent.kind() == "enum_definition" => {
                    Kind::Variant(word(parent.child_by_field_name("type")?))
                }
                OutlineKind::Constant => Kind::Constant,
                OutlineKind::Method | OutlineKind::Field => return None,
                _ => Kind::Type,
            };
            return Some((self.file, kind));
        }

        // A file stem may itself contain dots. Match the longest explicit
        // prefix, leaving either one symbol or an enum and its member.
        let mut first = name;
        while let Some(prev) = adjacent(first, Node::prev_sibling) {
            if name.end_byte() - prev.start_byte() > 1024 {
                return None;
            }
            first = prev;
        }
        let mut prefix = String::new();
        let mut last = first;
        let mut head = first;
        let mut path = Some(self.file);
        while let Some(next) = adjacent(last, Node::next_sibling) {
            if next.end_byte() - first.start_byte() > 1024 {
                return None;
            }
            prefix.push_str(word(last));
            if let Some(import) = self.imports.get(prefix.as_str()) {
                head = next;
                path = import.as_deref();
            }
            prefix.push('.');
            last = next;
        }
        let role = if name.start_byte() < head.start_byte() {
            Kind::Module
        } else if head == last {
            if parent.kind() == "literal" {
                Kind::Constant
            } else {
                Kind::Type
            }
        } else if parent.kind() == "literal" && adjacent(head, Node::next_sibling)? == last {
            if name == head {
                Kind::Type
            } else {
                Kind::Variant(word(head))
            }
        } else {
            return None;
        };
        Some((path?, role))
    }
}

// Follow only a dotted identifier. A service's name and its base are
// siblings in the grammar, separated by 'extends' instead of a dot.
fn adjacent<'a>(name: Node<'a>, step: fn(&Node<'a>) -> Option<Node<'a>>) -> Option<Node<'a>> {
    let mut siblings = std::iter::successors(step(&name), step).filter(|n| !n.is_extra());
    if siblings.next()?.kind() != "." {
        return None;
    }
    siblings.next().filter(|n| n.kind() == "identifier")
}

fn open(search: &mut Search<'_>, path: &Path) -> Result<Vec<Target>> {
    let source = search.q.source;
    if path == source.path() || search.q.intent != Intent::Declaration {
        return Ok(vec![]);
    }
    let id = source.at(source.origin().clone(), path)?;
    Ok(search
        .load(&id)?
        .and_then(|doc| doc.at_offset(id, 0, Evidence::File))
        .into_iter()
        .collect())
}

fn reference_files(search: &mut Search<'_>, owner: &Path, name: &str) -> Result<Vec<SourceId>> {
    let source = search.q.source;
    let mut files = vec![source.clone()];
    if source.git_path().is_none() {
        return Ok(files);
    }
    if let Some(index) = search.index {
        let paths = index.thrift_paths(name, owner, LIMIT * 4 + 1)?;
        search.truncated |= paths.len() > LIMIT * 4;
        for path in paths.into_iter().take(LIMIT * 4) {
            if path != source.path() && LanguageId::detect(&path) == LanguageId::Thrift {
                files.push(source.at(Origin::Project, &path)?);
            }
        }
    } else {
        let filename = owner.file_name().and_then(|s| s.to_str());
        search.visit_cold(LanguageId::Thrift, |path, text| {
            if path != source.path()
                && text.contains(name)
                && (path == owner || filename.is_some_and(|s| text.contains(s)))
            {
                files.push(source.at(Origin::Project, path)?);
            }
            Ok(files.len() < LIMIT)
        })?;
    }
    Ok(files)
}

pub(super) fn refine(
    search: &mut Search<'_>,
    tree: &tree_sitter::Tree,
    current: Option<SymbolKind>,
    include: bool,
) -> Result<Option<Vec<Target>>> {
    let source = search.q.source;
    let cancel = search.q.cancel;
    let Some(current) = current else {
        return Ok(None);
    };
    if search.q.intent == Intent::Implementations {
        return Ok(None);
    }
    if include {
        let Some(path) = included_path(source.path(), &search.name) else {
            return Ok(Some(vec![]));
        };
        return open(search, &path).map(Some);
    }
    let root = tree.root_node();
    let scope = Scope::new(source.path(), search.q.text, root);
    let Some((path, kind)) = root
        .named_descendant_for_byte_range(search.start, search.start + search.name.len())
        .and_then(|node| scope.binding(node, current))
    else {
        return Ok(Some(vec![]));
    };
    if kind == Kind::Module {
        return open(search, path).map(Some);
    }
    let name = search.name.clone();
    let (wanted, files) = if search.q.intent == Intent::References {
        (SymbolKind::Reference, reference_files(search, path, &name)?)
    } else {
        (
            SymbolKind::Definition,
            vec![source.at(source.origin().clone(), path)?],
        )
    };
    let mut targets = Vec::new();
    let local = search.local;
    let start = search.start;
    let index = search.index.filter(|_| wanted == SymbolKind::Reference);
    for id in files {
        let Some(doc) = search.load(&id)? else {
            continue;
        };
        let parsed;
        let symbols;
        let other;
        let (root, candidates, context) = if &id == source {
            (root, local, &scope)
        } else {
            if let Some(index) = index
                && !index.matches_digest(id.path(), doc.revision.bytes())?
            {
                search.truncated = true;
                continue;
            }
            parsed = crate::syntax::parse_source(id.path(), &doc.text, cancel)?;
            symbols = crate::syntax::parsed_symbols(id.path(), &doc.text, cancel, Some(&parsed))?;
            other = Scope::new(id.path(), &doc.text, parsed.root_node());
            (parsed.root_node(), symbols.as_slice(), &other)
        };
        for symbol in candidates
            .iter()
            .filter(|s| s.kind == wanted && s.name == name)
        {
            check_cancel(cancel)?;
            let at = doc.lines[symbol.line - 1] + symbol.column - 1;
            if &id == source && at == start {
                continue;
            }
            let Some(node) = root.named_descendant_for_byte_range(at, at + name.len()) else {
                continue;
            };
            if !context
                .binding(node, wanted)
                .is_some_and(|(owner, key)| owner == path && key == kind)
            {
                continue;
            }
            let evidence = if &id == source {
                Evidence::Document
            } else {
                Evidence::Package
            };
            targets.extend(doc.at_offset(id.clone(), at, evidence));
            if targets.len() == LIMIT {
                search.truncated = true;
                return Ok(Some(targets));
            }
        }
    }
    Ok(Some(targets))
}
