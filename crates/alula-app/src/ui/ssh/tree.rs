//! Remote paths use SFTP's slash separators, even on Windows. Only explicitly
//! opened directories have a listing. Flatten the cache for GPUI's virtual list.
use super::{BrowserState, Entry, Kind, basename, join, parent};
use std::collections::{BTreeSet, HashMap};

#[derive(Default)]
pub(super) struct Tree {
    children: HashMap<String, Vec<Entry>>,
    expanded: BTreeSet<String>,
}

pub(super) struct Row {
    pub path: String,
    pub depth: usize,
    pub expanded: bool,
    pub kind: Kind,
    pub size: Option<u64>,
    pub modified: Option<u32>,
}

impl Tree {
    pub fn root(dir: &str, entries: Vec<Entry>) -> Self {
        let mut tree = Self::default();
        tree.replace(dir, entries);
        tree
    }

    pub fn child(&self, path: &str) -> Option<&Entry> {
        self.children
            .get(parent(path))?
            .iter()
            .find(|e| e.name == basename(path))
    }

    // Client::list orders every branch on the worker, including link targets.
    pub fn replace(&mut self, dir: &str, entries: Vec<Entry>) {
        let Some(previous) = self.children.insert(dir.to_owned(), entries) else {
            return;
        };
        // A rename, deletion or replacement must also evict cached descendants.
        let current: HashMap<_, _> = self.children[dir]
            .iter()
            .map(|entry| (entry.name.as_str(), entry.kind))
            .collect();
        let removed: BTreeSet<_> = previous
            .iter()
            .filter(|e| {
                matches!(e.kind, Kind::Directory | Kind::Link)
                    && current.get(e.name.as_str()) != Some(&e.kind)
            })
            .map(|e| e.name.as_str())
            .collect();
        if !removed.is_empty() {
            let keep = |path: &String| {
                !path
                    .strip_prefix(dir.trim_end_matches('/'))
                    .and_then(|s| s.strip_prefix('/'))
                    .is_some_and(|rest| {
                        removed.contains(rest.split('/').next().unwrap_or_default())
                    })
            };
            self.children.retain(|p, _| keep(p));
            self.expanded.retain(keep);
        }
    }

    pub fn expand(&mut self, dir: String, entries: Vec<Entry>) {
        self.replace(&dir, entries);
        self.expanded.insert(dir);
    }

    pub fn toggle_cached(&mut self, dir: &str) -> bool {
        if !self.children.contains_key(dir) {
            return false;
        }
        if !self.expanded.remove(dir) {
            self.expanded.insert(dir.to_owned());
        }
        true
    }

    pub fn loaded(&self, dir: &str) -> bool {
        self.children.contains_key(dir)
    }

    pub fn reveal(&mut self, root: &str, path: &str) -> bool {
        let mut changed = false;
        let mut p = parent(path);
        while p != root && p != "/" && self.loaded(p) {
            changed |= self.expanded.insert(p.to_owned());
            p = parent(p);
        }
        changed
    }

    fn rows(&self, root: &str, hidden: bool) -> Vec<Row> {
        let mut rows = Vec::new();
        let Some(entries) = self.children.get(root) else {
            return rows;
        };
        let mut stack = vec![(root.to_owned(), entries.iter())];
        while !stack.is_empty() {
            let depth = stack.len() - 1;
            let (dir, entries) = &mut stack[depth];
            let Some(entry) = entries.next() else {
                stack.pop();
                continue;
            };
            if !hidden && entry.name.starts_with('.') {
                continue;
            }
            let Ok(path) = join(dir, &entry.name) else {
                continue;
            };
            let expanded = self.expanded.contains(&path);
            if expanded && let Some(children) = self.children.get(&path) {
                stack.push((path.clone(), children.iter()));
            }
            rows.push(Row {
                path,
                depth,
                expanded,
                kind: entry.kind,
                size: entry.size,
                modified: entry.modified,
            });
        }
        rows
    }
}

impl BrowserState {
    pub(super) fn rebuild(&mut self) {
        self.entries = self.tree.rows(&self.dir, self.show_hidden);
        if let Some(path) = &self.selected
            && !self.entries.iter().any(|row| &row.path == path)
        {
            self.selected = None;
        }
    }

