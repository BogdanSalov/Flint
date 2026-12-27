# Flint semantic analysis (v0.4)

The compiler checks the existing AST in multiple passes, without reparsing
source or copying the AST into a second untyped tree.

1. Collect module declarations, named types, functions, constants, fields and
   variants into a symbol registry. Resolve imports, including forward imports.
2. Resolve type aliases and all declaration signatures; register implementations,
   compare trait signatures and validate by-value aggregate layout cycles.
3. Check function bodies, globals, enum discriminants and expression types.
   Bind local declarations to nested scopes, check initialization, mutability,
   flow, pointer contracts and unsafe contexts.
4. Publish a typed semantic model (symbol IDs, scope IDs, resolved type syntax,
   per-expression types and the symbol associated with a name or member).
   The model is a foundation for a future lowered HIR/IR; it is not an IR yet.

## Public API

```rust
use flint::{check, SemanticType, PrimitiveType};
let source = "fn add(x: u32, y: u32) -> u32 { return x + y; }";
let result = check(source);
assert!(result.is_ok());
assert!(result.semantic.expressions.values().any(|e|
    e.ty == SemanticType::Primitive(PrimitiveType::U32)));
```

- `analyze(&Program)` analyzes an existing complete AST.
- `check(source)` runs lexer, parser and semantic passes. A broken syntax tree
  does not run semantics. `CheckOutput.semantic.diagnostics` contains every
  semantic error; `CheckOutput.diagnostics` remains a nullability-only view
  for compatibility. `check_nullability` also filters the unified pass.
- `analyze_with_options` and `check_with_options` configure target pointer
  width (16, 32, 64, 128; default 64).
- `flint check file.flint` returns nonzero on any lexical, syntax or semantic
  failure. `flint types file.flint` prints ordered symbols and typed expressions.

## Type rules

Types are nominal for structs, unions and enums; aliases are transparent.
Two primitive values of different types are not implicitly converted.
An explicit numeric `as` cast is needed to mix variables of different numeric
types. Integer/float literals with no suffix take the appropriate primitive
type from a local expected context (annotation, argument, return, or compatible
operand); otherwise default to i32/f64. Suffixes remain exact. The checker
validates integer bounds (including a signed minimum under unary minus) and
finite floating-point range. It does not compute runtime overflow or
floating-point underflow.

Operators require compatible operand types; arithmetic requires matching
numeric types, bitwise and shift operators matching integer types, logical
operators bool, and ranges matching integers. Conditions require bool.
Assignments require a mutable place or a provably first initialization of
a previously uninitialized local binding. The assignment expression has its
target's type. Calls require matching arity and types; declared extern
variadics accept additional arguments (full platform ABI promotion rules
are deferred). Tuple/array literals are checked element-wise.

Pointer contracts from [nullability.md](nullability.md) are now integrated
with full pointee types. Implicit outer weakening from non-null to nullable,
or mutable to read-only, is allowed with identical pointee types. Nested
pointer/reference contracts are invariant. References remain non-null.
Explicit integer-to-pointer casts may form nullable pointers; a direct
integer-to-non-null cast without proof is rejected. Reinterpretation of a
pointee type requires unsafe and cannot erase nested nullability. Non-null
alone is not proof that an address is valid, aligned or live.

Arrays have a checked constant length fitting target usize. The first
integer constant evaluator supports signed 128-bit arithmetic, bit operations,
integer literals, and const-name references (including simple local
constants); values beyond that evaluator's range and layout-dependent
length expressions are deferred. Constant/static initializers must be
constant-expression syntax, not arbitrary runtime function calls. Full
constant folding, target layout and evaluation of all constant values
remain future work.

## Resolution and control flow

- Lexical local bindings shadow outer names; duplicate names in the same
  scope or qualified namespace are rejected. Globals and signatures
  support forward references. Private items/fields are visible within the
  declaring module and its descendants. Inline modules and direct imports
  (including aliases) resolve within the source; external module declarations
  create namespace placeholders, but no filesystem/module loader runs yet. A multi-segment
  module declaration is visible from its lexical declaring module.
- Inherent associated functions are callable through `Type::function`.
  Trait implementations require matching function signatures and all
  non-default methods; duplicate trait implementations are rejected.
  Trait method dispatch, generics, associated constants/types, Self,
  operator overloading and record-construction syntax are not supported.
- Parameters start initialized. Local reads require definite initialization.
  Branch joins conservatively intersect initialized bindings; possible
  initialization prevents reassignment of an immutable binding. Loops do not
  establish definite initialization on exit. A non-void function must return
  or diverge on every recognized path.
- Break/continue require a loop. Return is forbidden inside defer; a deferred
  body's initialization effects are not applied at its declaration.
- Match statements check literal, tuple/variant, wildcard, binding and or
  patterns, guards, duplicate bindings and exhaustiveness. Unconditional
  wildcard/binding, both bool values or every enum variant with irrefutable
  payload patterns establish exhaustiveness. Guarded arms do not add coverage.
- Immutable local nullable pointers are refined after recognized null tests
  in branches and short-circuit conditions; refinement survives joins only
  on paths where it is proven. Mutable/global narrowing is conservative.
- Inline assembly, volatile access, unsafe-function calls, union field
  access and raw pointee reinterpretation require an unsafe context. Ordinary
  raw-pointer access preserves previous Flint syntax and checks its null
  contract and pointee mutability, not address validity. Assembly is opaque.

## Known limits

This is the initial complete front-end semantic *stage*, not a production
type system or memory-safety verifier. The AST grammar remains unchanged.
General borrow checking, alias/lifetime validity, effects across assembly,
interprocedural flow, definite initialization of individual aggregate fields,
layout/ABI, runtime arithmetic checking, target-specific instruction
validation, module-file loading, typed IR lowering and code generation
remain to be implemented. Diagnostics continue across independent errors.
