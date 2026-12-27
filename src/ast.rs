//! Owned abstract syntax tree. Semantic types and symbol resolution belong to
//! later compiler passes; every syntax node retains its original source span.

use crate::token::{PrimitiveType, Radix, Span};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node<T> {
    pub kind: T,
    pub span: Span,
}

impl<T> Node<T> {
    pub fn new(kind: T, span: Span) -> Self { Self { kind, span } }
}

pub type Name = Node<String>;
pub type Path = Node<Vec<Name>>;
pub type Item = Node<ItemKind>;
pub type Type = Node<TypeKind>;
pub type Expr = Node<ExprKind>;
pub type Stmt = Node<StmtKind>;
pub type Block = Node<Vec<Stmt>>;
pub type Pattern = Node<PatternKind>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub items: Vec<Item>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility { Private, Public }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemKind {
    Function(Function),
    Global { visibility: Visibility, binding: Binding },
    Struct { visibility: Visibility, name: Name, fields: Vec<Field> },
    Union { visibility: Visibility, name: Name, fields: Vec<Field> },
    Enum { visibility: Visibility, name: Name, variants: Vec<Variant> },
    TypeAlias { visibility: Visibility, name: Name, target: Type },
    Module { visibility: Visibility, path: Path, items: Option<Vec<Item>> },
    Import { visibility: Visibility, path: Path, alias: Option<Name> },
    Trait { visibility: Visibility, name: Name, items: Vec<Item> },
    Impl { trait_type: Option<Type>, target: Type, items: Vec<Item> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub visibility: Visibility,
    pub name: Name,
    pub is_unsafe: bool,
    /// None for ordinary functions; Some for functions declared with extern.
    pub foreign: Option<Foreign>,
    pub params: Vec<Param>,
    pub variadic: bool,
    pub return_type: Type,
    /// Absent for external declarations or trait signatures.
    pub body: Option<Block>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foreign {
    /// Optional ABI string with its original quotes/escape spelling.
    pub abi: Option<Node<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub name: Name,
    pub mutable: bool,
    pub ty: Type,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub visibility: Visibility,
    pub name: Name,
    pub ty: Type,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub name: Name,
    pub payload: VariantPayload,
    pub discriminant: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VariantPayload {
    Unit,
    Tuple(Vec<Type>),
    Record(Vec<Field>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Storage { Let, Const, Static }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub storage: Storage,
    pub mutable: bool,
    pub name: Name,
    pub ty: Option<Type>,
    pub initializer: Option<Expr>,
    pub span: Span,
}

/// Raw pointer contracts; references are always non-null.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Nullability { NonNull, Nullable }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeKind {
    Primitive(PrimitiveType),
    Named(Path),
    Pointer { mutable: bool, nullability: Nullability, target: Box<Type> },
    Reference { mutable: bool, target: Box<Type> },
    Array { element: Box<Type>, length: Box<Expr> },
    Slice(Box<Type>),
    Tuple(Vec<Type>),
    Function { params: Vec<Type>, result: Box<Type> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StmtKind {
    Binding(Binding),
    Expression(Expr),
    Block(Block),
    Return(Option<Expr>),
    If { condition: Expr, then_block: Block, else_branch: Option<Box<Stmt>> },
    While { condition: Expr, body: Block },
    For { name: Name, iterable: Expr, body: Block },
    Loop(Block),
    Match { value: Expr, arms: Vec<MatchArm> },
    Break,
    Continue,
    Unsafe(Block),
    Defer(Box<Stmt>),
    Asm(Assembly),
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assembly {
    /// Raw target assembly code, including whitespace and comments.
    pub text: String,
    pub body_span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: ArmBody,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArmBody { Block(Block), Expression(Expr) }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternKind {
    Wildcard,
    Name(Path),
    Literal(Literal),
    Negative(Literal),
    Tuple(Vec<Pattern>),
    Variant { path: Path, fields: Vec<Pattern> },
    Or(Vec<Pattern>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Literal {
    pub kind: LiteralKind,
    /// Original spelling; decoding and numeric range checking happen later.
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiteralKind {
    Integer { radix: Radix, suffix: Option<PrimitiveType> },
    Float { suffix: Option<PrimitiveType> },
    Boolean(bool),
    Character,
    String,
    Null,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp { Positive, Negative, Not, BitNot, Dereference, AddressOf, AddressOfMut, Volatile }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinaryOp {
    Add, Subtract, Multiply, Divide, Remainder,
    Equal, NotEqual, Less, LessEqual, Greater, GreaterEqual,
    LogicalAnd, LogicalOr, BitAnd, BitOr, BitXor, ShiftLeft, ShiftRight,
    Range, RangeInclusive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Assign, Add, Subtract, Multiply, Divide, Remainder,
    BitAnd, BitOr, BitXor, ShiftLeft, ShiftRight,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprKind {
    Literal(Literal),
    Name(Path),
    Group(Box<Expr>),
    Tuple(Vec<Expr>),
    Array(Vec<Expr>),
    Unary { op: UnaryOp, operand: Box<Expr> },
    Binary { op: BinaryOp, left: Box<Expr>, right: Box<Expr> },
    Assign { op: AssignOp, target: Box<Expr>, value: Box<Expr> },
    Cast { value: Box<Expr>, target: Type },
    Call { callee: Box<Expr>, args: Vec<Expr> },
    Index { base: Box<Expr>, index: Box<Expr> },
    Member { base: Box<Expr>, name: Name },
    SizeOf(Type),
    AlignOf(Type),
}
