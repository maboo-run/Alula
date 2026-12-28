//! Resolve constants and parameters against the active buffer. Project files can also
//! use direct imports. Other snapshots only use their own syntax tree.
mod ecma;
mod headers;
mod java;
mod php_parameters;
mod python;
mod rust;
mod shell;
mod shell_parameters;

use crate::{
    LanguageId::{self, *},
    files::check_cancel,
};
use anyhow::Result;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::AtomicBool,
};
use tree_sitter::Node;

#[derive(Default)]
pub(crate) struct Bindings {
    pub parameters: Vec<Range<usize>>,
    pub constants: Vec<Range<usize>>,
}

#[derive(Default)]
struct Imports {
    names: HashSet<String>,
    namespaces: HashMap<String, Rc<HashSet<String>>>,
    ranges: Vec<Range<usize>>,
}

type Exports = Rc<HashSet<String>>;

/// Bounded per-buffer cache, including misses so repeated imports don't keep
/// hitting the filesystem. Every dependency goes through the project reader.
struct Modules<'a> {
    root: &'a Path,
    path: &'a Path,
    cancel: &'a AtomicBool,
    remaining: usize,
    files: HashMap<PathBuf, Option<Exports>>,
}

impl Modules<'_> {
    fn read(
        &mut self,
        file: &Path,
        extract: impl FnOnce(Node<'_>, &str) -> HashSet<String>,
    ) -> Result<Option<Exports>> {
        check_cancel(self.cancel)?;
        if let Some(known) = self.files.get(file) {
            return Ok(known.clone());
        }
        if file == self.path
            || self.files.len() >= 256
            || self.remaining == 0
            || file.as_os_str().len() > 4096
        {
            return Ok(None);
        }
        let exports = crate::read_text(self.root, file, self.remaining.min(2 * 1024 * 1024))
            .ok()
            .and_then(|text| {
                self.remaining -= text.len();
                let parsed = crate::syntax::parse_source(file, &text, self.cancel).ok()?;
                Some(Rc::new(extract(parsed.root_node(), &text)))
            });
        self.files.insert(file.to_owned(), exports.clone());
        Ok(exports)
    }
}

pub(crate) fn bindings(
    project: Option<&Path>,
    path: &Path,
    tree: Node<'_>,
    text: &str,
    cancel: &AtomicBool,
) -> Result<Bindings> {
    check_cancel(cancel)?;
    let lang = LanguageId::detect(path);
    let Some(root) = project else {
        return Ok(resolve(lang, tree, text, Imports::default()));
    };
    let mut loader = Modules {
        root,
        path,
        cancel,
        remaining: crate::syntax::MAX_SOURCE_BYTES,
        files: HashMap::new(),
    };
    let imports = match lang {
        JavaScript | TypeScript | Tsx => ecma::imports(&mut loader, tree, text)?,
        Rust => rust::imports(&mut loader, tree, text)?,
        Python => python::imports(&mut loader, tree, text)?,
        Java => java::imports(&mut loader, tree, text)?,
        C => headers::imports(&mut loader, tree, text)?,
        _ => Imports::default(),
    };
    check_cancel(cancel)?;
    Ok(resolve(lang, tree, text, imports))
}

#[derive(Clone, Copy)]
enum Role<'a> {
    Binding(bool),
    Shadow(usize),
    Parameter,
    Constant,
    Read,
    Callee,
    Member(&'a str),
    Skip,
}

fn has_child(n: Node<'_>, kind: &str) -> bool {
    n.children(&mut n.walk()).any(|child| child.kind() == kind)
}

fn function(kind: &str) -> bool {
    matches!(
        kind,
        "function_declaration"
            | "function_expression"
            | "arrow_function"
            | "generator_function"
            | "generator_function_declaration"
            | "method_definition"
            | "method_declaration"
            | "constructor_declaration"
            | "lambda_expression"
            | "function_definition"
            | "lambda"
            | "function_item"
            | "closure_expression"
    )
}

