//! Binary SFTP v3 frames (draft-ietf-secsh-filexfer-02). The SSH process
//! supplies the transport. No remote names pass through a command interpreter.
use super::{Client, Kind};
use crate::tf;
use anyhow::{Result, bail, ensure};
use std::io::{Read, Write};

const MAX_PACKET: usize = 1024 * 1024;
pub(super) const POSIX_RENAME: &[u8] = b"posix-rename@openssh.com";

pub(super) const OPEN: u8 = 3;
pub(super) const CLOSE: u8 = 4;
pub(super) const READ: u8 = 5;
pub(super) const WRITE: u8 = 6;
pub(super) const LSTAT: u8 = 7;
pub(super) const FSTAT: u8 = 8;
pub(super) const FSETSTAT: u8 = 10;
pub(super) const OPENDIR: u8 = 11;
pub(super) const READDIR: u8 = 12;
pub(super) const REMOVE: u8 = 13;
pub(super) const MKDIR: u8 = 14;
pub(super) const RMDIR: u8 = 15;
pub(super) const REALPATH: u8 = 16;
pub(super) const STAT: u8 = 17;
pub(super) const RENAME: u8 = 18;
pub(super) const STATUS: u8 = 101;
pub(super) const HANDLE: u8 = 102;
pub(super) const DATA: u8 = 103;
pub(super) const NAME: u8 = 104;
pub(super) const ATTRS: u8 = 105;
pub(super) const EXTENDED: u8 = 200;
pub(super) const PERMISSIONS: u32 = 4;
pub(super) const EOF: u32 = 1;
pub(super) const NO_SUCH_FILE: u32 = 2;

pub(super) struct Request(Vec<u8>);

impl Request {
    pub(super) fn new(opcode: u8) -> Self {
        // Leave room for the frame size and request ID (or protocol version).
        Self(vec![0, 0, 0, 0, opcode, 0, 0, 0, 0])
    }

    pub(super) fn number(mut self, n: u32) -> Self {
        self.0.extend_from_slice(&n.to_be_bytes());
        self
    }

    pub(super) fn offset(mut self, n: u64) -> Self {
        self.0.extend_from_slice(&n.to_be_bytes());
        self
    }

    pub(super) fn string(mut self, bytes: &[u8]) -> Self {
        self.0
            .extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        self.0.extend_from_slice(bytes);
        self
    }

    pub(super) fn path(self, path: &str) -> Result<Self> {
        ensure!(
            !path.is_empty() && !path.contains('\0') && path.len() <= 65535,
            tf!("远程路径无效", "Invalid remote path")
        );
        Ok(self.string(path.as_bytes()))
    }
}

pub(super) struct Packet {
    bytes: Vec<u8>,
    pos: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Attributes {
    pub size: Option<u64>,
    pub mode: Option<u32>,
    pub modified: Option<u32>,
    pub owner: Option<(u32, u32)>,
}

impl Attributes {
    pub fn kind(&self) -> Kind {
        match self.mode.unwrap_or(0) & 0o170000 {
            0o040000 => Kind::Directory,
            0o100000 => Kind::File,
            0o120000 => Kind::Link,
            _ => Kind::Other,
        }
    }
}

impl Packet {
    fn take(&mut self, len: usize) -> Result<&[u8]> {
        ensure!(len <= self.bytes.len() - self.pos, "Truncated SFTP field");
        let start = self.pos;
        self.pos += len;
        Ok(&self.bytes[start..self.pos])
    }

