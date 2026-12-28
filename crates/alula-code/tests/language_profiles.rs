use alula_code::{
    LanguageId, SearchOptions, SymbolIndex, SymbolKind, document_symbols, highlight,
    supports_folding, syntax_profiles,
};
use std::{fs, path::Path, process::Command, sync::atomic::AtomicBool};

// Keep editor registration order, extension aliases and indexing policy independent
// of the registry under test. The first extension also supplies the sample path.
const CASES: &[(&str, &str, &str, bool)] = &[
    (
        "markdown",
        "md markdown mdown mkd mkdn mdwn",
        "# Title\n",
        false,
    ),
    ("yaml", "yaml yml", "answer: 42\n", false),
    ("toml", "toml", "answer = 42\n", false),
    ("bash", "sh bash zsh", "echo \"hello\"\n", false),
    ("html", "html htm", "<p>hello</p>", false),
    (
        "vue",
        "vue",
        "<script setup lang=\"ts\">\nconst Answer = 42\n</script>",
        true,
    ),
    ("css", "css", "p { color: red; }", false),
    ("rust", "rs", "fn Answer() {}", true),
    ("go", "go", "package demo\nfunc Answer() {}", true),
    ("python", "py pyi", "Answer: int = 42\n", true),
    ("java", "java", "class Answer {}", true),
    (
        "c",
        "c h cc cpp cxx hh hpp hxx",
        "int Answer(void) { return 42; }",
        true,
    ),
    (
        "php",
        "php phtml php3 php4 php5 php7 php8 phps",
        "<?php function Answer() {}",
        true,
    ),
    (
        "javascript",
        "js mjs cjs jsx",
        "export const Answer = 42",
        true,
    ),
    (
        "typescript",
        "ts mts cts",
        "export const Answer: number = 42",
        true,
    ),
    ("tsx", "tsx", "export const Answer = () => <p />", true),
    (
        "thrift",
        "thrift thift",
        "struct Answer { 1: i64 id }",
        true,
    ),
    (
        "xml",
        "xml xsd xsl xslt xhtml plist svg pom wsdl resx csproj",
        "<mapper namespace=\"demo\"><select id=\"Answer\"/></mapper>",
        true,
    ),
    ("json", "json jsonc jsonl", "{\"answer\": true}", false),
];

#[test]
fn aliases_select_the_same_editor_parser_and_symbol_policy() {
    let profiles = syntax_profiles();
    assert_eq!(profiles.len(), CASES.len());
    for (profile, &(editor, aliases, text, indexed)) in profiles.iter().zip(CASES) {
        assert_eq!(profile.id.editor(), editor);
        let mut baseline = None;
        for alias in aliases.split_whitespace() {
            let file = format!("示例.{}", alias.to_ascii_uppercase());
            let path = Path::new(&file);
            assert_eq!(LanguageId::detect(path), profile.id, "{file}");
            assert_eq!(supports_folding(path), indexed, "{file}");
            let colors = highlight(path, text).unwrap();
            assert!(!colors.is_empty(), "{file}");
            assert_eq!(
                &colors,
                baseline.get_or_insert_with(|| colors.clone()),
                "{file}"
            );
        }
        for other in profiles {
            let script = |name| matches!(name, "typescript" | "javascript" | "tsx");
            assert_eq!(
                profile.id.compatible(other.id),
                profile.id == other.id || (script(editor) && script(other.id.editor()))
            );
        }
    }
    for file in ["README", ".rs", "no.xyz", "odd.文件", "file."] {
        let path = Path::new(file);
        assert_eq!(LanguageId::detect(path), LanguageId::Text);
        assert!(!supports_folding(path));
        assert!(highlight(path, "fn test() {}").unwrap().is_empty());
    }
}

#[test]
fn index_and_document_definitions_agree_across_languages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("mixed");
    fs::create_dir(&root).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    let cancel = AtomicBool::new(false);
    let mut expected = Vec::new();
    for &(editor, aliases, text, indexed) in CASES {
        let file = format!("sample.{}", aliases.split_whitespace().next().unwrap());
        let path = Path::new(&file);
        fs::write(root.join(path), text).unwrap();
        let definitions: Vec<_> = document_symbols(path, text, &cancel)
            .unwrap()
            .into_iter()
            .filter(|s| s.kind == SymbolKind::Definition && s.name == "Answer")
            .collect();
        assert_eq!(definitions.len(), usize::from(indexed), "{editor}");
        for hit in &definitions {
            assert!(
                text.lines().nth(hit.line - 1).unwrap()[hit.column - 1..].starts_with("Answer")
            );
        }
        expected.extend(definitions);
    }
    let mut index = SymbolIndex::open(&dir.path().join("mixed.sqlite")).unwrap();
    for count in [expected.len(), 0] {
        assert_eq!(
            index
                .refresh(&root, &SearchOptions::default(), &cancel)
                .unwrap()
                .indexed,
            count
        );
        let actual = index
            .find("Answer", Some(SymbolKind::Definition), 100)
            .unwrap();
        assert_eq!(actual.len(), expected.len());
        for hit in &expected {
            assert!(actual.contains(hit), "{hit:?}");
        }
    }
}
