use alula_code::{HighlightProject, binding_highlights, highlight};
use std::{path::Path, sync::atomic::AtomicBool};

fn check(file: &str, marked: &str) {
    let mut parts = marked.split('§');
    let mut text = parts.next().unwrap().to_owned();
    let mut expected = Vec::new();
    for rest in parts {
        let len = rest
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(rest.len());
        expected.push(text.len()..text.len() + len);
        text.push_str(rest);
    }
    let path = Path::new(file);
    let root = tempfile::tempdir().unwrap();
    let project = HighlightProject::new(root.path());
    for spans in [
        highlight(path, &text).unwrap(),
        binding_highlights(Some(&project), path, &text, &AtomicBool::new(false)).unwrap(),
    ] {
        let actual: Vec<_> = spans
            .into_iter()
            .filter(|s| s.kind == "variable.special")
            .map(|s| s.range)
            .collect();
        assert_eq!(actual, expected, "{file}\n{text}");
    }
}

#[test]
fn script_bindings_cover_defaults_destructuring_and_captured_parameters() {
    for file in ["test.js", "test.ts", "test.tsx"] {
        check(
            file,
            r#"const cap = 8;
            function run(§cb, {size: §limit, §step = §limit}, §cap = §step) {
                let out = §cb(§limit + §cap + §step);
                const apply = §x => §cb(§x, {§limit, step: §step});
                { let limit = out; out = limit + obj.limit + §step; }
                return apply(§cap);
            }
            show(cap);
        "#,
        );
    }
    check(
        "view.tsx",
        "const view = (§item: Data, §View: Component, §name?: string) => <§View name={§name}>{§item.name}</§View>;",
    );
    check(
        "callback.ts",
        "const limit = 1; type Call = (§limit: number) => void; function f(§cb: Call) { §cb(limit); }",
    );
}

#[test]
fn python_reassignments_keep_the_parameter_binding_and_exclude_fields() {
    check(
        "a.py",
        r#"class Task:
    def run(§self, §cb, §value: int = 3, *§args, **§kwargs):
        §value = §cb(§value)
        §self.value = §value
        def inner():
            value = 3
            return value + §self.value
        return (lambda §x: §cb(§x, §value, *§args, **§kwargs))(§value)
"#,
    );
    check(
        "defaults.py",
        "LIMIT = 3\ndef run(§LIMIT=LIMIT):\n    return (lambda §x=§LIMIT: §x)() + §LIMIT\n",
    );
    check(
        "loop.py",
        "def read(§items):\n    return [items for items in §items] + §items\n",
    );
}

#[test]
fn rust_let_binds_after_its_initializer() {
    check(
        "a.rs",
        r#"fn run(§value: i32, §f: fn(i32) -> i32) -> i32 {
        let load = |§step| §f(§value + §step);
        { let value = §value + 1; use_it(value); }
        let value = §value + 2;
        load(value)
    }"#,
    );
    check(
        "method.rs",
        "impl Reader { fn run(&§self, §point: Point) -> i32 { §self.point + §point.x } }",
    );
    check(
        "loops.rs",
        "fn run(§items: &[u8]) { for items in §items { emit(items); } emit(§items); }",
    );
}

#[test]
fn java_constructor_method_and_lambda_parameters_are_local() {
    check(
        "A.java",
        r#"class A {
        static final int limit = 7;
        int field;
        A(int §field) { this.field = §field; }
        int read(int §limit, int... §values) {
            return Arrays.stream(§values).map(§v -> §v + §limit).sum() + A.limit;
        }
        int other() { return limit; }
    }"#,
    );
}

#[test]
fn c_pointer_parameters_shadow_constants_but_not_members() {
    check(
        "a.c",
        r#"const int limit = 4;
    int run(const int *§limit, int (*§cb)(int), Item §it) {
        int result = §cb(*§limit) + §it.limit;
        { int limit = 0; result += limit; }
        return result + *§limit;
    }
    int next(void) { return limit; }"#,
    );
    check(
        "prototype.c",
        "const int cap = 3; void log(int §cap); int *run(int *§p, int (*§f)(int §cap)) { §f(cap); return §p; }",
    );
}

#[test]
fn diff_uses_the_binding_on_each_side_of_an_unchanged_line() {
    for (file, text) in [
        (
            "main.go",
            "package p\nconst limit = 4\nfunc run(limit int) int {\n return limit\n}\n",
        ),
        (
            "main.js",
            "const limit = 4;\nfunction run(limit) {\n return limit;\n}\n",
        ),
        (
            "Main.java",
            "class Main { static final int limit = 4;\n int run(int limit) {\n return limit;\n }\n}\n",
        ),
        (
            "main.c",
            "const int limit = 4;\nint run(int limit) {\n return limit;\n}\n",
        ),
    ] {
        let edited = text
            .replacen("limit)", "other)", 1)
            .replace("limit int", "other int");
        let rows =
            alula_code::highlighted_diff(Path::new(file), text, &edited, &AtomicBool::new(false))
                .unwrap();
        let row = rows
            .iter()
            .find(|row| {
                row.old
                    .as_ref()
                    .is_some_and(|line| line.text.contains("return limit"))
            })
            .unwrap();
        for (line, kind) in [
            (row.old.as_ref().unwrap(), "variable.special"),
            (row.new.as_ref().unwrap(), "constant"),
        ] {
            assert!(
                line.highlights
                    .iter()
                    .any(|h| h.kind == kind && &line.text[h.range.clone()] == "limit"),
                "{file} {kind} {line:?}"
            );
        }
    }
}
