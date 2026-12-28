//! Shell assignments are mutable unless a declaration explicitly marks them read-only.
use std::{collections::HashMap, ops::Range};
use tree_sitter::Node;

fn bindings<'a>(node: Node<'a>, text: &str, local: bool) -> Vec<Node<'a>> {
    let mut readonly = match node.child(0).map(|c| c.kind()) {
        Some("readonly") if !local => true,
        Some("local") if local => false,
        Some("declare" | "typeset") => false,
        _ => return vec![],
    };
    let mut names = Vec::new();
    for arg in node.named_children(&mut node.walk()) {
        let raw = &text[arg.byte_range()];
        if let Some(flags) = raw.strip_prefix('-') {
            // Function attributes and inspection commands do not bind variables.
            if flags.contains(['f', 'F', 'p']) || (local && flags.contains('g')) {
                return vec![];
            }
            readonly |= flags.contains('r');
        } else {
            let name = arg.child_by_field_name("name").unwrap_or(arg);
            if name.kind() == "variable_name" {
                names.push(name);
            }
        }
    }
    if local || readonly { names } else { vec![] }
}

pub(super) fn ranges(tree: Node<'_>, text: &str) -> Vec<Range<usize>> {
    let mut result = Vec::new();
    let mut globals = HashMap::new();
    for command in tree
        .named_children(&mut tree.walk())
        .filter(|n| n.kind() == "declaration_command")
    {
        for name in bindings(command, text, false) {
            globals
                .entry(&text[name.byte_range()])
                .or_insert(command.end_byte());
            result.push(name.byte_range());
        }
    }
    if globals.is_empty() {
        return result;
    }
    // Walk in source order. A local binding is visible after its initializer
    // and expires at the end of its function, including nested blocks.
    let mut shadows = HashMap::<_, Range<usize>>::new();
    let mut pending = vec![(tree, 0)];
    while let Some((node, mut end)) = pending.pop() {
        match node.kind() {
            "function_definition" => end = node.end_byte(),
            "declaration_command" if end != 0 => {
                for name in bindings(node, text, true) {
                    let name = &text[name.byte_range()];
                    if shadows
                        .get(name)
                        .is_none_or(|r| !r.contains(&node.start_byte()))
                    {
                        shadows.insert(name, node.end_byte()..end);
                    }
                }
            }
            "simple_expansion" | "expansion" => {
                if let Some(id) = node.named_child(0).filter(|n| n.kind() == "variable_name") {
                    let name = &text[id.byte_range()];
                    if globals
                        .get(name)
                        .is_some_and(|start| end != 0 || *start <= id.start_byte())
                        && shadows
                            .get(name)
                            .is_none_or(|r| !r.contains(&id.start_byte()))
                    {
                        result.push(id.byte_range());
                    }
                }
            }
            _ => {}
        }
        let first = pending.len();
        pending.extend(node.named_children(&mut node.walk()).map(|n| (n, end)));
        pending[first..].reverse();
    }
    result.sort_unstable_by_key(|r| r.start);
    result
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn readonly_shell_names_respect_expansions_and_function_locals() {
        let (text, expected) = super::super::tests::unmark(
            r#"
            echo "$limit"
            readonly §limit=42 §unit=ms
            declare -ir §delay=7
            declare -r §timeout=10
            source helpers.sh
            echo "$§timeout $imported"
            declare -i regular=1
            name=log
            readonly §name
            echo "$§limit ${§unit} ${§delay:-0} $§name $regular" '$limit' # $delay
            show() {
                echo "$§delay"
                local limit="$§limit"
                declare unit
                echo "$limit ${unit} $§name"
            }
            echo "$§limit $§unit"
            declare -p regular
            readonly -f show
            echo "$regular $show"
        "#,
        );
        let file = Path::new("run.sh");
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("helpers.sh"), "readonly imported=3").unwrap();
        for root in [None, Some(&crate::HighlightProject::new(dir.path()))] {
            assert_eq!(
                crate::constant_ranges(root, file, &text, &Default::default()).unwrap(),
                expected
            );
        }
        let ranges = crate::highlight(file, &text)
            .unwrap()
            .into_iter()
            .filter(|span| span.kind == "constant")
            .map(|span| span.range)
            .collect::<Vec<_>>();
        assert_eq!(ranges, expected);
    }
}
