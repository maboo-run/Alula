//! Inspect user installations without running a shell, server or package manager.
//! Both Settings and navigation call this, including after an SDK is removed.
use super::*;
use alula_platform::i18n::tr;
use alula_platform::tf;
use sdk::Kind;
use toolchain::outside;

#[derive(Debug)]
pub(super) struct Unavailable {
    pub caption: &'static str,
    detail: String,
}
impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}
impl std::error::Error for Unavailable {}

fn missing(caption: &'static str, detail: impl Into<String>) -> anyhow::Error {
    Unavailable {
        caption,
        detail: detail.into(),
    }
    .into()
}

fn install_hint(lang: &str) -> &'static str {
    match lang {
        "php" => tr("请安装 Node.js，再运行 npm install -g intelephense"),
        "python" => tr("请安装 Node.js，再运行 npm install -g pyright"),
        "typescript" | "javascript" | "vue" => {
            tr("请安装 Node.js，再运行 npm install -g typescript typescript-language-server")
        }
        "go" => tr("请安装 Go SDK 和 gopls"),
        "rust" => tr("请安装 Rust 工具链，再运行 rustup component add rust-analyzer"),
        "java" => tr("请安装 JDK 21 或更高版本和 JDT LS"),
        "c" => tr("请安装 clangd 或 Xcode 命令行工具"),
        _ => tr("请安装对应服务并检查命令路径"),
    }
}

pub struct Program {
    // Settings display the selected launcher even when an npm shim is
    // translated to an explicit Node executable and script at launch.
    pub bin: PathBuf,
    args: Vec<String>,
    node_script: Option<(PathBuf, PathBuf)>,
    pub(super) runtime: Option<sdk::Installation>,
}

impl Program {
    pub(super) fn command(&self) -> Command {
        let mut command = if let Some((node, script)) = &self.node_script {
            let mut command = Command::new(node);
            command.arg(script);
            command
        } else {
            Command::new(&self.bin)
        };
        command.args(&self.args);
        command
    }
}

fn available(path: &Path, project: Option<&Path>) -> bool {
    HOST.executable(path) && outside(path, project)
}

fn interpreter(bin: &Path) -> Option<String> {
    let mut line = String::new();
    BufReader::new(std::fs::File::open(bin).ok()?.take(512))
        .read_line(&mut line)
        .ok()?;
    let mut words = line.strip_prefix("#!")?.split_whitespace();
    let first = words.next()?;
    Some(
        if first == "/usr/bin/env" {
            words.find(|word| !word.starts_with('-'))?
        } else {
            first
        }
        .to_owned(),
    )
}

fn check_java(java: &Path, project: Option<&Path>) -> Result<()> {
    let hint = tr("请安装 JDK 21 或更高版本，在「语言与工具链 → Java」指定安装目录");
    if !available(java, project) {
        return Err(missing(
            tr("缺少 Java"),
            tf!(
                "JDT LS 找不到可用的 java。{hint}",
                "JDT LS couldn’t find a usable java executable. {hint}"
            ),
        ));
    }
    let release = java
        .parent()
        .and_then(Path::parent)
        .map(|root| root.join("release"));
    if let Some(file) = release.filter(|p| {
        p.metadata().is_ok_and(|m| m.is_file() && m.len() <= 65536) && outside(p, project)
    }) && let Ok(text) = std::fs::read_to_string(file)
        && let Some(version) = text.lines().find_map(|l| l.strip_prefix("JAVA_VERSION="))
        && let Some(major) = version
            .trim_matches('"')
            .split('.')
            .next()
            .and_then(|s| s.parse::<u32>().ok())
        && major < 21
    {
        return Err(missing(
            tr("Java 版本过低"),
            tf!(
                "JDT LS 检测到 Java {version}。{hint}",
                "JDT LS detected Java {version}. {hint}"
            ),
        ));
    }
    Ok(())
}

