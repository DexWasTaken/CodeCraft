; Colours for Go, from the node names of tree-sitter-go. When two patterns name the same text, the later one wins.

(comment) @comment

[(interpreted_string_literal) (raw_string_literal) (rune_literal)] @string
(escape_sequence) @string.escape

[(int_literal) (float_literal) (imaginary_literal)] @number

[(true) (false) (nil) (iota)] @constant

(type_identifier) @type
(label_name) @type

(function_declaration name: (identifier) @function)
(method_declaration name: (field_identifier) @function)
(method_elem name: (field_identifier) @function)
(call_expression function: (identifier) @function)
(call_expression function: (selector_expression field: (field_identifier) @function))

["break" "case" "chan" "const" "continue" "default" "defer" "else" "fallthrough" "for" "func" "go" "goto" "if" "import" "interface" "map" "package" "range" "return" "select" "struct" "switch" "type" "var"] @keyword

["-" "-=" "--" ":=" "!" "!=" "..." "*" "*=" "/" "/=" "&" "&&" "&=" "&^" "&^=" "%" "%=" "^" "^=" "+" "++" "+=" "<-" "<" "<<" "<<=" "<=" "=" "==" ">" ">=" ">>" ">>=" "|" "|=" "||" "~"] @operator

["." "," ":" ";" "(" ")" "[" "]" "{" "}"] @punctuation
