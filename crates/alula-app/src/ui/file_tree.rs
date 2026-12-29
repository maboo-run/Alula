//! Project presentation. Git snapshots always retain their own version and order.
use super::*;
use std::collections::{BTreeMap, HashMap};
use std::time::SystemTime;

// Keep the full name at its natural width. Only the label clips, so the
// status mark next to it stays visible as the sidebar is resized.
pub(super) fn label(name: String) -> Div {
    div()
        .flex()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(
            div()
                .flex_shrink_0()
                .debug_selector(|| format!("tree-text-{name}"))
                .child(name),
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Test,
    Mock,
}

// Work on the displayed path, including deleted files and compact directories.
// Recognize whole words, conventional suffixes and upper-case word boundaries.
fn role(path: &Path) -> Option<Role> {
    let mut found = None;
    for component in path {
        let Some(name) = component.to_str() else {
            continue;
        };
        for word in name.split(['_', '.', '-']) {
            let matches = |token: &str| {
                word.ends_with(token)
                    || word
                        .split_at_checked(token.len())
                        .is_some_and(|(prefix, rest)| {
                            prefix.eq_ignore_ascii_case(token)
                                && (rest.is_empty()
                                    || rest.starts_with(|c: char| c.is_ascii_uppercase()))
                        })
            };
            if matches("Mock") || matches("Mocks") {
                return Some(Role::Mock);
            }
            if matches("Test")
                || matches("Tests")
                || matches("Spec")
                || matches("Specs")
                || word.eq_ignore_ascii_case("testdata")
            {
                found = Some(Role::Test);
            }
        }
    }
    found
}

// Layer a faint tint beneath the label, leaving selection, hover and Git badges intact.
pub(super) fn tint(path: &Path, list: &'static str, index: usize, cx: &App) -> Option<Div> {
    let (kind, color) = match role(path)? {
        Role::Test => ("test", 0x29a76d),
        Role::Mock => ("mock", 0x9962df),
    };
    let alpha = if cx.theme().is_dark() { 0.15 } else { 0.09 };
    Some(
        div()
            .debug_selector(|| format!("{list}-{kind}-{index}"))
            .absolute()
            .inset_0()
            .rounded_md()
            .bg(Hsla::from(rgb(color)).opacity(alpha)),
    )
}

#[derive(Default)]
pub(super) struct TreeInfo {
    scan: Option<CancellationToken>,
    entries: HashMap<PathBuf, (SystemTime, u64)>,
    pub folders: Arc<BTreeSet<PathBuf>>,
}

pub(super) fn paths<'a>(
    files: &'a [PathBuf],
    folders: &'a BTreeSet<PathBuf>,
) -> impl Iterator<Item = (&'a PathBuf, bool)> {
    files
        .iter()
        .map(|p| (p, false))
        .chain(folders.iter().map(|p| (p, true)))
}

impl Drop for TreeInfo {
    fn drop(&mut self) {
        if let Some(scan) = self.scan.take() {
            scan.cancel();
        }
    }
}

pub(super) fn file_tooltip(
    mut path: String,
    bytes: Option<u64>,
    modified: Option<chrono::DateTime<chrono::Local>>,
) -> String {
    if let Some(bytes) = bytes {
        let size = match bytes {
            0..1024 => format!("{bytes} B"),
            1024..1048576 => format!("{:.1} KiB", bytes as f64 / 1024.),
            _ => format!("{:.1} MiB", bytes as f64 / 1048576.),
        };
        path.push_str("  ·  ");
        path.push_str(&size);
    }
    if let Some(modified) = modified {
        path.push_str(&format!("  ·  {}", modified.format("%Y-%m-%d %H:%M")));
    }
    path
}

impl TreeInfo {
    pub fn tooltip(&self, path: &Path) -> String {
        let Some(&(time, bytes)) = self.entries.get(path) else {
            return path.display().to_string();
        };
        file_tooltip(path.display().to_string(), Some(bytes), Some(time.into()))
    }