/// Resolve a built-in command and check only dependencies required by this
/// launcher. An alternative native server need not use the default runtime.
pub fn inspect(
    lang: &str,
    command: &str,
    go: &GoPaths,
    roots: &BTreeMap<String, PathBuf>,
    project: Option<&Path>,
) -> Result<Program> {
    let (file, args) = command_words(command)?;
    let detect_node = || {
        Kind::Node
            .detect(roots)
            .filter(|sdk| sdk.tool().is_some_and(|p| outside(&p, project)))
    };
    let npm = npm_language(lang);
    let mut runtime = npm.then(detect_node).flatten();
    let bin = server_file(&file, go, || {
        runtime.as_ref().and_then(sdk::Installation::tool)
    })
    .map_err(|err| {
        let hint = if Path::new(&file).is_absolute() {
            tr("请重新选择可执行文件或恢复自动识别")
        } else {
            install_hint(lang)
        };
        missing(tr("LSP 不可用"), tf!("{err}。{hint}", "{err}. {hint}"))
    })?;
    ensure!(outside(&bin, project), tr("不自动执行项目目录内的程序"));
    let script = HOST.npm_script(&bin, project)?;
    let name = HOST.name(&bin);
    let name = name.as_ref();
    let launcher = if cfg!(windows) {
        None
    } else {
        interpreter(&bin)
    };
    let interpreter = launcher.as_deref().map(Path::new);
    if interpreter
        .and_then(Path::file_name)
        .is_some_and(|v| v == "node")
        || script.is_some()
        || (!cfg!(windows) && launcher.is_none() && toolchain::npm_package(name).is_some())
    {
        let usable = match interpreter {
            Some(path) if path.is_absolute() => available(path, project),
            _ => {
                if !npm {
                    runtime = detect_node();
                }
                runtime.is_some()
            }
        };
        if !usable {
            let reason = if interpreter.is_some_and(Path::is_absolute) {
                tr("启动脚本指定的 Node.js 路径不可用，请修复该路径或重装语言服务器")
            } else if roots.contains_key("node") {
                tr("指定的 Node.js 路径不可用")
            } else {
                tr("未找到 Node.js")
            };
            return Err(missing(
                tr("缺少 Node.js"),
                tf!(
                    "{name} 无法启动，{reason}。请安装 Node.js，或在「语言与工具链」中展开 Vue、JavaScript 或 TypeScript，选择 Node.js 安装目录",
                    "{name} couldn’t start: {reason}. Install Node.js or choose its folder under Vue, JavaScript or TypeScript in Languages & Tools"
                ),
            ));
        }
    }
    if let Some(path) = interpreter.filter(|p| p.file_name().is_some_and(|v| v == "python3")) {
        let usable = if path.is_absolute() {
            available(path, project)
        } else {
            runtime = Kind::Python.detect(roots).filter(|sdk| {
                HOST.tool(&sdk.root, "python3")
                    .is_some_and(|p| outside(&p, project))
            });
            runtime.is_some()
        };
        if !usable {
            return Err(missing(
                tr("缺少 Python 3"),
                tf!(
                    "{name} 启动脚本找不到 Python 3。请安装 Python 3，并检查脚本中的解释器路径或「语言与工具链 → Python」",
                    "{name} startup script can’t find Python 3. Install Python 3 and check the script interpreter or Languages & Tools → Python"
                ),
            ));
        }
    }
    match name {
        "gopls" if launcher.is_none() => {
            if !go.paths[0]
                .as_ref()
                .and_then(|root| HOST.tool(root, "go"))
                .is_some_and(|p| outside(&p, project))
            {
                return Err(missing(
                    tr("缺少 Go SDK"),
                    tr("gopls 找不到 go。请安装 Go SDK，在「语言与工具链 → Go」指定 GOROOT"),
                ));
            }
        }
        "rust-analyzer" if launcher.is_none() => {
            if !Kind::Rust.detect(roots).is_some_and(|s| {
                ["rustc", "cargo"].iter().all(|tool| {
                    HOST.tool(&s.root, tool)
                        .is_some_and(|p| outside(&p, project))
                })
            }) {
                return Err(missing(
                    tr("缺少 Rust 工具链"),
                    tr(
                        "rust-analyzer 需要 rustc 和 Cargo。请安装 Rust 工具链，在「语言与工具链 → Rust」选择工具链目录",
                    ),
                ));
            }
        }
        "jdtls" => {
            let java = args.iter().enumerate().find_map(|(i, arg)| {
                arg.strip_prefix("--java-executable=").or_else(|| {
                    (arg == "--java-executable")
                        .then(|| args.get(i + 1).map(String::as_str))
                        .flatten()
                })
            });
            if let Some(java) = java {
                check_java(Path::new(java), project)?;
            } else if launcher.is_none() || bin.canonicalize()?.with_file_name("jdtls.py").is_file()
            {
                let sdk = Kind::Java
                    .detect(roots)
                    .ok_or_else(|| missing(tr("缺少 Java"), tr("JDT LS 找不到 Java。请安装 JDK 21 或更高版本，在「语言与工具链 → Java」指定安装目录")))?;
                let java = HOST.tool(&sdk.root, "java").ok_or_else(|| {
                    missing(
                        tr("缺少 Java"),
                        tr("JDT LS 找不到 java，请检查 JDK 安装目录"),
                    )
                })?;
                check_java(&java, project)?;
            }
        }
        #[cfg(target_os = "macos")]
        "clangd" if bin == Path::new("/usr/bin/clangd") => {
            let developer = std::env::var_os("DEVELOPER_DIR").map(PathBuf::from);
            if !developer
                .into_iter()
                .chain([
                    "/Library/Developer/CommandLineTools".into(),
                    "/Applications/Xcode.app/Contents/Developer".into(),
                ])
                .any(|d| {
                    [
                        "usr/bin/clangd",
                        "Toolchains/XcodeDefault.xctoolchain/usr/bin/clangd",
                    ]
                    .iter()
                    .any(|rel| available(&d.join(rel), project))
                })
            {
                return Err(missing(
                    tr("缺少 clangd"),
                    tr(
                        "系统 clangd 启动器找不到开发工具。请安装 Xcode 命令行工具，或手动指定 clangd",
                    ),
                ));
            }
        }
        _ => {}
    }
    let node_script = if let Some(script) = script {
        let node = runtime
            .as_ref()
            .and_then(sdk::Installation::tool)
            .filter(|p| available(p, project))
            .context(tr("无法启动 npm 语言服务，请检查 Node.js 安装目录"))?;
        Some((node, script))
    } else {
        None
    };
    Ok(Program {
        bin,
        args,
        runtime,
        node_script,
    })
}

