//! One serial SFTP v3 session, driven from a background worker.
mod wire;
use self::wire::*;
use crate::tf;
use anyhow::{Context, Result, ensure};
use std::{
    hash::{BuildHasher, RandomState},
    io::{Read, Write},
};

const CHUNK: usize = 32 * 1024;
const OPEN_READ: u32 = 1;
const OPEN_WRITE: u32 = 2;
const OPEN_CREATE_EXCLUSIVE: u32 = OPEN_WRITE | 8 | 32;
const MAX_ENTRIES: usize = 100_000;
const MAX_NAME_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Directory,
    File,
    Link,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub kind: Kind,
    pub size: Option<u64>,
    pub modified: Option<u32>,
}

pub struct Client<R: Read, W: Write> {
    reader: R,
    writer: W,
    seq: u32,
    connected: bool,
    posix_rename: bool,
    skipped_entries: usize,
}

fn permissions_error() -> String {
    tf!(
        "无法安全保留远程文件的所有者、用户组或权限，请另存到本地",
        "Cannot safely preserve remote ownership or permissions. Save a local copy."
    )
}

fn check_owner(original: &Attributes, staged: &Attributes) -> Result<()> {
    // Never change ownership of the temporary file. If a shared directory
    // would assign a different owner/group, refuse the replacement.
    ensure!(
        staged.kind() == Kind::File && original.owner.is_some() && original.owner == staged.owner,
        permissions_error()
    );
    Ok(())
}

fn changed() -> String {
    tf!(
        "远程文件已变更，未覆盖。请重新打开或另存",
        "Remote file changed. Reopen it or save a copy."
    )
}

impl<R: Read, W: Write> Client<R, W> {
    pub fn new(reader: R, writer: W) -> Result<Self> {
        let mut client = Self {
            reader,
            writer,
            seq: 0,
            connected: true,
            posix_rename: false,
            skipped_entries: 0,
        };
        client.negotiate()?;
        Ok(client)
    }

    pub fn connected(&self) -> bool {
        self.connected
    }

    pub fn home(&mut self) -> Result<String> {
        let mut packet = self.request(Request::new(REALPATH).path(".")?, NAME)?;
        ensure!(packet.number()? == 1, "Expected one SFTP home path");
        let home = std::str::from_utf8(packet.string()?)?;
        ensure!(
            home.starts_with('/') && !home.contains('\0') && home.len() <= 65535,
            "Invalid SFTP home path"
        );
        Ok(home.to_owned())
    }

    fn handle(&mut self, request: Request) -> Result<Vec<u8>> {
        let mut packet = self.request(request, HANDLE)?;
        let handle = packet.string()?;
        ensure!(handle.len() <= 256, "Invalid SFTP handle");
        Ok(handle.to_vec())
    }

    // Always release remote handles, including after a local read/write failure.
    fn with_handle<T>(
        &mut self,
        handle: &[u8],
        run: impl FnOnce(&mut Self, &[u8]) -> Result<T>,
    ) -> Result<T> {
        let result = run(self, handle);
        let close = self.status(Request::new(CLOSE).string(handle));
        let value = result?;
        close?;
        Ok(value)
    }

    /// Entries omitted from the most recent directory listing because the
    /// exact path cannot be represented in the UTF-8 editor.
    pub fn skipped_entries(&self) -> usize {
        self.skipped_entries
    }

    /// Directories first, then lowercase name and finally the exact name.
    pub fn list(&mut self, path: &str) -> Result<Vec<Entry>> {
        self.skipped_entries = 0;
        let handle = self.handle(Request::new(OPENDIR).path(path)?)?;
        let mut entries = self.with_handle(&handle, |client, h| {
            let mut entries = Vec::new();
            let mut count = 0;
            let mut bytes = 0;
            while let Some(mut packet) =
                client.request_until(Request::new(READDIR).string(h), NAME, Some(EOF))?
            {
                let n = packet.number()? as usize;
                ensure!(
                    n > 0 && n <= MAX_ENTRIES - count,
                    tf!(
                        "远程目录条目过多，请直接输入子目录路径",
                        "Too many entries. Open a subfolder by path."
                    )
                );
                count += n;
                for _ in 0..n {
                    // Never convert an undecodable name to a lossy display
                    // string and then accidentally act on a different path.
                    let raw = packet.string()?;
                    bytes += raw.len();
                    ensure!(bytes <= MAX_NAME_BYTES, "SFTP directory too large");
                    let name = std::str::from_utf8(raw).map(str::to_owned);
                    packet.string()?; // server-specific longname
                    let attr = packet.attributes()?;
                    let Ok(name) = name else {
                        client.skipped_entries += 1;
                        continue;
                    };
                    ensure!(
                        !name.is_empty() && !name.contains(['/', '\0']),
                        "Invalid SFTP directory entry"
                    );
                    if matches!(name.as_str(), "." | "..") {
                        continue;
                    }
                    let entry = Entry {
                        name,
                        kind: attr.kind(),
                        size: attr.size,
                        modified: attr.modified,
                    };
                    // Fold once per entry, and borrow the original for ties.
                    entries.push((entry.name.to_lowercase(), entry));
                }
            }
            Ok(entries)
        })?;
        entries.sort_unstable_by(|(lower_a, a), (lower_b, b)| {
            let left = (a.kind != Kind::Directory, lower_a, &a.name);
            let right = (b.kind != Kind::Directory, lower_b, &b.name);
            left.cmp(&right)
        });
        Ok(entries.into_iter().map(|(_, entry)| entry).collect())
    }

