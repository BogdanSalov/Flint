use flint::ast::*;
use flint::{parse, ParseErrorKind, PrimitiveType as P};

fn program(source: &str) -> Program {
    let output = parse(source);
    assert!(output.is_ok(), "lex: {:?}\nparse: {:?}", output.lexical_diagnostics, output.diagnostics);
    output.program
}
fn function(item: &Item) -> &Function {
    match &item.kind { ItemKind::Function(f) => f, other => panic!("expected function, got {other:?}") }
}
fn expression(source: &str) -> Expr {
    let tree = program(&format!("fn test() -> void {{ {source}; }}"));
    let body = function(&tree.items[0]).body.as_ref().unwrap();
    match &body.kind[0].kind { StmtKind::Expression(e) => e.clone(), other => panic!("{other:?}") }
}
fn ty(source: &str) -> Type {
    let tree = program(&format!("type T = {source};"));
    match &tree.items[0].kind { ItemKind::TypeAlias { target, .. } => target.clone(), other => panic!("{other:?}") }
}

#[test]
fn empty_program_and_full_span() {
    let src = "// empty\r\n";
    let tree = program(src);
    assert!(tree.items.is_empty());
    assert_eq!(tree.span.text(src), Some(src));
}
#[test]
fn example_parses() {
    let tree = program(include_str!("../examples/hello.flint"));
    assert_eq!(tree.items.len(), 3);
    let main = function(&tree.items[2]);
    assert_eq!(main.name.kind, "kernel_entry");
    assert_eq!(main.body.as_ref().unwrap().kind.len(), 7);
}
#[test]
fn typed_function_and_node_spans() {
    let src = "pub fn add(mut a: u64, b: u64,) -> u64 { return a + b; }";
    let tree = program(src);
    let f = function(&tree.items[0]);
    assert_eq!(tree.items[0].span.text(src), Some(src));
    assert_eq!(f.visibility, Visibility::Public);
    assert_eq!(f.name.span.text(src), Some("add"));
    assert_eq!(f.params.len(), 2);
    assert!(f.params[0].mutable);
    assert_eq!(f.params[0].ty.kind, TypeKind::Primitive(P::U64));
    assert_eq!(f.params[0].span.text(src), Some("mut a: u64"));
    assert_eq!(f.return_type.kind, TypeKind::Primitive(P::U64));
    let body = f.body.as_ref().unwrap();
    assert_eq!(body.span.text(src), Some("{ return a + b; }"));
    let StmtKind::Return(Some(value)) = &body.kind[0].kind else { panic!("return"); };
    assert_eq!(value.span.text(src), Some("a + b"));
    assert!(matches!(&value.kind, ExprKind::Binary { op: BinaryOp::Add, .. }));
}
#[test]
fn foreign_declaration_with_abi_and_variadics() {
    let tree = program(r#"pub unsafe extern "C" fn printf(fmt: *const u8, ...) -> i32;"#);
    let f = function(&tree.items[0]);
    assert!(f.is_unsafe && f.variadic);
    assert!(f.body.is_none());
    assert_eq!(f.foreign.as_ref().unwrap().abi.as_ref().unwrap().kind, "\"C\"");
    assert!(matches!(&f.params[0].ty.kind, TypeKind::Pointer { mutable: false, .. }));
}
#[test]
fn globals_locals_and_type_inference_syntax() {
    let tree = program("const MAX: usize = 10; static mut total: u32 = 0; fn f() -> void { let x = 2; let mut y: u32; const C: u8 = 1; }");
    let ItemKind::Global { binding, .. } = &tree.items[1].kind else { panic!("global"); };
    assert_eq!(binding.storage, Storage::Static);
    assert!(binding.mutable);
    let body = function(&tree.items[2]).body.as_ref().unwrap();
    let StmtKind::Binding(binding) = &body.kind[0].kind else { panic!("binding"); };
    assert!(binding.ty.is_none() && binding.initializer.is_some());
    let StmtKind::Binding(binding) = &body.kind[1].kind else { panic!("binding"); };
    assert!(binding.ty.is_some() && binding.initializer.is_none());
}
#[test]
fn aggregate_types_and_aliases() {
    let tree = program("pub struct Header { pub len: u32, ptr: *const u8, } union Value { a: i32, b: f32 } enum Result { Ok(u32), Err { code: i32 }, None = 0, } type Index = usize;");
    let ItemKind::Struct { fields, .. } = &tree.items[0].kind else { panic!("struct"); };
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].visibility, Visibility::Public);
    assert!(matches!(&tree.items[1].kind, ItemKind::Union { .. }));
    let ItemKind::Enum { variants, .. } = &tree.items[2].kind else { panic!("enum"); };
    assert!(matches!(&variants[0].payload, VariantPayload::Tuple(_)));
    assert!(matches!(&variants[1].payload, VariantPayload::Record(_)));
    assert!(variants[2].discriminant.is_some());
    assert!(matches!(&tree.items[3].kind, ItemKind::TypeAlias { .. }));
}
#[test]
fn modules_imports_traits_and_implementations() {
    let tree = program("module hw::ports; pub import hw::ports as p; module io { pub fn read() -> u8 { return 0; } } trait Read { fn read(p: &u8) -> u8; } impl Read for Device { fn read(p: &u8) -> u8 { return *p; } } impl Device { fn reset() -> void {} }");
    assert!(matches!(&tree.items[0].kind, ItemKind::Module { items: None, .. }));
    assert!(matches!(&tree.items[1].kind, ItemKind::Import { alias: Some(_), .. }));
    let ItemKind::Module { items: Some(items), .. } = &tree.items[2].kind else { panic!("module"); };
    assert_eq!(items.len(), 1);
    let ItemKind::Trait { items, .. } = &tree.items[3].kind else { panic!("trait"); };
    assert!(function(&items[0]).body.is_none());
    assert!(matches!(&tree.items[4].kind, ItemKind::Impl { trait_type: Some(_), .. }));
    assert!(matches!(&tree.items[5].kind, ItemKind::Impl { trait_type: None, .. }));
}
#[test]
fn composite_type_syntax() {
    let t = ty("*mut [u8; 64]");
    let TypeKind::Pointer { mutable: true, target, nullability: Nullability::NonNull } = t.kind else { panic!("pointer"); };
    assert!(matches!(target.kind, TypeKind::Array { .. }));
    let t = ty("&&mut hw::Device");
    let TypeKind::Reference { mutable: false, target } = t.kind else { panic!("outer reference"); };
    assert!(matches!(target.kind, TypeKind::Reference { mutable: true, .. }));
    assert!(matches!(ty("[u8]").kind, TypeKind::Slice(_)));
    assert!(matches!(ty("(i32, bool,)").kind, TypeKind::Tuple(v) if v.len() == 2));
    assert!(matches!(ty("(u32)").kind, TypeKind::Primitive(P::U32)));
    assert!(matches!(ty("fn(*const u8, usize) -> void").kind, TypeKind::Function { params, .. } if params.len() == 2));
}
#[test]
fn arithmetic_precedence_and_associativity() {
    let e = expression("a + b * c - d");
    let ExprKind::Binary { op: BinaryOp::Subtract, left, .. } = e.kind else { panic!("subtract"); };
    let ExprKind::Binary { op: BinaryOp::Add, right, .. } = left.kind else { panic!("add"); };
    assert!(matches!(right.kind, ExprKind::Binary { op: BinaryOp::Multiply, .. }));
    let e = expression("a = b += c");
    let ExprKind::Assign { op: AssignOp::Assign, value, .. } = e.kind else { panic!("assign"); };
    assert!(matches!(value.kind, ExprKind::Assign { op: AssignOp::Add, .. }));
}
#[test]
fn bitwise_comparison_logical_and_range_precedence() {
    let e = expression("a || b && c == d << 1 + 2");
    let ExprKind::Binary { op: BinaryOp::LogicalOr, right, .. } = e.kind else { panic!("or"); };
    let ExprKind::Binary { op: BinaryOp::LogicalAnd, right, .. } = right.kind else { panic!("and"); };
    let ExprKind::Binary { op: BinaryOp::Equal, right, .. } = right.kind else { panic!("equal"); };
    let ExprKind::Binary { op: BinaryOp::ShiftLeft, right, .. } = right.kind else { panic!("shift"); };
    assert!(matches!(right.kind, ExprKind::Binary { op: BinaryOp::Add, .. }));
    assert!(matches!(expression("0..=n + 1").kind, ExprKind::Binary { op: BinaryOp::RangeInclusive, .. }));
}
#[test]
fn postfix_unary_and_cast_binding() {
    let e = expression("*f(1).field[2] as u64 + 3");
    let ExprKind::Binary { op: BinaryOp::Add, left, .. } = e.kind else { panic!("add"); };
    let ExprKind::Cast { value, target } = left.kind else { panic!("cast"); };
    assert_eq!(target.kind, TypeKind::Primitive(P::U64));
    let ExprKind::Unary { op: UnaryOp::Dereference, operand } = value.kind else { panic!("deref"); };
    let ExprKind::Index { base, .. } = operand.kind else { panic!("index"); };
    let ExprKind::Member { base, .. } = base.kind else { panic!("member"); };
    assert!(matches!(base.kind, ExprKind::Call { .. }));
    assert!(matches!(expression("&mut x").kind, ExprKind::Unary { op: UnaryOp::AddressOfMut, .. }));
    assert!(matches!(expression("volatile *ptr").kind, ExprKind::Unary { op: UnaryOp::Volatile, .. }));
}
#[test]
fn literals_arrays_tuples_builtins() {
    let e = expression("[0xFFu16, 1.5f32, true, null, 'ї', \"x\",]");
    let ExprKind::Array(values) = e.kind else { panic!("array"); };
    assert_eq!(values.len(), 6);
    let ExprKind::Literal(lit) = &values[0].kind else { panic!("literal"); };
    assert_eq!(lit.text, "0xFFu16");
    assert!(matches!(lit.kind, LiteralKind::Integer { suffix: Some(P::U16), .. }));
    assert!(matches!(expression("(1, 2,)").kind, ExprKind::Tuple(v) if v.len() == 2));
    assert!(matches!(expression("(1)").kind, ExprKind::Group(_)));
    assert!(matches!(expression("sizeof([u8; 4])").kind, ExprKind::SizeOf(_)));
    assert!(matches!(expression("alignof(hw::Header)").kind, ExprKind::AlignOf(_)));
}
#[test]
fn control_flow_and_defer() {
    let tree = program("fn run() -> void { if a { return; } else if b { f(); } else {} while a { break; } for i in 0..10 { continue; } loop { defer close(); break; } defer { cleanup(); } }");
    let body = function(&tree.items[0]).body.as_ref().unwrap();
    assert_eq!(body.kind.len(), 5);
    let StmtKind::If { else_branch: Some(branch), .. } = &body.kind[0].kind else { panic!("if"); };
    assert!(matches!(&branch.kind, StmtKind::If { .. }));
    assert!(matches!(&body.kind[1].kind, StmtKind::While { .. }));
    assert!(matches!(&body.kind[2].kind, StmtKind::For { .. }));
    assert!(matches!(&body.kind[3].kind, StmtKind::Loop(_)));
    assert!(matches!(&body.kind[4].kind, StmtKind::Defer(_)));
}
#[test]
fn match_patterns_and_guards() {
    let tree = program("fn f() -> void { match value { 0 | 1 => reset(), Result::Ok(x) if x > 1 => { use_value(x); } -1 => fail(), _ => {}, } }");
    let body = function(&tree.items[0]).body.as_ref().unwrap();
    let StmtKind::Match { arms, .. } = &body.kind[0].kind else { panic!("match"); };
    assert_eq!(arms.len(), 4);
    assert!(matches!(&arms[0].pattern.kind, PatternKind::Or(v) if v.len() == 2));
    assert!(matches!(&arms[1].pattern.kind, PatternKind::Variant { .. }));
    assert!(arms[1].guard.is_some());
    assert!(matches!(&arms[2].pattern.kind, PatternKind::Negative(_)));
    assert!(matches!(&arms[3].pattern.kind, PatternKind::Wildcard));
}
#[test]
fn asm_preserves_body_and_source_span() {
    let raw = "\n mov eax, [rbx + 8]\n ; } comment\n";
    let source = format!("fn f() -> void {{ unsafe {{ asm {{{raw}}}; }} return; }}");
    let tree = program(&source);
    let body = function(&tree.items[0]).body.as_ref().unwrap();
    let StmtKind::Unsafe(block) = &body.kind[0].kind else { panic!("unsafe"); };
    let StmtKind::Asm(asm) = &block.kind[0].kind else { panic!("asm"); };
    assert_eq!(asm.text, raw);
    assert_eq!(asm.body_span.text(&source), Some(raw));
    assert!(block.kind[0].span.text(&source).unwrap().starts_with("asm"));
    assert!(matches!(&body.kind[1].kind, StmtKind::Return(None)));
}
#[test]
fn errors_recover_in_blocks_and_between_items() {
    let output = parse("fn first() -> void { let bad = ; let ok: u8 = 1; return; } junk; fn second() -> void {}");
    assert!(!output.is_ok());
    assert_eq!(output.diagnostics.len(), 2, "{:?}", output.diagnostics);
    assert_eq!(output.program.items.len(), 2);
    let body = function(&output.program.items[0]).body.as_ref().unwrap();
    assert_eq!(body.kind.len(), 2);
    assert!(matches!(&body.kind[0].kind, StmtKind::Binding(_)));
    assert_eq!(function(&output.program.items[1]).name.kind, "second");
}
#[test]
fn lexical_errors_remain_available() {
    let output = parse("fn fail() -> void { let n = 0b2; } fn ok() -> void {}");
    assert!(!output.is_ok());
    assert_eq!(output.lexical_diagnostics.len(), 1);
    assert_eq!(output.program.items.len(), 2);
}
#[test]
fn malformed_syntax_is_rejected() {
    for source in [
        "fn f(a) -> void {}", "fn f() {}", "fn f() -> void;",
        "fn f(...) -> void {}", "extern fn f() -> void {}",
        "fn f() -> void { let x; }", "const X = 1;", "static X: i32;",
        "fn f() -> void { const mut x: u8 = 1; }",
        "type T = *u8;", "fn f() -> void { if x return; }",
        "fn f() -> void { asm }", "fn f() -> void { return 1 }",
        "fn f() -> void { match x { 1 => foo() 2 => bar() } }",
        "enum E { Foo(u8) = 1 }", "pub impl T {}",
    ] {
        assert!(!parse(source).is_ok(), "accepted invalid syntax: {source}");
    }
}
#[test]
fn omitted_closing_brace_keeps_next_function() {
    let output = parse("fn broken() -> void { return; fn next() -> void {}");
    assert!(!output.is_ok());
    assert_eq!(output.program.items.len(), 1);
    assert_eq!(function(&output.program.items[0]).name.kind, "next");
}
#[test]
fn nesting_and_long_chain_have_diagnostics() {
    let source = format!("fn deep() -> void {{ {}1{}; }}", "(".repeat(100), ")".repeat(100));
    let result = parse(&source);
    assert!(result.diagnostics.iter().any(|d| d.kind == ParseErrorKind::NestingLimit));
    let source = format!("fn long() -> void {{ x{}; }}", "+1".repeat(200));
    let result = parse(&source);
    assert!(result.diagnostics.iter().any(|d| d.kind == ParseErrorKind::ExpressionChainLimit));
}
#[test]
fn parser_is_not_a_type_checker() {
    // Syntax succeeds even though the assignment and missing symbol should
    // be rejected by the future semantic analysis pass.
    let result = parse("fn f() -> u32 { let a: u32 = true; return unknown; }");
    assert!(result.is_ok());
}

#[test]
fn systems_example_parses() {
    let tree = program(include_str!("../examples/systems.flint"));
    assert_eq!(tree.items.len(), 8);
}
