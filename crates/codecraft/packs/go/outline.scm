; The outline of a Go file. @name is what to show, and the @definition node is all of what it names.

(function_declaration name: (identifier) @name) @definition.function
(method_declaration name: (field_identifier) @name) @definition.method

; The first pattern that names a definition is the one that counts, so the general one comes last.
(type_spec name: (type_identifier) @name type: (struct_type)) @definition.struct
(type_spec name: (type_identifier) @name type: (interface_type)) @definition.interface
(type_spec name: (type_identifier) @name) @definition.type
(type_alias name: (type_identifier) @name) @definition.type

; Only at the top: the constants and variables inside functions would fill the outline.
(source_file (const_declaration [(const_spec name: (identifier) @name) @definition.constant]))
(source_file (var_declaration [(var_spec name: (identifier) @name) @definition.variable (var_spec_list (var_spec name: (identifier) @name) @definition.variable)]))