fn scope(lang: LanguageId, kind: &str) -> bool {
    function(kind)
        || match lang {
            JavaScript | TypeScript | Tsx => matches!(
                kind,
                "statement_block"
                    | "for_statement"
                    | "for_in_statement"
                    | "catch_clause"
                    | "switch_body"
                    | "function_type"
                    | "method_signature"
                    | "function_signature"
                    | "enum_body"
            ),
            Java => matches!(
                kind,
                "block"
                    | "for_statement"
                    | "enhanced_for_statement"
                    | "catch_clause"
                    | "class_body"
                    | "enum_body"
                    | "interface_body"
            ),
            Rust => matches!(
                kind,
                "block"
                    | "declaration_list"
                    | "enum_variant_list"
                    | "function_type"
                    | "for_expression"
            ),
            C => matches!(kind, "compound_statement" | "for_statement"),
            Python => matches!(
                kind,
                "class_definition"
                    | "list_comprehension"
                    | "set_comprehension"
                    | "dictionary_comprehension"
                    | "generator_expression"
            ),
            Php => matches!(
                kind,
                "declaration_list" | "enum_declaration_list" | "namespace_definition"
            ),
            _ => false,
        }
}

fn owner<'a>(n: Node<'_>, parent: Option<Node<'_>>, text: &'a str) -> Option<&'a str> {
    let item = match n.kind() {
        "class_definition" => n,
        "class_body"
        | "interface_body"
        | "enum_body"
        | "enum_variant_list"
        | "declaration_list"
        | "enum_declaration_list" => parent?,
        _ => return None,
    };
    let field = if item.kind() == "impl_item" {
        "type"
    } else {
        "name"
    };
    Some(&text[item.child_by_field_name(field)?.byte_range()])
}

fn is_const(decl: Node<'_>) -> bool {
    decl.child_by_field_name("kind")
        .is_some_and(|k| k.kind() == "const")
}

fn callable(var: Node<'_>) -> bool {
    var.child_by_field_name("value")
        .is_some_and(|v| function(v.kind()) || v.kind() == "class")
}

// Default arguments and the first iterable of a comprehension are evaluated
// in Python's enclosing scope, before the local names are bound.
fn python_outer_read(scope: Node<'_>, pos: usize) -> bool {
    let outside = match scope.kind() {
        "function_definition" | "lambda" => scope.child_by_field_name("parameters"),
        "module" | "class_definition" => None,
        _ => scope
            .named_child(1)
            .filter(|clause| clause.kind() == "for_in_clause")
            .and_then(|clause| clause.child_by_field_name("right")),
    };
    outside.is_some_and(|value| value.byte_range().contains(&pos))
}