    pub fn number(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into()?))
    }

    pub fn string(&mut self) -> Result<&[u8]> {
        let len = self.number()? as usize;
        self.take(len)
    }

    pub fn attributes(&mut self) -> Result<Attributes> {
        let flags = self.number()?;
        ensure!(flags & !0x8000_000f == 0, "Invalid SFTP attribute mask");
        let mut attr = Attributes {
            size: None,
            mode: None,
            modified: None,
            owner: None,
        };
        if flags & 1 != 0 {
            attr.size = Some(u64::from_be_bytes(self.take(8)?.try_into()?));
        }
        if flags & 2 != 0 {
            attr.owner = Some((self.number()?, self.number()?));
        }
        if flags & PERMISSIONS != 0 {
            attr.mode = Some(self.number()?);
        }
        if flags & 8 != 0 {
            self.number()?; // atime
            attr.modified = Some(self.number()?);
        }
        if flags & 0x8000_0000 != 0 {
            for _ in 0..self.number()? {
                self.string()?;
                self.string()?;
            }
        }
        Ok(attr)
    }

    fn status(&mut self, expected: u8, stop: Option<u32>) -> Result<bool> {
        let code = self.number()?;
        if stop == Some(code) {
            return Ok(false);
        }
        if code == 0 {
            ensure!(expected == STATUS, "Missing SFTP reply body");
            return Ok(true);
        }
        let reason = match code {
            NO_SUCH_FILE => tf!("远程文件或目录不存在", "Remote file or folder not found"),
            3 => tf!(
                "没有访问该远程路径的权限",
                "Permission denied for the remote path"
            ),
            8 => tf!(
                "服务器不支持此文件操作",
                "The server does not support this file operation"
            ),
            _ => {
                let text = String::from_utf8_lossy(self.string()?);
                let text: String = text.chars().filter(|c| !c.is_control()).take(256).collect();
                tf!(
                    "远程文件操作失败（{code}） {text}",
                    "Remote file operation failed ({code}) {text}"
                )
            }
        };
        bail!(reason)
    }
}

impl<R: Read, W: Write> Client<R, W> {
    pub(super) fn negotiate(&mut self) -> Result<()> {
        // INIT and VERSION use the same header layout as normal requests
        // with a version number in place of the request ID.
        let (kind, mut packet) = self.exchange(Request::new(1), 3)?;
        ensure!(kind == 2, "Expected SFTP VERSION");
        while packet.pos < packet.bytes.len() {
            let rename = packet.string()? == POSIX_RENAME;
            let version = packet.string()?;
            self.posix_rename |= rename && version == b"1";
        }
        Ok(())
    }

    fn exchange(&mut self, mut request: Request, id: u32) -> Result<(u8, Packet)> {
        ensure!(
            self.connected,
            tf!(
                "SSH 连接已断开，请重新连接",
                "SSH connection closed. Reconnect to continue."
            )
        );
        let len = request.0.len() - 4;
        ensure!(len <= MAX_PACKET, "SFTP request too large");
        request.0[..4].copy_from_slice(&(len as u32).to_be_bytes());
        request.0[5..9].copy_from_slice(&id.to_be_bytes());

        // An interrupted frame cannot be resynchronized. Don't send further
        // writes, including cleanup requests, on a damaged stream.
        self.connected = false;
        self.writer.write_all(&request.0)?;
        self.writer.flush()?;
        let mut header = [0; 4];
        self.reader.read_exact(&mut header)?;
        let len = u32::from_be_bytes(header) as usize;
        ensure!((5..=MAX_PACKET).contains(&len), "Invalid SFTP packet size");
        let mut bytes = vec![0; len];
        self.reader.read_exact(&mut bytes)?;
        let opcode = bytes[0];
        let mut packet = Packet { bytes, pos: 1 };
        ensure!(
            packet.number()? == id,
            "Unexpected SFTP version or response ID"
        );
        self.connected = true;
        Ok((opcode, packet))
    }

    pub(super) fn request_until(
        &mut self,
        request: Request,
        want: u8,
        stop: Option<u32>,
    ) -> Result<Option<Packet>> {
        self.seq = self.seq.wrapping_add(1);
        let (kind, mut packet) = self.exchange(request, self.seq)?;
        if kind == STATUS {
            if !packet.status(want, stop)? {
                return Ok(None);
            }
        } else {
            ensure!(kind == want, "Unexpected SFTP message type {kind}");
        }
        Ok(Some(packet))
    }

    pub(super) fn request(&mut self, request: Request, want: u8) -> Result<Packet> {
        self.request_until(request, want, None)?
            .ok_or_else(|| anyhow::anyhow!("Missing SFTP response"))
    }

    pub(super) fn status(&mut self, request: Request) -> Result<()> {
        self.request(request, STATUS)?;
        Ok(())
    }
}
