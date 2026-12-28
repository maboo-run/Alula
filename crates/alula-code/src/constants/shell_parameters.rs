//! Numeric expansion names refer to function arguments only inside a shell
//! function. Exclude $0, which still names the shell or script.
use std::ops::Range;
use tree_sitter::Node;

pub(super) fn ranges(tree: Node<'_>, text: &str) -> Vec<Range<usize>> {
    let mut pending = vec![(tree, false)];
    let mut result = vec![];
    while let Some((node, in_function)) = pending.pop() {
        if result.len() >= crate::syntax::MAX_CAPTURES {
            break;
        }
        if in_function
            && matches!(node.kind(), "simple_expansion" | "expansion")
            && let Some(id) = node.named_child(0).filter(|n| n.kind() == "variable_name")
        {
            let name = &text[id.byte_range()];
            // Tree-sitter groups the suffix into one variable_name, but $10
            // expands the first argument followed by a literal zero.
            if node.kind() == "simple_expansion" {
                if matches!(name.as_bytes().first(), Some(b'1'..=b'9')) {
                    result.push(id.start_byte()..id.start_byte() + 1);
                }
            } else if name.bytes().all(|b| b.is_ascii_digit()) && name.bytes().any(|b| b != b'0') {
                result.push(id.byte_range());
            }
        }
        let first = pending.len();
        let local = in_function || node.kind() == "function_definition";
        pending.extend(
            node.named_children(&mut node.walk())
                .map(|child| (child, local)),
        );
        pending[first..].reverse();
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn unbraced_positionals_consume_one_digit_only() {
        let text = r#"f() { echo "$10" "$2suffix" "$01" "${10}"; }"#;
        let args = crate::highlight(std::path::Path::new("run.sh"), text)
            .unwrap()
            .into_iter()
            .filter(|span| span.kind == "variable.special")
            .map(|span| &text[span.range])
            .collect::<Vec<_>>();
        assert_eq!(args, ["1", "2", "10"]);
    }

    #[test]
    fn shell_positionals_are_limited_to_function_expansions() {
        let (text, expected) = super::super::tests::unmark(
            r#"
            echo "$1" "${10}"
            fun() {
                local limit="$§1"
                echo "${§10}" "${§2:-$§3}" "$0" "$?" '$1' "\$4" # $5
                nested() { printf "%s" "$§6"; }
                echo "$§7"
            }
            function alt { echo ${§8} $§9; }
            echo $1
        "#,
        );
        let path = std::path::Path::new("run.sh");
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
}
