use alula_platform::process::{OutputPipe, ProcessGroup};
use anyhow::{Context, Result, bail};
use std::{
    ffi::OsString,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const OUTPUT_LIMIT: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn from_flag(flag: Arc<AtomicBool>) -> Self {
        Self(flag)
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

pub(crate) struct Output {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
}

fn capture(
    mut reader: impl OutputPipe,
    overflow: &AtomicBool,
    finished: &AtomicBool,
) -> std::io::Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut buffer = [0; 16384];
    let mut tail_reads = 0;
    loop {
        if finished.load(Ordering::Acquire) {
            tail_reads += 1;
            if tail_reads > 64 {
                return Err(std::io::Error::other(
                    "Git output continued after process exit",
                ));
            }
        }
        let count = match reader.read(&mut buffer) {
            Ok(count) => count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if finished.load(Ordering::Acquire) {
                    return Ok(data);
                }
                reader.wait_readable(Duration::from_millis(4))?;
                continue;
            }
            Err(error) => return Err(error),
        };
        if count == 0 {
            return Ok(data);
        }
        if data.len() + count > OUTPUT_LIMIT {
            overflow.store(true, Ordering::Relaxed);
            return Ok(data);
        }
        data.extend_from_slice(&buffer[..count]);
    }
}

fn write_input(
    mut writer: impl Write,
    mut input: &[u8],
    finished: &AtomicBool,
) -> std::io::Result<()> {
    while !input.is_empty() {
        match writer.write(input) {
            Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
            Ok(count) => input = &input[count..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if finished.load(Ordering::Acquire) {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                thread::sleep(Duration::from_millis(4));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub(crate) fn run(
    executable: &Path,
    dir: &Path,
    args: &[OsString],
    input: Option<&[u8]>,
    timeout: Duration,
    token: &CancellationToken,
) -> Result<Output> {
    if token.is_cancelled() {
        bail!("Git operation cancelled");
    }
    let mut command = Command::new(executable);
    command
        .current_dir(dir)
        .args([
            "--no-pager",
            "--literal-pathspecs",
            "-c",
            "color.ui=false",
            "-c",
            "core.askPass=",
        ])
        .args(args)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "Never")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for key in [
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_LITERAL_PATHSPECS",
        "GIT_GLOB_PATHSPECS",
        "GIT_NOGLOB_PATHSPECS",
        "GIT_ICASE_PATHSPECS",
    ] {
        command.env_remove(key);
    }

    let operation = args
        .first()
        .and_then(|arg| arg.to_str())
        .unwrap_or("command");
    // Background reads may overlap an explicit stage or commit. Do not
    // acquire the index lock just to refresh Git's cached file metadata.
    if matches!(operation, "status" | "diff") {
        command.env("GIT_OPTIONAL_LOCKS", "0");
    }
    let mut child = ProcessGroup::spawn(command).context("Could not start Git")?;
    child
        .prepare_capture()
        .context("Could not configure Git pipes")?;
    let overflow = AtomicBool::new(false);
    let stdout = child.take_stdout().unwrap();
    let stderr = child.take_stderr().unwrap();
    let stdin = child.take_stdin();

    let finished = AtomicBool::new(false);
    let (done, ready) = std::sync::mpsc::channel();
    let (status, stdout, input_result) = thread::scope(|scope| -> Result<_> {
        let output = scope.spawn(|| {
            let result = capture(stdout, &overflow, &finished);
            let _ = done.send(());
            result
        });
        let errors = scope.spawn(|| {
            let result = capture(stderr, &overflow, &finished);
            let _ = done.send(());
            result
        });
        let write_finished = &finished;
        let writer = stdin
            .zip(input)
            .map(|(pipe, input)| scope.spawn(move || write_input(pipe, input, write_finished)));
        let status = wait(child, token, &overflow, timeout, &ready);
        finished.store(true, Ordering::Release);
        let stdout = output.join().expect("stdout reader panicked");
        let stderr = errors.join().expect("stderr reader panicked");
        let input_result = writer.map_or(Ok(()), |w| w.join().expect("stdin writer panicked"));
        if overflow.load(Ordering::Relaxed) {
            bail!("Git {operation} exceeded the output limit");
        }
        let status = status?;
        stderr?;
        Ok((status, stdout?, input_result))
    })?;
    if status.success() {
        input_result?;
    }
    Ok(Output {
        code: status.code(),
        stdout,
    })
}

fn wait(
    mut child: ProcessGroup,
    token: &CancellationToken,
    overflow: &AtomicBool,
    timeout: Duration,
    ready: &std::sync::mpsc::Receiver<()>,
) -> Result<std::process::ExitStatus> {
    let started = Instant::now();
    let mut retry_exit = false;
    loop {
        if token.is_cancelled() {
            break Err(anyhow::anyhow!("Git operation cancelled"));
        }
        if overflow.load(Ordering::Relaxed) {
            break Err(anyhow::anyhow!("Git exceeded the output limit"));
        }
        if started.elapsed() >= timeout {
            break Err(anyhow::anyhow!("Git operation timed out"));
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {
                // EOF can precede process exit by a few microseconds. Retry
                // once promptly, then resume bounded cancellation checks.
                let delay = if retry_exit {
                    Duration::from_micros(250)
                } else {
                    Duration::from_millis(8)
                };
                retry_exit = ready.recv_timeout(delay).is_ok();
            }
            Err(error) => break Err(error.into()),
        }
    }
}
