//! Opt-in navigation checks against a trusted, existing checkout. Keep paths and
//! expectations outside the source tree. See docs/development-guide.md.
use alula_code::{list_files, navigation::*};
use std::{
    env, fs,
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires a trusted workspace, local servers and explicit cross-file cases"]
fn workspace_jumps() {
    let root = fs::canonicalize(env::var_os("ALULA_WORKSPACE").unwrap()).unwrap();
    let cases = fs::read_to_string(env::var_os("ALULA_CASES").unwrap()).unwrap();
    let files = list_files(&root, 100_000).unwrap();
    let mut client = lsp::Client::new(Default::default(), 10);
    if let Ok(value) = env::var("ALULA_LIMIT") {
        client = client.with_memory_limit(value.parse().unwrap());
    }
    let expect_limit = env::var("ALULA_EXPECT_LIMIT").is_ok_and(|v| v == "1");
    let started = Instant::now();
    let mut failed = Vec::new();
    let peak = || client.peak_bytes().unwrap_or_default() as f64 / 1048576.;
    let jump = |case: &str| {
        let fields: Vec<_> = case.split('\t').collect();
        let [src, row, name, dst, target_row, ref flags @ ..] = fields[..] else {
            panic!("expected at least five tab-separated fields")
        };
        let (intent, local, offline) = match flags {
            [] => (Intent::Smart, false, false),
            ["document"] => (Intent::Smart, true, false),
            ["implementation"] => (Intent::Implementations, false, false),
            ["offline-implementation"] => (Intent::Implementations, false, true),
            _ => panic!("unexpected workspace case flags {flags:?}"),
        };
        let source = SourceId::project(&root, Path::new(src)).unwrap();
        let dest = root.join(dst);
        let text = source.read(8 * 1024 * 1024).unwrap();
        let expected = fs::read_to_string(&dest).unwrap();
        let line = row.parse::<usize>().unwrap() - 1;
        let start = Position { row: line, byte: 0 }.offset(&text).unwrap();
        let offset = start + text[start..].lines().next().unwrap().find(name).unwrap();
        let start = Instant::now();
        let response = resolve_with_server(
            None,
            Query {
                source: &source,
                text: &text,
                offset,
                intent,
                cancel: &AtomicBool::new(false),
            },
            &files,
            Default::default(),
            (!offline).then_some(&client),
        );
        let elapsed = start.elapsed();
        let ok = response.as_ref().is_ok_and(|r| {
            r.targets.iter().any(|t| {
                let evidence = if offline {
                    !r.truncated && r.server.is_none() && t.evidence != Evidence::Spelling
                } else if local {
                    r.server.is_none() && !r.truncated && t.evidence == Evidence::Document
                } else {
                    (t.evidence == Evidence::LanguageServer) != expect_limit
                };
                evidence
                    && t.source.project_root() == root
                    && t.source.root().join(t.source.path()) == dest
                    && (if dst.starts_with("vendor/") || Path::new(dst).is_absolute() {
                        t.source.git_path().is_none()
                    } else {
                        t.source.git_path() == Some(Path::new(dst))
                    })
                    && t.verify(&expected)
                    && t.position.row + 1 == target_row.parse::<usize>().unwrap()
                    && expected[t.position.offset(&expected).unwrap()..].starts_with(name)
            })
        });
        eprintln!(
            "{:.3}s {src}:{row} {name} -> {dst}:{target_row} hit={ok} time={:.1}ms pid={:?} peak={:.1}MiB {}",
            started.elapsed().as_secs_f64(),
            elapsed.as_secs_f64() * 1000.,
            client.process_id(),
            peak(),
            if offline {
                "Offline".to_owned()
            } else if local {
                "Document".to_owned()
            } else {
                client.status()
            }
        );
        if !ok {
            match response {
                Ok(r) => {
                    eprintln!(
                        "intent {:?} truncated={} targets={}",
                        r.intent,
                        r.truncated,
                        r.targets.len()
                    );
                    for t in r.targets.iter().take(3) {
                        eprintln!(
                            "actual {:?} {}:{}:{}",
                            t.evidence,
                            t.source.path().display(),
                            t.position.row + 1,
                            t.position.byte + 1
                        );
                    }
                }
                Err(e) => eprintln!("error {e}"),
            }
        }
        ok
    };
    let first = cases.lines().next().unwrap();
    let delay = env::var("ALULA_PRELOAD").map_or(0, |s| s.parse::<u64>().unwrap());
    let mut pid = None;
    if delay > 0 {
        let src = SourceId::project(&root, Path::new(first.split_once('\t').unwrap().0)).unwrap();
        client.preload(&src, Default::default(), &Default::default());
        pid = client.process_id();
        assert!(pid.is_some(), "{}", client.status());
        eprintln!(
            "initialized {:?} pid={pid:?} limit={}MiB",
            started.elapsed(),
            client.memory_limit_mib()
        );
        std::thread::sleep(Duration::from_secs(delay).saturating_sub(started.elapsed()));
        eprintln!("before click {:?} peak={:.1}MiB", started.elapsed(), peak());
    }
    if !jump(first) {
        failed.push("first");
    }
    if expect_limit {
        assert!(
            client
                .status()
                .contains(&format!("超过 {} MiB", client.memory_limit_mib())),
            "{}",
            client.status()
        );
        assert!(client.process_id().is_none() && failed.is_empty());
        return;
    }
    let first_pid = client.process_id();
    if pid.is_some() {
        assert_eq!(pid, first_pid);
    }
    if !jump(first) {
        failed.push("repeat");
    }
    for case in cases.lines().skip(1) {
        if !jump(case) {
            failed.push(case);
        }
    }
    let seconds = env::var("ALULA_OBSERVE").map_or(30, |s| s.parse::<u64>().unwrap());
    for sec in (5..=seconds).step_by(5) {
        std::thread::sleep(Duration::from_secs(sec).saturating_sub(started.elapsed()));
        if started.elapsed().as_secs() == sec {
            eprintln!("{sec}s peak={:.1}MiB {}", peak(), client.status());
        }
    }
    if !jump(first) {
        failed.push("late");
    }
    assert_eq!(first_pid, client.process_id());
    assert!(failed.is_empty(), "{failed:?}");
}
