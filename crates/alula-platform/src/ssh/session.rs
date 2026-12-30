//! OpenSSH owns authentication, known_hosts, jump hosts, and transport.
//! A new, private IPC connection carries each askpass exchange. Neither the
//! user's answer nor an authentication token is put in the environment.
use crate::{TerminalSession, process::ProcessGroup, tf};
use anyhow::{Context, Result, ensure};
use portable_pty::CommandBuilder;
use std::{
    env,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    thread,
    time::Duration,
};

#[cfg(unix)]
#[path = "session/unix.rs"]
mod ipc;
#[cfg(windows)]
#[path = "session/windows.rs"]
mod ipc;

const ENDPOINT: &str = "ALULA_SSH_ASKPASS_ENDPOINT";
const MAX_MESSAGE: usize = 16 * 1024;
// OpenSSH's readpass.c reads at most 1023 bytes including the final newline.
const MAX_ANSWER: usize = 1022;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum PromptKind {
    Confirm,
    Secret,
    Info,
}

pub struct Prompt {
    pub kind: PromptKind,
    pub message: String,
    /// Only an explicit "yes" accepts a confirmation. None cancels the session.
    pub reply: Sender<Option<String>>,
}

pub struct Session {
    state: Arc<State>,
    terminal: CommandBuilder,
}

struct State {
    child: Mutex<ProcessGroup>,
    endpoint: PathBuf,
    stopped: AtomicBool,
    stderr: Mutex<Vec<u8>>,
}

fn ssh_commands(
    ssh: &Path,
    alias: &str,
    config: Option<&Path>,
    _listener: &ipc::Listener,
) -> (Command, CommandBuilder) {
    // Never inherit local/remote commands, unrelated forwards or a shared
    // control socket from the user's config.
    let options = [
        "-a",
        "-x",
        "-oClearAllForwardings=yes",
        "-oPermitLocalCommand=no",
        "-oRemoteCommand=none",
        "-oStrictHostKeyChecking=ask",
        "-oNoHostAuthenticationForLocalhost=no",
        "-oVerifyHostKeyDNS=no",
        "-oBatchMode=no",
        "-oConnectTimeout=15",
        "-oServerAliveInterval=15",
        "-oServerAliveCountMax=3",
        // These options appeared in OpenSSH 8.7.
        "-oIgnoreUnknown=ForkAfterAuthentication,StdinNull,SessionType",
        "-oForkAfterAuthentication=no",
        "-oStdinNull=no",
    ];
    let mut sftp = Command::new(ssh);
    let mut terminal = CommandBuilder::new(ssh);
    if let Some(config) = config {
        sftp.arg("-F").arg(config);
        #[cfg(windows)]
        {
            terminal.arg("-F");
            terminal.arg(config);
        }
    }
    sftp.args(options).args(["-T", "-s"]);
    terminal.args(options);
    terminal.args([
        "-tt",
        "-e",
        "none",
        "-oSessionType=default",
        "-oControlMaster=no",
    ]);
    terminal.env("SSH_ASKPASS_REQUIRE", "never");
    #[cfg(unix)]
    {
        // One private 0700 directory per connection, even for identical
        // aliases. The SFTP process owns the socket for its entire lifetime.
        let socket = _listener.path().with_file_name("master");
        sftp.args(["-oControlMaster=yes", "-oControlPersist=no", "-S"])
            .arg(&socket);
        // ssh normally retries a regular connection if the master disappears.
        // Ignore any changed Host block and fail closed on that race.
        terminal.args(["-F", "none", "-oProxyCommand=/usr/bin/false", "-S"]);
        terminal.arg(socket);
    }
    #[cfg(windows)]
    {
        // Win32-OpenSSH has no multiplexing. Authenticate the same alias in
        // the PTY, never forwarding the SFTP askpass endpoint or its answers.
        sftp.args(["-oControlMaster=no", "-oControlPath=none"]);
        terminal.arg("-oControlPath=none");
    }
    sftp.args(["--", alias, "sftp"]);
    terminal.args(["--", alias]);
    (sftp, terminal)
}

