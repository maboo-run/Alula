use super::*;
use std::io::{BufRead, BufReader};
use std::time::Instant;

#[test]
fn host_confirmation_has_no_hint_on_openssh() {
    assert_eq!(prompt_type("", "Password: "), b's');
    assert_eq!(prompt_type("", "Key passphrase: "), b's');
    assert_eq!(prompt_type("none", "Touch security key"), b'i');
    assert_eq!(prompt_type("confirm", "Allow?"), b'y');
    assert_eq!(prompt_type("", "Continue (yes/no/[fingerprint])? "), b'y');
}

#[test]
fn invalid_or_oversized_packet_is_rejected() {
    let data = u32::MAX.to_be_bytes();
    assert!(read_packet(&mut data.as_slice(), MAX_MESSAGE).is_err());
    assert!(read_packet(&mut b"\0\0\0\x03a".as_slice(), MAX_ANSWER).is_err());
}

fn start_fixture(cmd: Command, tx: Sender<Prompt>) -> Result<(Session, ChildStdout, ChildStdin)> {
    let listener = ipc::Listener::new()?;
    let (_, terminal) = ssh_commands(Path::new("ssh"), "demo", None, &listener);
    Session::start(cmd, tx, listener, terminal)
}

fn fake_ssh() -> Command {
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args(["--exact", "ssh::session::tests::fake_child", "--nocapture"])
        .env("ALULA_TEST_SSH_FIXTURE", "1");
    command
}

// Only the OS process private to this test connects to the askpass endpoint.
#[test]
fn fake_child() {
    if env::var_os("ALULA_TEST_SSH_FIXTURE").is_none() {
        return;
    }
    assert_eq!(env::var("SSH_ASKPASS_REQUIRE").unwrap(), "force");
    let path = PathBuf::from(env::var_os(ENDPOINT).unwrap());
    for (kind, text, expected) in [
        (b'y', "Continue?", "yes"),
        (b's', "Password:", "test answer"),
    ] {
        let mut stream = ipc::connect(&path).unwrap();
        stream.write_all(&[kind]).unwrap();
        write_packet(&mut stream, text.as_bytes()).unwrap();
        let data = read_packet(&mut stream, MAX_ANSWER).unwrap();
        assert_eq!(data, expected.as_bytes());
        stream.write_all(&[1]).unwrap();
        drop(stream);
        // Wait for the previous Windows pipe instance to disconnect.
        if kind == b'y' {
            thread::sleep(Duration::from_millis(40));
        }
    }
    eprintln!("test diagnostic");
    println!("authenticated");
    io::stdout().flush().unwrap();
    let mut byte = [0];
    let _ = io::stdin().read_exact(&mut byte);
}

#[test]
fn private_prompt_round_trip_and_termination() {
    let (tx, rx) = mpsc::channel();
    let (session, stdout, _stdin) = start_fixture(fake_ssh(), tx).unwrap();
    let q = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(q.kind, PromptKind::Confirm);
    assert_eq!(q.message, "Continue?");
    q.reply.send(Some("yes".into())).unwrap();
    let p = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(p.kind, PromptKind::Secret);
    p.reply.send(Some("test answer".into())).unwrap();
    assert!(
        BufReader::new(stdout)
            .lines()
            .any(|line| line.unwrap().contains("authenticated"))
    );
    assert!(!session.exited());
    let deadline = Instant::now() + Duration::from_secs(3);
    while session.error().is_none() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(session.error().as_deref(), Some("test diagnostic"));
    session.terminate();
    assert!(session.exited());
    assert!(session.spawn_terminal(16, 80).is_err());
}

#[test]
fn cancelled_confirmation_ends_child() {
    let (tx, rx) = mpsc::channel();
    let (session, _stdout, _stdin) = start_fixture(fake_ssh(), tx).unwrap();
    let prompt = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(prompt.kind, PromptKind::Confirm);
    prompt.reply.send(None).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !session.exited() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(15));
    }
}

