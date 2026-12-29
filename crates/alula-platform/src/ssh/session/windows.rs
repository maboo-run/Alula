//! One non-inheritable, local named pipe per SSH session. Its name isn't a
//! credential. Both ends verify peer process IDs before sending any data.
use super::*;
use std::{
    fs::File,
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::{null, null_mut},
    sync::atomic::AtomicU64,
};
use windows_sys::Win32::{
    Foundation::{ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
            GetNamedPipeServerProcessId, PIPE_REJECT_REMOTE_CLIENTS,
        },
    },
};

const PREFIX: &str = r"\\.\pipe\alula-ssh-";

pub(super) fn ssh_path() -> Result<PathBuf> {
    env::var_os("SystemRoot")
        .map(|dir| PathBuf::from(dir).join(r"System32\OpenSSH\ssh.exe"))
        .filter(|p| p.is_absolute() && p.is_file())
        .with_context(|| {
            tf!(
                "找不到系统 OpenSSH 客户端",
                "System OpenSSH client not found"
            )
        })
}

pub(super) struct Listener {
    file: File,
    path: PathBuf,
}

impl Listener {
    pub(super) fn new() -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = PathBuf::from(format!("{PREFIX}{}-{id}", std::process::id()));
        let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: name is UTF-16 NUL-terminated. Only a successful, uniquely
        // owned pipe handle is converted to a File.
        let handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_REJECT_REMOTE_CLIENTS,
                1,
                (MAX_ANSWER + 4) as u32,
                (MAX_MESSAGE + 5) as u32,
                0,
                null(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            file: unsafe { File::from_raw_handle(handle) },
            path,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn accept(&self, pid: u32, answer: impl FnOnce(&mut &File)) -> io::Result<()> {
        let handle = self.file.as_raw_handle();
        // SAFETY: file owns a synchronous pipe, hence a null OVERLAPPED.
        if unsafe { ConnectNamedPipe(handle, null_mut()) } == 0 {
            let e = io::Error::last_os_error();
            match e.raw_os_error().map(|c| c as u32) {
                Some(ERROR_PIPE_CONNECTED) => {}
                Some(ERROR_NO_DATA) => {
                    unsafe { DisconnectNamedPipe(handle) };
                    return Ok(());
                }
                _ => return Err(e),
            }
        }
        let mut client = 0;
        // SAFETY: pipe is live and the PID output points to a u32.
        if unsafe { GetNamedPipeClientProcessId(handle, &mut client) } != 0
            && belongs_to_ssh(client, pid)
        {
            answer(&mut &self.file);
        }
        unsafe { DisconnectNamedPipe(handle) };
        Ok(())
    }
}

// The askpass executable may also be a child of a ProxyJump process.
fn belongs_to_ssh(mut pid: u32, leader: u32) -> bool {
    // SAFETY: snapshot owns a non-inheritable handle, and the initialized
    // PROCESSENTRY32W buffer is large enough for Process32First/NextW.
    unsafe {
        let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if handle == INVALID_HANDLE_VALUE {
            return false;
        }
        let snapshot = OwnedHandle::from_raw_handle(handle);
        let mut item = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut parents = std::collections::HashMap::new();
        let mut ok = Process32FirstW(snapshot.as_raw_handle(), &mut item);
        while ok != 0 {
            parents.insert(item.th32ProcessID, item.th32ParentProcessID);
            ok = Process32NextW(snapshot.as_raw_handle(), &mut item);
        }
        for _ in 0..32 {
            if pid == leader {
                return true;
            }
            let Some(parent) = parents.get(&pid) else {
                break;
            };
            pid = *parent;
        }
    }
    false
}

pub(super) fn connect(path: &Path) -> io::Result<File> {
    let expected = path
        .to_str()
        .and_then(|s| s.strip_prefix(PREFIX))
        .and_then(|s| s.split_once('-'))
        .filter(|(_, seq)| seq.parse::<u64>().is_ok())
        .and_then(|(pid, _)| pid.parse::<u32>().ok())
        .ok_or(io::ErrorKind::InvalidInput)?;
    // A following prompt may race the previous pipe's DisconnectNamedPipe.
    for _ in 0..10 {
        let file = match File::options()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(path)
        {
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                thread::sleep(Duration::from_millis(10));
                continue;
            }
            r => r?,
        };
        let mut server = 0;
        // SAFETY: the file handle is valid and the PID pointer is writable.
        if unsafe { GetNamedPipeServerProcessId(file.as_raw_handle(), &mut server) } != 0
            && server == expected
        {
            return Ok(file);
        }
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Err(io::ErrorKind::TimedOut.into())
}