impl Session {
    pub fn spawn(alias: &str, prompts: Sender<Prompt>) -> Result<(Self, ChildStdout, ChildStdin)> {
        Self::spawn_with_config(alias, prompts, None)
    }

    pub fn spawn_with_config(
        alias: &str,
        prompts: Sender<Prompt>,
        config: Option<&Path>,
    ) -> Result<(Self, ChildStdout, ChildStdin)> {
        super::config::validate_alias(alias)?;
        let listener = ipc::Listener::new()?;
        let (cmd, terminal) = ssh_commands(&ipc::ssh_path()?, alias, config, &listener);
        Self::start(cmd, prompts, listener, terminal)
    }

    /// Start OpenSSH itself as the PTY child. Logging out or failing to
    /// connect must end this terminal without exposing a local shell.
    pub fn spawn_terminal(&self, rows: u16, cols: u16) -> Result<TerminalSession> {
        ensure!(
            !self.exited(),
            tf!("SSH 连接已关闭", "SSH connection closed")
        );
        TerminalSession::spawn_command(self.terminal.clone(), rows, cols)
            .with_context(|| tf!("无法启动 SSH 终端", "Could not start SSH terminal"))
    }

    fn start(
        mut cmd: Command,
        prompts: Sender<Prompt>,
        listener: ipc::Listener,
        terminal: CommandBuilder,
    ) -> Result<(Self, ChildStdout, ChildStdin)> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env(ENDPOINT, listener.path())
            .env("SSH_ASKPASS", env::current_exe()?)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env_remove("SSH_ASKPASS_PROMPT");
        let mut child = ProcessGroup::spawn(cmd)
            .with_context(|| tf!("无法启动系统 SSH 客户端", "Could not start system SSH"))?;
        let pid = child.id();
        let stdin = child.take_stdin().context("missing SSH stdin")?;
        let stdout = child.take_stdout().context("missing SSH stdout")?;
        let mut stderr = child.take_stderr().context("missing SSH stderr")?;
        let state = Arc::new(State {
            child: Mutex::new(child),
            endpoint: listener.path().to_owned(),
            stopped: AtomicBool::new(false),
            stderr: Mutex::new(Vec::new()),
        });
        let session = Self {
            state: state.clone(),
            terminal,
        };
        let owner = Arc::downgrade(&state);
        thread::Builder::new()
            .name("ssh-stderr".into())
            .spawn(move || {
                let mut buf = [0; 2048];
                while let Ok(n) = stderr.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    let Some(owner) = owner.upgrade() else { break };
                    let mut tail = owner.stderr.lock().unwrap();
                    tail.extend_from_slice(&buf[..n]);
                    let excess = tail.len().saturating_sub(MAX_MESSAGE);
                    tail.drain(..excess);
                }
            })?;
        thread::Builder::new()
            .name("ssh-askpass".into())
            .spawn(move || {
                while !state.stopped.load(Ordering::Acquire) {
                    let result = listener.accept(pid, |pipe| {
                        if !state.stopped.load(Ordering::Acquire)
                            && answer_request(pipe, &prompts, &state.stopped).is_err()
                        {
                            state.child.lock().unwrap().terminate();
                        }
                    });
                    if result.is_err() {
                        state.child.lock().unwrap().terminate();
                        break;
                    }
                }
            })?;
        Ok((session, stdout, stdin))
    }

    /// May be called while the SFTP worker is blocked in a pipe read.
    pub fn terminate(&self) {
        if !self.state.stopped.swap(true, Ordering::AcqRel) {
            self.state.child.lock().unwrap().terminate();
            // Wake a blocking accept even if no prompt was ever requested.
            let _ = ipc::connect(&self.state.endpoint);
        }
    }

    pub fn exited(&self) -> bool {
        self.state.stopped.load(Ordering::Acquire)
            || !matches!(self.state.child.lock().unwrap().try_wait(), Ok(None))
    }

    pub fn error(&self) -> Option<String> {
        let message = clean_message(&self.state.stderr.lock().unwrap());
        (!message.is_empty()).then_some(message)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.terminate();
    }
}

