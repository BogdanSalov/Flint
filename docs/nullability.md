# Raw-pointer nullability (v0.4)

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
non-null-pointer slot (or conversely) is forbidden. The unified [semantic analyzer](semantic.md) also checks pointee type identity and disallows implicit mutability strengthening.

The null literal needs a known nullable pointer context. An untyped
`let p = null;` is rejected. Untyped variadic null arguments require an
explicit nullable pointer cast. Integer/scalar casts into non-null raw
pointers are conservatively rejected: they have no non-null proof yet.
An integer can be explicitly cast to a nullable pointer; address-range validation and actual address validity are future work.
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
Take an immutable local copy and compare it with null. Early-return joins and simple short-circuit boolean refinement are recognized by the unified analyzer. Lifetime and interprocedural flow analysis are deferred. This is a conservative first pass, not a borrow checker.

## Current implementation

Run `cargo run -- check examples/nullability.flint`, or use
`flint::check(source)` / `flint::check_nullability(&program)`.

The pass checks resolvable direct calls (including forward declarations,
externs, inline modules and direct imports) and typed function values,
binding initialization, assignment, return values, casts, dereferences,
indexing and known field access. It tracks lexical locals, aliases,
aggregate field types and nested pointer contracts. Diagnostics include
source spans and argument position/name context.

Nullability now runs inside the unified [semantic analyzer](semantic.md), which also checks general types, scopes, mutability and conservative definite assignment. Memory lifetime, ownership, actual integer-address validity and effects of unsafe assembly remain outside its guarantees.
A non-null pointer is not necessarily a valid or dereferenceable address.
The parser alone accepts both types; use the check command to run this pass.

The syntax is intended to permit a nullable raw pointer to have the same
machine representation as its non-null counterpart, without an extra
boolean tag. Actual ABI and code generation remain to be implemented.
