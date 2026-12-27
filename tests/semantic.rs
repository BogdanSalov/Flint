use flint::{check, check_with_options, SemanticErrorKind as E, SemanticOptions, SemanticType as T, PrimitiveType as P, SymbolKind};

fn good(source:&str)->flint::CheckOutput{
    let result=check(source);
    assert!(result.is_ok(),"lex={:?}\nparse={:?}\nsemantic={:?}",result.syntax.lexical_diagnostics,result.syntax.diagnostics,result.semantic.diagnostics);
    result
}
fn bad(source:&str,k:E){
    let result=check(source);
    assert!(result.syntax.is_ok(),"{source}: {:?}",result.syntax.diagnostics);
    assert!(!result.is_ok(),"accepted: {source}");
    assert!(result.semantic.diagnostics.iter().any(|d|d.kind==k),"{source}: expected {k:?}, got {:?}",result.semantic.diagnostics);
}

#[test]
fn all_examples_check(){
    good(include_str!("../examples/hello.flint"));
    good(include_str!("../examples/systems.flint"));
    good(include_str!("../examples/nullability.flint"));
}
#[test]
fn strict_primitive_types_and_explicit_casts(){
    good("fn f(a: u8, b: u32) -> u32 { return a as u32 + b; }");
    bad("fn f(a: u8, b: u32) -> u32 { return a + b; }",E::TypeMismatch);
    bad("fn f() -> void { let x: u8 = true; }",E::TypeMismatch);
    bad("fn f() -> void { let x: u32 = 1u8; }",E::TypeMismatch);
    bad("fn f() -> void { let x: f64 = 1u32; }",E::TypeMismatch);
    bad("fn f() -> void { let b = true; let x = b as u32; }",E::InvalidCast);
}
#[test]
fn literals_context_and_integer_bounds(){
    good("fn f(a: u64) -> u64 { let small: i8 = -128; let b: u128 = 340282366920938463463374607431768211455u128; return 1 + a; }");
    for source in ["fn f() -> void {let x: u8 = 256;}","fn f() -> void {let x: i8 = -129;}","fn f() -> void {let x = 128i8;}","fn f() -> void {let x: u8 = -1;}","fn f() -> void {let x: f32 = 1e40f32;}"]{bad(source,E::InvalidLiteral);}
    let result=good("fn f() -> void { let a = 10; let b = 2.5; let c: u8 = 9; }");
    let find=|name:&str|result.semantic.symbols.iter().find(|s|s.name==name).unwrap().ty.clone().unwrap();
    assert_eq!(find("a"),T::Primitive(P::I32));assert_eq!(find("b"),T::Primitive(P::F64));assert_eq!(find("c"),T::Primitive(P::U8));
}
#[test]
fn target_pointer_width(){
    let source="fn f() -> void { let x: usize = 4294967296; }";
    good(source);
    let result=check_with_options(source,SemanticOptions{pointer_bits:32});
    assert!(result.semantic.diagnostics.iter().any(|d|d.kind==E::InvalidLiteral));
}
#[test]
fn typed_expressions_and_symbol_ids(){
    let source="fn add(a: u32, b: u32) -> u32 { return a + b; }";
    let result=good(source);
    let (span,info)=result.semantic.expressions.iter().find(|(s,_)|s.text(source)==Some("a + b")).unwrap();
    assert_eq!(info.ty,T::Primitive(P::U32));
    assert!(result.semantic.expression(*span).is_some());
    let (_,info)=result.semantic.expressions.iter().find(|(s,_)|s.text(source)==Some("a")).unwrap();
    assert_eq!(result.semantic.symbol(info.symbol.unwrap()).unwrap().kind,SymbolKind::Parameter);
    assert!(!result.semantic.scopes.is_empty());
}
#[test]
fn forward_calls_and_argument_counts(){
    good("fn first() -> u32 { return second(1); } fn second(a: u32) -> u32 { return a; }");
    bad("fn f(a: u8) -> void {} fn call() -> void { f(); }",E::ArgumentCount);
    bad("fn f() -> void {} fn call() -> void { f(1); }",E::ArgumentCount);
    bad("fn f(a: u8) -> void {} fn call() -> void { f(true); }",E::TypeMismatch);
    bad("fn call() -> void { let x = 1; x(); }",E::NotCallable);
    good("extern fn printf(fmt: *const u8, ...) -> void; fn f(p: *const u8) -> void { printf(p, 1); }");
}
#[test]
fn duplicate_names_and_lexical_scope(){
    bad("fn f() -> void {} fn f() -> void {}",E::DuplicateSymbol);
    bad("fn f(a: u8, a: u8) -> void {}",E::DuplicateSymbol);
    bad("fn f() -> void { let x = 1; let x = 2; }",E::DuplicateSymbol);
    bad("fn f() -> void { {let x = 1;} x; }",E::UnknownName);
    good("fn f(a: u8) -> u8 { { let a: bool = true; } return a; }");
}
#[test]
fn modules_imports_privacy_and_unknown_types(){
    good("module m { pub fn f() -> u32 { return 1; } } import m::f as g; fn x() -> u32 { return g(); }");
    bad("module m { fn private() -> void {} } fn f() -> void { m::private(); }",E::PrivateSymbol);
    good("module kernel::memory; import kernel::memory as mem;");
    bad("module kernel { module memory {} } import kernel::memory as mem;",E::PrivateSymbol);
    bad("import no::such;",E::UnknownName);
    bad("import b as a; import a as b;",E::ImportCycle);
    bad("fn f(x: Missing) -> void {}",E::UnknownType);
    bad("fn f() -> void {} type T = f;",E::InvalidType);
}
#[test]
fn aliases_and_recursive_nominals(){
    good("type Size = u64; struct Node { next: ?*mut Node, n: Size } fn f(x: Size) -> u64 { return x; }");
    bad("type A = B; type B = A;",E::AliasCycle);
    bad("struct A { b: B } struct B { a: A }",E::RecursiveLayout);
    bad("struct A { field: u8, field: bool }",E::DuplicateSymbol);
}
#[test]
fn void_not_a_value(){
    bad("fn f(a: void) -> void {}",E::InvalidType);
    bad("struct S { v: void }",E::InvalidType);
    bad("fn f() -> void {} fn g() -> void { let x = f(); }",E::InvalidType);
    good("fn f(p: *const void) -> void {}");
}
#[test]
fn assignments_mutability_and_places(){
    good("fn f() -> void { let x: u8; x = 1; let mut y: u8 = 2; y += x; }");
    bad("fn f() -> void { let x = 1; x = 2; }",E::ImmutableAssignment);
    bad("fn f() -> void { 1 = 2; }",E::NotAssignable);
    bad("fn f(p: *const u8) -> void { *p = 1; }",E::ImmutableAssignment);
    good("fn f(p: *mut u8) -> void { *p = 1; }");
    bad("fn f() -> void { let x = 1; let p = &mut x; }",E::ImmutableAssignment);
    bad("fn f(p: *const u8) -> void { let x = p as *mut u8; }",E::InvalidCast);
}
#[test]
fn initialization_flow(){
    bad("fn f() -> u32 { let x: u32; return x; }",E::Uninitialized);
    bad("fn f(b: bool) -> u32 { let mut x: u32; if b { x = 1; } return x; }",E::Uninitialized);
    good("fn f(b: bool) -> u32 { let x: u32; if b { x = 1; } else { x = 2; } return x; }");
    bad("fn f(b: bool) -> void { let x: u32; if b { x = 1; } x = 2; }",E::ImmutableAssignment);
    good("fn f(b: bool) -> u32 { let x: u32; if b { return 0; } else { x = 1; } return x; }");
    bad("fn f() -> u32 { let mut x: u32; while true { x = 1; break; } return x; }",E::Uninitialized);
}
#[test]
fn return_and_control_flow(){
    bad("fn f() -> u32 {}",E::MissingReturn);
    bad("fn f(b: bool) -> u32 { if b { return 1; } }",E::MissingReturn);
    bad("fn f() -> u32 { return; }",E::TypeMismatch);
    bad("fn f() -> void { return 1; }",E::TypeMismatch);
    bad("fn f() -> void { break; }",E::InvalidControlFlow);
    bad("fn f() -> void { defer { return; } }",E::InvalidControlFlow);
    good("fn f(b: bool) -> u32 { if b { return 1; } else { return 2; } }");
    good("fn infinite() -> u32 { loop {} }");
    bad("fn f() -> void { if 1 {} }",E::TypeMismatch);
    bad("fn f() -> void { while 3 {} }",E::TypeMismatch);
}
#[test]
fn constants_and_array_lengths(){
    good("const N: usize = 2 + 2; type A = [u8; N]; fn f() -> void { let a: A = [1,2,3,4]; const M: usize = 2; let b: [u8; M] = [1,2]; }");
    bad("type A = [u8; -1];",E::InvalidConstant);
    bad("type A = [u8; 1 / 0];",E::InvalidConstant);
    bad("type A = [u8; 1u8 + 2u32];",E::TypeMismatch);
    bad("fn f() -> u8 { return 1; } const C: u8 = f();",E::InvalidConstant);
    bad("const A: u8 = B; const B: u8 = A;",E::InvalidConstant);
}
#[test]
fn arrays_tuples_and_member_access(){
    good("struct R { field: u32 } fn f(r: &mut R) -> u32 { r.field = 1; let a: [u32; 2] = [1,2]; let t: (u8,bool) = (1,true); return a[1] + r.field; }");
    bad("fn f() -> void { let a: [u32; 2] = [1]; }",E::TypeMismatch);
    bad("fn f() -> void { let a: [u32; 2] = [1,2]; a[2]; }",E::InvalidOperator);
    bad("fn f() -> void { let a = []; }",E::CannotInfer);
    bad("struct R { field: u32 } fn f(r: &R) -> void { r.field = 1; }",E::ImmutableAssignment);
    bad("struct R { field: u32 } fn f(r: &R) -> void { r.missing; }",E::UnknownMember);
}
#[test]
fn enum_patterns_and_exhaustiveness(){
    good("enum E { A, B(u32) } fn f(e: E) -> u32 { match e { E::A => { return 0; } E::B(x) => { return x; } } }");
    bad("enum E { A, B } fn f(e: E) -> void { match e { E::A => {} } }",E::NonExhaustiveMatch);
    bad("enum E { A, B(u8) } fn f(e: E) -> void { match e { E::B() => {}, _ => {} } }",E::InvalidPattern);
    bad("fn f(b: bool) -> void { match b { true => {} } }",E::NonExhaustiveMatch);
    good("fn f(b: bool) -> u32 { match b { true => {return 1;} false => {return 2;} } }");
    bad("fn f(b: bool) -> void { match b { x | _ => {} } }",E::InvalidPattern);
    bad("enum E { A=1, B=1 }",E::InvalidConstant);
}
#[test]
fn trait_contracts_and_inherent_functions(){
    good("struct R {} trait Read { fn read(x: &R) -> u8; } impl Read for R { fn read(x: &R) -> u8 { return 1; } } impl R { fn count() -> u32 {return 2;} } fn f() -> u32 {return R::count();}");
    bad("struct R {} trait Read { fn read() -> u8; } impl Read for R {}",E::InvalidTrait);
    bad("struct R {} trait Read { fn read() -> u8; } impl Read for R { fn read() -> u32 {return 1;} }",E::InvalidTrait);
    bad("struct R {} trait Read {} impl Read for R {} impl Read for R {}",E::DuplicateImplementation);
}
#[test]
fn unsafe_context(){
    good("unsafe fn low() -> void { asm { nop } } fn f() -> void { unsafe { low(); } }");
    bad("fn f() -> void { asm { nop } }",E::UnsafeRequired);
    bad("unsafe fn low() -> void {} fn f() -> void { low(); }",E::UnsafeRequired);
    bad("union U { a: u8 } fn f(x: &U) -> u8 { return x.a; }",E::UnsafeRequired);
    good("union U { a: u8 } unsafe fn f(x: &U) -> u8 { return x.a; }");
}
#[test]
fn nullability_and_type_mutability_are_integrated(){
    use flint::NullabilityErrorKind as N;
    good("extern fn use_ptr(p: ?*const u8) -> void; fn f(p: *mut u8) -> void { use_ptr(p); }");
    bad("extern fn use_ptr(p: *mut u8) -> void; fn f(p: *const u8) -> void { use_ptr(p); }",E::TypeMismatch);
    bad("extern fn use_ptr(p: *mut u8) -> void; fn f(p: ?*mut u8) -> void { use_ptr(p); }",E::Nullability(N::NullableToNonNull));
    good("extern fn use_ptr(p: *mut u8) -> void; fn f(p: ?*mut u8) -> void { if p == null { return; } use_ptr(p); }");
}
#[test]
fn malformed_input_never_runs_semantics(){
    let result=check("fn broken( {");
    assert!(!result.is_ok());assert!(result.semantic.symbols.is_empty());
}
