use super::*;
use std::{
    fs::Permissions,
    os::{
        fd::AsRawFd,
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
        },
    },
};

pub(super) fn ssh_path() -> Result<PathBuf> {
    [
        "/usr/bin/ssh",
        "/bin/ssh",
        "/usr/local/bin/ssh",
        "/opt/homebrew/bin/ssh",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| crate::is_executable(p))
    .with_context(|| {
        tf!(
            "找不到系统 OpenSSH 客户端",
            "System OpenSSH client not found"
        )
    })
}

pub(super) struct Listener {
    socket: UnixListener,
    path: PathBuf,
    _directory: tempfile::TempDir,
}

impl Listener {
    pub(super) fn new() -> io::Result<Self> {
        // A deep TMPDIR can exceed sockaddr_un::sun_path (104 bytes on macOS).
        let directory = tempfile::Builder::new()
            .prefix("alula-ssh-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in("/tmp")?;
        let path = directory.path().join("askpass");
        Ok(Self {
            socket: UnixListener::bind(&path)?,
            path,
            _directory: directory,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn accept(
        &self,
        group: u32,
        answer: impl FnOnce(&mut UnixStream),
    ) -> io::Result<()> {
        let (mut stream, _) = match self.socket.accept() {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(()),
            other => other?,
        };
        // The private directory limits access by uid. Restrict it further to
        // the new SSH process group, including any ProxyJump helper children.
        if let Some(pid) = peer_pid(&stream)
            // SAFETY: pid comes from the connected socket's kernel credentials.
            && unsafe { libc::getpgid(pid) } == group as libc::pid_t
        {
            answer(&mut stream);
        }
        Ok(())
    }
}

pub(super) fn connect(path: &Path) -> io::Result<UnixStream> {
    UnixStream::connect(path)
}

#[cfg(target_os = "macos")]
fn peer_pid(sock: &UnixStream) -> Option<libc::pid_t> {
    let mut pid: libc::pid_t = 0;
    let mut len = size_of_val(&pid) as libc::socklen_t;
    // SAFETY: LOCAL_PEERPID writes one pid_t into the supplied sized buffer.
    let rc = unsafe {
        libc::getsockopt(
            sock.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&raw mut pid).cast(),
            &mut len,
        )
    };
    (rc == 0 && pid > 0).then_some(pid)
}

#[cfg(target_os = "linux")]
fn peer_pid(sock: &UnixStream) -> Option<libc::pid_t> {
    let mut cred = std::mem::MaybeUninit::<libc::ucred>::uninit();
    let size = size_of::<libc::ucred>() as libc::socklen_t;
    let mut len = size;
    // SAFETY: SO_PEERCRED fills a ucred on success. Check its size before use.
    let rc = unsafe {
        libc::getsockopt(
            sock.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            cred.as_mut_ptr().cast(),
            &mut len,
        )
    };
    (rc == 0 && len == size).then(|| unsafe { cred.assume_init() }.pid)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn peer_pid(_: &UnixStream) -> Option<libc::pid_t> {
    None
}
