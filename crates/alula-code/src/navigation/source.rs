use alula_platform::i18n::tr;
use std::path::{Component, Path, PathBuf};

use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Eq, Hash, PartialEq)]
pub enum Origin {
    Project,
    Virtual(std::sync::Arc<VirtualSource>),
    Dependency {
        root: PathBuf,
        module: String,
        version: String,
    },
}

/// A private file per immutable snapshot. Tabs and history can outlive the
/// server, without keeping a copy of every dependency body in the heap.
#[derive(Debug)]
pub struct VirtualSource {
    pub(super) directory: tempfile::TempDir,
    pub(super) uri: String,
    pub(super) label: String,
    pub(super) revision: Revision,
}
impl PartialEq for VirtualSource {
    fn eq(&self, other: &Self) -> bool {
        self.directory.path() == other.directory.path()
    }
}
impl Eq for VirtualSource {}
impl std::hash::Hash for VirtualSource {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.directory.path().hash(h);
    }
}

/// Paths displayed by a reader are never used as Git pathspecs.
#[derive(Debug, Clone, Eq, Hash, PartialEq)]
pub struct SourceId {
    project: PathBuf,
    origin: Origin,
    path: PathBuf,
}

pub(super) fn safe(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|c| matches!(c,Component::Normal(n) if !n.eq_ignore_ascii_case(".git")))
}

impl SourceId {
    pub fn project(root: &Path, path: &Path) -> Result<Self> {
        ensure!(safe(path), "invalid repository source path");
        Ok(Self {
            project: root.canonicalize()?,
            origin: Origin::Project,
            path: path.to_owned(),
        })
    }
    pub(super) fn at(&self, origin: Origin, path: &Path) -> Result<Self> {
        ensure!(safe(path), "invalid source path");
        Ok(Self {
            project: self.project.clone(),
            origin,
            path: path.to_owned(),
        })
    }
    pub fn project_root(&self) -> &Path {
        &self.project
    }
    pub fn root(&self) -> &Path {
        match &self.origin {
            Origin::Project => &self.project,
            Origin::Virtual(v) => v.directory.path(),
            Origin::Dependency { root, .. } => root,
        }
    }
    pub fn origin(&self) -> &Origin {
        &self.origin
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn git_path(&self) -> Option<&Path> {
        matches!(self.origin, Origin::Project).then_some(&self.path)
    }
    pub(super) fn virtual_uri(&self) -> Option<&str> {
        match &self.origin {
            Origin::Virtual(v) => Some(&v.uri),
            _ => None,
        }
    }
    pub fn same_virtual_snapshot(&self, other: &Self) -> bool {
        matches!((&self.origin,&other.origin), (Origin::Virtual(a), Origin::Virtual(b))
            if self.project==other.project && a.uri==b.uri && a.revision==b.revision)
    }
    pub fn display(&self) -> String {
        match &self.origin {
            Origin::Project => self.path.display().to_string(),
            Origin::Virtual(v) => v.label.clone(),
            Origin::Dependency {
                module, version, ..
            } => format!("{module}@{version}/{}", self.path.display()),
        }
    }
    pub fn read(&self, limit: usize) -> Result<String> {
        let text = crate::read_text(self.root(), &self.path, limit)?;
        if let Origin::Virtual(v) = &self.origin {
            ensure!(
                Revision::of(&text) == v.revision,
                tr("依赖源码已改变，请重新查询")
            );
        }
        Ok(text)
    }
}

/// Immutable snapshots bind offsets and returned locations to the exact bytes parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Revision([u8; 32]);
impl Revision {
    pub(super) fn to_array(self) -> [u8; 32] {
        self.0
    }
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }
    pub fn of(text: &str) -> Self {
        Self(Sha256::digest(text.as_bytes()).into())
    }
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub struct Position {
    /// Both coordinates are zero based. Column counts UTF-8 bytes.
    pub row: usize,
    pub byte: usize,
}
impl Position {
    pub fn at(text: &str, offset: usize) -> Option<Self> {
        let before = text.get(..offset)?;
        Some(Self {
            row: before.bytes().filter(|b| *b == b'\n').count(),
            byte: before.rsplit('\n').next()?.len(),
        })
    }
    pub fn offset(self, text: &str) -> Option<usize> {
        let mut lines = text.split('\n');
        let mut start = 0;
        for _ in 0..self.row {
            start += lines.next()?.len() + 1;
        }
        let line = lines.next()?;
        line.is_char_boundary(self.byte)
            .then_some(start + self.byte)
    }
    pub fn from_search(text: &str, line: usize, column: usize) -> Option<Self> {
        let row = line.checked_sub(1)?;
        let line = text.split('\n').nth(row)?;
        let index = column.checked_sub(1)?;
        let byte = line
            .char_indices()
            .map(|(i, _)| i)
            .chain([line.len()])
            .nth(index)?;
        Some(Self { row, byte })
    }
}
