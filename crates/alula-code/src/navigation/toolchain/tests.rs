use super::Host::*;
use std::{fs, path::Path};

#[test]
fn windows_command_preserves_drive_paths_unc_spaces_and_literal_arguments() {
    assert_eq!(
        Windows.split(r"C:\Users\O'Brien\tool.exe --flag").unwrap(),
        [r"C:\Users\O'Brien\tool.exe", "--flag"]
    );
    let words = Windows.split(r#"C:\工具\server.exe --cache "C:\Program Files\Server" "\\host\folder name\a" "" "$HOME" "#).unwrap();
    assert_eq!(
        words,
        [
            r"C:\工具\server.exe",
            "--cache",
            r"C:\Program Files\Server",
            r"\\host\folder name\a",
            "",
            "$HOME"
        ]
    );
    let input = [
        r"C:\Program Files\O'Brien\tool.exe",
        "a b",
        "",
        "a\"b",
        r"C:\last\",
        "&dir",
        "%APPDATA%",
    ];
    assert_eq!(Windows.split(&shell_words::join(input)).unwrap(), input);
    assert!(Windows.split(r#""missing end"#).is_err());
    assert_eq!(
        Unix.split(r#"tool a\ b --flag 'C:\a' """#).unwrap(),
        ["tool", "a b", "--flag", r"C:\a", ""]
    );
}

#[test]
fn windows_tools_use_installed_layouts_and_never_guess_runnable_scripts() {
    assert_eq!(Windows.name(Path::new("GOPLS.EXE")), "gopls");
    assert_eq!(
        Windows.name(Path::new("Pyright-LangServer.CMD")),
        "pyright-langserver"
    );
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    for (dir, name) in [
        ("Go SDK/bin", "go"),
        ("Node JS", "node"),
        ("PHP", "php"),
        ("Python 314", "python"),
        ("venv/Scripts", "python"),
        ("jdk/bin", "java"),
        ("jdk/bin", "javac"),
        ("LLVM/bin", "clang"),
        ("rust/bin", "rustc"),
        ("rust/bin", "cargo"),
    ] {
        let bin = base.join(dir);
        let root = base.join(dir.split('/').next().unwrap());
        fs::create_dir_all(&bin).unwrap();
        let tool = bin.join(format!("{name}.exe"));
        fs::write(&tool, "").unwrap();
        assert_eq!(Windows.tool(&root, name).as_ref(), Some(&tool));
        assert_eq!(Windows.sdk_root(&tool), Some(root.as_path()));
        assert_eq!(
            Windows.candidate(&bin.join(name), false).as_ref(),
            Some(&tool)
        );
    }
    for script in [
        "untrusted.cmd",
        "untrusted.bat",
        "untrusted.ps1",
        "untrusted",
    ] {
        let path = base.join(script);
        fs::write(&path, "").unwrap();
        assert!(Windows.candidate(&path, true).is_none());
    }
    assert!(
        Windows
            .candidate(Path::new("relative/tool.exe"), true)
            .is_none()
    );
}

#[test]
fn windows_npm_shims_use_only_installed_package_entrypoints() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().canonicalize().unwrap().join("user tools");
    let package = bin.join("node_modules/pyright");
    fs::create_dir_all(package.join("lib")).unwrap();
    let shim = bin.join("pyright-langserver.cmd");
    fs::write(&shim, "not a command").unwrap();
    let script = package.join("lib/entry point.js");
    fs::write(&script, "").unwrap();
    let manifest = package.join("package.json");
    assert_eq!(
        Windows
            .candidate(&bin.join("pyright-langserver"), true)
            .as_ref(),
        Some(&shim)
    );
    assert!(Windows.candidate(&shim, false).is_none());
    for json in [
        r#"{"name":"pyright","bin":{"pyright-langserver":"./lib/entry point.js"}}"#,
        r#"{"name":"pyright","bin":"lib/entry point.js"}"#,
    ] {
        fs::write(&manifest, json).unwrap();
        assert_eq!(
            Windows.npm_script(&shim, None).unwrap(),
            Some(script.clone())
        );
        assert!(Windows.npm_script(&shim, Some(&package)).is_err());
    }
    for bad in [
        "../outside.js",
        "lib/not-there.js",
        "lib/entry point.cmd",
        "C:/elsewhere.js",
    ] {
        fs::write(
            &manifest,
            serde_json::json!({"name":"pyright","bin":bad}).to_string(),
        )
        .unwrap();
        assert!(Windows.npm_script(&shim, None).is_err());
    }
    fs::write(
        &manifest,
        r#"{"name":"pyright","bin":"lib/entry point.js"}"#,
    )
    .unwrap();
    fs::write(shim.with_extension("exe"), "").unwrap();
    assert_eq!(
        Windows.candidate(&bin.join("pyright-langserver"), true),
        Some(shim.with_extension("exe"))
    );
    assert!(
        Windows
            .npm_script(&shim.with_extension("exe"), None)
            .unwrap()
            .is_none()
    );
}

#[cfg(unix)]
#[test]
fn windows_npm_excludes_linked_sources_outside_the_installation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let package = root.join("node_modules/intelephense");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"intelephense","bin":"index.js"}"#,
    )
    .unwrap();
    fs::write(root.join("elsewhere.js"), "").unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere.js"), package.join("index.js")).unwrap();
    let path = root.join("intelephense.cmd");
    fs::write(&path, "").unwrap();
    assert!(Windows.npm_script(&path, None).is_err());
}