// Collapse only the binding side of patterns. Initializers and defaults are reads.
fn role<'a, 'tree>(
    lang: LanguageId,
    mut n: Node<'tree>,
    mut ancestors: &[Node<'tree>],
    text: &'a str,
) -> Role<'a> {
    use Role::*;
    let name = &text[n.byte_range()];
    while let Some((&p, rest)) = ancestors.split_last() {
        ancestors = rest;
        let is = |key| p.child_by_field_name(key) == Some(n);
        let qualifier = |key| {
            p.child_by_field_name(key)
                .filter(|q| q.byte_range().len() <= 1024)
                .map_or(Skip, |q| Member(&text[q.byte_range()]))
        };
        return match p.kind() {
            "array_pattern"
            | "object_pattern"
            | "rest_pattern"
            | "tuple_pattern"
            | "slice_pattern"
            | "reference_pattern"
            | "mut_pattern"
            | "list_pattern"
            | "list_splat_pattern"
            | "dictionary_splat_pattern" => {
                n = p;
                continue;
            }
            "pair_pattern" if is("value") => {
                n = p;
                continue;
            }
            "assignment_pattern" | "object_assignment_pattern" if is("left") => {
                n = p;
                continue;
            }
            "variable_declarator" if is("name") => {
                let Some(&d) = ancestors.last() else {
                    return Skip;
                };
                if d.kind() == "spread_parameter" {
                    Parameter
                } else if lang == Java {
                    Binding(
                        d.kind() == "constant_declaration"
                            || d.named_child(0)
                                .is_some_and(|c| c.kind() == "modifiers" && has_child(c, "final")),
                    )
                } else {
                    Binding(!callable(p) && is_const(d))
                }
            }
            "for_in_statement" if is("left") => Binding(is_const(p)),
            "arrow_function" if is("parameter") => Parameter,
            "catch_clause" if is("parameter") => Binding(false),
            "catch_formal_parameter" | "enhanced_for_statement" if is("pattern") || is("name") => {
                Binding(false)
            }
            "let_declaration" if is("pattern") => Shadow(p.end_byte()),
            "for_expression" if is("pattern") => Shadow(
                p.child_by_field_name("body")
                    .map_or(p.end_byte(), |body| body.start_byte()),
            ),
            "formal_parameters"
            | "parameters"
            | "closure_parameters"
            | "lambda_parameters"
            | "self_parameter"
            | "inferred_parameters" => Parameter,
            "required_parameter"
            | "optional_parameter"
            | "formal_parameter"
            | "parameter"
            | "default_parameter"
            | "typed_default_parameter"
                if is("pattern") || is("name") =>
            {
                Parameter
            }
            "typed_parameter" if !is("type") => Parameter,
            "lambda_expression" if is("parameters") => Parameter,
            "const_item" | "const_parameter" | "enum_constant" | "enum_variant" | "enum_case"
            | "enumerator" | "preproc_def" | "enum_assignment"
                if is("name") =>
            {
                Binding(true)
            }
            "enum_body" if n.kind() == "property_identifier" => Binding(true),
            "const_element" if p.named_child(0) == Some(n) => Binding(true),
            "init_declarator" if is("declarator") => {
                n = p;
                continue;
            }
            "pointer_declarator" | "array_declarator" | "function_declarator"
                if lang == C
                    && is("declarator")
                    && (p.kind() != "function_declarator"
                        || n.kind() == "parenthesized_declarator") =>
            {
                n = p;
                continue;
            }
            "parenthesized_declarator" if lang == C => {
                n = p;
                continue;
            }
            "parameter_declaration" if lang == C && is("declarator") => Parameter,
            "declaration" if lang == C => Binding(
                // In `const int *p` the pointed-to value is const, not p.
                n.kind() != "pointer_declarator"
                    && n.child_by_field_name("declarator")
                        .is_none_or(|d| d.kind() != "pointer_declarator")
                    && p.named_children(&mut p.walk())
                        .any(|c| c.kind() == "type_qualifier" && &text[c.byte_range()] == "const"),
            ),
            "assignment" if lang == Python && is("left") => {
                let final_type = p.child_by_field_name("type").is_some_and(|t| {
                    matches!(
                        text[t.byte_range()].split('[').next().unwrap().trim(),
                        "Final" | "typing.Final"
                    )
                });
                let module = matches!(ancestors, [root,_] if root.kind() == "module");
                Binding(
                    final_type
                        || (module
                            && name.bytes().any(|b| b.is_ascii_uppercase())
                            && !name.chars().any(char::is_lowercase)),
                )
            }
            "for_in_clause" | "for_statement" if lang == Python && is("left") => Binding(false),
            // In PHP the parser already distinguishes class constants from
            // static fields and calls, including classes declared elsewhere.
            "class_constant_access_expression" => {
                if p.named_child(1) == Some(n) && !name.eq_ignore_ascii_case("class") {
                    Constant
                } else {
                    Skip
                }
            }
            "scoped_identifier" if lang == Rust && is("name") => qualifier("path"),
            "field_access" if is("field") => qualifier("object"),
            "attribute" if is("attribute") => qualifier("object"),
            "member_expression" if is("property") => qualifier("object"),
            "call_expression" | "function_call_expression" | "call" if is("function") => Callee,
            "new_expression" if is("constructor") => Callee,
            "jsx_opening_element" | "jsx_self_closing_element" | "jsx_closing_element" => {
                if is("name") && name.starts_with(char::is_uppercase) {
                    Callee
                } else {
                    Skip
                }
            }
            "export_specifier"
                if is("name")
                    && matches!(ancestors, [.., statement, _] if statement.child_by_field_name("source").is_none()) =>
            {
                Read
            }
            "export_specifier" => Skip,
            "import_specifier"
            | "aliased_import"
            | "namespace_import"
            | "import_clause"
            | "variable_name"
            | "member_access_expression"
            | "nullsafe_member_access_expression"
            | "qualified_name"
            | "namespace_name"
            | "named_type"
            | "dotted_name"
            | "type"
            | "function_declarator"
            | "macro_invocation"
            | "scoped_identifier" => Skip,
            _ if is("name") || n.kind() == "property_identifier" => Skip,
            _ => Read,
        };
    }
    Role::Skip
}

