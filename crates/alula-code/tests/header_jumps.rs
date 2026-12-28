use alula_code::{SearchOptions, SymbolIndex, navigation::*};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

#[test]
fn header_prototype_finds_body_by_included_header_not_stem() {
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
    let header = "#ifndef API_H\n#define API_H\nint compute(int count);\n#endif\n";
    let mut files = vec![];
    for (file, text) in [
        ("module/include/api.h", header),
        (
            "module/src/worker.c",
            "#include \"api.h\"\nint compute(int n) { return n; }",
        ),
        (
            "module/src/bad.c",
            "#include \"api.h\"\nint compute(double n) { return 0; }",
        ),
        (
            "module/src/wrong_return.c",
            "#include \"api.h\"\nfloat compute(int n) { return 0; }",
        ),
        ("module/include/api.c", "int compute(int n) { return 5; }"),
        (
            "module/src/caller.c",
            "#include \"../include/api.h\"\nint main() { return compute(3); }",
        ),
        ("other/include/api.h", header),
        (
            "other/src/worker.c",
            "#include \"api.h\"\nint compute(int n) { return n+1; }",
        ),
        (
            "native/include/price.hpp",
            "long price(long);\nlong price(double);\n",
        ),
        (
            "native/impl/different.cc",
            "#include \"../include/price.hpp\"\nlong price(double v) { return 0; }\n",
        ),
        (
            "native/impl/calc.cpp",
            "#include \"../include/price.hpp\"\nlong price(long value) { return value; }\n",
        ),
    ] {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        fs::write(root.join(file), text).unwrap();
        files.push(PathBuf::from(file));
    }
    let cancel = AtomicBool::new(false);
    let mut index = SymbolIndex::open(&root.join(".git/symbols.db")).unwrap();
    index
        .refresh(root, &SearchOptions::default(), &cancel)
        .unwrap();
    for db in [None, Some(&index)] {
        for (file, symbol, want) in [
            ("module/include/api.h", "compute", "module/src/worker.c"),
            ("module/src/caller.c", "compute", "module/src/worker.c"),
            ("native/include/price.hpp", "price", "native/impl/calc.cpp"),
        ] {
            let src = SourceId::project(root, Path::new(file)).unwrap();
            let text = fs::read_to_string(root.join(file)).unwrap();
            let found = resolve_with_files(
                db,
                Query {
                    source: &src,
                    text: &text,
                    offset: text.find(symbol).unwrap(),
                    intent: Intent::Implementations,
                    cancel: &cancel,
                },
                &files,
            )
            .unwrap();
            assert_eq!(found.targets.len(), 1, "{file} {found:?}");
            let at = &found.targets[0];
            assert_eq!(at.source.git_path(), Some(Path::new(want)));
            let body = fs::read_to_string(root.join(want)).unwrap();
            assert_eq!(at.position.offset(&body), body.rfind(symbol));
            assert!(at.verify(&body));
        }
    }
}