    fn stat(&mut self, path: &str, follow_links: bool) -> Result<Attributes> {
        let op = if follow_links { STAT } else { LSTAT };
        self.request(Request::new(op).path(path)?, ATTRS)?
            .attributes()
    }

    fn fstat(&mut self, handle: &[u8]) -> Result<Attributes> {
        self.request(Request::new(FSTAT).string(handle), ATTRS)?
            .attributes()
    }

    fn vacant(&mut self, path: &str) -> Result<()> {
        // LSTAT catches dangling symlinks too. The final no-clobber rename
        // still protects a destination created while the upload was running.
        let existing =
            self.request_until(Request::new(LSTAT).path(path)?, ATTRS, Some(NO_SUCH_FILE))?;
        ensure!(
            existing.is_none(),
            tf!(
                "远程已有同名文件或目录，请更换名称",
                "A remote item with this name already exists. Choose another name."
            )
        );
        Ok(())
    }

    pub fn read(&mut self, path: &str, limit: usize) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        self.receive(path, &mut data, limit as u64, None)?;
        Ok(data)
    }

    pub fn download(&mut self, path: &str, out: &mut impl Write) -> Result<()> {
        self.receive(path, out, u64::MAX, None)
    }

    fn receive(
        &mut self,
        path: &str,
        out: &mut impl Write,
        limit: u64,
        replacing: Option<&Attributes>,
    ) -> Result<()> {
        let attr = self.stat(path, replacing.is_none())?;
        let flags = if let Some(original) = replacing {
            ensure!(
                attr == *original && attr.size.is_none_or(|n| n == limit),
                changed()
            );
            // Require access to the original, not just write access to its
            // directory. Neither CREATE nor TRUNCATE is requested.
            OPEN_READ | OPEN_WRITE
        } else {
            OPEN_READ
        };
        ensure!(
            attr.kind() == Kind::File,
            tf!("只能读取普通文件", "Only regular files can be read")
        );
        let too_large = || {
            tf!(
                "远程文件超出编辑大小上限，请下载后查看",
                "File too large to edit. Download it instead."
            )
        };
        let stale = || {
            tf!(
                "远程文件已变化，请重新读取",
                "Remote file changed. Read it again."
            )
        };
        ensure!(attr.size.is_none_or(|n| n <= limit), too_large());
        let handle = self.handle(Request::new(OPEN).path(path)?.number(flags).number(0))?;
        self.with_handle(&handle, |client, h| {
            let mut offset = 0u64;
            loop {
                let read = Request::new(READ)
                    .string(h)
                    .offset(offset)
                    .number(CHUNK as u32);
                let Some(mut packet) = client.request_until(read, DATA, Some(EOF))? else {
                    break;
                };
                let chunk = packet.string()?;
                ensure!(
                    !chunk.is_empty() && chunk.len() <= CHUNK,
                    "Invalid SFTP data length"
                );
                ensure!(chunk.len() as u64 <= limit - offset, too_large());
                offset += chunk.len() as u64;
                ensure!(attr.size.is_none_or(|n| offset <= n), stale());
                out.write_all(chunk)?;
            }
            ensure!(attr.size.is_none_or(|n| n == offset), stale());
            if replacing.is_none() {
                ensure!(client.stat(path, true)? == attr, stale());
            }
            Ok(())
        })
    }

    pub fn create(&mut self, path: &str, mut data: &[u8]) -> Result<()> {
        self.upload(path, &mut data)
    }

    pub fn upload(&mut self, path: &str, input: &mut impl Read) -> Result<()> {
        self.vacant(path)?;
        self.stage(path, input, None)
    }

    pub fn save(&mut self, path: &str, expected: &[u8], mut data: &[u8]) -> Result<()> {
        ensure!(
            self.posix_rename,
            tf!(
                "服务器不支持安全替换，请另存为新文件",
                "This server does not support atomic replacement. Save as a new file."
            )
        );
        let attr = self.stat(path, false)?;
        ensure!(
            attr.kind() == Kind::File,
            tf!(
                "为避免覆盖符号链接，只能保存普通文件",
                "Only regular files can be saved. Symbolic links are protected."
            )
        );
        // Never copy setuid/setgid/sticky flags to newly supplied contents.
        ensure!(
            attr.owner.is_some() && attr.mode.is_some_and(|m| m & 0o7000 == 0),
            permissions_error()
        );
        ensure!(
            attr.mode.unwrap_or(0) & 0o222 != 0,
            tf!("远程文件为只读", "Remote file is read-only")
        );
        self.stage(path, &mut data, Some((attr, expected)))
    }

    fn prepare_replacement(
        &mut self,
        path: &str,
        handle: &[u8],
        original: &Attributes,
        expected: &[u8],
    ) -> Result<()> {
        // Compare exact bytes, even when an edit kept the size and mtime.
        let mut current = Vec::new();
        self.receive(path, &mut current, expected.len() as u64, Some(original))?;
        ensure!(current == expected, changed());

        // Only broaden permissions after checking the original. The final
        // path metadata is verified after CLOSE in case the server silently
        // alters or ignores FSETSTAT.
        let mode = original.mode.with_context(permissions_error)? & 0o777;
        self.status(
            Request::new(FSETSTAT)
                .string(handle)
                .number(PERMISSIONS)
                .number(mode),
        )
        .with_context(permissions_error)
    }

    // Stage private, exclusive, same-directory files. Never truncate a
    // destination, and never clean up a name that we failed to create.
    fn stage(
        &mut self,
        path: &str,
        input: &mut impl Read,
        previous: Option<(Attributes, &[u8])>,
    ) -> Result<()> {
        let dir = path.rfind('/').map_or("", |i| &path[..=i]);
        let nonce = RandomState::new().hash_one(self.seq);
        let tmp = format!("{dir}.alula-{nonce:016x}.tmp");
        let open = Request::new(OPEN)
            .path(&tmp)?
            .number(OPEN_CREATE_EXCLUSIVE)
            .number(PERMISSIONS)
            .number(0o600);
        let handle = self.handle(open)?;
        let result = self
            .with_handle(&handle, |client, h| {
                if let Some((original, _)) = &previous {
                    let staged = client.fstat(h).with_context(permissions_error)?;
                    check_owner(original, &staged)?;
                    ensure!(
                        staged.mode.is_some_and(|m| m & 0o7077 == 0),
                        permissions_error()
                    );
                }
                let mut chunk = [0; CHUNK];
                let mut offset = 0u64;
                loop {
                    let len = input.read(&mut chunk)?;
                    if len == 0 {
                        break;
                    }
                    client.status(
                        Request::new(WRITE)
                            .string(h)
                            .offset(offset)
                            .string(&chunk[..len]),
                    )?;
                    offset += len as u64;
                }
                if let Some((original, expected)) = &previous {
                    client.prepare_replacement(path, h, original, expected)?;
                }
                Ok(offset)
            })
            .and_then(|written| {
                // Check what the server actually made visible after CLOSE,
                // before publishing either a new file or a replacement.
                let staged = self.stat(&tmp, false)?;
                ensure!(
                    staged.kind() == Kind::File && staged.size == Some(written),
                    tf!(
                        "远程临时文件写入不完整，已取消操作",
                        "Incomplete write to the remote temporary file. Operation cancelled."
                    )
                );
                if let Some((attr, _)) = previous {
                    check_owner(&attr, &staged)?;
                    ensure!(staged.mode == attr.mode, permissions_error());
                    // SFTP v3 has no compare-and-swap. Check metadata again
                    // after CLOSE and directly before the atomic rename.
                    ensure!(self.stat(path, false)? == attr, changed());
                    self.status(
                        Request::new(EXTENDED)
                            .string(POSIX_RENAME)
                            .path(&tmp)?
                            .path(path)?,
                    )
                } else {
                    self.rename(&tmp, path)
                }
            });
        if result.is_err() {
            let _ = self.remove_file(&tmp);
        }
        result
    }

    pub fn mkdir(&mut self, path: &str) -> Result<()> {
        self.vacant(path)?;
        self.status(Request::new(MKDIR).path(path)?.number(0))
    }

    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.vacant(to)?;
        self.status(Request::new(RENAME).path(from)?.path(to)?)
    }

    pub fn remove_file(&mut self, path: &str) -> Result<()> {
        self.status(Request::new(REMOVE).path(path)?)
    }

    pub fn rmdir(&mut self, path: &str) -> Result<()> {
        self.status(Request::new(RMDIR).path(path)?)
    }
}

#[cfg(test)]
mod tests;
