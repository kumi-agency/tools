(comment) @comment

(function_definition name: (_) @name body: (_) @body) @symbol.function
(program (variable_assignment name: (variable_name) @name ["=" "+="] @body) @symbol.variable)
(program (variable_assignments
  (variable_assignment name: (variable_name) @name ["=" "+="] @body) @symbol.variable))
(program (declaration_command
  (variable_assignment name: (variable_name) @name ["=" "+="] @body) @symbol.variable))