fn resolve(lang: LanguageId, root: Node<'_>, text: &str, imports: Imports) -> Bindings {
    use Role::*;
    let mut parameters = match lang {
        Shell => {
            return Bindings {
                parameters: shell_parameters::ranges(root, text),
                constants: shell::ranges(root, text),
            };
        }
        Php => php_parameters::ranges(root, text),
        JavaScript | TypeScript | Tsx | Java | C | Rust | Python => Vec::new(),
        _ => return Bindings::default(),
    };
    // Record enclosing scopes once. A later declaration (e.g. a Java field)
    // can still explain a use earlier in the file.
    let mut scopes = vec![(0, None)];
    let mut stack = vec![(root, 0)];
    let mut ancestors = Vec::new();
    let mut bindings = imports
        .names
        .iter()
        .map(|name| ((0, name.as_str()), (0, Binding(true))))
        .collect::<HashMap<_, _>>();
    let mut members = HashMap::new();
    let mut sites = Vec::new();
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        let (parent, outer) = *stack.last().unwrap();
        if lang == Php
            && node.kind() == "namespace_use_clause"
            && std::iter::once(&node)
                .chain(ancestors.iter().rev().take(2))
                .any(|n| {
                    n.child_by_field_name("type")
                        .is_some_and(|kind| kind.kind() == "const")
                })
            && let Some(import) = node
                .child_by_field_name("alias")
                .or_else(|| node.named_child(0))
        {
            let name = text[import.byte_range()].rsplit('\\').next().unwrap();
            bindings.insert((outer, name), (0, Binding(true)));
        }
        if lang == Php
            && node.kind() == "function_call_expression"
            && let Some((name, _)) = crate::syntax::php_defined_constant(node, text)
        {
            bindings.insert((0, name), (node.start_byte(), Binding(true)));
        }
        if matches!(lang, JavaScript | TypeScript | Tsx | Python)
            && matches!(
                node.kind(),
                "function_declaration"
                    | "generator_function_declaration"
                    | "function_definition"
                    | "class_declaration"
                    | "class_definition"
            )
            && let Some(name) = node.child_by_field_name("name")
        {
            bindings.insert((outer, &text[name.byte_range()]), (0, Binding(false)));
        }
        // C prototypes, including callback signatures, have private parameter lists.
        let prototype = lang == C
            && node.kind() == "parameter_list"
            && (parent.kind() != "function_definition"
                || ancestors
                    .iter()
                    .rev()
                    .take_while(|n| **n != parent)
                    .any(|n| n.kind() == "parameter_declaration"));
        if prototype || scope(lang, node.kind()) {
            stack.push((node, scopes.len()));
            scopes.push((outer, owner(node, ancestors.last().copied(), text)));
        } else if (matches!(
            node.kind(),
            "identifier"
                | "name"
                | "shorthand_property_identifier"
                | "shorthand_property_identifier_pattern"
                | "property_identifier"
        ) || (lang == Rust && node.kind() == "self"))
            && !node.is_missing()
            && node.byte_range().len() <= 1024
        {
            let name = &text[node.byte_range()];
            let mut site = role(lang, node, &ancestors, text);
            // A Rust let or loop pattern shadows the old name only after its
            // initializer. The first shadow in the block hides outer names.
            if let Shadow(start) = site {
                bindings
                    .entry((outer, name))
                    .or_insert((start, Binding(false)));
            }
            if matches!(site, Binding(_) | Parameter) {
                let mut index = outer;
                if matches!(lang, JavaScript | TypeScript | Tsx)
                    && matches!(ancestors.as_slice(), [..,d,_] if d.kind()=="variable_declaration")
                {
                    index = stack
                        .iter()
                        .rev()
                        .find(|(s, _)| function(s.kind()))
                        .map_or(0, |(_, i)| *i);
                }
                // Reassigning a Python argument or redeclaring it with JS var
                // keeps the original binding. A nested scope can still shadow it.
                if matches!(lang, Python | JavaScript | TypeScript | Tsx)
                    && matches!(site, Binding(false))
                    && matches!(bindings.get(&(index, name)), Some((_, Parameter)))
                {
                    site = Parameter;
                }
                if let Some(owner) = scopes[index].1 {
                    members.insert((owner, name), matches!(site, Binding(true)));
                }
                // PHP and Rust associated constants require an explicit qualifier.
                let module_item = lang == Rust
                    && matches!(ancestors.as_slice(), [.., module, _, _] if module.kind() == "mod_item");
                if scopes[index].1.is_none() || !matches!(lang, Php | Rust) || module_item {
                    let start = if lang == C || (lang == Java && parent.kind() == "block") {
                        node.start_byte()
                    } else {
                        0
                    };
                    bindings.insert((index, name), (start, site));
                }
            }
            if !matches!(site, Skip | Binding(false) | Shadow(_)) {
                let index = if lang == Python
                    && matches!(site, Read | Callee | Member(_))
                    && python_outer_read(parent, node.start_byte())
                {
                    scopes[outer].0
                } else {
                    outer
                };
                sites.push((index, name, site, node.byte_range()));
                if sites.len() >= crate::syntax::MAX_CAPTURES {
                    break;
                }
            }
        }
        if cursor.goto_first_child() {
            ancestors.push(node);
            continue;
        }
        loop {
            if stack
                .last()
                .is_some_and(|(scope, _)| *scope == cursor.node())
            {
                stack.pop();
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                break;
            }
            ancestors.pop();
        }
        if stack.is_empty() {
            break;
        }
    }
    let lookup = |mut index, name, pos| loop {
        if let Some(&(start, binding)) = bindings.get(&(index, name))
            && start <= pos
        {
            break Some(binding);
        }
        if index == 0 {
            break None;
        }
        index = scopes[index].0;
    };
    let mut ranges = imports.ranges;
    let imported = !ranges.is_empty();
    ranges.extend(
        sites
            .into_iter()
            .filter_map(|(mut index, name, site, range)| {
                let resolved = match site {
                    Read | Callee => lookup(index, name, range.start)?,
                    _ => site,
                };
                let found = match resolved {
                    Parameter => {
                        parameters.push(range);
                        return None;
                    }
                    Binding(value) => value && !matches!(site, Callee),
                    Constant => true,
                    Member(mut qualifier) => {
                        if matches!(qualifier, "Self" | "self" | "static" | "this") {
                            while index > 0 && scopes[index].1.is_none() {
                                index = scopes[index].0;
                            }
                            qualifier = scopes[index].1?;
                        } else if matches!(lang, JavaScript | TypeScript | Tsx | Java | Python)
                            && lookup(index, qualifier.split('.').next()?, range.start).is_some()
                        {
                            return None;
                        }
                        members.get(&(qualifier, name)).copied().unwrap_or(false)
                            || imports
                                .namespaces
                                .get(qualifier)
                                .is_some_and(|names| names.contains(name))
                    }
                    _ => false,
                };
                found.then_some(range)
            }),
    );
    if imported {
        ranges.sort_unstable_by_key(|r| r.start);
        ranges.dedup();
    }
    Bindings {
        parameters,
        constants: ranges,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tree_sitter::Parser;

    // Prefix the exact declaration and use sites with §, including repeated names.
    pub(super) fn unmark(marked: &str) -> (String, Vec<Range<usize>>) {
        let mut pieces = marked.split('§');
        let mut text = pieces.next().unwrap().to_owned();
        let mut expected = vec![];
        for piece in pieces {
            let len = piece
                .find(|c: char| c != '_' && !c.is_alphanumeric())
                .unwrap_or(piece.len());
            expected.push(text.len()..text.len() + len);
            text.push_str(piece);
        }
        (text, expected)
    }

    fn check(lang: LanguageId, marked: &str) {
        let (text, expected) = unmark(marked);
        let mut parser = Parser::new();
        parser
            .set_language(&crate::grammars::get(lang, false).unwrap().language)
            .unwrap();
        let tree = parser.parse(&text, None).unwrap();
        let root = tree.root_node();
        assert!(!root.has_error(), "{}", root.to_sexp());
        assert_eq!(
            resolve(lang, root, &text, Imports::default()).constants,
            expected,
            "{lang:?} {text}\n{}",
            root.to_sexp()
        );
    }

    #[test]
    fn script_const_uses_follow_blocks_parameters_and_patterns() {
        for lang in [JavaScript, TypeScript, Tsx] {
            check(
                lang,
                r#"export const §retryLimit = 3, §maxWait = §retryLimit * 4;
                const compute = () => §maxWait;
                const {mode: §currentMode, §port} = opts;
                function f(retryLimit) { return retryLimit + §maxWait; }
                const run = (maxWait) => maxWait + §retryLimit;
                { let port = 0; log(port, §currentMode); }
                log(§port, obj.port, { port: §port }, { §port }, 'port');
                compute(); // retryLimit
            "#,
            );
        }
        check(
            Tsx,
            "const §titleText: string = 'x'; const view = (titleText: string) => <div titleText={titleText}/>; const §item = <p>{§titleText}</p>;",
        );
        check(
            TypeScript,
            "enum Status { §Ready, §Busy = 3 } let s = Status.§Ready; function read(Status: any) { return Status.Ready; }",
        );
        check(
            JavaScript,
            "const §cap = 3; function read() { if (ok) {var cap = 2;} return cap; } function alt() { function cap() {} return cap; } const test = cap => cap; log(§cap);",
        );
        check(
            TypeScript,
            "const §size = 5; for (const §value of list) {use(§value);} function f({size}: Options) {return size;} let output = 1;",
        );
        check(
            JavaScript,
            "const §上限 = 2; export { §上限 as limit }; use(§上限);",
        );
    }

    #[test]
    fn java_const_uses_keep_owner_and_shadowing() {
        check(
            Java,
            "class Main { static final int §requestLimit = 8; int get(int requestLimit) { return requestLimit + Main.§requestLimit; } int read() { final int §offset = 1; return §requestLimit + §offset; } } class Other { int requestLimit; int get() { return requestLimit + Main.§requestLimit; } }",
        );
        check(
            Java,
            "interface Api { int §maxValue = 5; } enum Kind { §Ready, §Done } class Use { int size = Api.§maxValue; Kind kind = Kind.§Ready; }",
        );
    }

    #[test]
    fn rust_const_uses_are_scoped() {
        check(
            Rust,
            "const §DEFAULT_COUNT: usize = 3; fn value() -> usize { const §step: usize = §DEFAULT_COUNT; §step } fn other(step: usize) -> usize { step + §DEFAULT_COUNT }",
        );
        check(
            Rust,
            "struct Flags; impl Flags { const §maxValue: u8 = 3; fn get() -> u8 { Self::§maxValue } } fn f() -> u8 { Flags::§maxValue + Other::maxValue }",
        );
        check(
            Rust,
            "mod constants { pub const §limit: u8 = 3; pub fn get() -> u8 { §limit } } fn f() -> u8 { constants::§limit }",
        );
    }

    #[test]
    fn c_const_uses_exclude_fields_and_shadowing() {
        check(
            C,
            "#define §maxValue 5\nconst int §retryLimit = §maxValue; enum Mode { §Ready, §Idle }; int next(int retryLimit) { return retryLimit + §Ready; } int run() { return §retryLimit + obj.retryLimit + §Idle; }",
        );
        check(
            C,
            "const int §count = 3, §step = 1; int get(){ int count = §step; return count; }",
        );
        check(
            C,
            "const int §count = 3; void send(int count); int f(){ return §count; } int g(int *count) { return *count; }",
        );
    }

    #[test]
    fn php_constants_exclude_variables_calls_and_include_class_access() {
        check(
            Php,
            "<?php const §retryLimit = 8; function read() { return §retryLimit + $retryLimit + retryLimit(); } class A { const §maxWait = 5; function run() { return self::§maxWait; } } echo A::§maxWait + B::§maxWait + $a->maxWait;",
        );
        check(
            Php,
            "<?php define('cacheTime', 10); echo §cacheTime; enum Mode { case §Fast; } echo Mode::§Fast;",
        );
    }

    #[test]
    fn python_final_and_module_conventions_preserve_shadowing() {
        check(
            Python,
            "from typing import Final\n§retryLimit: Final[int] = 3\n§MAX_RETRIES = §retryLimit\nplain = 1\ndef get(retryLimit):\n    return retryLimit + §MAX_RETRIES + plain + obj.retryLimit\n",
        );
    }
}
