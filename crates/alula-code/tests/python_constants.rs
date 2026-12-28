use alula_code::constant_ranges;
use std::{fs, path::Path, sync::atomic::AtomicBool};

fn check(root: &Path, marked: &str) {
    let mut parts = marked.split('§');
    let mut text = parts.next().unwrap().to_owned();
    let mut expected = vec![];
    for part in parts {
        let len = part
            .find(|ch: char| ch != '_' && !ch.is_alphanumeric())
            .unwrap_or(part.len());
        expected.push(text.len()..text.len() + len);
        text.push_str(part);
    }
    let path = Path::new("app/main.py");
    let actual = constant_ranges(
        Some(&alula_code::HighlightProject::new(root)),
        path,
        &text,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(actual, expected, "{text}");
    let snapshot = constant_ranges(None, path, &text, &AtomicBool::new(false)).unwrap();
    assert!(
        snapshot.is_empty(),
        "historical snapshots cannot use disk imports"
    );
}

#[test]
fn local_imports_only_highlight_declared_python_constants() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir_all(root.join("app/config")).unwrap();
    fs::write(
        root.join("app/config/values.py"),
        r#"from typing import Final
retryLimit: Final[int] = 3
MAX_WAIT = 2
editable = 4
def helper():
    LOCAL = 1
    return LOCAL
class Other:
    FIELD = 2
"#,
    )
    .unwrap();
    fs::write(
        root.join("app/config/__init__.py"),
        "timeout: typing.Final = 1\n",
    )
    .unwrap();
    check(
        root,
        r#"import config.values as opts
import config.values
from config import §timeout
from config.values import (§retryLimit as §cap, §MAX_WAIT, editable, helper, LOCAL, FIELD)
log(§cap, §MAX_WAIT, §timeout, opts.§retryLimit, config.values.§MAX_WAIT)
log(editable, opts.editable, LOCAL, FIELD, helper(), obj.retryLimit, "MAX_WAIT")
def use(cap, opts, config):
    return cap + opts.retryLimit + config.values.MAX_WAIT + §MAX_WAIT
"#,
    );
    check(
        root,
        r#"from config.values import §retryLimit as §cap
from config.values import editable as cap
import config.values as settings
import unknown as settings
log(cap, settings.retryLimit)
"#,
    );
}

#[test]
fn python_relative_modules_and_stubs_stay_inside_project() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    fs::create_dir_all(root.join("app")).unwrap();
    fs::write(root.join("app/values.pyi"), "amount: typing.Final[int]\n").unwrap();
    fs::write(tmp.path().join("outside.py"), "HIDDEN = 1\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(tmp.path().join("outside.py"), root.join("app/link.py")).unwrap();
    check(
        &root,
        r#"from .values import §amount
from . import values as limits
from ...outside import HIDDEN
import link
log(§amount, limits.§amount, HIDDEN, link.HIDDEN)
"#,
    );
}
