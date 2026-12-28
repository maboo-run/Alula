use alula_code::{navigation::*, *};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

#[test]
fn go_badges_check_method_sets_across_packages_and_revalidate_after_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    assert!(
        Command::new("git")
            .current_dir(root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    let contract = "package api\ntype Sink interface {\n Record(x int) error\n Close()\n}\ntype Missing interface { NotPresent() }";
    let concrete = "package disk\ntype Store struct{}\nfunc (s *Store) Record(x int) error {return nil}\nfunc (s *Store) Other() {}\n";
    let mut files = vec![];
    for (file, text) in [
        ("go.mod", "module example.org/demo\ngo 1.22\n"),
        ("api/api.go", contract),
        ("disk/body.go", concrete),
        ("disk/finish.go", "package disk\nfunc (s *Store) Close() {}"),
        (
            "other/wrong.go",
            "package other\ntype Wrong interface { Record(x string) error }",
        ),
    ] {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        fs::write(root.join(file), text).unwrap();
        files.push(PathBuf::from(file));
    }
    let cancel = AtomicBool::new(false);
    let mut index = SymbolIndex::open(&root.join(".git/s.db")).unwrap();
    index
        .refresh(root, &SearchOptions::default(), &cancel)
        .unwrap();
    let scan = |db: Option<&SymbolIndex>, file: &str, text: &str| {
        go_markers(
            db,
            &SourceId::project(root, Path::new(file)).unwrap(),
            text,
            &files,
            Default::default(),
            8,
            &cancel,
        )
        .unwrap()
    };
    for db in [None, Some(&index)] {
        let up = scan(db, "disk/body.go", concrete);
        assert_eq!(up.len(), 1);
        assert_eq!(up[&2].hint, "实现 Sink.Record");
        assert_eq!(up[&2].position.offset(concrete), concrete.find("Record"));
        let down = scan(db, "api/api.go", contract);
        assert_eq!(down.len(), 3);
        assert!(down[&1].hint.contains("Store"));
        assert!(down[&2].hint.contains("Store.Record"));
    }
    fs::write(
        root.join("disk/finish.go"),
        "package disk\nfunc (s *Store) Close(id int) {}",
    )
    .unwrap();
    assert!(scan(Some(&index), "disk/body.go", concrete).is_empty());
    assert!(scan(Some(&index), "api/api.go", contract).is_empty());
}
