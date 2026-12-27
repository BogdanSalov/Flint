# Flint intermediate representation (IR), v0.5

Pipeline: source → lexer → parser / AST → semantic analysis → typed IR → IR
verification → (future) optimization, target layout and machine-code generation.

`cargo run -- ir examples/systems.flint` prints a deterministic, human-readable
dump. `flint::build_ir(source)` returns the checked frontend result, IR
diagnostics, and an optional verified `IrModule`. With
`build_ir_with_options`, 16/32/64/128-bit target pointer widths are supported for
literal checking. No external Rust dependencies are used.

## Representation

- A module owns nominal types (structs, unions, enums with symbolic tags and
  payloads), typed global constants/statics, and functions. Function IDs are
  resolved semantic symbol IDs; extern declarations preserve ABI spelling.
- A function body contains a control-flow graph with an entry, typed function
  parameters, addressable local slots, a value type table and basic blocks.
  Each SSA temporary has one definition. Block parameters and jump arguments
  represent merge values (e.g. short-circuit boolean expressions). Addressable
  locals deliberately remain in memory; a future promotion pass can convert
  eligible slots to SSA block parameters.
- Every block has precisely one terminator: jump, conditional branch, return, or
  unreachable. A branch has two argument-free targets; a jump may pass typed
  arguments to block parameters.
- Explicit places (local/global/deref/pointer index plus field/index projections)
  distinguish memory from values. Loads, stores and address-of preserve the
  semantic type; volatile accesses are explicit. Compound assignments evaluate
  the destination once. A nullable pointer is widened with a coercion; narrowing
  derived from semantic control-flow proofs is represented as `AssumeNonNull`.
  This is an assertion based on the frontend proof, not a runtime null check.
- Constants preserve integer bits, floating-point bits, Unicode characters and
  strings, booleans, and null. Global initializer expressions remain symbolic
  (with types and constant references). `sizeof` and `alignof` are symbolic
  until target-specific layout.
- Direct/indirect calls, aggregate construction, tuple/enum payload extraction,
  enum variant tests, arithmetic, casts and comparisons are typed. Inline asm
  preserves source text and is an opaque side-effecting optimization barrier.

## Control flow

If/else, while, loop, for (integer range including inclusive endpoints, arrays,
slices and references to arrays/slices), match (patterns, alternatives, guards),
break, continue, return and nested blocks lower to CFG edges. Range latch checks
the inclusive endpoint before incrementing to avoid overflow at the maximum
value. Deferred statements are lowered in reverse registration order on normal
scope exit, return, break and continue; return values are evaluated before cleanup.

## Verification and limitations

The verifier checks unique SSA definitions, definition-before-use, dominance
on reachable edges, block/slot/value IDs, CFG terminators, jump argument types,
function signatures, return and branch types, constant and instruction operand/
result types. Invalid frontend input produces no IR. This is a structural and
type verifier: it does not independently reconstruct frontend initialization,
mutability, unsafe or null-refinement proofs. Taking the address of a flow-refined
pointer storage slot retains the declared (nullable) type of the slot; only loaded
values are refined. Copy the proven pointer into a new local to borrow a slot
whose declared type is non-null.

The dump is an inspection format, not a stable serialized IR format. Trait
dispatch, record enum construction, module loading and borrow/lifetime analysis
remain frontend limitations. No physical enum/struct layout, backend ABI,
machine registers, instruction selection, register allocation, assembly
validation, optimization or executable emission is implemented. Index bounds,
overflow, aliasing and runtime trap policy still require language/backend decisions.
