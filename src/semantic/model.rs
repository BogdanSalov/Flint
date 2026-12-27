//! Stable semantic types, symbols, scopes, and per-expression type information.

use crate::{ast::{Nullability, Visibility}, token::{PrimitiveType as P, Span}};
use super::NullabilityErrorKind;
use std::{collections::HashMap, fmt};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SymbolId(pub usize);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScopeId(pub usize);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FunctionType {
    pub params: Vec<SemanticType>,
    pub result: Box<SemanticType>,
    pub variadic: bool,
    pub is_unsafe: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SemanticType {
    Error,
    Null,
    Primitive(P),
    Named { id: SymbolId, name: String },
    Pointer { mutable: bool, nullability: Nullability, target: Box<SemanticType> },
    Reference { mutable: bool, target: Box<SemanticType> },
    Array { element: Box<SemanticType>, length: u128 },
    Slice(Box<SemanticType>),
    Tuple(Vec<SemanticType>),
    Function(FunctionType),
    Range(Box<SemanticType>),
}

impl SemanticType {
    pub const VOID: Self = Self::Primitive(P::Void);
    pub const BOOL: Self = Self::Primitive(P::Bool);
    pub fn is_error(&self) -> bool { matches!(self, Self::Error) }
    pub fn is_integer(&self) -> bool { matches!(self, Self::Primitive(p) if p.is_integer()) }
    pub fn is_float(&self) -> bool { matches!(self, Self::Primitive(p) if p.is_float()) }
    pub fn is_number(&self) -> bool { self.is_integer() || self.is_float() }
    pub fn is_pointer(&self) -> bool { matches!(self, Self::Pointer {..} | Self::Reference {..}) }
    pub fn is_nullable(&self) -> bool { matches!(self, Self::Null | Self::Pointer {nullability: Nullability::Nullable, ..}) }
    pub fn contains_pointer(&self) -> bool {
        match self {
            Self::Pointer {..} | Self::Reference {..} | Self::Null => true,
            Self::Array {element, ..} | Self::Slice(element) | Self::Range(element) => element.contains_pointer(),
            Self::Tuple(xs) => xs.iter().any(Self::contains_pointer),
            Self::Function(f) => f.params.iter().any(Self::contains_pointer) || f.result.contains_pointer(),
            _ => false,
        }
    }
}
impl fmt::Display for SemanticType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn list(f: &mut fmt::Formatter<'_>, xs: &[SemanticType]) -> fmt::Result {
            for (i,x) in xs.iter().enumerate() { if i != 0 { f.write_str(", ")?; } write!(f, "{x}")?; }
            Ok(())
        }
        match self {
            Self::Error => f.write_str("<error>"), Self::Null => f.write_str("null"),
            Self::Primitive(p) => f.write_str(p.spelling()),
            Self::Named {name, ..} => f.write_str(name),
            Self::Pointer {mutable, nullability, target} => write!(f, "{}*{} {target}", if *nullability == Nullability::Nullable {"?"} else {""}, if *mutable {"mut"} else {"const"}),
            Self::Reference {mutable, target} => write!(f, "&{}{target}", if *mutable {"mut "} else {""}),
            Self::Array {element, length} => write!(f, "[{element}; {length}]"),
            Self::Slice(t) => write!(f, "[{t}]"),
            Self::Tuple(xs) => { f.write_str("(")?; list(f,xs)?; if xs.len()==1 {f.write_str(",")?;} f.write_str(")") },
            Self::Function(sig) => { if sig.is_unsafe {f.write_str("unsafe ")?;} f.write_str("fn(")?; list(f,&sig.params)?;
                if sig.variadic {if !sig.params.is_empty(){f.write_str(", ")?;} f.write_str("...")?;} write!(f, ") -> {}", sig.result) },
            Self::Range(t) => write!(f, "range<{t}>"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    Module, Import, Function, Method, Global, Constant, Struct, Union, Enum,
    EnumVariant, TypeAlias, Trait, Field, Parameter, Local, PatternBinding,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub id: SymbolId,
    pub name: String,
    pub qualified_name: String,
    pub kind: SymbolKind,
    pub visibility: Visibility,
    pub mutable: bool,
    pub span: Span,
    pub scope: Option<ScopeId>,
    pub ty: Option<SemanticType>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub id: ScopeId,
    pub parent: Option<ScopeId>,
    pub symbols: Vec<SymbolId>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueCategory { Value, Place { mutable: bool } }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpressionInfo {
    pub ty: SemanticType,
    pub symbol: Option<SymbolId>,
    pub category: ValueCategory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticErrorKind {
    DuplicateSymbol, UnknownName, UnknownType, PrivateSymbol, ImportCycle,
    AliasCycle, RecursiveLayout, InvalidType, TypeMismatch, InvalidLiteral,
    CannotInfer, InvalidOperator, InvalidCast, NotCallable, ArgumentCount,
    NotAssignable, ImmutableAssignment, Uninitialized, MissingReturn,
    InvalidControlFlow, InvalidConstant, InvalidPattern, NonExhaustiveMatch,
    UnknownMember, InvalidTrait, DuplicateImplementation, UnsafeRequired,
    Nullability(NullabilityErrorKind),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticDiagnostic {
    pub kind: SemanticErrorKind,
    pub span: Span,
    pub message: String,
    pub context: String,
}
impl fmt::Display for SemanticDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f,"{}:{}: {} ({})",self.span.start.line,self.span.start.column,self.message,self.context)
    }
}
impl std::error::Error for SemanticDiagnostic {}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SemanticOutput {
    pub options: SemanticOptions,
    /// Resolved enum variant used by a pattern (keyed by pattern span).
    pub pattern_variants: HashMap<Span, SymbolId>,
    /// Locals introduced by a match arm, shared by all or-pattern alternatives.
    pub pattern_bindings: HashMap<Span, Vec<SymbolId>>,
    /// Evaluated symbolic enum tags, independent of physical enum layout.
    pub enum_discriminants: HashMap<SymbolId, i128>,
    pub symbols: Vec<Symbol>,
    pub scopes: Vec<Scope>,
    /// Keys refer to expression spans in the original AST.
    pub expressions: HashMap<Span, ExpressionInfo>,
    /// Type syntax spans and their resolved semantic types.
    pub types: HashMap<Span, SemanticType>,
    pub diagnostics: Vec<SemanticDiagnostic>,
}
impl SemanticOutput {
    pub fn is_ok(&self) -> bool { self.diagnostics.is_empty() }
    pub fn symbol(&self, id: SymbolId) -> Option<&Symbol> { self.symbols.get(id.0) }
    pub fn expression(&self, span: Span) -> Option<&ExpressionInfo> { self.expressions.get(&span) }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SemanticOptions {
    /// Target pointer width for checking usize/isize literal bounds.
    pub pointer_bits: u32,
}
impl Default for SemanticOptions { fn default() -> Self { Self {pointer_bits: 64} } }
