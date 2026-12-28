//! Compare declaration locations, including promoted interface methods. A
//! matching identifier alone is never promoted to a verified method reference.
use super::*;

impl Packages {
    // Match the full static interface of a call. An embedded method can
    // originate in a smaller interface than the one used by the caller.
    fn dispatch_evidence(
        &mut self,
        search: &mut Search<'_>,
        declared: &Decl,
        contract: Option<&interfaces::Methods>,
        (package, receiver): &(Package, String),
    ) -> Option<Evidence> {
        let (_, _, caller) = self
            .declarations(package)
            .find(|(_, _, d)| d.is_type && d.name == *receiver)?;
        let (owner, methods);
        let (pkg, ty, required) = match (declared.interface, caller.interface) {
            (true, false) => (package, receiver, contract?),
            (false, true) => {
                owner = Package::of(search.q.source);
                methods = self.required_methods(search, package, receiver).ok()?;
                (&owner, &declared.receiver, &methods)
            }
            _ => return None,
        };
        (required.contains_key(&search.name)
            && interfaces::satisfies(&promotion::Promotions::build(self), pkg, ty, required))
        .then_some(Evidence::MethodSet)
    }

    fn member_locations(
        &mut self,
        search: &mut Search<'_>,
        pkg: &Package,
        receiver: &str,
    ) -> Result<Vec<(SourceId, Position)>> {
        let direct: Vec<_> = self
            .declarations(pkg)
            .filter(|(_, _, d)| d.receiver == receiver && d.name == search.name)
            .map(|(id, _, d)| (id.clone(), d.pos))
            .collect();
        if !direct.is_empty() {
            return Ok(direct);
        }
        if !self
            .files
            .iter()
            .any(|(id, f)| Package::of(id) == *pkg && f.embedded.contains_key(receiver))
        {
            let name = search.name.clone();
            return Ok(self
                .selector(search, pkg, receiver, &name)?
                .map(|(id, pos, _)| (id, pos))
                .into_iter()
                .collect());
        }
        Ok(self
            .required_methods(search, pkg, receiver)?
            .remove(&search.name)
            .map(|method| method.locations)
            .unwrap_or_default())
    }

    pub(super) fn member_references(
        &mut self,
        search: &mut Search<'_>,
        declared: Option<&Decl>,
        candidates: &[Target],
    ) -> Result<Option<Vec<Target>>> {
        let source = search.q.source;
        let cursor = Position::at(search.q.text, search.start);
        let field_decl = self.files[source]
            .fields
            .values()
            .find(|f| Some(f.pos) == cursor)
            .map(|f| f.pos);
        let origin = if let Some(pos) = field_decl {
            vec![(source.clone(), pos)]
        } else if let Some(d) = declared {
            if d.receiver.is_empty() {
                return Ok(None);
            }
            vec![(source.clone(), d.pos)]
        } else {
            let Some(chain) = self.files[source].selector.clone() else {
                return Ok(None);
            };
            self.scan(search, &Package::of(source))?;
            let Ok((pkg, ty)) = self.resolve_chain(search, source, chain) else {
                return Ok(None);
            };
            if ty.is_empty() {
                return Ok(None);
            }
            self.member_locations(search, &pkg, &ty)?
        };
        if origin.is_empty() {
            return Ok(None);
        }
        // Either side of a method reference can be the interface. The other
        // methods of a concrete receiver may be spread over its package.
        let owner = Package::of(source);
        let contract = match declared {
            Some(d) if d.interface => self.required_methods(search, &owner, &d.receiver).ok(),
            Some(_) => {
                self.scan(search, &owner)?;
                None
            }
            None => None,
        };
        let mut grouped = HashMap::<&SourceId, Vec<&Target>>::new();
        for hit in candidates {
            grouped.entry(&hit.source).or_default().push(hit);
        }
        let mut result = Vec::new();
        let mut known = HashMap::new();
        let cancel = search.q.cancel;
        let mut files = grouped.into_iter().collect::<Vec<_>>();
        files.sort_by_key(|(source, _)| source.path());
        for (id, hits) in files {
            check_cancel(cancel)?;
            let doc = &search.docs[id];
            let tree = crate::syntax::parse_source(id.path(), &doc.text, cancel)?;
            if !self.files.contains_key(id) {
                self.files.insert(
                    id.clone(),
                    Facts::from_tree(id, &doc.text, tree.root_node(), None, cancel)?,
                );
            }
            let pos = |hit: &Target| doc.lines[hit.position.row] + hit.position.byte;
            let offsets = hits.iter().map(|t| pos(t)).collect();
            let mut chains =
                self.files[id].caller_chains(tree.root_node(), &doc.text, &offsets, cancel)?;
            let sites = hits
                .into_iter()
                .map(|hit| (hit, chains.remove(&pos(hit))))
                .collect::<Vec<_>>();
            self.scan(search, &Package::of(id))?;
            for (hit, chain) in sites {
                check_cancel(cancel)?;
                let identity = chain.and_then(|c| self.resolve_chain(search, id, c).ok());
                let matched = if let Some((pkg, ty)) = identity {
                    if ty.is_empty() {
                        continue;
                    }
                    let key = (pkg, ty);
                    if !known.contains_key(&key) {
                        let locations = self
                            .member_locations(search, &key.0, &key.1)
                            .unwrap_or_default();
                        let evidence = if locations.iter().any(|l| origin.contains(l)) {
                            Some(Evidence::Package)
                        } else {
                            declared.and_then(|d| {
                                self.dispatch_evidence(search, d, contract.as_ref(), &key)
                            })
                        };
                        known.insert(key.clone(), (!locations.is_empty()).then_some(evidence));
                    }
                    known[&key]
                } else {
                    None
                };
                let mut target = hit.clone();
                match matched {
                    Some(Some(evidence)) => target.evidence = evidence,
                    Some(None) => continue,
                    None if field_decl.is_some() || id.origin() != source.origin() => continue,
                    None => {}
                }
                result.push(target);
            }
        }
        Ok(Some(result))
    }
}

