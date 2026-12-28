//! Resolve embedded interfaces in the declaring file's import scope. Keep the
//! method location separate from the interface that constrains the receiver.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use std::collections::BTreeMap;

pub(super) struct Method {
    signature: String,
    pub(super) locations: Vec<(SourceId, Position)>,
}

pub(super) type Methods = BTreeMap<String, Method>;

impl Method {
    pub(super) fn accepts(&self, name: &str, actual: &promotion::Found<'_>) -> bool {
        actual.decl.signature == self.signature
            && (name.starts_with(char::is_uppercase)
                || self
                    .locations
                    .iter()
                    .all(|(owner, _)| Package::of(owner) == Package::of(actual.id)))
    }
}

pub(super) fn satisfies(
    graph: &promotion::Promotions<'_>,
    package: &Package,
    receiver: &str,
    methods: &Methods,
) -> bool {
    !methods.is_empty()
        && methods.iter().all(|(name, m)| {
            graph
                .find(package, receiver, name)
                .is_some_and(|d| m.accepts(name, &d))
        })
}

impl Packages {
    pub(super) fn required_methods(
        &mut self,
        search: &mut Search<'_>,
        pkg: &Package,
        iface: &str,
    ) -> Result<Methods> {
        let mut queue = vec![(pkg.clone(), iface.to_owned())];
        let mut seen = HashSet::new();
        let mut methods = Methods::new();
        while let Some((owner, name)) = queue.pop() {
            check_cancel(search.q.cancel)?;
            if !seen.insert((owner.clone(), name.clone())) {
                continue;
            }
            ensure!(seen.len() <= 64, tr("接口嵌入层级超出限制"));
            self.scan(search, &owner)?;
            let mut found = false;
            for (id, facts) in &self.files {
                if Package::of(id) != owner {
                    continue;
                }
                if let Some(parents) = facts.embedded.get(&name) {
                    found = true;
                    for parent in parents {
                        if let Some((alias, ty)) = parent.split_once('.') {
                            let import = facts.imports.get(alias).with_context(|| {
                                tf!(
                                    "无法定位嵌入接口 {parent} 的导入",
                                    "Can’t locate import for embedded interface {parent}"
                                )
                            })?;
                            let package =
                                Modules::read(id).resolve_import(id, import, &self.paths)?;
                            queue.push((package, ty.to_owned()));
                        } else {
                            queue.push((owner.clone(), parent.clone()));
                        }
                    }
                }
                for d in facts
                    .declarations
                    .iter()
                    .filter(|d| d.interface && d.receiver == name)
                {
                    let method = methods.entry(d.name.clone()).or_insert_with(|| Method {
                        signature: d.signature.clone(),
                        locations: Vec::new(),
                    });
                    ensure!(method.signature == d.signature, tr("嵌入接口存在冲突签名"));
                    method.locations.push((id.clone(), d.pos));
                }
            }
            ensure!(
                found,
                tf!(
                    "无法核对嵌入接口 {name} 的完整方法集",
                    "Can’t verify full method set of embedded interface {name}"
                )
            );
        }
        Ok(methods)
    }

    pub(super) fn factory_method(
        &mut self,
        search: &mut Search<'_>,
        pkg: &Package,
        iface: &str,
    ) -> Result<Option<Target>> {
        let mut factories = self
            .files
            .iter()
            .filter(|(id, _)| Package::of(id) == *pkg)
            .flat_map(|(id, f)| {
                f.factories
                    .iter()
                    .filter(|(name, _)| name == iface)
                    .map(move |(_, chain)| (id.clone(), chain.clone()))
            });
        let Some((id, chain)) = factories.next() else {
            return Ok(None);
        };
        if factories.next().is_some() {
            return Ok(None);
        }
        drop(factories);
        let Ok((owner, ty)) = self.resolve_chain(search, &id, chain) else {
            return Ok(None);
        };
        if !self
            .declarations(&owner)
            .any(|(_, _, d)| d.is_type && !d.interface && d.name == ty)
        {
            return Ok(None);
        }
        let Ok(methods) = self.required_methods(search, pkg, iface) else {
            return Ok(None);
        };
        let graph = promotion::Promotions::build(self);
        if !methods.iter().all(|(name, m)| {
            graph
                .find(&owner, &ty, name)
                .is_some_and(|actual| m.accepts(name, &actual))
        }) {
            return Ok(None);
        }
        let Some(actual) = graph.find(&owner, &ty, &search.name) else {
            return Ok(None);
        };
        if actual.decl.interface || actual.id == search.q.source {
            return Ok(None);
        }
        Ok(search.docs[actual.id].target(actual.id.clone(), actual.decl.pos, Evidence::MethodSet))
    }

