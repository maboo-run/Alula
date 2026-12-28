use super::FileStamp;
use crate::i18n::tr;
use rustix::fs::{FileType, Mode, OFlags, Stat, fstat, mkdirat, open, openat};
use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Result},
    os::fd::OwnedFd,
    path::{Path, PathBuf},
};

pub(super) struct Directory(pub(super) OwnedFd);

// Editors can preserve mtime across a replacement or an in-place write.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Identity {
    device: rustix::fs::Dev,
    inode: u64,
    mtime: i64,
    ctime: i64,
    mtime_nsec: u32,
    ctime_nsec: u32,
}

fn regular_file(stat: &Stat) -> Result<FileStamp> {
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            tr("只能打开普通文件"),
        ));
    }
    Ok(FileStamp {
        size: stat.st_size as u64,
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        identity: Identity {
            device: stat.st_dev,
            inode: stat.st_ino,
            mtime: stat.st_mtime,
            ctime: stat.st_ctime,
            mtime_nsec: stat.st_mtime_nsec as u32,
            ctime_nsec: stat.st_ctime_nsec as u32,
        },
    })
}

impl super::BatchReader<'_> {
    pub(super) fn descend(&mut self, parent: &Path) -> Result<()> {
        const MAX_HANDLES: usize = 12;
        let suffix = loop {
            let Some((prefix, _)) = self.parents.last() else {
                self.parents
                    .push((PathBuf::new(), Directory::root(self.root)?));
                break parent;
            };
            if let Ok(suffix) = parent.strip_prefix(prefix) {
                break suffix;
            }
            self.parents.pop();
        };
        for part in suffix {
            let (path, dir) = self.parents.last().unwrap();
            let child = (path.join(part), dir.child(part)?);
            // Keep the selected root and the nearest ancestors, even when
            // switching between siblings deeper than the handle limit.
            if self.parents.len() == MAX_HANDLES {
                self.parents.remove(1);
            }
            self.parents.push(child);
        }
        Ok(())
    }
}

impl Directory {
    fn flags() -> OFlags {
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::DIRECTORY
    }

    fn root(root: &Path) -> Result<Self> {
        Ok(Self(open(root, Self::flags(), Mode::empty())?))
    }

    fn child(&self, name: &OsStr) -> Result<Self> {
        Ok(Self(openat(&self.0, name, Self::flags(), Mode::empty())?))
    }

    pub(super) fn open(root: &Path, parent: &Path) -> Result<Self> {
        let mut dir = Self::root(root)?;
        for part in parent {
            dir = dir.child(part)?;
        }
        Ok(dir)
    }

    pub(super) fn file_with_stamp(&self, name: &OsStr, create: bool) -> Result<(File, FileStamp)> {
        let (flags, mode) = if create {
            (
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL,
                Mode::from_raw_mode(0o666),
            )
        } else {
            (OFlags::RDONLY | OFlags::NONBLOCK, Mode::empty())
        };
        let fd = openat(
            &self.0,
            name,
            flags | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            mode,
        )?;
        let stamp = regular_file(&fstat(&fd)?)?;
        Ok((File::from(fd), stamp))
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) fn stamp(&self, name: &OsStr) -> Result<FileStamp> {
        use rustix::fs::{AtFlags, statat};
        regular_file(&statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)?)
    }

    pub(super) fn file_or_link(&self, name: &OsStr) -> Result<super::FileOrLink> {
        use super::FileOrLink;
        use rustix::{fs::readlinkat, io::Errno};
        match self.file(name, false) {
            Ok(file) => Ok(FileOrLink::File(file)),
            Err(e) if e.raw_os_error() == Some(Errno::LOOP.raw_os_error()) => Ok(FileOrLink::Link(
                readlinkat(&self.0, name, Vec::new())?.into_bytes(),
            )),
            Err(e) => Err(e),
        }
    }

    pub(super) fn mkdir(&self, name: &OsStr) -> Result<()> {
        Ok(mkdirat(&self.0, name, Mode::from_raw_mode(0o777))?)
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    pub(super) fn rename(&self, from: &OsStr, to: &OsStr) -> Result<()> {
        use rustix::fs::{AtFlags, RenameFlags, renameat_with, statat};
        let stat = statat(&self.0, from, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                tr("仅支持重命名普通文件"),
            ));
        }
        if from != to {
            renameat_with(&self.0, from, &self.0, to, RenameFlags::NOREPLACE)?;
        }
        Ok(())
    }

    #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
    pub(super) fn rename(&self, _: &OsStr, _: &OsStr) -> Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            tr("该平台不支持安全重命名"),
        ))
    }
}
