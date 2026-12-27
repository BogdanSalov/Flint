use flint::{check, parse, NullabilityErrorKind as E};
use flint::ast::{ItemKind, Nullability as N, TypeKind};

fn valid(source: &str) {
    let result = check(source);
    assert!(result.is_ok(), "syntax: {:?}, nullability: {:?}, semantic: {:?}", result.syntax.diagnostics, result.diagnostics, result.semantic.diagnostics);
}
fn errors(source: &str) -> Vec<E> {
    let result = check(source);
    assert!(result.syntax.is_ok(), "invalid test syntax = {:?}", result.syntax.diagnostics);
    result.diagnostics.into_iter().map(|d| d.kind).collect()
}

#[test]
fn pointer_type_has_explicit_contract_and_span() {
    let source = "fn f(a: *mut u8, b: ?*const u8, c: *mut ?*mut u8) -> ?*mut u8 {}";
    let output = parse(source);
    assert!(output.is_ok());
    let ItemKind::Function(f) = &output.program.items[0].kind else { panic!("function"); };
    assert!(matches!(f.params[0].ty.kind, TypeKind::Pointer {nullability: N::NonNull, mutable: true, ..}));
    assert!(matches!(f.params[1].ty.kind, TypeKind::Pointer {nullability: N::Nullable, mutable: false, ..}));
    assert_eq!(f.params[1].ty.span.text(source), Some("?*const u8"));
    let TypeKind::Pointer {nullability: N::NonNull, target, ..} = &f.params[2].ty.kind else { panic!("pointer"); };
    assert!(matches!(target.kind, TypeKind::Pointer {nullability: N::Nullable, ..}));
    assert!(matches!(f.return_type.kind, TypeKind::Pointer {nullability: N::Nullable, ..}));
}
#[test]
fn question_mark_only_precedes_raw_pointer() {
    for source in ["type T = ?u8;", "type T = ?&u8;", "type T = *?mut u8;", "type T = ??*mut u8;"] {
        assert!(!parse(source).is_ok(), "{source}");
    }
}