#[test]
fn node_scripts_are_passed_to_the_runtime_as_literal_arguments() {
    let node = PathBuf::from(r"C:\Program Files\nodejs\node.exe");
    let script = PathBuf::from(r"C:\npm & tools\node_modules\pyright\langserver.index.js");
    let args = vec![
        "--stdio".to_owned(),
        "a & b".into(),
        "%APPDATA%".into(),
        "".into(),
    ];
    let program = Program {
        bin: PathBuf::from(r"C:\npm & tools\pyright-langserver.cmd"),
        args: args.clone(),
        node_script: Some((node.clone(), script.clone())),
        runtime: None,
    };
    let cmd = program.command();
    assert_eq!(cmd.get_program(), node.as_os_str());
    let mut actual = cmd.get_args();
    assert_eq!(actual.next(), Some(script.as_os_str()));
    assert!(actual.eq(args.iter().map(std::ffi::OsStr::new)));
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    #[test]
    fn picked_node_runtime_and_settings_resolve_the_same_unlisted_server() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let bin = root.join("node sdk/bin");
        fs::create_dir_all(&bin).unwrap();
        for name in ["node", "local-server-test"] {
            fs::write(bin.join(name), "#!/usr/bin/env node\n").unwrap();
            fs::set_permissions(bin.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let roots = [("node".into(), root.join("node sdk"))].into();
        let command = "local-server-test --stdio";
        let go = GoPaths::default();
        let actual = inspect("typescript", command, &go, &roots, None).unwrap();
        let picked = program_in("typescript", command, &go, &roots, None).unwrap();
        assert_eq!(actual.bin, picked.0);
        assert_eq!(actual.args, picked.1);
        assert!(program_in("typescript", command, &go, &roots, Some(&root)).is_err());
        assert!(inspect("typescript", command, &go, &roots, Some(&root)).is_err());
    }

    #[test]
    fn absent_server_and_missing_runtime_are_distinct_for_all_presets() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let roots = ["node", "java", "rust"]
            .map(|key| (key.to_string(), root.join(key)))
            .into();
        let go = GoPaths::default();
        for (lang, _, default) in SERVERS {
            let name = default.split_whitespace().next().unwrap();
            let bin = root.join(name);
            let command = shell_words::join([bin.to_str().unwrap()]);
            let check = || inspect(lang, &command, &go, &roots, None);
            let err = check().err().unwrap().to_string();
            assert!(err.contains(name) && err.contains("重新选择"), "{err}");
            if !bin.exists() {
                symlink("/usr/bin/true", &bin).unwrap();
            }
            let expected = match lang {
                "go" => "Go SDK",
                "rust" => "Cargo",
                "java" => "JDK",
                "c" => {
                    assert!(check().is_ok());
                    continue;
                }
                _ => "Node.js",
            };
            let failure = check().err().unwrap();
            assert!(failure.is::<Unavailable>(), "{failure}");
            let err = failure.to_string();
            assert!(err.contains(expected) && err.contains("安装"), "{err}");
            assert!(err.contains("语言与工具链"), "{err}");
            fs::remove_file(bin).unwrap();
        }
    }

    #[test]
    fn jdtls_reports_missing_python_before_launching_a_script() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let tool = root.join("jdtls");
        fs::write(&tool, "#!/missing/python3\n").unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        let cmd = shell_words::join([tool.to_str().unwrap()]);
        let err = inspect("java", &cmd, &GoPaths::default(), &BTreeMap::new(), None)
            .err()
            .unwrap();
        assert!(
            err.is::<Unavailable>() && err.to_string().contains("Python 3"),
            "{err}"
        );
    }

    #[test]
    fn renamed_node_launcher_and_standalone_replacement_use_their_own_requirements() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let tool = root.join("custom php");
        let cmd = shell_words::join([tool.to_str().unwrap()]);
        let roots = [("node".into(), root.join("missing"))].into();
        let check = || inspect("php", &cmd, &GoPaths::default(), &roots, None);
        fs::write(&tool, "#!/usr/bin/env node\n").unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(check().err().unwrap().to_string().contains("Node.js"));
        fs::write(&tool, "#!/bin/sh\nexit 0\n").unwrap();
        assert!(check().is_ok());
    }

    #[test]
    fn jdtls_requires_a_compatible_local_vm_and_respects_explicit_java() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let bin = root.join("bin");
        fs::create_dir(&bin).unwrap();
        for name in ["java", "javac", "jdtls"] {
            symlink("/usr/bin/true", bin.join(name)).unwrap();
        }
        let roots = [("java".into(), root.clone())].into();
        let check = |cmd: &str| inspect("java", cmd, &GoPaths::default(), &roots, None);
        let cmd = shell_words::join([bin.join("jdtls").to_str().unwrap()]);
        fs::write(root.join("release"), "JAVA_VERSION=\"17.0.1\"").unwrap();
        assert!(check(&cmd).err().unwrap().to_string().contains("17.0.1"));
        fs::write(root.join("release"), "JAVA_VERSION=\"21.0.1\"").unwrap();
        assert!(check(&cmd).is_ok());
        assert!(check(&format!("{cmd} --java-executable=/missing/java")).is_err());
    }
}