#[test]
fn helper_only_runs_for_explicit_askpass_invocation() {
    // Re-enter through the exact public helper used before launching GPUI.
    // The test harness supplies "--exact" as argv[1] in place of the prompt.
    if env::var_os("ALULA_TEST_ASKPASS_HELPER").is_some() {
        std::process::exit(run_askpass_if_requested().unwrap_or(2));
    }
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "ssh::session::tests::helper_only_runs_for_explicit_askpass_invocation",
            "--nocapture",
        ])
        .env("ALULA_TEST_ASKPASS_HELPER", "1");
    let (tx, rx) = mpsc::channel();
    let (_session, mut stdout, _stdin) = start_fixture(command, tx).unwrap();
    let prompt = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(prompt.kind, PromptKind::Secret);
    assert_eq!(prompt.message, "--exact");
    prompt.reply.send(Some("test answer".into())).unwrap();
    let mut response = String::new();
    stdout.read_to_string(&mut response).unwrap();
    assert!(response.ends_with("test answer\n"));
}

#[test]
fn rejects_non_ssh_peer() {
    let listener = ipc::Listener::new().unwrap();
    let peer = ipc::connect(listener.path()).unwrap();
    // No valid process has this group or PID. The server should close the
    // unrelated peer's connection before even parsing its request.
    listener
        .accept(u32::MAX, |_| panic!("unrelated peer accepted"))
        .unwrap();
    drop(peer);
}

#[test]
fn alias_must_not_inject_an_option() {
    let (send, _rx) = mpsc::channel();
    assert!(Session::spawn("-t", send).is_err());
}

#[test]
fn ssh_terminal_runs_the_client_directly_without_sftp_or_shell_flags() {
    let listener = ipc::Listener::new().unwrap();
    let config = Path::new("config with spaces");
    let (sftp, terminal) = ssh_commands(Path::new("ssh"), "demo", Some(config), &listener);
    let args = terminal.get_argv();
    assert_eq!(args[0], sftp.get_program());
    assert!(sftp.get_args().any(|arg| arg == "-s"));
    assert!(sftp.get_args().any(|arg| arg == config));
    assert_eq!(sftp.get_args().last().unwrap(), "sftp");
    assert!(args.ends_with(&["--".into(), "demo".into()]));
    for option in [
        "-tt",
        "-a",
        "-x",
        "-oStrictHostKeyChecking=ask",
        "-oPermitLocalCommand=no",
        "-oRemoteCommand=none",
        "-oClearAllForwardings=yes",
    ] {
        assert!(args.iter().any(|arg| arg == option), "{option}");
    }
    for option in ["-T", "-s", "-l", "-i", "sftp"] {
        assert!(!args.iter().any(|arg| arg == option), "{option}");
    }
    assert_eq!(terminal.get_env("SSH_ASKPASS_REQUIRE").unwrap(), "never");
    #[cfg(windows)]
    {
        assert!(args.iter().any(|arg| arg == config));
        assert!(args.iter().any(|arg| arg == "-oControlPath=none"));
    }
}

#[cfg(unix)]
#[test]
fn same_alias_terminals_only_attach_to_their_own_connection() {
    let first = ipc::Listener::new().unwrap();
    let second = ipc::Listener::new().unwrap();
    let mut sockets = vec![];
    for listener in [&first, &second] {
        let (sftp, terminal) = ssh_commands(Path::new("ssh"), "demo", None, listener);
        let socket = sftp
            .get_args()
            .skip_while(|arg| *arg != "-S")
            .nth(1)
            .unwrap();
        assert_eq!(Path::new(socket).parent(), listener.path().parent());
        assert_ne!(socket, listener.path());
        assert!(sftp.get_args().any(|arg| arg == "-oControlMaster=yes"));
        assert!(sftp.get_args().any(|arg| arg == "-oControlPersist=no"));
        let args = terminal.get_argv();
        assert!(
            args.windows(2)
                .any(|pair| pair[0] == "-S" && pair[1] == socket)
        );
        assert!(
            args.windows(2)
                .any(|pair| pair[0] == "-F" && pair[1] == "none")
        );
        assert!(
            args.iter()
                .any(|arg| arg == "-oProxyCommand=/usr/bin/false")
        );
        sockets.push(socket.to_owned());
    }
    assert_ne!(sockets[0], sockets[1]);
}
