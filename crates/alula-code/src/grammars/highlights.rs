//! Compose editor and patch highlight queries. Symbol indexing never needs
//! these strings, including for languages that use Tree-sitter tags.
use crate::LanguageId;

// Identical ranges take the first match. Leave generic names until after
// functions, methods, named constants, constructors and JSX tags.
fn ordered_highlights(id: LanguageId, source: &str) -> String {
    use LanguageId::*;
    // Use the host's separate variable.special slot for parameter declarations.
    // The binding pass extends this style to their references.
    let parameters = match id {
        Go => {
            "(parameter_declaration name: (identifier) @variable.special)
               (variadic_parameter_declaration name: (identifier) @variable.special)"
        }
        Python => {
            "(parameters (identifier) @variable.special)
                   (typed_parameter (identifier) @variable.special)
                   (default_parameter name: (identifier) @variable.special)
                   (typed_default_parameter name: (identifier) @variable.special)"
        }
        Java => "(formal_parameter name: (identifier) @variable.special)",
        C => "(parameter_declaration declarator: (identifier) @variable.special)",
        JavaScript => "(formal_parameters (identifier) @variable.special)",
        Php => "(simple_parameter name: (variable_name) @variable.special)",
        _ => "",
    };
    let booleans = match id {
        Go | Java | Python | C | JavaScript | TypeScript | Tsx | Json => {
            "[(true) (false)] @boolean"
        }
        Rust => "(boolean_literal) @boolean",
        Php => "(boolean) @boolean",
        _ => "",
    };
    let docs = match id {
        Java => r#"((block_comment) @comment.doc (#match? @comment.doc "^/[*][*]"))"#,
        JavaScript | TypeScript | Tsx | Php => {
            r#"((comment) @comment.doc (#match? @comment.doc "^/[*][*]"))"#
        }
        Rust => {
            "(line_comment (doc_comment)) @comment.doc
                 (block_comment (doc_comment)) @comment.doc"
        }
        _ => "",
    };
    let marks = match id {
        Go | Java | Python | C | Php | JavaScript | TypeScript | Tsx | Rust => {
            r#"
            ["(" ")" "[" "]" "{" "}"] @punctuation.bracket
            ["," "." ";" ":"] @punctuation.delimiter
            ["+" "-" "*" "/" "=" "==" "!="] @operator
            (escape_sequence) @string.escape
        "#
        }
        Json => r#"["[" "]" "{" "}"] @punctuation.bracket ["," ":"] @punctuation.delimiter"#,
        _ => "",
    };
    let mut patterns = source.lines().collect::<Vec<_>>();
    patterns.sort_by_key(|line| {
        matches!(
            *line,
            "(identifier) @variable"
                | "(field_identifier) @property"
                | "(property_identifier) @property"
        )
    });
    format!(
        "{parameters}\n{booleans}\n{docs}\n{}\n{marks}",
        patterns.join("\n")
    )
    .replace("@variable.parameter", "@variable.special")
}

const CONSTANT: &str = r#"((identifier) @constant (#match? @constant "^_*[A-Z][A-Z0-9_]+$"))"#;

fn script(id: LanguageId) -> String {
    // Several upstream grammars match initial capitals as constructors
    // before checking for constants. Keep JSX tags ahead of both.
    let js = format!(
        "{}\n(lexical_declaration kind: \"const\" (variable_declarator name: (identifier) @constant))",
        tree_sitter_javascript::HIGHLIGHT_QUERY
    );
    // Use the syntax field directly for mixed-case components and HTML tags.
    let jsx = r#"
            (jsx_opening_element name: (identifier) @tag)
            (jsx_self_closing_element name: (identifier) @tag)
            (jsx_closing_element name: (identifier) @tag)
            (jsx_attribute (property_identifier) @attribute)
        "#;
    let ts = tree_sitter_typescript::HIGHLIGHTS_QUERY;

    match id {
        LanguageId::JavaScript => format!("{jsx}\n{CONSTANT}\n{js}"),
        LanguageId::TypeScript => format!("{CONSTANT}\n{ts}\n{js}"),
        _ => format!("{jsx}\n{CONSTANT}\n{ts}\n{js}"),
    }
}

