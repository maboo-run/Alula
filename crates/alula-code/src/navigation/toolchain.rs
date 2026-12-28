//! Host rules shared by SDK discovery, server settings and launch. Never run
//! a program to detect it or rely on a project's current directory.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use std::{borrow::Cow, env};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Host {
    Unix,
    Windows,
}
use Host::*;

pub(super) const HOST: Host = if cfg!(windows) { Windows } else { Unix };

pub(super) fn path_dirs() -> impl Iterator<Item = PathBuf> {
    env::var_os("PATH")
        .into_iter()
        .flat_map(|s| env::split_paths(&s).collect::<Vec<_>>())
        .filter(|dir| dir.is_absolute())
}

pub(super) fn env_dir(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

pub(super) fn outside(path: &Path, project: Option<&Path>) -> bool {
    project.is_none_or(|root| {
        !path.starts_with(root)
            && path.canonicalize().is_ok_and(|p| {
                // On Windows canonicalize can add the verbatim path prefix.
                let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
                !p.starts_with(root)
            })
    })
}

impl Host {
    // Preserve POSIX settings and the single-quoted output of the file picker.
    // In hand-entered Windows paths, backslashes are literal except before a
    // double quote. Always hand argv to Command directly.
    pub(super) fn split(self, line: &str) -> Result<Vec<String>> {
        ensure!(!line.contains('\0'), tr("命令不能包含空字符"));
        if self == Unix {
            return Ok(shell_words::split(line)?);
        }
        let mut words = Vec::new();
        let mut word = String::new();
        let mut started = false;
        let mut quote = None;
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                c if quote == Some(c) => quote = None,
                c if quote == Some('\'') => word.push(c),
                '\'' if started && !word.ends_with(['\'', '=']) => word.push(ch),
                '"' | '\'' if quote.is_none() => quote = Some(ch),
                '\\' if quote.is_none() && chars.peek() == Some(&'\'') => {
                    chars.next();
                    word.push('\'');
                }
                '\\' => {
                    let mut n = 1;
                    while chars.next_if_eq(&'\\').is_some() {
                        n += 1;
                    }
                    if chars.peek() == Some(&'"') {
                        word.extend(std::iter::repeat_n('\\', n / 2));
                        if n % 2 == 1 {
                            chars.next();
                            word.push('"');
                        }
                    } else {
                        word.extend(std::iter::repeat_n('\\', n));
                    }
                }
                c if c.is_whitespace() && quote.is_none() => {
                    if started {
                        words.push(std::mem::take(&mut word));
                        started = false;
                    }
                    continue;
                }
                c => word.push(c),
            }
            started = true;
        }
        ensure!(quote.is_none(), tr("命令中的引号不匹配"));
        if started {
            words.push(word);
        }
        Ok(words)
    }

    pub(super) fn name(self, path: &Path) -> Cow<'_, str> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if self == Unix {
            return Cow::Borrowed(name);
        }
        let lower = name.to_ascii_lowercase();
        let name = lower
            .strip_suffix(".exe")
            .or_else(|| lower.strip_suffix(".cmd"))
            .unwrap_or(&lower);
        Cow::Owned(name.into())
    }

    pub(super) fn is_bin(self, path: &Path, python: bool) -> bool {
        if self == Unix {
            return path.ends_with("bin");
        }
        path.file_name().is_some_and(|s| {
            s.eq_ignore_ascii_case("bin") || (python && s.eq_ignore_ascii_case("Scripts"))
        })
    }

    pub(super) fn sdk_root(self, tool: &Path) -> Option<&Path> {
        let dir = tool.parent()?;
        let name = self.name(tool);
        if self.is_bin(dir, name.starts_with("python")) {
            dir.parent()
        } else if self == Windows
            && (name.starts_with("python") || matches!(name.as_ref(), "node" | "php"))
        {
            Some(dir)
        } else {
            None
        }
    }

    pub(super) fn tool(self, root: &Path, name: &str) -> Option<PathBuf> {
        self.tool_file(root, name, |p| self.executable(p))
    }

    pub(super) fn tool_file(
        self,
        root: &Path,
        name: &str,
        accept: impl Fn(&Path) -> bool,
    ) -> Option<PathBuf> {
        let dirs: &[&str] = match self {
            Windows if name.starts_with("python") => &["Scripts", "", "bin"],
            Windows if matches!(name, "node" | "php") => &["", "bin"],
            _ => &["bin"],
        };
        let file = if self == Windows {
            Cow::Owned(format!("{name}.exe"))
        } else {
            Cow::Borrowed(name)
        };
        dirs.iter()
            .map(|dir| root.join(dir).join(file.as_ref()))
            .find(|p| accept(p))
    }

    pub(super) fn executable(self, path: &Path) -> bool {
        #[cfg(all(test, not(windows)))]
        if self == Windows {
            return path.is_absolute()
                && path.is_file()
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        }
        alula_platform::is_executable(path)
    }

    // Only allow the npm shim names for which we resolve a JS entry point.
    // A custom JSON language command must always be a native executable.
    pub(super) fn candidate(self, path: &Path, npm: bool) -> Option<PathBuf> {
        if !path.is_absolute() {
            return None;
        }
        if self == Unix {
            return self.executable(path).then(|| path.to_owned());
        }
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
        {
            return self.executable(path).then(|| path.to_owned());
        }
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("cmd"))
        {
            return (npm && npm_package(&self.name(path)).is_some() && path.is_file())
                .then(|| path.to_owned());
        }
        let mut exe = path.as_os_str().to_owned();
        exe.push(".exe");
        let exe = PathBuf::from(exe);
        if self.executable(&exe) {
            return Some(exe);
        }
        if npm && npm_package(&self.name(path)).is_some() {
            let shim = path.with_extension("cmd");
            if shim.is_file() {
                return Some(shim);
            }
        }
        None
    }

    // Never invoke cmd.exe or interpret a batch file. For npm's standard
    // Windows shims, read the package's bin metadata and run Node directly.
    pub(super) fn npm_script(self, path: &Path, project: Option<&Path>) -> Result<Option<PathBuf>> {
        if self != Windows
            || !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("cmd"))
        {
            return Ok(None);
        }
        let name = self.name(path);
        let package = npm_package(&name).context(tr("请选择可执行文件，不支持批处理脚本"))?;
        let prefix = path
            .parent()
            .context(tr("找不到 npm 安装目录"))?
            .canonicalize()?;
        let dir = prefix
            .join("node_modules")
            .join(package)
            .canonicalize()
            .with_context(|| {
                tf!(
                    "找不到已安装的 npm 包 {package}",
                    "Installed npm package {package} not found"
                )
            })?;
        ensure!(
            dir.starts_with(&prefix) && outside(&dir, project),
            tr("npm 包目录无效或位于项目内")
        );
        let text = crate::read_text(&dir, Path::new("package.json"), 256 * 1024)?;
        let metadata: serde_json::Value = serde_json::from_str(&text)?;
        ensure!(metadata["name"] == package, tr("npm 包名与启动程序不一致"));
        let bin = &metadata["bin"];
        let entry = bin
            .as_str()
            .or_else(|| bin[name.as_ref()].as_str())
            .context(tr("缺少 npm 启动入口"))?;
        let relative = Path::new(entry.strip_prefix("./").unwrap_or(entry));
        ensure!(
            !entry.contains([':', '\\', '\0'])
                && source::safe(relative)
                && matches!(
                    relative.extension().and_then(|ext| ext.to_str()),
                    Some("js" | "cjs" | "mjs")
                ),
            tr("无效的 npm 启动入口")
        );
        let script = dir.join(relative).canonicalize()?;
        ensure!(
            script.is_file() && script.starts_with(&dir) && outside(&script, project),
            tr("npm 启动入口须位于已安装的包内")
        );
        Ok(Some(script))
    }

    pub(super) fn server_dirs(self, go: &GoPaths) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(work) = &go.paths[1] {
            dirs.push(work.join("bin"));
        }
        dirs.extend(path_dirs());
        if let Some(home) = env::home_dir() {
            for sub in [".cargo/bin", ".local/bin", "go/bin", ".npm-global/bin"] {
                dirs.push(home.join(sub));
            }
        }
        if self == Windows {
            if let Some(prefix) = env_dir("APPDATA") {
                dirs.push(prefix.join("npm"));
            }
            if let Some(prefix) = env_dir("ProgramFiles") {
                dirs.extend([prefix.join("nodejs"), prefix.join("LLVM/bin")]);
            }
        } else {
            dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
        }
        dirs
    }

    pub(super) fn find(self, file: &str, go: &GoPaths, npm: bool) -> Result<PathBuf> {
        let path = Path::new(file);
        if path.is_absolute() {
            return self.candidate(path, npm).with_context(|| {
                tf!(
                    "程序不存在或不可执行 {file}",
                    "Missing or non-executable program: {file}"
                )
            });
        }
        ensure!(
            path.file_name() == Some(path.as_os_str()),
            tr("请填写可执行文件的绝对路径")
        );
        self.server_dirs(go)
            .into_iter()
            .find_map(|dir| self.candidate(&dir.join(file), npm))
            .with_context(|| tf!("未找到可执行程序 {file}", "Executable not found: {file}"))
    }
}

pub(super) fn npm_package(name: &str) -> Option<&'static str> {
    match name {
        "intelephense" => Some("intelephense"),
        "typescript-language-server" => Some("typescript-language-server"),
        "pyright-langserver" => Some("pyright"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