#[cfg(windows)]
#[test]
fn windows_picker_sdk_and_server_use_the_same_tools_and_argument_boundaries() {
    use super::super::{
        GoPaths, lsp,
        sdk::{self, Kind},
    };
    use std::{env, process::Command};
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap().join("本地工具");
    for (kind, dir, executable) in [
        (Kind::Node, "Node JS", "node.exe"),
        (Kind::Python, "python venv", "Scripts/python.exe"),
        (Kind::Python, "Python314", "python.exe"),
        (Kind::Java, "JDK 21", "bin/javac.exe"),
        (Kind::Php, "PHP", "php.exe"),
        (Kind::Rust, "rust", "bin/rustc.exe"),
        (Kind::C, "LLVM", "bin/clang.exe"),
    ] {
        let root = base.join(dir);
        let file = root.join(executable);
        let bin = file.parent().unwrap();
        fs::create_dir_all(bin).unwrap();
        fs::write(&file, "").unwrap();
        for selected in [&file, &root] {
            let installation = kind
                .detect(&[(kind.key().to_owned(), selected.clone())].into())
                .unwrap();
            assert_eq!(installation.root, root);
            assert_eq!(installation.tool().unwrap(), file);
            let mut cmd = Command::new("never-run");
            installation.configure(&mut cmd).unwrap();
            let path = cmd
                .get_envs()
                .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
                .unwrap()
                .1
                .unwrap();
            assert_eq!(env::split_paths(path).next().as_deref(), Some(bin));
        }
    }
    let go = base.join("Go SDK");
    fs::create_dir_all(go.join("src/runtime")).unwrap();
    fs::create_dir_all(go.join("bin")).unwrap();
    fs::write(go.join("bin/go.exe"), "").unwrap();
    assert_eq!(sdk::go_root(&go.join("bin/go.exe")).unwrap(), go);
    let paths = GoPaths::detect(None, [Some(go), None, None]);
    let gopls = base.join("go server/gopls.exe");
    fs::create_dir_all(gopls.parent().unwrap()).unwrap();
    fs::write(&gopls, "").unwrap();
    let command = lsp::with_executable("", r#"gopls --flag "a b""#, &gopls).unwrap();
    let cfg = Default::default();
    let selected = lsp::program_in("go", &command, &paths, &cfg, None).unwrap();
    assert_eq!(selected.1, ["--flag", "a b"]);
    assert_eq!(
        lsp::inspect("go", &command, &paths, &cfg, None)
            .unwrap()
            .bin,
        selected.0
    );
}
