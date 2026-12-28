use alula_code::constant_ranges;
use std::{fs, path::Path, sync::atomic::AtomicBool};

#[test]
fn java_references_follow_verified_types_and_static_imports() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let dir = root.join("src/main/java/demo");
    fs::create_dir_all(dir.join("app")).unwrap();
    fs::create_dir_all(dir.join("api")).unwrap();
    for (path, code) in [
        (
            "api/Limits",
            "package demo.api; public class Limits {
            public static final int maxRows = 7, minRows = 2;
            public final int perInstance = 1;
            public static int changeable = 8;
            private static final int hidden = 0;
            public static class Nested { public static final int foreign = 5; }
        }",
        ),
        (
            "api/Config",
            "package demo.api; public interface Config { int delay = 1; }",
        ),
        (
            "api/Stage",
            "package demo.api; public enum Stage { Ready, Done; public static final int total = 2; }",
        ),
        (
            "app/Local",
            "package demo.app; class Local { static final int localCap = 3; }",
        ),
        (
            "api/Other",
            "package wrong; public interface Other { int delay = 2; }",
        ),
        (
            "api/Missing",
            "package demo.api; interface Wrong { int delay = 2; }",
        ),
    ] {
        fs::write(dir.join(format!("{path}.java")), code).unwrap();
    }
    let source = r#"package demo.app;
        import demo.api.Limits;
        import demo.api.Config;
        import demo.api.Stage;
        import demo.api.Other;
        import demo.api.Missing;
        import static demo.api.Limits.§maxRows;
        import static demo.api.Limits.changeable;
        import static demo.api.Stage.*;
        class Use {
            int read() {
                int sum = §maxRows + Limits.§minRows + Config.§delay + Local.§localCap;
                int maxRows = 4;
                return sum + maxRows + Stage.§total;
            }
            Stage next() { return Stage.§Ready == §Done ? §Ready : Stage.§Done; }
            int shadow(int maxRows, Obj Limits) { return maxRows + Limits.minRows; }
            int reject(Obj other) {
                return Other.delay + Missing.delay + Limits.perInstance + Limits.hidden
                    + other.maxRows + Limits.foreign + changeable + Limits.changeable;
            }
        }
        class Field { int maxRows; int read() { return maxRows + Limits.§maxRows; } }
    "#;
    let mut pieces = source.split('§');
    let mut text = pieces.next().unwrap().to_owned();
    let mut expected = Vec::new();
    for suffix in pieces {
        let len = suffix.find(|c: char| !c.is_alphanumeric()).unwrap();
        expected.push(text.len()..text.len() + len);
        text.push_str(suffix);
    }
    let path = Path::new("src/main/java/demo/app/Use.java");
    let cancel = AtomicBool::new(false);
    assert_eq!(
        constant_ranges(
            Some(&alula_code::HighlightProject::new(root)),
            path,
            &text,
            &cancel
        )
        .unwrap(),
        expected
    );
    assert!(
        constant_ranges(None, path, &text, &cancel)
            .unwrap()
            .is_empty()
    );
}