fn yaml() -> String {
    // Specific keys must win over scalar captures for identical ranges.
    let yaml = tree_sitter_yaml::HIGHLIGHTS_QUERY;
    let key = yaml.find("(block_mapping_pair").expect("YAML key query");
    format!("{}\n{}", &yaml[key..], &yaml[..key])
        .replace("@constant.builtin", "@constant")
        .replace("@punctuation.special", "@punctuation")
}

pub(super) fn source(id: LanguageId) -> String {
    use LanguageId::*;
    let source = match id {
        Markdown => r#"
                [(atx_heading) (setext_heading) (fenced_code_block_delimiter)] @keyword
                ; A single heading under construction can lack the final newline.
                (ERROR . [(atx_h1_marker) (atx_h2_marker) (atx_h3_marker)
                          (atx_h4_marker) (atx_h5_marker) (atx_h6_marker)]) @keyword
                [(info_string) (link_label)] @function
                [(indented_code_block) (code_fence_content) (link_destination)] @string
                [(block_quote_marker) (thematic_break) (pipe_table_delimiter_row)] @comment
                [(list_marker_plus) (list_marker_minus) (list_marker_star)
                 (list_marker_dot) (list_marker_parenthesis)] @constant
                [(task_list_marker_checked) (task_list_marker_unchecked)] @boolean
                "#
        .to_owned(),
        Yaml => yaml(),
        Toml => tree_sitter_toml_ng::HIGHLIGHTS_QUERY
            .replace("(pair\n  (bare_key)) @property", "")
            .replace("(bare_key) @type", "(bare_key) @property")
            .replace("(quoted_key) @string", "(quoted_key) @property"),
        Shell => tree_sitter_bash::HIGHLIGHT_QUERY
            .replace("(variable_name) @property", "(variable_name) @variable"),
        Html | Vue => tree_sitter_html::HIGHLIGHTS_QUERY.to_owned(),
        Css => tree_sitter_css::HIGHLIGHTS_QUERY.to_owned(),
        Rust => format!(
            "(const_item name: (identifier) @constant)\n{CONSTANT}\n{}\n(identifier) @variable",
            tree_sitter_rust::HIGHLIGHTS_QUERY
                .replace(
                    "(integer_literal) @constant.builtin",
                    "(integer_literal) @number"
                )
                .replace(
                    "(float_literal) @constant.builtin",
                    "(float_literal) @number"
                )
        ),
        Go => format!(
            "(method_elem name: (field_identifier) @function.method)\n(package_identifier) @type\n(const_spec name: (identifier) @constant)\n{}",
            tree_sitter_go::HIGHLIGHTS_QUERY
        ),
        Python => format!("{CONSTANT}\n{}", tree_sitter_python::HIGHLIGHTS_QUERY),
        Java => format!(
            "(field_declaration (modifiers \"final\") (variable_declarator name: (identifier) @constant))\n{}",
            tree_sitter_java::HIGHLIGHTS_QUERY
        ),
        C => format!(
            "(declaration (type_qualifier \"const\") declarator: (init_declarator declarator: (identifier) @constant))\n{}",
            tree_sitter_c::HIGHLIGHT_QUERY
        ),
        Php => tree_sitter_php::HIGHLIGHTS_QUERY.to_owned(),
        JavaScript | TypeScript | Tsx => script(id),
        Thrift => include_str!("thrift-highlights.scm").to_owned(),
        Xml => tree_sitter_xml::XML_HIGHLIGHT_QUERY
            .replace("@markup.heading", "@keyword")
            .replace("@markup.raw", "@string")
            .replace("@markup.link", "@string.special")
            .replace("@type.builtin", "@type"),
        Json => tree_sitter_json::HIGHLIGHTS_QUERY.to_owned(),
        Text => return String::new(),
    };
    // Normalize capture names in predicates and patterns together.
    ordered_highlights(id, &source)
        .replace("@escape", "@string.escape")
        .replace("@delimiter", "@punctuation.delimiter")
        .replace("@module", "@type")
        .replace("@comment.documentation", "@comment.doc")
        .replace("@string.special.key", "@property")
}