    pub fn rows(
        &self,
        files: &[PathBuf],
        expanded: &BTreeSet<PathBuf>,
        query: &str,
        prefs: &Settings,
    ) -> Arc<Vec<TreeEntry>> {
        let compact = prefs.compact_folders || prefs.compact_deep_folders;
        // Index immediate children once. Never collapse paths across siblings.
        let mut children: BTreeMap<&Path, BTreeMap<&Path, bool>> = BTreeMap::new();
        for (file, directory) in paths(files, &self.folders) {
            if !query.is_empty() && !file.to_string_lossy().to_lowercase().contains(query) {
                continue;
            }
            let mut child = file.as_path();
            // A collapsed subtree needs only its outer directory in the index.
            if !compact && query.is_empty() {
                for dir in file
                    .ancestors()
                    .skip(1)
                    .take_while(|p| !p.as_os_str().is_empty())
                {
                    if !expanded.contains(dir) {
                        child = dir;
                    }
                }
            }
            while let Some(parent) = child.parent() {
                if children
                    .entry(parent)
                    .or_default()
                    .insert(child, directory || child != file)
                    .is_some()
                {
                    break;
                }
                child = parent;
            }
        }
        let mut rows = Vec::new();
        let mut stack = vec![(Path::new(""), 0usize, true)];
        while let Some((mut path, depth, directory)) = stack.pop() {
            let root = path.as_os_str().is_empty();
            if !root {
                let first = path;
                if compact && directory && query.is_empty() {
                    let mut levels = 1;
                    while let Some(next) = children.get(path).filter(|v| v.len() == 1) {
                        let Some((&folder, &true)) = next.first_key_value() else {
                            break;
                        };
                        path = folder;
                        levels += 1;
                    }
                    if !prefs.compact_folders && levels < 3 {
                        path = first;
                    }
                }
                let label = (first != path).then(|| {
                    path.strip_prefix(first.parent().unwrap())
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                });
                rows.push(TreeEntry {
                    path: path.to_owned(),
                    depth,
                    directory,
                    label,
                });
                if !directory || (query.is_empty() && !expanded.contains(path)) {
                    continue;
                }
            }
            if let Some(items) = children.get(path) {
                let mut order = items
                    .iter()
                    .map(|(&p, &dir)| (p, depth + usize::from(!root), dir))
                    .collect::<Vec<_>>();
                order.sort_by_key(|(p, _, dir)| {
                    (
                        !dir,
                        std::cmp::Reverse(if prefs.tree_modified {
                            self.entries.get(*p).map(|m| m.0)
                        } else {
                            None
                        }),
                    )
                });
                stack.extend(order.into_iter().rev());
            }
        }
        Arc::new(rows)
    }
}

impl Workspace {
    pub(super) fn tree_scan_pending(&self) -> bool {
        self.tree_info.scan.is_some()
    }
    pub(super) fn refresh_tree_info(&mut self, cx: &mut Context<Self>) {
        if let Some(scan) = self.tree_info.scan.take() {
            scan.cancel();
        }
        if !(self.settings.tree_modified || self.settings.tree_details) {
            self.tree_info.entries.clear();
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let token = CancellationToken::default();
        self.tree_info.scan = Some(token.clone());
        let worker = token.clone();
        let generation = self.repo_generation;
        let files = self.files.clone();
        let folders = self.tree_info.folders.clone();
        cx.spawn(async move |weak, cx| {
            let entries = cx
                .background_executor()
                .spawn(async move {
                    let mut result = HashMap::new();
                    for (file, _) in paths(&files, &folders) {
                        if worker.is_cancelled() {
                            break;
                        }
                        for path in file.ancestors().take_while(|p| !p.as_os_str().is_empty()) {
                            if result.contains_key(path) {
                                break;
                            }
                            let full = root.join(path);
                            if !full
                                .canonicalize()
                                .is_ok_and(|p| p == full && p.starts_with(&root))
                            {
                                continue;
                            }
                            if let Ok(meta) = full.symlink_metadata()
                                && let Ok(time) = meta.modified()
                            {
                                result.insert(path.to_owned(), (time, meta.len()));
                            }
                        }
                    }
                    result
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if generation != s.repo_generation || token.is_cancelled() {
                    return;
                }
                s.tree_info.scan = None;
                if entries != s.tree_info.entries {
                    s.tree_info.entries = entries;
                    s.rebuild_tree(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{BTreeSet, Settings, TreeInfo};
    #[test]
    fn test_and_mock_roles_respect_word_boundaries_and_nested_paths() {
        use super::{Role::*, role};
        for path in [
            "test/demo.rs",
            "__tests__/ui.ts",
            "OrderTests.java",
            "a_test.go",
            "widgets.spec.tsx",
            "test_api.py",
        ] {
            assert_eq!(role(path.as_ref()), Some(Test), "{path}");
        }
        for path in [
            "tests/__mocks__/api.ts",
            "mockClient.go",
            "client_mock.go",
            "MockStore.java",
            "store.mock.ts",
            "mock_entry_test.go",
        ] {
            assert_eq!(role(path.as_ref()), Some(Mock), "{path}");
        }
        for path in [
            "latest.go",
            "contest/player.rs",
            "mockingbird.js",
            "tester/api.go",
            "specification.md",
        ] {
            assert_eq!(role(path.as_ref()), None, "{path}");
        }
    }
    #[test]
    fn compact_rows_preserve_file_identity_and_sibling_order() {
        let files = vec![
            "a.txt".into(),
            "z/a/b/item.rs".into(),
            "z/a/b/item2.rs".into(),
        ];
        let prefs = Settings {
            compact_folders: true,
            ..Default::default()
        };
        let info = TreeInfo::default();
        let dirs = BTreeSet::from(["z/a/b".into()]);
        let rows = info.rows(&files, &dirs, "", &prefs);
        assert_eq!(rows[0].label.as_deref(), Some("z/a/b"));
        assert_eq!(rows[1].path, files[1]);
        assert_eq!(rows[1].depth, 1);
        assert_eq!(rows[3].path, files[0]);
        assert_eq!(
            info.rows(&files, &dirs, "item2", &prefs)
                .last()
                .unwrap()
                .path,
            files[2]
        );
    }
}
