# Raw-pointer nullability (v0.3)

Flint distinguishes non-null and nullable raw pointers in type syntax.

| Type | Meaning |
|---|---|
| `*mut T` | Non-null pointer to mutable T |
| `*const T` | Non-null pointer to T, read-only through this pointer |
| `?*mut T` | Nullable pointer to mutable T |
| `?*const T` | Nullable pointer to T, read-only through this pointer |
| `&T`, `&mut T` | References (always non-null) |

`?` belongs to the raw pointer immediately following it, not the
pointee. For example, `?*mut *const u8` has a nullable outer pointer,
whereas `*mut ?*const u8` has a non-null outer pointer to a nullable
inner pointer. Nullable references and general optional types are not
part of this grammar.

The AST records this contract as `TypeKind::Pointer { nullability, mutable,
target }`, where the `Nullability` enum has `NonNull` and `Nullable`.

## Function contracts

```flint
extern fn required(p: *mut u8) -> void;
extern fn optional(p: ?*mut u8) -> void;

fn test(p: *mut u8, maybe: ?*mut u8) -> void {
    required(p);      // valid
    optional(p);      // valid: outer nullability widening
    optional(maybe);  // valid
    optional(null);   // valid
    // required(null);   // error
    // required(maybe);  // error
    if maybe != null {
        required(maybe); // branch-local non-null proof
    }
}
```

Outer widening (non-null to nullable) is implicit for this pass.
Nullable-to-non-null is never implicit. Nested contracts are invariant;
converting a pointer to a nullable-pointer slot into a pointer to a
non-null-pointer slot (or conversely) is forbidden. Complete pointee-type
and mutability compatibility will be enforced in a later type-checker pass.

The null literal needs a known nullable pointer context. An untyped
`let p = null;` is rejected. Untyped variadic null arguments require an
explicit nullable pointer cast. Integer/scalar casts into non-null raw
pointers are conservatively rejected: they have no non-null proof yet.
A scalar can be explicitly cast to a nullable pointer for the purposes of
this pass; legal scalar kinds and address-range validation are future work.
Casting to a non-null pointer cannot bypass nullability checks. Explicit casts
from a reference are non-null, subject to nested contracts.

## Branch-local refinement

The pass understands direct `p != null` on an immutable local binding or
parameter in the true branch, and `p == null` in the false branch.
It also recognizes these direct tests in while conditions and handles
reversed operands. A refined binding reverts to its original contract
on exit from the branch. In a refined branch, dereferencing, indexing and
passing it to a non-null parameter are permitted.

Mutable local bindings and global pointers are not narrowed automatically.
Take an immutable local copy and compare it with null. Early-return,
complex boolean expression, lifetime and interprocedural flow analysis
are deferred. This is a conservative first pass, not a borrow checker.

## Current implementation

Run `cargo run -- check examples/nullability.flint`, or use
`flint::check(source)` / `flint::check_nullability(&program)`.

The pass checks resolvable direct calls (including forward declarations,
externs, inline modules and direct imports) and typed function values,
binding initialization, assignment, return values, casts, dereferences,
indexing and known field access. It tracks lexical locals, aliases,
aggregate field types and nested pointer contracts. Diagnostics include
source spans and argument position/name context.

It does not replace the full semantic analyzer: unknown calls with
pointer arguments are conservatively reported, unknown values cannot
establish a non-null contract, and complete module linking, trait/method
dispatch, duplicate detection, general type compatibility, pointer
pointee mutability, definite assignment, lifetimes, ownership, integer
address validation, and unsafe/assembly effects are not implemented.
A non-null pointer is not necessarily a valid or dereferenceable address.
The parser alone accepts both types; use the check command to run this pass.

The syntax is intended to permit a nullable raw pointer to have the same
machine representation as its non-null counterpart, without an extra
boolean tag. Actual ABI and code generation remain to be implemented.
