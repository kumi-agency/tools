(comment) @comment
(decorator) @attribute
(export_statement declaration: (_) @inner) @outer
(lexical_declaration . (variable_declarator) @inner .) @outer
(variable_declaration . (variable_declarator) @inner .) @outer

(function_declaration name: (_) @name) @symbol.function
(generator_function_declaration name: (_) @name) @symbol.function
(class_declaration name: (_) @name) @symbol.class
(class_body (method_definition name: (_) @name) @symbol.method)
(variable_declarator name: (identifier) @name
  value: [(arrow_function body: (_) @body)
          (function_expression body: (_) @body)
          (generator_function body: (_) @body)]) @symbol.function
(variable_declarator name: (identifier) @name
  value: (class body: (_) @body)) @symbol.class
(ambient_declaration (_) @inner) @outer
(abstract_class_declaration name: (_) @name) @symbol.class
(interface_declaration name: (_) @name) @symbol.interface
(type_alias_declaration name: (_) @name) @symbol.type
(enum_declaration name: (_) @name) @symbol.enum
(internal_module name: (_) @name) @symbol.namespace
(module name: (_) @name) @symbol.namespace
(function_signature name: (_) @name) @symbol.function
(interface_body (method_signature name: (_) @name) @symbol.method)
(class_body (method_signature name: (_) @name) @symbol.method)
(abstract_method_signature name: (_) @name) @symbol.method
(public_field_definition name: (_) @name
  value: [(arrow_function body: (_) @body)
          (function_expression body: (_) @body)]) @symbol.method
(public_field_definition name: (_) @name) @symbol.fixed_field

(variable_declarator value: (object
  [(method_definition name: (_) @name)
   (pair key: (_) @name
     value: [(arrow_function body: (_) @body)
             (function_expression body: (_) @body)])] @symbol.member))
(variable_declarator value: (as_expression (object
  [(method_definition name: (_) @name)
   (pair key: (_) @name
     value: [(arrow_function body: (_) @body)
             (function_expression body: (_) @body)])] @symbol.member)))
(variable_declarator value: (satisfies_expression (object
  [(method_definition name: (_) @name)
   (pair key: (_) @name
     value: [(arrow_function body: (_) @body)
             (function_expression body: (_) @body)])] @symbol.member)))
(assignment_expression right: (object
  [(method_definition name: (_) @name)
   (pair key: (_) @name
     value: [(arrow_function body: (_) @body)
             (function_expression body: (_) @body)])] @symbol.member))
(export_statement value: (object
  [(method_definition name: (_) @name)
   (pair key: (_) @name
     value: [(arrow_function body: (_) @body)
             (function_expression body: (_) @body)])] @symbol.member))

(export_statement "default"
  value: [(arrow_function body: (_) @body)
          (function_expression body: (_) @body)
          (generator_function body: (_) @body)]) @symbol.function
(export_statement "default" value: (class body: (_) @body)) @symbol.class
(export_statement "default" value: (object)) @symbol.variable

(program (expression_statement (assignment_expression
  left: (member_expression) @target
  right: [(arrow_function body: (_) @body)
          (function_expression body: (_) @body)
          (generator_function body: (_) @body)])) @symbol.function)
(program (expression_statement (assignment_expression
  left: (member_expression) @target
  right: (class body: (_) @body))) @symbol.class)
(program (expression_statement (assignment_expression
  left: (member_expression) @target
  right: (object))) @symbol.variable)

(program (lexical_declaration
  (variable_declarator name: (identifier) @name value: (_)? @value) @symbol.variable))
(program (variable_declaration
  (variable_declarator name: (identifier) @name value: (_)? @value) @symbol.variable))
(export_statement declaration: (lexical_declaration
  (variable_declarator name: (identifier) @name) @symbol.variable))
(export_statement declaration: (variable_declaration
  (variable_declarator name: (identifier) @name) @symbol.variable))
(ambient_declaration (lexical_declaration
  (variable_declarator name: (identifier) @name) @symbol.variable))
(ambient_declaration (variable_declaration
  (variable_declarator name: (identifier) @name) @symbol.variable))
(internal_module body: (statement_block (lexical_declaration
  (variable_declarator name: (identifier) @name) @symbol.variable)))
(module body: (statement_block (lexical_declaration
  (variable_declarator name: (identifier) @name) @symbol.variable)))