// Resolve each file's bindings once, even for a value referenced many times.
// An imported value must be selected on the actual package alias, not a field
// on a local variable that shadows the import.
pub(super) fn package_values(
    search: &Search<'_>,
    owner: &Facts,
    candidates: Vec<Target>,
) -> Result<Vec<Target>> {
    let mut groups = HashMap::<SourceId, Vec<Target>>::new();
    for hit in candidates {
        groups.entry(hit.source.clone()).or_default().push(hit);
    }
    let mut result = Vec::new();
    let origin = Package::of(search.q.source);
    for (id, hits) in groups {
        let same_dir = Package::of(&id) == origin;
        if !same_dir && !search.name.starts_with(char::is_uppercase) {
            continue;
        }
        let doc = &search.docs[&id];
        let cancel = search.q.cancel;
        let tree = crate::syntax::parse_source(id.path(), &doc.text, cancel)?;
        let root = tree.root_node();
        let other;
        let file = if id == *search.q.source {
            owner
        } else {
            other = Facts::from_tree(&id, &doc.text, root, None, cancel)?;
            &other
        };
        let alias = if same_dir && file.package == owner.package {
            None
        } else if file.implicit_imports.contains(&owner.namespace) {
            // A package may declare a different name from its directory.
            Some(owner.package.as_str())
        } else if let Some((alias, _)) = file
            .imports
            .iter()
            .find(|(_, path)| **path == owner.namespace)
        {
            if alias == "_" {
                continue;
            }
            (alias != ".").then_some(alias.as_str())
        } else {
            continue;
        };
        let mut positions = HashSet::new();
        for (pos, binding) in
            locals::bindings(root, &doc.text, alias.unwrap_or(&search.name), cancel)?
        {
            if binding.is_some() {
                continue;
            }
            let at = doc.lines[pos.row] + pos.byte;
            if let Some(alias) = alias {
                if let Some(operand) = root.named_descendant_for_byte_range(at, at + alias.len())
                    && let Some(selector) = operand.parent()
                    && selector.kind() == "selector_expression"
                    && selector.child_by_field_name("operand") == Some(operand)
                    && let Some(field) = selector.child_by_field_name("field")
                {
                    positions.insert(field.start_byte());
                }
            } else {
                positions.insert(at);
            }
        }
        for mut hit in hits {
            if positions.contains(&(doc.lines[hit.position.row] + hit.position.byte)) {
                hit.evidence = Evidence::Package;
                result.push(hit);
            }
        }
    }
    Ok(result)
}