    // On a concrete declaration walk in the opposite direction. A name
    // match alone is insufficient, including for a single method click.
    pub(super) fn interfaces_for(
        &mut self,
        search: &mut Search<'_>,
        pkg: &Package,
        decl: &Decl,
    ) -> Result<Vec<Target>> {
        let ty = if decl.is_type {
            &decl.name
        } else {
            &decl.receiver
        };
        let mut seeds = self
            .declarations(pkg)
            .filter(|(_, _, d)| d.receiver == *ty && (decl.is_type || d.name == decl.name))
            .map(|(_, _, d)| d.name.clone())
            .collect::<Vec<_>>();
        seeds.sort();
        seeds.dedup();
        // An unindexed query must not rescan the workspace per method.
        let limit = if search.index.is_some() { 16 } else { 1 };
        search.truncated |= seeds.len() > limit;
        for name in seeds.iter().take(limit) {
            for hit in search.symbols(name, SymbolKind::Definition)? {
                let id = search.q.source.at(Origin::Project, &hit.path)?;
                self.scan(search, &Package::of(&id))?;
                if search.exhausted() {
                    search.truncated = true;
                    break;
                }
            }
        }
        let interfaces = self
            .files
            .iter()
            .flat_map(|(id, f)| {
                f.declarations
                    .iter()
                    .filter(|d| d.is_type && d.interface)
                    .map(move |d| (id.clone(), d.name.clone(), d.pos))
            })
            .collect::<Vec<_>>();
        let mut contracts = Vec::new();
        for (id, name, pos) in interfaces {
            check_cancel(search.q.cancel)?;
            if let Ok(methods) = self.required_methods(search, &Package::of(&id), &name)
                && !methods.is_empty()
                && (decl.is_type || methods.contains_key(&decl.name))
            {
                contracts.push((id, pos, methods));
            }
        }
        let graph = promotion::Promotions::build(self);
        let mut result = Vec::new();
        for (id, pos, methods) in contracts {
            check_cancel(search.q.cancel)?;
            if !satisfies(&graph, pkg, ty, &methods) {
                continue;
            }
            let locations = if decl.is_type {
                vec![(id, pos)]
            } else {
                methods[&decl.name].locations.clone()
            };
            for (id, pos) in locations {
                if let Some(mut t) = search.docs[&id].target(id.clone(), pos, Evidence::MethodSet) {
                    t.role = Role::Interface;
                    result.push(t);
                }
            }
        }
        Ok(result)
    }

    pub(super) fn implementations(
        &mut self,
        search: &mut Search<'_>,
        required: &Methods,
        method: bool,
    ) -> Result<Vec<Target>> {
        let seed = if method {
            search.name.clone()
        } else {
            required
                .keys()
                .next()
                .context(tr("未找到可核对的接口方法集"))?
                .clone()
        };
        // Do not spend the document cache on unrelated files during the
        // first index build. Only candidate packages need full semantic data.
        let hits = search.symbols(&seed, SymbolKind::Definition)?;
        for hit in hits {
            check_cancel(search.q.cancel)?;
            let id = search.q.source.at(Origin::Project, &hit.path)?;
            // A cold search may have exhausted the I/O budget while collecting
            // seed declarations. Parsing a cached package still costs no new reads.
            if !search.docs.contains_key(&id) && search.exhausted() {
                search.truncated = true;
                continue;
            }
            self.scan(search, &Package::of(&id))?;
        }

        let graph = promotion::Promotions::build(self);
        let mut targets = Vec::new();
        let mut emitted = HashSet::new();
        for (id, facts) in &self.files {
            let package = Package::of(id);
            for d in facts
                .declarations
                .iter()
                .filter(|d| d.is_type && !d.interface)
            {
                check_cancel(search.q.cancel)?;
                let mut result = (id, d.pos);
                let mut inherited = false;
                let mut pointer = false;
                let matches = required.iter().all(|(name, expected)| {
                    let Some(actual) = graph.find(&package, &d.name, name) else {
                        return false;
                    };
                    if !expected.accepts(name, &actual) {
                        return false;
                    }
                    inherited |=
                        actual.decl.receiver != d.name || Package::of(actual.id) != package;
                    pointer |= actual.pointer_only;
                    if method && *name == search.name {
                        if actual.decl.interface {
                            return false;
                        }
                        result = (actual.id, actual.decl.pos);
                    }
                    true
                });
                let (owner, pos) = result;
                let evidence = match (inherited, pointer) {
                    (true, true) => Evidence::PromotedPointer,
                    (true, false) => Evidence::Promoted,
                    _ => Evidence::MethodSet,
                };
                if matches
                    && emitted.insert((owner, pos.row, pos.byte))
                    && let Some(t) = search.docs[owner].target(owner.clone(), pos, evidence)
                {
                    targets.push(t);
                }
            }
        }
        Ok(targets)
    }
}