#[test]
fn accepts_null_only_for_nullable_function_argument() {
    valid("fn opt(p: ?*mut u8) -> void {} fn f() -> void { opt(null); }");
    assert_eq!(errors("fn req(p: *mut u8) -> void {} fn f() -> void { req(null); }"), [E::NullNotAllowed]);
}
#[test]
fn pointer_widens_but_never_implicitly_narrows() {
    valid("fn opt(p: ?*mut u8) -> void {} fn f(p: *mut u8) -> void { opt(p); }");
    assert_eq!(errors("fn req(p: *mut u8) -> void {} fn f(p: ?*mut u8) -> void { req(p); }"), [E::NullableToNonNull]);
}
#[test]
fn signatures_can_appear_after_calls() {
    assert_eq!(errors("fn f() -> void { req(null); } extern fn req(p: *const u8) -> void;"), [E::NullNotAllowed]);
}
#[test]
fn aliases_modules_imports_and_shadowing() {
    assert_eq!(errors("module m { type NonNull = *mut u8; pub fn req(p: NonNull) -> void {} } import m::req as need; fn f() -> void { need(null); }"), [E::NullNotAllowed]);
    valid("fn take(p: *mut u8) -> void {} fn f(take: fn(?*mut u8) -> void) -> void { take(null); }");
}
#[test]
fn binding_assignment_and_return_contracts() {
    valid("fn f(p: *mut u8) -> ?*mut u8 { let mut x: ?*mut u8 = p; x = null; return x; }");
    assert_eq!(errors("fn f(p: ?*mut u8) -> *mut u8 { let mut x: *mut u8 = null; x = p; return null; }"),
        [E::NullNotAllowed, E::NullableToNonNull, E::NullNotAllowed]);
    assert_eq!(errors("fn f() -> void { let x = null; }"), [E::UntypedNull]);
}
#[test]
fn call_results_keep_nullability() {
    assert_eq!(errors("extern fn maybe() -> ?*mut u8; extern fn req(p: *mut u8) -> void; fn f() -> void { req(maybe()); }"),
        [E::NullableToNonNull]);
}
#[test]
fn immutable_locals_narrow_only_in_the_proven_branch() {
    valid("extern fn req(p: *mut u8) -> void; fn f(p: ?*mut u8) -> void { if p != null { req(p); } if null == p {} else { req(p); } }");
    assert_eq!(errors("extern fn req(p: *mut u8) -> void; fn f(p: ?*mut u8) -> void { if p != null { req(p); } req(p); }"), [E::NullableToNonNull]);
    assert_eq!(errors("extern fn req(p: *mut u8) -> void; fn f(mut p: ?*mut u8) -> void { if p != null { req(p); } }"), [E::NullableToNonNull]);
}
#[test]
fn nullable_dereference_and_index_are_rejected_unless_refined() {
    assert_eq!(errors("fn f(p: ?*mut u8) -> void { *p = 0; p[1] = 1; }"), [E::NullableDereference, E::NullableDereference]);
    valid("fn f(p: ?*mut u8) -> void { if p != null { *p = 0; p[1] = 1; } }");
}
#[test]
fn references_non_null_and_cast_cannot_trick_checker() {
    assert_eq!(errors("fn req(p: &u8) -> void {} fn f() -> void { req(null); }"), [E::NullNotAllowed]);
    assert_eq!(errors("fn f(p: ?*mut u8) -> void { let x = p as *mut u8; let y = null as *const u8; let z = 0 as *mut u8; }"),
        [E::NullableToNonNull, E::NullNotAllowed, E::CannotProveNonNull]);
    valid("fn f() -> void { let x: ?*mut u8 = 0 as ?*mut u8; let y: u8 = 1; let p: *const u8 = &y as *const u8; }");
}
#[test]
fn cannot_change_nested_nullability_in_either_direction() {
    assert_eq!(errors("extern fn req(p: *mut *mut u8) -> void; extern fn opt(p: *mut ?*mut u8) -> void; fn f(a: *mut ?*mut u8, b: *mut *mut u8) -> void { req(a); opt(b); }"),
        [E::NestedNullabilityMismatch, E::NestedNullabilityMismatch]);
    valid("extern fn req(p: ?*mut ?*mut u8) -> void; fn f(p: *mut ?*mut u8) -> void { req(p); }");
}
#[test]
fn local_fields_and_typed_aggregate_initializers() {
    assert_eq!(errors("struct Pair { a: ?*mut u8 } extern fn req(p: *mut u8) -> void; fn f(pair: &Pair) -> void { req(pair.a); }"), [E::NullableToNonNull]);
    assert_eq!(errors("fn f(p: *mut u8) -> void { let x: [*mut u8; 2] = [p, null]; }"), [E::NullNotAllowed]);
}
#[test]
fn unresolved_pointer_calls_and_unknown_values_are_not_silently_accepted() {
    assert_eq!(errors("extern fn req(p: *mut u8) -> void; fn f() -> void { req(missing()); unknown(null); }"),
        [E::CannotProveNonNull, E::UnresolvedPointerCall]);
}
#[test]
fn rejects_mutable_alias_of_refined_binding() {
    assert_eq!(errors("fn f(p: ?*mut u8) -> void { if p != null { let pp = &mut p; } }"),
        [E::MutableBorrowOfImmutablePointer]);
}
#[test]
fn diagnostics_highlight_argument() {
    let source = "fn x(p: *mut u8) -> void {} fn f() -> void { x(null); }";
    let result = check(source);
    assert_eq!(result.diagnostics[0].span.text(source), Some("null"));
    assert_eq!(result.diagnostics[0].context, "argument 1 of x");
}
#[test]
fn previous_examples_pass_nullability() {
    valid(include_str!("../examples/hello.flint"));
    valid(include_str!("../examples/systems.flint"));
}
