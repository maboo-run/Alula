(typedef_identifier) @name @definition.type
(struct_definition type: (identifier) @name) @definition.type
(union_definition type: (identifier) @name) @definition.type
(exception_definition (identifier) @name) @definition.type
(enum_definition (identifier) @name) @definition.enum
(senum_definition type: (identifier) @name) @definition.enum
(const_definition (identifier) @name) @definition.constant
(interaction_definition type: (identifier) @name) @definition.interface
(service_definition "service" . (comment)* . (identifier) @name) @definition.interface
(function_definition (identifier) @name) @definition.method
(field (identifier) @name) @definition.field

; The declaration above wins over the broad service capture (extends, performs).
(service_definition (identifier) @name) @reference.type
(type (identifier) @name) @reference.type
(definition_type (identifier) @name) @reference.type
(literal (identifier) @name) @reference.constant
