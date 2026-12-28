use alula_platform::is_executable;
use std::{fs, path::Path};

#[test]
fn executable_selection_requires_an_absolute_regular_program() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tool.EXE");
    assert!(!is_executable(Path::new("tool.EXE")));
    assert!(!is_executable(&path));
    assert!(!is_executable(dir.path()));
    fs::write(&path, []).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!is_executable(&path));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(is_executable(&path));
    #[cfg(windows)]
    {
        let script = dir.path().join("tool.cmd");
        fs::rename(path, &script).unwrap();
        assert!(!is_executable(&script));
    }
}
