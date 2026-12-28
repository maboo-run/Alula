//! Stage and replace in the same directory, checking the expected content
//! again after the replacement has reached disk.
use super::{Directory, split};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsStr,
    fs::File,
    io::{Read, Write},
    path::Path,
};

pub fn replace_checked(
    root: &Path,
    path: &Path,
    original: &[u8],
    replacement: &[u8],
) -> Result<()> {
    let (parent, name) = split(path)?;
    let directory = Directory::open(root, parent)?;
    save(&directory, name, original, replacement)
}

fn check_original(file: File, original: &[u8]) -> Result<std::fs::Metadata> {
    let metadata = file.metadata()?;
    let mut contents = Vec::new();
    file.take((original.len() as u64).saturating_add(1))
        .read_to_end(&mut contents)?;
    ensure!(contents == original, "file changed on disk");
    Ok(metadata)
}

#[cfg(unix)]
fn save(directory: &Directory, name: &OsStr, original: &[u8], replacement: &[u8]) -> Result<()> {
    use rustix::{
        fs::{AtFlags, Mode, OFlags, openat, renameat, unlinkat},
        io::Errno,
    };
    use std::{
        os::unix::fs::MetadataExt,
        sync::atomic::{AtomicU64, Ordering},
    };

    let dir = &directory.0;
    let initial = check_original(directory.file(name, false)?, original)?;
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    let (temp, mut file) = loop {
        let id = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let temp = format!(".alula-{}-{id}.tmp", std::process::id());
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        match openat(dir, temp.as_str(), flags, Mode::RUSR | Mode::WUSR) {
            Ok(fd) => break (temp, File::from(fd)),
            Err(Errno::EXIST) => continue,
            Err(err) => return Err(err).context("creating resolved file"),
        }
    };
    let result = (|| {
        file.write_all(replacement)?;
        file.set_permissions(initial.permissions())?;
        file.sync_all()?;
        let current = check_original(directory.file(name, false)?, original)?;
        ensure!(
            current.dev() == initial.dev() && current.ino() == initial.ino(),
            "file changed on disk"
        );
        let prepared = file.metadata()?;
        let linked = rustix::fs::statat(dir, temp.as_str(), AtFlags::SYMLINK_NOFOLLOW)?;
        ensure!(
            linked.st_dev as u64 == prepared.dev() && linked.st_ino == prepared.ino(),
            "temporary file changed on disk"
        );
        renameat(dir, temp.as_str(), dir, name).context("replacing resolved file")?;
        File::from(dir.try_clone()?).sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = unlinkat(dir, temp.as_str(), AtFlags::empty());
    }
    result
}

#[cfg(windows)]
fn save(directory: &Directory, name: &OsStr, original: &[u8], replacement: &[u8]) -> Result<()> {
    let initial = check_original(directory.file(name, false)?, original)?;
    let mut temp = tempfile::NamedTempFile::new_in(&directory.path)?;
    temp.write_all(replacement)?;
    temp.as_file().set_permissions(initial.permissions())?;
    temp.as_file().sync_all()?;
    check_original(directory.file(name, false)?, original)?;
    temp.persist(directory.path.join(name))
        .context("replacing resolved file")?;
    Ok(())
}
