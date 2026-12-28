//! Operations on a single entry below a caller-selected directory.
//! Validate the relative path before opening any of its components.

use crate::i18n::tr;
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Result},
    path::{Component, Path, PathBuf},
};

mod replace;
pub use replace::replace_checked;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix::Directory;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::Directory;

fn invalid_path() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        tr("请选择目录内的有效相对路径"),
    )
}

// Keep Win32 device names and alternate streams out of both regular and
// verbatim paths. Check this policy on every test host.
#[cfg(any(test, windows))]
fn windows_name(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        || name.bytes().any(|b| b < 32)
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "AUX" | "NUL" | "PRN" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn split(path: &Path) -> Result<(&Path, &OsStr)> {
    let name = path.file_name().ok_or_else(invalid_path)?;
    // Path::components silently discards a trailing separator or "/.".
    if !path
        .as_os_str()
        .as_encoded_bytes()
        .ends_with(name.as_encoded_bytes())
    {
        return Err(invalid_path());
    }
    for part in path.components() {
        let Component::Normal(_name) = part else {
            return Err(invalid_path());
        };
        #[cfg(windows)]
        if !windows_name(&_name.to_string_lossy()) {
            return Err(invalid_path());
        }
    }
    Ok((path.parent().ok_or_else(invalid_path)?, name))
}

/// Check a configured executable without launching it or invoking a shell.
pub fn is_executable(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(windows)]
    {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    }
}

/// Open a regular file without following links.
pub fn open_file(root: &Path, path: &Path) -> Result<File> {
    let (parent, name) = split(path)?;
    Directory::open(root, parent)?.file(name, false)
}

/// Metadata from the same handle that passed the regular-file check.
#[derive(Debug)]
pub struct FileStamp {
    size: u64,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    identity: unix::Identity,
}

impl FileStamp {
    pub fn size(&self) -> u64 {
        self.size
    }
}

impl Directory {
    fn file(&self, name: &OsStr, create: bool) -> Result<File> {
        self.file_with_stamp(name, create).map(|(file, _)| file)
    }
}

/// Reuse validated directory handles for related paths in a single scan.
pub struct BatchReader<'a> {
    root: &'a Path,
    parents: Vec<(PathBuf, Directory)>,
}

impl<'a> BatchReader<'a> {
    pub fn new(root: &'a Path) -> Self {
        Self {
            root,
            parents: Vec::new(),
        }
    }

    fn entry<'p>(&mut self, path: &'p Path) -> Result<(&Directory, &'p OsStr)> {
        let (parent, name) = split(path)?;
        if self
            .parents
            .last()
            .is_none_or(|(prev, _)| prev.as_os_str() != parent.as_os_str())
        {
            #[cfg(unix)]
            self.descend(parent)?;
            #[cfg(windows)]
            {
                // Directory itself pins the entire Windows parent chain.
                self.parents.clear();
                self.parents
                    .push((parent.to_owned(), Directory::open(self.root, parent)?));
            }
        }
        Ok((&self.parents.last().unwrap().1, name))
    }

    pub fn open(&mut self, path: &Path) -> Result<(File, FileStamp)> {
        let (dir, name) = self.entry(path)?;
        dir.file_with_stamp(name, false)
    }

    /// False also covers missing, inaccessible and unsupported entries.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub fn unchanged(&mut self, path: &Path, stamp: &FileStamp) -> bool {
        self.entry(path)
            .and_then(|(dir, name)| dir.stamp(name))
            .is_ok_and(|current| current.size == stamp.size && current.identity == stamp.identity)
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    pub fn unchanged(&mut self, _path: &Path, _stamp: &FileStamp) -> bool {
        false
    }
}

pub enum FileOrLink {
    File(File),
    Link(Vec<u8>),
}

/// Like open_file, but return the final symlink's target name as opaque
/// bytes, without opening the target or following any parent links.
pub fn open_file_or_link(root: &Path, path: &Path) -> Result<FileOrLink> {
    let (parent, name) = split(path)?;
    Directory::open(root, parent)?.file_or_link(name)
}

/// Create a new file without replacing an existing entry.
pub fn create_file(root: &Path, path: &Path) -> Result<File> {
    let (parent, name) = split(path)?;
    Directory::open(root, parent)?.file(name, true)
}

/// Create only the final directory component.
pub fn create_dir(root: &Path, path: &Path) -> Result<()> {
    let (parent, name) = split(path)?;
    Directory::open(root, parent)?.mkdir(name)
}

/// Rename a regular file within its own directory. The filesystem arbitrates
/// competing writers, including a destination created after validation.
pub fn rename_file(root: &Path, old: &Path, new: &Path) -> Result<()> {
    let (parent, from) = split(old)?;
    let (other, to) = split(new)?;
    if parent != other {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            tr("只能在原目录内重命名"),
        ));
    }
    Directory::open(root, parent)?.rename(from, to)
}

#[test]
fn windows_component_policy_rejects_devices_streams_and_aliases() {
    for name in [
        "", "C:", "x:y", "a/b", r"a\b", "a*", "a?", "a\0b", "a.", "name ", "CON", "prn.md",
        "Nul .md", "com1", "lPt3.foo", "LPT³", "AUX.ext", "CONOUT$",
    ] {
        assert!(!windows_name(name), "{name:?}");
    }
    for name in [".config", "lpt100", "compose.txt", "草稿 2.md", "auxiliary"] {
        assert!(windows_name(name), "{name:?}");
    }
}
