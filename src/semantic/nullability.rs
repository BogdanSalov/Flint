use crate::ast::*;
use crate::token::Span;
use std::{collections::HashMap, fmt};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NullabilityErrorKind {
    NullNotAllowed,
    NullableToNonNull,
    NestedNullabilityMismatch,
    NullableDereference,
    CannotProveNonNull,
    InvalidPointerValue,
    UntypedNull,
    UnresolvedPointerCall,
    MutableBorrowOfImmutablePointer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NullabilityDiagnostic {
    pub kind: NullabilityErrorKind,
    pub span: Span,
    pub context: String,
}

impl fmt::Display for NullabilityDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self.kind {
            NullabilityErrorKind::NullNotAllowed => "null is not allowed here",
            NullabilityErrorKind::NullableToNonNull => "nullable pointer cannot be used as a non-null pointer",
            NullabilityErrorKind::NestedNullabilityMismatch => "nested pointer nullability must match",
            NullabilityErrorKind::NullableDereference => "nullable pointer must be proven non-null before accessing its target",
            NullabilityErrorKind::CannotProveNonNull => "cannot prove that the value is a non-null pointer",
            NullabilityErrorKind::InvalidPointerValue => "value is not a compatible pointer or reference",
            NullabilityErrorKind::UntypedNull => "null requires an explicit nullable pointer type",
            NullabilityErrorKind::UnresolvedPointerCall => "cannot determine the nullability contract of this call",
            NullabilityErrorKind::MutableBorrowOfImmutablePointer => "cannot mutably borrow an immutable pointer binding",
        };
        write!(f, "{}:{}: {} ({})", self.span.start.line, self.span.start.column, message, self.context)
    }
}
impl std::error::Error for NullabilityDiagnostic {}

type Qname = Vec<String>;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ty {
    Unknown,
    Null,
    Scalar,
    Pointer(Nullability, Box<Ty>),
    Ref(Box<Ty>),
    Sequence(Box<Ty>),
    ArrayValue(Vec<Ty>),
    Tuple(Vec<Ty>),
    Named(Qname),
    Function(Vec<Ty>, Box<Ty>),
}

impl Ty {
    fn non_null(&self) -> bool { matches!(self, Ty::Pointer(Nullability::NonNull, _) | Ty::Ref(_)) }
    fn maybe_null(&self) -> bool { matches!(self, Ty::Null | Ty::Pointer(Nullability::Nullable, _)) }
    fn is_pointer(&self) -> bool { matches!(self, Ty::Pointer(..) | Ty::Ref(_)) }
}

#[derive(Clone)]
struct Local {
    ty: Ty,
    mutable: bool,
}

