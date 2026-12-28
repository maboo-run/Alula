use super::*;
use std::os::{fd::AsFd, unix::process::CommandExt};

pub(super) struct Group(libc::pid_t);

impl Group {
    pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, Self)> {
        let child = command.process_group(0).spawn()?;
        let group = Self(child.id() as libc::pid_t);
        Ok((child, group))
    }

    pub(super) fn terminate(&self) {
        // A negative PID targets only the process group created above.
        unsafe { libc::kill(-self.0, libc::SIGKILL) };
    }

    pub(super) fn memory_bytes(&self) -> u64 {
        group_bytes(self.0 as u32)
    }
}

pub(super) fn nonblocking(child: &Child) -> io::Result<()> {
    fn configure(pipe: impl AsFd) -> io::Result<()> {
        use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
        fcntl_setfl(&pipe, fcntl_getfl(&pipe)? | OFlags::NONBLOCK)?;
        Ok(())
    }
    child.stdout.as_ref().map(configure).transpose()?;
    child.stderr.as_ref().map(configure).transpose()?;
    child.stdin.as_ref().map(configure).transpose()?;
    Ok(())
}

impl<T: io::Read + AsFd> OutputPipe for T {
    fn wait_readable(&self, timeout: Duration) -> io::Result<()> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let mut pipes = [PollFd::new(self, PollFlags::IN)];
        let timeout = Timespec::try_from(timeout).map_err(|_| io::ErrorKind::InvalidInput)?;
        if let Err(err) = poll(&mut pipes, Some(&timeout))
            && err != rustix::io::Errno::INTR
        {
            return Err(err.into());
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn group_bytes(pid: u32) -> u64 {
    let mut pids = [0i32; 256];
    // proc_listpgrppids takes bytes and returns a count of PIDs.
    let count = unsafe {
        libc::proc_listpgrppids(
            pid as i32,
            pids.as_mut_ptr().cast(),
            std::mem::size_of_val(&pids) as i32,
        )
    };
    let mut total = footprint(pid as i32);
    for &other in pids.iter().take(count.max(0) as usize) {
        if other > 0 && other != pid as i32 {
            total += footprint(other);
        }
    }
    total
}

#[cfg(target_os = "macos")]
fn footprint(pid: i32) -> u64 {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::uninit();
    // SAFETY: v2 matches the buffer type. A helper may exit between samples.
    unsafe {
        if libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, info.as_mut_ptr().cast()) == 0 {
            info.assume_init().ri_phys_footprint
        } else {
            0
        }
    }
}

#[cfg(target_os = "linux")]
fn group_bytes(pid: u32) -> u64 {
    let pages: u64 = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name()
                .as_encoded_bytes()
                .iter()
                .all(u8::is_ascii_digit)
        })
        .filter_map(|entry| {
            let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
            let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
            // Fields 5 (process group) and 24 (RSS in pages).
            if fields.nth(2)?.parse::<u32>().ok()? != pid {
                return None;
            }
            fields.nth(18)?.parse::<u64>().ok()
        })
        .sum();
    pages * unsafe { libc::sysconf(libc::_SC_PAGESIZE).max(0) as u64 }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn group_bytes(_: u32) -> u64 {
    0
}
