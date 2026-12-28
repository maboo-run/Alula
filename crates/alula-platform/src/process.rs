//! Private process trees for background commands and language servers.
use std::{
    io,
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus},
    time::Duration,
};

#[cfg(unix)]
mod unix;
#[cfg(windows)]
use crate::windows_job::Job as Group;
#[cfg(unix)]
use unix::Group;

/// Owns the leader and its descendants. Sharing this with a sampler keeps
/// the leader unreaped, so a PID cannot be reused while it is being sampled.
pub struct ProcessGroup {
    leader: Child,
    group: Option<Group>,
}

impl ProcessGroup {
    pub fn spawn(mut command: Command) -> io::Result<Self> {
        let (leader, group) = Group::spawn(&mut command)?;
        Ok(Self {
            leader,
            group: Some(group),
        })
    }

    pub fn id(&self) -> u32 {
        self.leader.id()
    }

    /// Configure before taking the pipes. Git needs bounded reads and writes
    /// even when a detached Unix helper inherits one end of a pipe.
    pub fn prepare_capture(&self) -> io::Result<()> {
        #[cfg(unix)]
        unix::nonblocking(&self.leader)?;
        Ok(())
    }

    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.leader.stdin.take()
    }

    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.leader.stdout.take()
    }

    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.leader.stderr.take()
    }

    /// Group footprint on macOS, resident bytes on Linux, and peak committed
    /// memory for the entire job on Windows. Unavailable samples count as zero.
    pub fn memory_bytes(&self) -> u64 {
        self.group.as_ref().map_or(0, Group::memory_bytes)
    }

    /// Stop all members without reaping the leader from a monitoring thread.
    pub fn terminate(&self) {
        if let Some(group) = &self.group {
            group.terminate();
        }
    }

    /// Once the leader exits, no surviving helper should keep its pipes open.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let status = self.leader.try_wait()?;
        if status.is_some()
            && let Some(group) = self.group.take()
        {
            group.terminate();
        }
        Ok(status)
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(group) = self.group.take() {
            group.terminate();
            let _ = self.leader.kill();
            let _ = self.leader.wait();
        }
    }
}

pub trait OutputPipe: io::Read {
    fn wait_readable(&self, timeout: Duration) -> io::Result<()>;
}

#[cfg(windows)]
impl<T: io::Read> OutputPipe for T {
    fn wait_readable(&self, timeout: Duration) -> io::Result<()> {
        std::thread::sleep(timeout);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        process::Stdio,
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    // Use the test executable so this checks native pipes and job inheritance
    // on Windows too, with no dependency on a shell or an installed runtime.
    fn fixture(role: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "process::tests::private_group_fixture",
                "--nocapture",
            ])
            .env("ALULA_TEST_PROCESS_ROLE", role);
        command
    }

    #[test]
    fn private_group_fixture() {
        match std::env::var("ALULA_TEST_PROCESS_ROLE").as_deref() {
            Ok("leader") => {
                let mut helper = fixture("helper").stdin(Stdio::null()).spawn().unwrap();
                // The leader can exit while its background task is still running.
                thread::spawn(move || helper.wait());
                std::io::stdin().read_exact(&mut [0]).unwrap();
            }
            Ok("helper") => {
                let memory = vec![42_u8; 32 * 1024 * 1024];
                println!("helper ready");
                std::io::stdout().flush().unwrap();
                thread::sleep(Duration::from_secs(10));
                std::hint::black_box(memory);
            }
            _ => {}
        }
    }

    #[test]
    fn private_group_accounts_for_helpers_and_closes_their_pipes() {
        let timeout = Duration::from_secs(4);
        for normal_exit in [false, true] {
            let mut command = fixture("leader");
            command.stdin(Stdio::piped()).stdout(Stdio::piped());
            let mut group = ProcessGroup::spawn(command).unwrap();
            let output = group.take_stdout().unwrap();
            let (tx, events) = mpsc::channel();
            let reader = thread::spawn(move || {
                for line in BufReader::new(output).lines() {
                    if line.unwrap().contains("helper ready") {
                        tx.send("ready").unwrap();
                    }
                }
                tx.send("closed").unwrap();
            });
            assert_eq!(events.recv_timeout(timeout).unwrap(), "ready");
            #[cfg(any(target_os = "macos", target_os = "linux", windows))]
            assert!(group.memory_bytes() >= 16 * 1024 * 1024);
            if normal_exit {
                // A successful command may leave a pipe open in a descendant.
                group.take_stdin().unwrap().write_all(b"x").unwrap();
                let started = Instant::now();
                loop {
                    if let Some(status) = group.try_wait().unwrap() {
                        assert!(status.success());
                        break;
                    }
                    assert!(started.elapsed() < timeout);
                    thread::sleep(Duration::from_millis(5));
                }
            } else {
                drop(group);
            }
            assert_eq!(events.recv_timeout(timeout).unwrap(), "closed");
            reader.join().unwrap();
        }
    }
}