#[derive(Default)]
struct Index<'a> {
    functions: HashMap<Qname, (&'a Function, Qname)>,
    globals: HashMap<Qname, (&'a Binding, Qname)>,
    aliases: HashMap<Qname, (&'a Type, Qname)>,
    fields: HashMap<Qname, (&'a [Field], Qname)>,
    imports: HashMap<Qname, Qname>,
}

fn path_names(path: &Path) -> Qname { path.kind.iter().map(|x| x.kind.clone()).collect() }
fn qualified(module: &[String], name: &str) -> Qname {
    let mut out = module.to_vec();
    out.push(name.to_owned());
    out
}

impl<'a> Index<'a> {
    fn collect(&mut self, items: &'a [Item], module: &[String]) {
        for item in items {
            match &item.kind {
                ItemKind::Function(f) => { self.functions.insert(qualified(module, &f.name.kind), (f, module.to_vec())); }
                ItemKind::Global { binding, .. } => {
                    self.globals.insert(qualified(module, &binding.name.kind), (binding, module.to_vec()));
                }
                ItemKind::TypeAlias { name, target, .. } => {
                    self.aliases.insert(qualified(module, &name.kind), (target, module.to_vec()));
                }
                ItemKind::Struct { name, fields, .. } | ItemKind::Union { name, fields, .. } => {
                    self.fields.insert(qualified(module, &name.kind), (fields.as_slice(), module.to_vec()));
                }
                ItemKind::Import { path, alias, .. } => {
                    let target = path_names(path);
                    if let Some(name) = alias.as_ref().map(|a| &a.kind).or_else(|| target.last()) {
                        self.imports.insert(qualified(module, name), target.clone());
                    }
                }
                ItemKind::Module { path, items: Some(items), .. } => {
                    let mut child = module.to_vec();
                    child.extend(path_names(path));
                    self.collect(items, &child);
                }
                _ => {}
            }
        }
    }

    fn find_key<V>(&self, map: &HashMap<Qname, V>, module: &[String], path: &[String]) -> Option<Qname> {
        for size in (0..=module.len()).rev() {
            let mut key = module[..size].to_vec();
            key.extend_from_slice(path);
            if map.contains_key(&key) { return Some(key); }
            if let Some(first) = path.first() {
                if let Some(imported) = self.imports.get(&qualified(&module[..size], first)) {
                    // Imports resolve directly relative to their declaring
                    // module or the root; no recursive import expansion.
                    for parent in (0..=size).rev() {
                        let mut key = module[..parent].to_vec();
                        key.extend_from_slice(imported);
                        key.extend_from_slice(&path[1..]);
                        if map.contains_key(&key) { return Some(key); }
                    }
                }
            }
        }
        None
    }

    fn ty(&self, ty: &Type, module: &[String]) -> Ty { self.ty_inner(ty, module, 0) }
    fn ty_inner(&self, ty: &Type, module: &[String], depth: usize) -> Ty {
        if depth >= 64 { return Ty::Unknown; }
        let child = |ty: &Type| self.ty_inner(ty, module, depth + 1);
        match &ty.kind {
            TypeKind::Primitive(_) => Ty::Scalar,
            TypeKind::Pointer { nullability, target, .. } => Ty::Pointer(*nullability, Box::new(child(target))),
            TypeKind::Reference { target, .. } => Ty::Ref(Box::new(child(target))),
            TypeKind::Array { element, .. } | TypeKind::Slice(element) => Ty::Sequence(Box::new(child(element))),
            TypeKind::Tuple(elements) => Ty::Tuple(elements.iter().map(child).collect()),
            TypeKind::Function { params, result } => Ty::Function(params.iter().map(child).collect(), Box::new(child(result))),
            TypeKind::Named(path) => {
                let names = path_names(path);
                if let Some(key) = self.find_key(&self.aliases, module, &names) {
                    let (target, alias_module) = &self.aliases[&key];
                    self.ty_inner(target, alias_module, depth + 1)
                } else if let Some(key) = self.find_key(&self.fields, module, &names) {
                    Ty::Named(key)
                } else { Ty::Named(names) }
            }
        }
    }

    fn function_ty(&self, f: &Function, module: &[String]) -> Ty {
        Ty::Function(f.params.iter().map(|p| self.ty(&p.ty, module)).collect(), Box::new(self.ty(&f.return_type, module)))
    }
}

/// Compare nested nullability invariantly. Widening a pointer is allowed only
/// at the outermost level: e.g. *mut ?*mut u8 is NOT interchangeable with
/// *mut *mut u8 in either direction.
fn nested_mismatch(expected: &Ty, actual: &Ty) -> bool {
    match (expected, actual) {
        (Ty::Pointer(a, p), Ty::Pointer(b, q)) => a != b || nested_mismatch(p, q),
        (Ty::Ref(p), Ty::Ref(q)) | (Ty::Sequence(p), Ty::Sequence(q)) => nested_mismatch(p, q),
        (Ty::Tuple(a), Ty::Tuple(b)) => a.iter().zip(b).any(|(p, q)| nested_mismatch(p, q)),
        (Ty::Function(a, r), Ty::Function(b, s)) => nested_mismatch(r, s) || a.iter().zip(b).any(|(p,q)| nested_mismatch(p,q)),
        // A change in type shape cannot erase or invent a nested contract.
        _ => contains_null_contract(expected) || contains_null_contract(actual),
    }
}

fn contains_null_contract(ty: &Ty) -> bool {
    match ty {
        Ty::Pointer(..) | Ty::Ref(_) | Ty::Null => true,
        Ty::Sequence(t) => contains_null_contract(t),
        Ty::Tuple(v) | Ty::ArrayValue(v) => v.iter().any(contains_null_contract),
        Ty::Function(a,r) => a.iter().any(contains_null_contract) || contains_null_contract(r),
        _ => false,
    }
}

struct Checker<'a> {
    index: Index<'a>,
    scopes: Vec<HashMap<String, Local>>,
    diagnostics: Vec<NullabilityDiagnostic>,
    module: Qname,
    return_type: Option<Ty>,
}

pub fn check_nullability(program: &Program) -> Vec<NullabilityDiagnostic> {
    let mut index = Index::default();
    index.collect(&program.items, &[]);
    let mut checker = Checker { index, scopes: Vec::new(), diagnostics: Vec::new(), module: Vec::new(), return_type: None };
    checker.items(&program.items);
    checker.diagnostics
}

impl Checker<'_> {
    fn emit(&mut self, kind: NullabilityErrorKind, span: Span, context: &str) {
        self.diagnostics.push(NullabilityDiagnostic { kind, span, context: context.to_owned() });
    }

    fn expect(&mut self, expected: &Ty, actual: &Ty, span: Span, context: &str) {
        use NullabilityErrorKind as E;
        if let (Ty::Sequence(element), Ty::ArrayValue(values)) = (expected, actual) {
            for value in values { self.expect(element, value, span, context); }
            return;
        }
        if let (Ty::Tuple(expected), Ty::Tuple(actual)) = (expected, actual) {
            for (a,b) in expected.iter().zip(actual) { self.expect(a, b, span, context); }
            return;
        }
        let error = match (expected, actual) {
            (Ty::Pointer(Nullability::Nullable, _), Ty::Null) => None,
            (Ty::Unknown, _) => None,
            (_, Ty::Null) => Some(E::NullNotAllowed),
            (Ty::Pointer(Nullability::NonNull, _), Ty::Pointer(Nullability::Nullable, _)) => Some(E::NullableToNonNull),
            (Ty::Ref(_), Ty::Pointer(Nullability::Nullable, _)) => Some(E::NullableToNonNull),
            (Ty::Pointer(_, p), Ty::Pointer(_, q)) | (Ty::Ref(p), Ty::Ref(q)) =>
                nested_mismatch(p, q).then_some(E::NestedNullabilityMismatch),
            (Ty::Function(_, _), Ty::Function(_, _)) | (Ty::Sequence(_), Ty::Sequence(_)) =>
                nested_mismatch(expected, actual).then_some(E::NestedNullabilityMismatch),
            (expected, Ty::Unknown) if expected.non_null() => Some(E::CannotProveNonNull),
            (expected, _) if expected.is_pointer() => Some(E::InvalidPointerValue),
            _ => None,
        };
        if let Some(error) = error { self.emit(error, span, context); }
    }

    fn local(&self, name: &str) -> Option<Local> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name)).cloned()
    }
    fn declare(&mut self, name: &str, local: Local) {
        if let Some(scope) = self.scopes.last_mut() { scope.insert(name.to_owned(), local); }
    }
    fn value(&self, path: &Path) -> Ty {
        let names = path_names(path);
        if names.len() == 1 {
            if let Some(local) = self.local(&names[0]) { return local.ty; }
        }
        if let Some(key) = self.index.find_key(&self.index.globals, &self.module, &names) {
            let (binding, module) = &self.index.globals[&key];
            return binding.ty.as_ref().map_or(Ty::Unknown, |ty| self.index.ty(ty, module));
        }
        if let Some(key) = self.index.find_key(&self.index.functions, &self.module, &names) {
            let (f, module) = &self.index.functions[&key];
            return self.index.function_ty(f, module);
        }
        Ty::Unknown
    }
    fn items(&mut self, items: &[Item]) {
        for item in items {
            match &item.kind {
                ItemKind::Function(f) => self.function(f),
                ItemKind::Global {binding, ..} => self.binding(binding),
                ItemKind::Module {path, items: Some(items), ..} => {
                    let size = self.module.len();
                    self.module.extend(path_names(path));
                    self.items(items);
                    self.module.truncate(size);
                }
                ItemKind::Trait {items, ..} | ItemKind::Impl {items, ..} => self.items(items),
                _ => {}
            }
        }
    }

    fn function(&mut self, f: &Function) {
        let Some(body) = &f.body else { return; };
        self.scopes.push(HashMap::new());
        let saved = self.return_type.replace(self.index.ty(&f.return_type, &self.module));
        for param in &f.params {
            let ty = self.index.ty(&param.ty, &self.module);
            self.declare(&param.name.kind, Local { ty, mutable: param.mutable });
        }
        self.block(body, None);
        self.return_type = saved;
        self.scopes.pop();
    }

    fn binding(&mut self, binding: &Binding) {
        let actual = binding.initializer.as_ref().map(|expr| self.expr(expr));
        let expected = binding.ty.as_ref().map(|ty| self.index.ty(ty, &self.module));
        if let (Some(expr), Some(actual), Some(expected)) = (&binding.initializer, &actual, &expected) {
            self.expect(expected, actual, expr.span, "initializer");
        } else if let (Some(expr), Some(Ty::Null)) = (&binding.initializer, &actual) {
            self.emit(NullabilityErrorKind::UntypedNull, expr.span, "initializer");
        }
        let ty = expected.or(actual).unwrap_or(Ty::Unknown);
        self.declare(&binding.name.kind, Local {ty, mutable: binding.mutable});
    }

    fn block(&mut self, block: &Block, refinement: Option<(String, Local)>) {
        self.scopes.push(HashMap::new());
        if let Some((name, local)) = refinement { self.declare(&name, local); }
        for statement in &block.kind { self.stmt(statement); }
        self.scopes.pop();
    }

    /// Recognize a simple, direct comparison of an immutable local with null.
    /// No global or mutable-local narrowing, no interprocedural flow claims.
    fn refinement(&self, condition: &Expr, truth: bool) -> Option<(String, Local)> {
        let ExprKind::Binary {op, left, right} = &ungroup(condition).kind else { return None; };
        if !matches!((op, truth), (BinaryOp::NotEqual, true) | (BinaryOp::Equal, false)) { return None; }
        let (name, null) = if is_null(left) { (right, left) } else { (left, right) };
        if !is_null(null) { return None; }
        let ExprKind::Name(path) = &ungroup(name).kind else { return None; };
        if path.kind.len() != 1 { return None; }
        let name = path.kind[0].kind.clone();
        let local = self.local(&name)?;
        if local.mutable { return None; }
        if let Ty::Pointer(Nullability::Nullable, target) = local.ty {
            Some((name, Local {ty: Ty::Pointer(Nullability::NonNull, target), mutable: false}))
        } else { None }
    }

    fn stmt(&mut self, statement: &Stmt) {
        match &statement.kind {
            StmtKind::Binding(binding) => self.binding(binding),
            StmtKind::Expression(expr) => { self.expr(expr); }
            StmtKind::Block(block) | StmtKind::Unsafe(block) | StmtKind::Loop(block) => self.block(block, None),
            StmtKind::Return(Some(expr)) => {
                let actual = self.expr(expr);
                if let Some(expected) = self.return_type.clone() { self.expect(&expected, &actual, expr.span, "return value"); }
            }
            StmtKind::If { condition, then_block, else_branch } => {
                self.expr(condition);
                let yes = self.refinement(condition, true);
                let no = self.refinement(condition, false);
                self.block(then_block, yes);
                if let Some(branch) = else_branch {
                    self.scopes.push(HashMap::new());
                    if let Some((name, local)) = no { self.declare(&name, local); }
                    self.stmt(branch);
                    self.scopes.pop();
                }
            }
            StmtKind::While {condition, body} => {
                self.expr(condition);
                let refined = self.refinement(condition, true);
                self.block(body, refined);
            }
            StmtKind::For {name, iterable, body} => {
                let iterable = self.expr(iterable);
                let element = match iterable { Ty::Sequence(e) => *e, Ty::ArrayValue(v) => join_values(v), _ => Ty::Unknown };
                self.block(body, Some((name.kind.clone(), Local {ty: element, mutable: false})));
            }
            StmtKind::Match {value, arms} => {
                self.expr(value);
                for arm in arms {
                    self.scopes.push(HashMap::new());
                    self.pattern_bindings(&arm.pattern);
                    if let Some(guard) = &arm.guard { self.expr(guard); }
                    match &arm.body {
                        ArmBody::Block(b) => self.block(b, None),
                        ArmBody::Expression(e) => { self.expr(e); }
                    }
                    self.scopes.pop();
                }
            }
            StmtKind::Defer(inner) => {
                // Refinements are limited to immutable local bindings.
                // Deferred lifetimes remain the responsibility of a later pass.
                self.stmt(inner);
            }
            _ => {}
        }
    }

    fn pattern_bindings(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Name(path) if path.kind.len() == 1 =>
                self.declare(&path.kind[0].kind, Local {ty: Ty::Unknown, mutable: false}),
            PatternKind::Tuple(fields) | PatternKind::Variant {fields, ..} | PatternKind::Or(fields) =>
                for field in fields { self.pattern_bindings(field); },
            _ => {}
        }
    }

    fn access_target(&mut self, ty: Ty, span: Span, context: &str) -> Ty {
        match ty {
            Ty::Null => { self.emit(NullabilityErrorKind::NullableDereference, span, context); Ty::Unknown }
            Ty::Pointer(nullable, target) => {
                if nullable == Nullability::Nullable { self.emit(NullabilityErrorKind::NullableDereference, span, context); }
                *target
            }
            Ty::Ref(target) | Ty::Sequence(target) => *target,
            Ty::ArrayValue(values) => join_values(values),
            _ => Ty::Unknown,
        }
    }

    fn member(&mut self, mut base: Ty, name: &str, span: Span) -> Ty {
        if base.is_pointer() || base == Ty::Null {
            base = self.access_target(base, span, "member access");
        }
        if let Ty::Named(key) = base {
            if let Some((fields, module)) = self.index.fields.get(&key) {
                if let Some(field) = fields.iter().find(|field| field.name.kind == name) {
                    return self.index.ty(&field.ty, module);
                }
            }
        }
        Ty::Unknown
    }

    fn expr(&mut self, expr: &Expr) -> Ty {
        match &expr.kind {
            ExprKind::Literal(lit) => if lit.kind == LiteralKind::Null { Ty::Null } else { Ty::Scalar },
            ExprKind::Name(path) => self.value(path),
            ExprKind::Group(inner) => self.expr(inner),
            ExprKind::Tuple(elements) => Ty::Tuple(elements.iter().map(|e| self.expr(e)).collect()),
            ExprKind::Array(elements) => Ty::ArrayValue(elements.iter().map(|e| self.expr(e)).collect()),
            ExprKind::Unary { op, operand } => {
                let value = self.expr(operand);
                match op {
                    UnaryOp::Dereference => self.access_target(value, operand.span, "dereference"),
                    UnaryOp::AddressOf | UnaryOp::AddressOfMut => {
                        if *op == UnaryOp::AddressOfMut {
                            if let ExprKind::Name(path) = &ungroup(operand).kind {
                                if path.kind.len() == 1 {
                                    if let Some(local) = self.local(&path.kind[0].kind) {
                                        if !local.mutable && local.ty.is_pointer() {
                                            self.emit(NullabilityErrorKind::MutableBorrowOfImmutablePointer, operand.span, "mutable borrow");
                                        }
                                    }
                                }
                            }
                        }
                        Ty::Ref(Box::new(value))
                    },
                    UnaryOp::Volatile => value,
                    _ => Ty::Scalar,
                }
            }
            ExprKind::Binary {op, left, right} => {
                let a = self.expr(left);
                let b = self.expr(right);
                if matches!(op, BinaryOp::Equal | BinaryOp::NotEqual | BinaryOp::Less | BinaryOp::LessEqual
                    | BinaryOp::Greater | BinaryOp::GreaterEqual | BinaryOp::LogicalAnd | BinaryOp::LogicalOr) {
                    Ty::Scalar
                } else if a.is_pointer() || b.is_pointer() || a.maybe_null() || b.maybe_null() {
                    // Pointer arithmetic does not automatically preserve a
                    // non-null proof.
                    Ty::Unknown
                } else { Ty::Scalar }
            }
            ExprKind::Assign {op, target, value} => {
                let expected = self.expr(target);
                let actual = self.expr(value);
                if *op == AssignOp::Assign {
                    self.expect(&expected, &actual, value.span, "assignment");
                } else if expected.non_null() {
                    self.emit(NullabilityErrorKind::CannotProveNonNull, expr.span, "compound pointer assignment");
                }
                expected
            }
            ExprKind::Cast {value, target} => {
                let actual = self.expr(value);
                let expected = self.index.ty(target, &self.module);
                if expected.is_pointer() {
                    match (&expected, &actual) {
                        (Ty::Pointer(_, p), Ty::Ref(q)) => {
                            if nested_mismatch(p, q) {
                                self.emit(NullabilityErrorKind::NestedNullabilityMismatch, value.span, "cast");
                            }
                        }
                        (Ty::Pointer(Nullability::Nullable, _), Ty::Scalar) => {}
                        (Ty::Pointer(Nullability::NonNull, _), Ty::Scalar) => {
                            self.emit(NullabilityErrorKind::CannotProveNonNull, value.span, "integer-to-pointer cast");
                        }
                        _ => self.expect(&expected, &actual, value.span, "cast"),
                    }
                }
                expected
            }
            ExprKind::Call {callee, args} => {
                let callable = self.expr(callee);
                let label = if let ExprKind::Name(path) = &ungroup(callee).kind { path_names(path).join("::") } else { "<expression>".into() };
                let actuals: Vec<_> = args.iter().map(|arg| self.expr(arg)).collect();
                if let Ty::Function(params, result) = callable {
                    for (i, ((arg, actual), expected)) in args.iter().zip(&actuals).zip(&params).enumerate() {
                        self.expect(expected, actual, arg.span, &format!("argument {} of {}", i + 1, label));
                    }
                    // An untyped extra argument has no declared nullability.
                    for (arg, actual) in args.iter().zip(&actuals).skip(params.len()) {
                        if *actual == Ty::Null { self.emit(NullabilityErrorKind::UntypedNull, arg.span, "untyped argument"); }
                    }
                    *result
                } else {
                    for (arg, actual) in args.iter().zip(&actuals) {
                        if contains_null_contract(actual) {
                            self.emit(NullabilityErrorKind::UnresolvedPointerCall, arg.span, &label);
                        }
                    }
                    Ty::Unknown
                }
            }
            ExprKind::Index {base, index} => {
                let base_ty = self.expr(base);
                self.expr(index);
                self.access_target(base_ty, base.span, "indexing")
            }
            ExprKind::Member {base, name} => {
                let base_ty = self.expr(base);
                self.member(base_ty, &name.kind, base.span)
            }
            ExprKind::SizeOf(_) | ExprKind::AlignOf(_) => Ty::Scalar,
        }
    }
}

fn ungroup(mut expr: &Expr) -> &Expr {
    while let ExprKind::Group(inner) = &expr.kind { expr = inner; }
    expr
}
fn is_null(expr: &Expr) -> bool {
    matches!(&ungroup(expr).kind, ExprKind::Literal(Literal {kind: LiteralKind::Null, ..}))
}
fn join_values(values: Vec<Ty>) -> Ty {
    let mut it = values.into_iter();
    let Some(mut joined) = it.next() else { return Ty::Unknown; };
    for value in it {
        if joined == value { continue; }
        joined = match (joined, value) {
            (Ty::Null, Ty::Pointer(_, target)) | (Ty::Pointer(_, target), Ty::Null) =>
                Ty::Pointer(Nullability::Nullable, target),
            (Ty::Pointer(_, a), Ty::Pointer(_, b)) if a == b => Ty::Pointer(Nullability::Nullable, a),
            _ => Ty::Unknown,
        };
    }
    joined
}
