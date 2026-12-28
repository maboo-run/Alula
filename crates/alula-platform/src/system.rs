use anyhow::{Context, Result, anyhow};
use std::{
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn detect_git() -> Result<PathBuf> {
    find_executable(OsStr::new("git"))
        .or_else(|| fallback_executable(git_fallbacks()))
        .ok_or_else(|| anyhow!("Git executable was not found"))
}

pub fn detect_shell() -> Result<PathBuf> {
    #[cfg(windows)]
    let (variable, names) = ("COMSPEC", &["pwsh", "powershell", "cmd"][..]);
    #[cfg(not(windows))]
    let (variable, names) = ("SHELL", &["zsh", "bash", "sh"][..]);
    env::var_os(variable)
        .as_deref()
        .and_then(find_executable)
        .or_else(|| {
            names
                .iter()
                .find_map(|name| find_executable(OsStr::new(name)))
        })
        .or_else(|| fallback_executable(shell_fallbacks()))
        .ok_or_else(|| anyhow!("no usable shell executable was found"))
}

fn git_fallbacks() -> &'static [&'static str] {
    #[cfg(target_os = "macos")]
    return &[
        "/opt/homebrew/bin/git",
        "/usr/local/bin/git",
        "/usr/bin/git",
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    return &["/usr/local/bin/git", "/usr/bin/git"];
    #[cfg(windows)]
    return &[];
}

fn shell_fallbacks() -> &'static [&'static str] {
    #[cfg(unix)]
    return &["/bin/zsh", "/bin/bash", "/bin/sh"];
    #[cfg(windows)]
    return &[];
}

fn fallback_executable(paths: &[&str]) -> Option<PathBuf> {
    paths
        .iter()
        .find_map(|path| find_executable(OsStr::new(path)))
}

fn find_executable(name: &OsStr) -> Option<PathBuf> {
    let name = Path::new(name);
    if name.components().count() > 1 {
        return executable_at(name.to_owned());
    }
    env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| env::split_paths(&paths).collect::<Vec<_>>())
        .find_map(|dir| executable_at(dir.join(name)))
}

fn executable_at(path: PathBuf) -> Option<PathBuf> {
    #[cfg(windows)]
    let path = if path.extension().is_none() {
        path.with_extension("exe")
    } else {
        path
    };

    let path = std::path::absolute(path).ok()?;
    crate::is_executable(&path).then_some(path)
}

pub fn open_default(path: &Path) -> Result<()> {
    let path = std::path::absolute(path)?;
    #[cfg(target_os = "macos")]
    return launch(Command::new("open").arg(path));
    #[cfg(windows)]
    return open_default_windows(&path);
    #[cfg(all(unix, not(target_os = "macos")))]
    return launch(Command::new("xdg-open").arg(path));
}

pub fn reveal_in_file_manager(path: &Path) -> Result<()> {
    let path = std::path::absolute(path)?;
    #[cfg(target_os = "macos")]
    return launch(Command::new("open").arg("-R").arg(path));
    #[cfg(windows)]
    return {
        let mut argument = std::ffi::OsString::from("/select,");
        argument.push(path);
        launch(Command::new("explorer.exe").arg(argument))
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    return launch(Command::new("xdg-open").arg(path.parent().unwrap_or(&path)));
}

pub fn open_in_editor(path: &Path, editor: Option<&Path>) -> Result<()> {
    let path = std::path::absolute(path)?;
    let editor = editor.map(Path::to_path_buf).or_else(|| {
        env::var_os("VISUAL")
            .or_else(|| env::var_os("EDITOR"))
            .map(PathBuf::from)
    });
    match editor {
        Some(editor) => launch(Command::new(editor).arg(path)),
        None => open_default(&path),
    }
}

fn launch(command: &mut Command) -> Result<()> {
    let program = command.get_program().to_owned();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("launch {}", program.to_string_lossy()))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(windows)]
fn open_default_windows(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let file = path
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect::<Vec<_>>();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err(anyhow!(
            "open {} failed with code {}",
            path.display(),
            result as isize
        ));
    }
    Ok(())
}
