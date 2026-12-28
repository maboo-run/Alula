use std::path::Path;

/// Parse headings using the same dialect as live rendering and previews.
pub fn markdown_options() -> markdown::ParseOptions {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.frontmatter = true;
    options.constructs.math_flow = true;
    options.constructs.math_text = true;
    options
}

use crate::grammars::{
    Grammar,
    Symbols::{self, *},
};
use std::sync::LazyLock;

// One declaration per editor language. Generate both directions without a
// linear extension search or a second registry. Text is the parser-free fallback.
macro_rules! languages {
    ($($id:ident, $name:literal, [$($ext:literal),+], $parser:expr, $symbols:expr;)+) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
        pub enum LanguageId { $($id,)+ Text }

        impl LanguageId {
            // Order is also used by the editor's color settings.
            pub(crate) const REGISTERED: &'static [Self] = &[$(Self::$id,)+];

            pub fn editor(self) -> &'static str {
                match self {
                    $(Self::$id => $name,)+
                    Self::Text => "text",
                }
            }

            fn from_extension(ext: &str) -> Self {
                match ext {
                    $($($ext)|+ => Self::$id,)+
                    _ => Self::Text,
                }
            }

            pub(crate) fn grammar(self) -> Option<&'static Grammar> {
                match self {
                    $(Self::$id => {
                        static GRAMMAR: LazyLock<Grammar> = LazyLock::new(||
                            Grammar::new(LanguageId::$id, $parser.into(), $symbols));
                        Some(&GRAMMAR)
                    })+
                    Self::Text => None,
                }
            }
        }
    };
}

const TS_TAGS: Symbols = Tags(&[
    tree_sitter_javascript::TAGS_QUERY,
    tree_sitter_typescript::TAGS_QUERY,
]);

languages! {
    Markdown, "markdown", ["md", "markdown", "mdown", "mkd", "mkdn", "mdwn"], tree_sitter_md::LANGUAGE, HighlightOnly;
    Yaml, "yaml", ["yaml", "yml"], tree_sitter_yaml::LANGUAGE, HighlightOnly;
    Toml, "toml", ["toml"], tree_sitter_toml_ng::LANGUAGE, HighlightOnly;
    Shell, "bash", ["sh", "bash", "zsh"], tree_sitter_bash::LANGUAGE, HighlightOnly;
    Html, "html", ["html", "htm"], tree_sitter_html::LANGUAGE, HighlightOnly;
    Vue, "vue", ["vue"], tree_sitter_html::LANGUAGE, Component;
    Css, "css", ["css"], tree_sitter_css::LANGUAGE, HighlightOnly;
    Rust, "rust", ["rs"], tree_sitter_rust::LANGUAGE, Tags(&[tree_sitter_rust::TAGS_QUERY]);
    Go, "go", ["go"], tree_sitter_go::LANGUAGE, Tags(&[tree_sitter_go::TAGS_QUERY]);
    Python, "python", ["py", "pyi"], tree_sitter_python::LANGUAGE, Tags(&[tree_sitter_python::TAGS_QUERY]);
    Java, "java", ["java"], tree_sitter_java::LANGUAGE, Tags(&[tree_sitter_java::TAGS_QUERY]);
    // C-compatible functions in C++ files use the C parser.
    C, "c", ["c", "h", "cc", "cpp", "cxx", "hh", "hpp", "hxx"], tree_sitter_c::LANGUAGE, Tags(&[tree_sitter_c::TAGS_QUERY]);
    Php, "php", ["php", "phtml", "php3", "php4", "php5", "php7", "php8", "phps"],
        tree_sitter_php::LANGUAGE_PHP, Tags(&[tree_sitter_php::TAGS_QUERY]);
    JavaScript, "javascript", ["js", "mjs", "cjs", "jsx"], tree_sitter_javascript::LANGUAGE, Tags(&[tree_sitter_javascript::TAGS_QUERY]);
    TypeScript, "typescript", ["ts", "mts", "cts"], tree_sitter_typescript::LANGUAGE_TYPESCRIPT, TS_TAGS;
    Tsx, "tsx", ["tsx"], tree_sitter_typescript::LANGUAGE_TSX, TS_TAGS;
    Thrift, "thrift", ["thrift", "thift"], arborium_thrift::language(), Tags(&[include_str!("grammars/thrift-tags.scm")]);
    Xml, "xml", ["xml", "xsd", "xsl", "xslt", "xhtml", "plist", "svg", "pom", "wsdl", "resx", "csproj"],
        tree_sitter_xml::LANGUAGE_XML, Mapper;
    Json, "json", ["json", "jsonc", "jsonl"], tree_sitter_json::LANGUAGE, HighlightOnly;
}

impl LanguageId {
    pub fn detect(path: &Path) -> Self {
        let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
            return Self::Text;
        };
        if ext.bytes().any(|b| b.is_ascii_uppercase()) {
            Self::from_extension(&ext.to_ascii_lowercase())
        } else {
            Self::from_extension(ext)
        }
    }

    pub fn compatible(self, other: Self) -> bool {
        use LanguageId::*;
        self == other
            || matches!(
                (self, other),
                (JavaScript | TypeScript | Tsx, JavaScript | TypeScript | Tsx)
            )
    }
}