fn clean_message(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw)
        .trim()
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect()
}

fn read_packet(reader: &mut impl Read, max: usize) -> Result<Vec<u8>> {
    let mut size = [0; 4];
    reader.read_exact(&mut size)?;
    let n = u32::from_be_bytes(size) as usize;
    ensure!(n <= max, "oversized askpass packet");
    let mut bytes = vec![0; n];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn write_packet(writer: &mut impl Write, data: &[u8]) -> Result<()> {
    writer.write_all(&(data.len() as u32).to_be_bytes())?;
    writer.write_all(data)?;
    writer.flush()?;
    Ok(())
}

fn answer_request(
    pipe: &mut (impl Read + Write),
    prompts: &Sender<Prompt>,
    stopped: &AtomicBool,
) -> Result<()> {
    let mut code = [0];
    pipe.read_exact(&mut code)?;
    let kind = match code[0] {
        b'y' => PromptKind::Confirm,
        b's' => PromptKind::Secret,
        b'i' => PromptKind::Info,
        _ => anyhow::bail!("unknown askpass prompt type"),
    };
    let message = clean_message(&read_packet(pipe, MAX_MESSAGE)?);
    let (reply, recv) = mpsc::channel();
    prompts
        .send(Prompt {
            kind,
            message,
            reply,
        })
        .map_err(|_| anyhow::anyhow!("SSH UI closed"))?;
    // The OpenSSH notification child can be stopped at any point, e.g. when
    // the user touches a security key. Its exit must not abort a connection.
    if kind == PromptKind::Info {
        return Ok(());
    }
    let answer = loop {
        ensure!(!stopped.load(Ordering::Acquire), "SSH closed");
        match recv.recv_timeout(Duration::from_millis(200)) {
            Ok(Some(answer)) => break answer,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            _ => anyhow::bail!("SSH prompt cancelled"),
        }
    };
    ensure!(
        kind != PromptKind::Confirm || answer == "yes",
        "SSH confirmation declined"
    );
    ensure!(
        answer.len() <= MAX_ANSWER && !answer.contains(['\n', '\r', '\0']),
        "invalid SSH response"
    );
    write_packet(pipe, answer.as_bytes())?;
    // Don't disconnect a Windows named pipe until its last bytes were read.
    pipe.read_exact(&mut code)?;
    Ok(())
}

fn prompt_type(hint: &str, message: &str) -> u8 {
    // OpenSSH passes "confirm" for permission requests, but its known-host
    // fingerprint prompt only sets RP_ECHO and supplies no askpass hint.
    if hint == "none" {
        b'i'
    } else if hint == "confirm" || message.contains("(yes/no") {
        b'y'
    } else {
        b's'
    }
}

/// Called before starting the UI. Never log the arguments or a reply here.
pub fn run_askpass_if_requested() -> Option<i32> {
    let path = env::var_os(ENDPOINT)?;
    let hint = env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    let prompt = env::args_os().nth(1).unwrap_or_default();
    let message = prompt.to_string_lossy();
    let code = prompt_type(&hint, &message);
    let result = (|| -> Result<()> {
        ensure!(message.len() <= MAX_MESSAGE, "SSH prompt too long");
        let mut pipe = ipc::connect(Path::new(&path))?;
        pipe.write_all(&[code])?;
        write_packet(&mut pipe, message.as_bytes())?;
        if code != b'i' {
            let answer = read_packet(&mut pipe, MAX_ANSWER)?;
            pipe.write_all(&[1])?;
            let mut stdout = io::stdout().lock();
            stdout.write_all(&answer)?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
        }
        Ok(())
    })();
    Some(if result.is_ok() { 0 } else { 1 })
}

#[cfg(test)]
mod tests;
