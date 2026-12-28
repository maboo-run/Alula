use alula_code::{
    SymbolKind, document_symbols, foldable_blocks, highlight,
    navigation::{OutlineKind, SourceId, outline_items},
};
use std::{path::Path, sync::atomic::AtomicBool};

const IDL: &str = r#"include "shared.thrift"
namespace go sample.rpc
# struct Ignore {}
typedef i64 UserId
enum Status {
  NEW = 1, SENT = 2
}
const Status DEFAULT_STATUS = Status.NEW
struct Request {
  1: required UserId user,
  2: optional map<string, list<shared.Item>> items,
  3: bool urgent = true (hint = "中文")
}
union Choice { 1: Request request }
exception Failure { 1: string message }
service Catalog extends shared.Base {
  /** Query */
  Request lookup(
    1: UserId id, 2: Status filter = DEFAULT_STATUS
  ) throws (1: Failure error)
  oneway void ping()
}
"#;

#[test]
fn thrift_colors_and_folds_follow_syntax() {
    let path = Path::new("sample.thrift");
    let tokens = highlight(path, IDL).unwrap();
    for (word, kind) in [
        ("include", "keyword"),
        ("\"shared.thrift\"", "string"),
        ("namespace", "keyword"),
        ("# struct Ignore {}", "comment"),
        ("typedef", "keyword"),
        ("i64", "type"),
        ("Status", "type"),
        ("NEW", "constant"),
        ("1", "number"),
        ("DEFAULT_STATUS", "constant"),
        ("required", "keyword"),
        ("optional", "keyword"),
        ("map", "type"),
        ("Item", "type"),
        ("items", "property"),
        ("true", "boolean"),
        ("hint", "attribute"),
        ("service", "keyword"),
        ("Base", "type"),
        ("/** Query */", "comment.doc"),
        ("lookup", "function"),
        ("filter", "variable.special"),
        ("throws", "keyword"),
        ("oneway", "keyword"),
    ] {
        let start = IDL.find(word).unwrap();
        assert!(
            tokens
                .iter()
                .any(|t| t.kind == kind && t.range == (start..start + word.len())),
            "{word} -> {kind}: {tokens:?}"
        );
    }
    let cancel = AtomicBool::new(false);
    assert_eq!(
        foldable_blocks(path, IDL, &cancel)
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        [(4, 7), (8, 13), (15, 22), (17, 20)]
    );
    assert!(
        foldable_blocks(
            path,
            "struct Draft {\n1: string title = \"}\"\n// }\n",
            &cancel
        )
        .unwrap()
        .is_empty()
    );
}

#[test]
fn thrift_outline_and_symbols_preserve_declarations_and_ownership() {
    use OutlineKind::*;
    let tmp = tempfile::tempdir().unwrap();
    let path = Path::new("service.thrift");
    let source = SourceId::project(tmp.path(), path).unwrap();
    let cancel = AtomicBool::new(false);
    let outline = outline_items(&source, IDL.to_owned(), &cancel).unwrap();
    assert_eq!(
        outline
            .iter()
            .map(|entry| (entry.label.as_str(), entry.kind, entry.parent))
            .collect::<Vec<_>>(),
        [
            ("UserId", Type, None),
            ("Status", Type, None),
            ("NEW", Constant, Some(1)),
            ("SENT", Constant, Some(1)),
            ("DEFAULT_STATUS", Constant, None),
            ("Request", Struct, None),
            ("user", Field, Some(5)),
            ("items", Field, Some(5)),
            ("urgent", Field, Some(5)),
            ("Choice", Struct, None),
            ("request", Field, Some(9)),
            ("Failure", Struct, None),
            ("message", Field, Some(11)),
            ("Catalog", Interface, None),
            ("lookup(id, filter)", Method, Some(13)),
            ("ping()", Method, Some(13)),
        ]
    );
    let symbols = document_symbols(path, IDL, &cancel).unwrap();
    let definitions: Vec<_> = symbols
        .iter()
        .filter(|sym| sym.kind == SymbolKind::Definition)
        .collect();
    assert_eq!(definitions.len(), outline.len());
    for (entry, sym) in outline.iter().zip(definitions) {
        let pos = entry.target.position;
        assert_eq!((pos.row + 1, pos.byte + 1), (sym.line, sym.column));
        assert!(IDL[pos.offset(IDL).unwrap()..].starts_with(&sym.name));
    }
    for name in ["Base", "Item", "Failure", "NEW", "UserId", "DEFAULT_STATUS"] {
        assert!(
            symbols
                .iter()
                .any(|s| s.kind == SymbolKind::Reference && s.name == name),
            "{name}"
        );
    }
    for name in ["Ignore", "sample", "rpc", "hint", "id", "filter", "error"] {
        assert!(!symbols.iter().any(|s| s.name == name), "{name}");
    }
}
