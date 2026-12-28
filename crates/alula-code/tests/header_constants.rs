use alula_code::constant_ranges;
use std::{fs, path::Path, sync::atomic::AtomicBool};

#[test]
fn quoted_headers_expose_only_file_scope_constants() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    fs::create_dir_all(root.join("include")).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("include/config.h"),
        r#"#ifndef CONFIG_H
#define CONFIG_H
#define defaultRows 24
#define twice(n) (n + n)
#include "indirect.h"
static const int retryLimit = 3, step = 2;
extern const unsigned ceiling;
extern const int factors[];
extern const int *indirectValue;
extern const int handler(void);
typedef enum { Ready, Done } Mode;
enum State { Paused } state;
extern int mutableValue;
static inline int run(void) { const int internal = 4; return internal; }
#endif
"#,
    )
    .unwrap();
    fs::write(root.join("include/indirect.h"), "#define indirect 3\n").unwrap();
    fs::write(root.join("src/special.h"), "#define systemOnly 3\n").unwrap();
    fs::write(tmp.path().join("outside.h"), "#define outside 1\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(tmp.path().join("outside.h"), root.join("src/link.h")).unwrap();
    let path = Path::new("src/run.c");
    let text = r#"#ifndef BUILD
#include "../include/config.h"
#include <special.h>
#include "../../outside.h"
#include "link.h"
#endif
int use(int retryLimit) {
    return retryLimit + defaultRows + Ready + ceiling;
}
int other() {
    log(obj.retryLimit, systemOnly, outside, indirect, CONFIG_H, twice(1), internal, mutableValue, indirectValue, handler);
    return retryLimit + step + Done + factors[Paused];
}
"#;
    let cancel = AtomicBool::new(false);
    let ranges = constant_ranges(
        Some(&alula_code::HighlightProject::new(&root)),
        path,
        text,
        &cancel,
    )
    .unwrap();
    let expected = [
        "defaultRows",
        "Ready",
        "ceiling",
        "retryLimit",
        "step",
        "Done",
        "factors",
        "Paused",
    ]
    .map(|name| {
        let start = text.rfind(name).unwrap();
        start..start + name.len()
    });
    assert_eq!(ranges, expected);
    assert!(
        constant_ranges(None, path, text, &cancel)
            .unwrap()
            .is_empty()
    );
}
