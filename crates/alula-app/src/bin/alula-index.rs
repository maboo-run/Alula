//! Short-lived index writer. No application, window, settings or UI runtime.
use std::{
    io::Read,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

fn run() -> anyhow::Result<usize> {
    let args = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let [root, db, git, rest @ ..] = args.as_slice() else {
        anyhow::bail!("expected root, database and git paths")
    };
    let max_file_bytes = match rest {
        [] => alula_code::SearchOptions::default().max_file_bytes,
        [mib] => alula_code::scan_file_bytes(mib.to_string_lossy().parse()?),
        _ => anyhow::bail!("expected an optional file limit in MiB"),
    };
    // The parent owns the only write end. EOF also cancels on abnormal exit.
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_exact(&mut [0]);
        flag.store(true, Ordering::Relaxed);
    });
    let options = alula_code::SearchOptions {
        max_file_bytes,
        git_executable: Some(git.clone()),
        ..Default::default()
    };
    Ok(alula_code::SymbolIndex::open(db)?
        .refresh(root, &options, &cancel)?
        .indexed)
}

pub(crate) fn main() {
    match run() {
        Ok(count) => println!("{count}"),
        Err(error) => {
            eprintln!(
                "{}",
                error.to_string().chars().take(512).collect::<String>()
            );
            std::process::exit(1)
        }
    }
}
