//! PHP parameters are function-scoped. Ordinary closures capture only their
//! explicit use list, while arrows can read parameters of enclosing functions.
use std::{collections::HashMap, ops::Range};
use tree_sitter::Node;

#[derive(Default)]
struct Scope<'a> {
    outer: Option<usize>,
    names: HashMap<&'a str, bool>,
}

fn parameter(scopes: &[Scope<'_>], mut index: usize, name: &str) -> bool {
    loop {
        let scope = &scopes[index];
        if let Some(&bound) = scope.names.get(name) {
            return bound;
        }
        let Some(outer) = scope.outer else {
            return false;
        };
        index = outer;
    }
}

fn variable(node: Node<'_>) -> Option<Node<'_>> {
    if node.kind() == "by_ref" {
        node.named_child(0)
    } else {
        Some(node)
    }
    .filter(|v| v.kind() == "variable_name")
}

pub(super) fn ranges(tree: Node<'_>, text: &str) -> Vec<Range<usize>> {
    let mut scopes = vec![Scope::default()];
    let mut pending = vec![(tree, 0)];
    let mut result = vec![];
    while let Some((node, mut index)) = pending.pop() {
        if result.len() >= crate::syntax::MAX_CAPTURES {
            break;
        }
        match node.kind() {
            "function_definition"
            | "method_declaration"
            | "anonymous_function"
            | "arrow_function" => {
                let mut scope = Scope {
                    outer: (node.kind() == "arrow_function").then_some(index),
                    ..Default::default()
                };
                if let Some(params) = node.child_by_field_name("parameters") {
                    for item in params.named_children(&mut params.walk()) {
                        if let Some(id) = item.child_by_field_name("name").and_then(variable) {
                            scope.names.insert(&text[id.byte_range()], true);
                        }
                    }
                }
                if node.kind() == "anonymous_function"
                    && let Some(captures) = node
                        .named_children(&mut node.walk())
                        .find(|n| n.kind() == "anonymous_function_use_clause")
                {
                    for id in captures
                        .named_children(&mut captures.walk())
                        .filter_map(variable)
                    {
                        let name = &text[id.byte_range()];
                        if parameter(&scopes, index, name) {
                            scope.names.insert(name, true);
                        }
                    }
                }
                index = scopes.len();
                scopes.push(scope);
            }
            "declaration_list" => index = 0,
            "global_declaration" => {
                for id in node.named_children(&mut node.walk()).filter_map(variable) {
                    scopes[index].names.insert(&text[id.byte_range()], false);
                }
                continue;
            }
            "variable_name" => {
                if index != 0 && parameter(&scopes, index, &text[node.byte_range()]) {
                    result.push(node.byte_range());
                }
                continue;
            }
            _ => {}
        }
        // A class static property has a dollar sigil too, e.g. Type::$value.
        let property = (node.kind() == "scoped_property_access_expression")
            .then(|| node.child_by_field_name("name"))
            .flatten();
        let first = pending.len();
        pending.extend(
            node.named_children(&mut node.walk())
                .filter(|child| Some(*child) != property)
                .map(|child| (child, index)),
        );
        pending[first..].reverse();
    }
    result
}

#[cfg(test)]
mod tests {
    fn check(marked: &str) {
        let (text, mut expected) = super::super::tests::unmark(marked);
        for range in &mut expected {
            range.start -= 1; // PHP's variable_name includes the sigil.
        }
        let path = std::path::Path::new("view.php");
        let tmp = tempfile::tempdir().unwrap();
        let project = crate::HighlightProject::new(tmp.path());
        let editor =
            crate::binding_highlights(Some(&project), path, &text, &Default::default()).unwrap();
        for spans in [crate::highlight(path, &text).unwrap(), editor] {
            let actual = spans
                .into_iter()
                .filter(|span| span.kind == "variable.special")
                .map(|span| span.range)
                .collect::<Vec<_>>();
            assert_eq!(actual, expected, "{text}");
        }
    }

    #[test]
    fn php_parameter_reads_writes_and_promoted_properties() {
        check(
            r#"<?php
            class Handler {
                public function __construct(private string $§name) { echo $§name, $this->name; }
                public function run(?Item &$§arg, int &...$§rest): int {
                    $§arg = $§arg ?? $§rest[0];
                    $name = self::$arg;
                    echo "$§arg", '$arg'; // $arg
                    return $§arg->value + count($§rest);
                }
            }
            function test(string $§参数 = '', $§LIMIT = 1) { return $§参数 . $§LIMIT; }
            function rebind($§arg) { echo $§arg; global $arg; echo $arg; }
            echo $name, $arg, $参数;
        "#,
        );
    }

    #[test]
    fn php_captures_only_visible_parameter_bindings() {
        check(
            r#"<?php
            function outer($§value, $§count) {
                $local = 1;
                $a = function ($§item) use (&$§value, $local) {
                    return fn ($§n) => $§item + $§value + $§n + $count + $local;
                };
                $b = fn ($§value) => $§value + $§count;
                $c = function () { return $value + $count; };
                function nested($§item) { return $value + $§item; }
                return $§count + $item;
            }
            function other($§count) { return $value + $§count; }
        "#,
        );
    }
}
