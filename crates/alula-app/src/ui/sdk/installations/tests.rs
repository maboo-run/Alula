use super::{fields, lsp, version};
use std::path::Path;

#[test]
fn installed_sdk_labels_use_local_version_files_only() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for (kind, file, text, expected) in [
        ("go", "VERSION", "go1.23.4\ntime 2024-12-01", "1.23.4"),
        ("java", "release", "JAVA_VERSION=\"21.0.1\"", "21.0.1"),
        ("python", "pyvenv.cfg", "version = 3.12.1", "3.12.1"),
        (
            "node",
            "include/node/node_version.h",
            "#define NODE_MAJOR_VERSION 20\n#define NODE_MINOR_VERSION 9\n#define NODE_PATCH_VERSION 1",
            "20.9.1",
        ),
        (
            "php",
            "include/php/main/php_version.h",
            "#define PHP_VERSION \"8.2.3\"",
            "8.2.3",
        ),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        assert_eq!(version(kind, &root).as_deref(), Some(expected));
        std::fs::write(path, "unknown").unwrap();
        assert!(version(kind, &root).is_none());
    }
    assert_eq!(
        version("rust", Path::new("1.85.0-aarch64-apple-darwin")).as_deref(),
        Some("1.85.0")
    );
    assert!(version("rust", Path::new("stable-aarch64-apple-darwin")).is_none());
    for &(key, _, _) in &lsp::SERVERS {
        assert!(!fields(key).is_empty(), "{key}");
    }
    assert_eq!(fields("vue"), fields("typescript"));
    assert_eq!(fields("vue"), fields("javascript"));
}

fn put(root: &Path, file: &str, value: &str) {
    let path = root.join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, value).unwrap();
}

#[test]
fn java_supports_legacy_major_and_modern_jdk_releases() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (value, expected) in [
        ("1.8.0_502", Some("8u502")),
        ("17", Some("17")),
        ("21.0.3+9-LTS", Some("21.0.3")),
        ("25-ea", Some("25-ea")),
        ("1.8.0_x", None),
        ("21 + script", None),
        ("not-a-release", None),
    ] {
        put(&root, "release", &format!("JAVA_VERSION=\"{value}\"\n"));
        assert_eq!(version("java", &root).as_deref(), expected, "{value}");
    }
}

#[cfg(unix)]
#[test]
fn python_common_prefix_shows_installed_versions_and_respects_active_environment() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("bin")).unwrap();
    for (minor, patch) in [("3.9", "6"), ("3.12", "13")] {
        let base = root.join(format!("Cellar/python@{minor}/Versions/{minor}"));
        let bin = format!("bin/python{minor}");
        put(&base, &bin, "#!/bin/sh\nexit 1\n");
        put(
            &base,
            &format!("include/python{minor}/patchlevel.h"),
            &format!("#define PY_VERSION   \"{minor}.{patch}\"\n"),
        );
        symlink(base.join(&bin), root.join(&bin)).unwrap();
    }
    symlink("missing", root.join("bin/python3.13")).unwrap();
    put(&root, "bin/python3.12-config", "ignore");
    assert_eq!(version("python", &root).as_deref(), Some("3.12.13 / 3.9.6"));
    symlink("python3.9", root.join("bin/python3")).unwrap();
    assert_eq!(version("python", &root).as_deref(), Some("3.9.6"));
    put(&root, "pyvenv.cfg", "version_info = 3.10.17.final.0\n");
    assert_eq!(version("python", &root).as_deref(), Some("3.10.17"));
    put(&root, "pyvenv.cfg", "version = 3.12.4\n");
    assert_eq!(version("python", &root).as_deref(), Some("3.12.4"));
}

