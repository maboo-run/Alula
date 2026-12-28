//! Go concrete selectors. Search by depth, before comparing signatures. A
//! shallow field or a method with the wrong signature still hides deeper ones.
use super::*;
type Key = (Package, String);
#[derive(Default)]
struct Members<'a> {
    owner: Option<(&'a SourceId, &'a Facts)>,
    invalid: bool,
    methods: HashMap<&'a str, (&'a SourceId, &'a Decl)>,
    fields: HashMap<&'a str, Position>,
    parents: Vec<(Key, bool)>,
    incomplete: bool,
}
pub(super) struct Found<'a> {
    pub id: &'a SourceId,
    pub decl: &'a Decl,
    pub pointer_only: bool,
}
pub(super) enum Member<'a> {
    Method(Found<'a>),
    Field(&'a SourceId, Position),
}
impl<'a> Member<'a> {
    pub fn method(self) -> Option<Found<'a>> {
        match self {
            Self::Method(m) => Some(m),
            Self::Field(..) => None,
        }
    }
}

pub(super) struct Promotions<'a>(HashMap<Key, Members<'a>>);
impl<'a> Promotions<'a> {
    pub fn build(packages: &'a Packages) -> Self {
        let mut entries: HashMap<Key, Members<'a>> = HashMap::new();
        for (id, facts) in &packages.files {
            let pkg = Package::of(id);
            for d in &facts.declarations {
                if d.is_type {
                    let m = entries.entry((pkg.clone(), d.name.clone())).or_default();
                    if m.owner.replace((id, facts)).is_some() {
                        m.invalid = true;
                    }
                } else if !d.receiver.is_empty() {
                    let m = entries
                        .entry((pkg.clone(), d.receiver.clone()))
                        .or_default();
                    if m.methods.insert(&d.name, (id, d)).is_some() {
                        m.invalid = true;
                    }
                }
            }
            for ((owner, name), field) in &facts.fields {
                entries
                    .entry((pkg.clone(), owner.clone()))
                    .or_default()
                    .fields
                    .insert(name, field.pos);
            }
            for (owner, parents) in &facts.promoted {
                let m = entries.entry((pkg.clone(), owner.clone())).or_default();
                for (name, pointer) in parents {
                    let target = if let Some((alias, ty)) = name.split_once('.') {
                        facts
                            .imports
                            .get(alias)
                            .and_then(|path| Modules::read(id).locate(id, path, &packages.paths))
                            .map(|p| (p, ty.to_owned()))
                    } else {
                        Some((pkg.clone(), name.clone()))
                    };
                    if let Some(target) = target {
                        m.parents.push((target, *pointer));
                    } else {
                        m.incomplete = true;
                    }
                }
            }
        }
        Self(entries)
    }
    pub fn find(&self, pkg: &Package, receiver: &str, name: &str) -> Option<Found<'a>> {
        self.member(pkg, receiver, name)?.method()
    }
    fn member(&self, pkg: &Package, receiver: &str, name: &str) -> Option<Member<'a>> {
        let root = (pkg.clone(), receiver.to_owned());
        let mut layer = vec![(&root, false)];
        let mut seen = HashSet::new();
        let mut visits = 0;
        while !layer.is_empty() {
            let mut next = Vec::new();
            let mut found = None;
            let mut incomplete = false;
            for (key, through_pointer) in layer {
                visits += 1;
                if visits > 256 {
                    return None;
                }
                let members = self.0.get(key)?;
                let (owner_id, owner) = members.owner?;
                if members.invalid {
                    return None;
                }
                if let Some(pos) = members.fields.get(name) {
                    if found.is_some() || (key.0 != *pkg && !name.starts_with(char::is_uppercase)) {
                        return None;
                    }
                    found = Some(Member::Field(owner_id, *pos));
                }
                if let Some(&(id, d)) = members.methods.get(name) {
                    if found.is_some() || (key.0 != *pkg && !name.starts_with(char::is_uppercase)) {
                        return None;
                    }
                    found = Some(Member::Method(Found {
                        id,
                        decl: d,
                        pointer_only: d.pointer && !through_pointer,
                    }));
                }
                incomplete |=
                    members.incomplete || owner.embedded.get(&key.1).is_some_and(|p| !p.is_empty());
                for (parent, ptr) in &members.parents {
                    // Count distinct paths at equal depth, including a diamond.
                    if !seen.contains(parent) {
                        next.push((parent, through_pointer || *ptr));
                    }
                }
            }
            if found.is_some() {
                return found;
            }
            if incomplete {
                return None;
            }
            seen.extend(next.iter().map(|(k, _)| *k));
            layer = next;
        }
        None
    }
}

impl Packages {
    // Ordinary fields need only the facts already loaded for the receiver.
    // Search embedded members in depth order only when there is no direct hit.
    pub(super) fn selector(
        &mut self,
        search: &mut Search<'_>,
        pkg: &Package,
        receiver: &str,
        name: &str,
    ) -> Result<Option<(SourceId, Position, Evidence)>> {
        if *pkg != Package::of(search.q.source) && !name.starts_with(char::is_uppercase) {
            return Ok(None);
        }
        let key = (receiver.to_owned(), name.to_owned());
        let mut fields = self
            .files
            .iter()
            .filter(|(id, _)| Package::of(id) == *pkg)
            .filter_map(|(id, f)| {
                f.fields
                    .get(&key)
                    .map(|field| (id.clone(), field.pos, Evidence::Package))
            });
        if let Some(hit) = fields.next() {
            return Ok(fields.next().is_none().then_some(hit));
        }
        drop(fields);
        Ok(self
            .promoted_member(search, pkg, receiver, name)?
            .map(|m| match m {
                Member::Field(id, pos) => (id.clone(), pos, Evidence::Promoted),
                Member::Method(m) => (m.id.clone(), m.decl.pos, Evidence::Promoted),
            }))
    }

    /// Load just the embedded parents of this receiver, respecting the normal
    /// project/module boundary and cancellation budget.
    pub(super) fn promoted_member(
        &mut self,
        search: &mut Search<'_>,
        pkg: &Package,
        receiver: &str,
        name: &str,
    ) -> Result<Option<Member<'_>>> {
        if receiver.is_empty()
            || !self
                .files
                .iter()
                .any(|(id, f)| Package::of(id) == *pkg && f.promoted.contains_key(receiver))
        {
            return Ok(None);
        }
        let mut queue = vec![(pkg.clone(), receiver.to_string())];
        let mut seen = HashSet::new();
        while let Some((p, ty)) = queue.pop() {
            check_cancel(search.q.cancel)?;
            if !seen.insert((p.clone(), ty.clone())) {
                continue;
            }
            if seen.len() > 64 {
                search.truncated = true;
                return Ok(None);
            }
            self.scan(search, &p)?;
            for (id, facts) in self.files.iter().filter(|(id, _)| Package::of(id) == p) {
                for (parent, _) in facts.promoted.get(&ty).into_iter().flatten() {
                    if let Some((alias, base)) = parent.split_once('.') {
                        if let Some(target) = facts
                            .imports
                            .get(alias)
                            .and_then(|path| Modules::read(id).locate(id, path, &self.paths))
                        {
                            queue.push((target, base.to_owned()));
                        }
                    } else {
                        queue.push((p.clone(), parent.clone()));
                    }
                }
            }
        }
        Ok(Promotions::build(self).member(pkg, receiver, name))
    }
}
