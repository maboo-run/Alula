; Use the editor's capture names and Tree-sitter predicates throughout.
((comment) @comment.doc (#match? @comment.doc "^(/[*][*]|///)"))
(comment) @comment
["include" "cpp_include" "namespace" "package" "const" "typedef" "enum" "senum"
 "struct" "union" "exception" "service" "extends" "throws" "interaction" "performs"
 (field_modifier) (function_modifier) (exception_modifier)] @keyword
(namespace_scope) @tag
(namespace) @type
[(primitive) "void" "list" "set" "map" "sink" "stream" (typedef_identifier)] @type
(enum_definition type: (identifier) @type)
(enum_definition (identifier) @constant)
(const_definition (identifier) @constant)
(function_definition (identifier) @function)
(field (identifier) @property)
(parameter (identifier) @variable.special)
(annotation_identifier (identifier) @attribute)
(literal (identifier) @constant)
(identifier) @type
(string) @string
(escape_sequence) @string.escape
[(number) (double)] @number
(boolean) @boolean
["=" "&"] @operator
["{" "}" "(" ")" "[" "]" "<" ">"] @punctuation.bracket
["." "," ";" ":"] @punctuation.delimiter