#[cfg(unix)]
#[test]
fn symlinked_tools_use_their_own_headers_without_running_them() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let prefix = root.join("prefix");
    let real = root.join("install");
    std::fs::create_dir_all(prefix.join("bin")).unwrap();
    for (key, tool, metadata, data, expected) in [
        (
            "node",
            "node",
            "include/node/node_version.h",
            "#define NODE_MAJOR_VERSION 22\n#define NODE_MINOR_VERSION 22\n#define NODE_PATCH_VERSION 3\n",
            "22.22.3",
        ),
        (
            "php",
            "php",
            "include/php/main/php_version.h",
            "#define  PHP_VERSION  \"8.4.7\"",
            "8.4.7",
        ),
        ("go", "go", "VERSION", "go1.24rc2\ntime date\n", "1.24rc2"),
        (
            "java",
            "javac",
            "release",
            "JAVA_VERSION=\"21.0.5\"",
            "21.0.5",
        ),
    ] {
        let bin = format!("bin/{tool}");
        put(&real, &bin, "#!/bin/sh\ntouch \"$0.ran\"\n");
        std::fs::set_permissions(real.join(&bin), std::fs::Permissions::from_mode(0o755)).unwrap();
        symlink(real.join(&bin), prefix.join(&bin)).unwrap();
        put(&real, metadata, data);
        assert_eq!(version(key, &prefix).as_deref(), Some(expected), "{key}");
        assert!(
            !prefix.join(format!("{bin}.ran")).exists()
                && !real.join(format!("{bin}.ran")).exists()
        );
    }
    put(
        &prefix,
        "include/node/node_version.h",
        "#define NODE_MAJOR_VERSION 12\n#define NODE_MINOR_VERSION 0\n#define NODE_PATCH_VERSION 1",
    );
    assert_eq!(version("node", &prefix).as_deref(), Some("22.22.3"));
}

#[test]
fn c_sdk_and_rust_toolchain_versions_come_from_the_selected_installation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    put(
        &root,
        "SDKSettings.json",
        r#"{"DefaultProperties":{"MACOSX_DEPLOYMENT_TARGET":"11.0"},"CanonicalName":"macosx26.5","Version":"26.5"}"#,
    );
    assert_eq!(version("c", &root).as_deref(), Some("macOS 26.5"));
    put(&root, "SDKSettings.json", "{}");
    put(
        &root,
        "include/clang/Basic/Version.inc",
        "#define CLANG_VERSION_STRING \"18.1.8\"",
    );
    assert_eq!(version("c", &root).as_deref(), Some("Clang 18.1.8"));
    let manifest = "lib/rustlib/multirust-channel-manifest.toml";
    put(
        &root,
        manifest,
        &format!(
            "[pkg.cargo]\nversion = \"0.92.0\"\n{}\n[pkg.rustc]\nversion = \"1.90.0 (abc 2025-09-18)\"\n",
            "#".repeat(100_000)
        ),
    );
    assert_eq!(version("rust", &root).as_deref(), Some("1.90.0"));
    put(
        &root,
        manifest,
        "[pkg.rustc]\n[pkg.rustfmt]\nversion = \"9.9.9\"",
    );
    assert_eq!(version("rust", &root), None);
}

#[test]
fn malformed_or_oversized_metadata_is_never_shown() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    for value in [
        "go1..2",
        "go.12",
        "go1.21+<html>",
        "go1.2beta-",
        "go1.2\0",
        "go1.23注释",
    ] {
        put(&root, "VERSION", value);
        assert_eq!(version("go", &root), None, "{value}");
    }
    put(
        &root,
        "pyvenv.cfg",
        &format!("version = 3.11.2\n{}", " ".repeat(70_000)),
    );
    assert_eq!(version("python", &root), None);
}

#[cfg(unix)]
#[test]
fn python_file_version_overrides_other_interpreters_in_the_same_directory() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for (minor, patch) in [("3.11", "15"), ("3.12", "13")] {
        let file = format!("bin/python{minor}");
        put(&root, &file, "#!/bin/sh\nexit 1\n");
        std::fs::set_permissions(root.join(file), std::fs::Permissions::from_mode(0o755)).unwrap();
        put(
            &root,
            &format!("include/python{minor}/patchlevel.h"),
            &format!("#define PY_VERSION \"{minor}.{patch}\""),
        );
    }
    symlink("python3.11", root.join("bin/python3")).unwrap();
    let selected = super::Kind::Python
        .detect(&[("python".into(), root.join("bin/python3.12"))].into())
        .unwrap();
    assert_eq!(
        super::versions::installed(&selected).as_deref(),
        Some("3.12.13")
    );
}