    pub(super) fn filter_rows(&mut self, query: &str) {
        self.visible.clear();
        self.filter_cursor = None;
        if query.is_empty() {
            self.visible.extend(0..self.entries.len());
            return;
        }
        // Keep the ancestry of matching files without scanning the remote host.
        let mut ancestors = vec![];
        let mut first_folder = None;
        for (i, row) in self.entries.iter().enumerate() {
            ancestors.truncate(row.depth);
            if basename(&row.path).to_lowercase().contains(query) {
                for &j in &ancestors {
                    if self.visible.last().is_none_or(|&v| v < j) {
                        self.visible.push(j);
                    }
                }
                let line = self.visible.len();
                if self.folder(row) {
                    first_folder.get_or_insert(line);
                } else if self.filter_cursor.is_none() || self.selected.as_ref() == Some(&row.path)
                {
                    self.filter_cursor = Some(line);
                }
                self.visible.push(i);
            }
            ancestors.push(i);
        }
        self.filter_cursor = self.filter_cursor.or(first_folder);
    }

    pub(super) fn expanded_dirs(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|e| e.expanded)
            .map(|e| e.path.clone())
            .collect()
    }

    pub(super) fn target_dir(&self) -> &str {
        let Some(path) = self.selected.as_deref() else {
            return &self.dir;
        };
        if self.tree.expanded.contains(path) {
            path
        } else if self.tree.loaded(parent(path)) {
            parent(path)
        } else {
            &self.dir
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, kind: Kind) -> Entry {
        Entry {
            name: name.into(),
            kind,
            size: None,
            modified: None,
        }
    }

    #[test]
    fn ssh_tree_shares_ancestry_and_remembers_nested_expansion() {
        let mut s = BrowserState {
            dir: "/".into(),
            tree: Tree::root(
                "/",
                vec![item("src", Kind::Directory), item("main.rs", Kind::File)],
            ),
            ..Default::default()
        };
        s.tree
            .expand("/src".into(), vec![item("inner", Kind::Directory)]);
        s.tree.expand(
            "/src/inner".into(),
            vec![
                item(".c.md", Kind::File),
                item("a.md", Kind::File),
                item("b.md", Kind::File),
            ],
        );
        s.rebuild();
        s.filter_rows(".md");
        assert_eq!(s.visible, [0, 1, 2, 3]);
        assert_eq!(s.entries[2].path, "/src/inner/a.md");
        assert!(s.tree.toggle_cached("/src"));
        s.rebuild();
        assert_eq!(s.entries.len(), 2);
        assert!(s.tree.toggle_cached("/src"));
        s.rebuild();
        assert_eq!(s.expanded_dirs(), ["/src", "/src/inner"]);
        assert_eq!(s.entries.len(), 5);
        assert!(!s.tree.toggle_cached("/missing"));
    }

    #[test]
    fn ssh_tree_preserves_worker_order_for_root_branches_and_links() {
        // Use a distinctive order so that sorting again in the UI would fail.
        let branch = || vec![item("z", Kind::File), item("A", Kind::File)];
        let mut tree = Tree::root(
            "/",
            vec![item("link", Kind::Link), item("src", Kind::Directory)],
        );
        tree.expand("/src".into(), branch());
        tree.expand("/link".into(), branch());
        let rows = tree.rows("/", true);
        assert_eq!(
            rows.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
            ["/link", "/link/z", "/link/A", "/src", "/src/z", "/src/A"]
        );
    }

    #[test]
    fn ssh_tree_evicts_replaced_descendants_without_touching_similar_names() {
        let mut tree = Tree::root(
            "/",
            vec![item("src", Kind::Directory), item("src2", Kind::Directory)],
        );
        tree.expand("/src".into(), vec![item("inner", Kind::Directory)]);
        tree.expand("/src/inner".into(), vec![]);
        tree.expand("/src2".into(), vec![]);
        tree.replace(
            "/",
            vec![item("src", Kind::Link), item("src2", Kind::Directory)],
        );
        assert!(!tree.loaded("/src"));
        assert!(!tree.loaded("/src/inner"));
        assert!(tree.loaded("/src2"));
        assert_eq!(tree.expanded, BTreeSet::from(["/src2".to_owned()]));
    }
}
