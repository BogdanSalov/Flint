//! Lexical vocabulary and source locations.

/// UTF-8 byte offset (zero-based); line and Unicode scalar column (one-based).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position {
    pub byte: usize,
    pub line: usize,
    pub column: usize,
}

/// Half-open source range: start included, end excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: Position,
    pub end: Position,
}

impl Span {
    pub fn text(self, source: &str) -> Option<&str> {
        source.get(self.start.byte..self.end.byte)
    }
}

macro_rules! vocabulary {
    ($name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($variant),+ }
        impl $name {
            pub fn from_spelling(text: &str) -> Option<Self> {
                match text { $($text => Some(Self::$variant),)+ _ => None }
            }
            pub const fn spelling(self) -> &'static str {
                match self { $(Self::$variant => $text,)+ }
            }
        }
    };
}

vocabulary!(Keyword {
    Let => "let", Mut => "mut", Const => "const", Static => "static",
    Fn => "fn", Return => "return", If => "if", Else => "else",
    Match => "match", While => "while", For => "for", In => "in",
    Loop => "loop", Break => "break", Continue => "continue",
    Struct => "struct", Enum => "enum", Union => "union", Type => "type",
    Impl => "impl", Trait => "trait", Pub => "pub", Module => "module",
    Import => "import", Extern => "extern", As => "as", Unsafe => "unsafe",
    Asm => "asm", Volatile => "volatile", Sizeof => "sizeof", Alignof => "alignof",
    Null => "null", Defer => "defer",
});

vocabulary!(PrimitiveType {
    I8 => "i8", I16 => "i16", I32 => "i32", I64 => "i64", I128 => "i128",
    U8 => "u8", U16 => "u16", U32 => "u32", U64 => "u64", U128 => "u128",
    Isize => "isize", Usize => "usize",
    F32 => "f32", F64 => "f64",
    Bool => "bool", Char => "char", Str => "str", Void => "void",
});

impl PrimitiveType {
    pub const fn is_integer(self) -> bool {
        matches!(self, Self::I8 | Self::I16 | Self::I32 | Self::I64 | Self::I128
            | Self::U8 | Self::U16 | Self::U32 | Self::U64 | Self::U128
            | Self::Isize | Self::Usize)
    }
    pub const fn is_float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }
}

vocabulary!(Symbol {
    LeftParen => "(", RightParen => ")", LeftBrace => "{", RightBrace => "}",
    LeftBracket => "[", RightBracket => "]", Semicolon => ";", Comma => ",",
    Colon => ":", Scope => "::", Dot => ".", Range => "..",
    RangeInclusive => "..=", Ellipsis => "...",
    Arrow => "->", FatArrow => "=>", At => "@", Hash => "#", Question => "?",
    Plus => "+", Minus => "-", Star => "*", Slash => "/", Percent => "%",
    Equal => "=", EqualEqual => "==", NotEqual => "!=",
    Less => "<", LessEqual => "<=", Greater => ">", GreaterEqual => ">=",
    Bang => "!", And => "&", Or => "|", Xor => "^", Tilde => "~",
    LogicalAnd => "&&", LogicalOr => "||",
    ShiftLeft => "<<", ShiftRight => ">>",
    PlusEqual => "+=", MinusEqual => "-=", StarEqual => "*=",
    SlashEqual => "/=", PercentEqual => "%=", AndEqual => "&=",
    OrEqual => "|=", XorEqual => "^=", ShiftLeftEqual => "<<=",
    ShiftRightEqual => ">>=",
});

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Radix { Binary, Octal, Decimal, Hexadecimal }

impl Radix {
    pub const fn base(self) -> u32 {
        match self {
            Self::Binary => 2, Self::Octal => 8, Self::Decimal => 10, Self::Hexadecimal => 16,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Identifier,
    Keyword(Keyword),
    Primitive(PrimitiveType),
    Integer { radix: Radix, suffix: Option<PrimitiveType> },
    Float { suffix: Option<PrimitiveType> },
    Boolean(bool),
    String,
    Character,
    /// Whole pair of braces; body is the exact original source between them.
    AsmBlock { body: Span },
    Symbol(Symbol),
    /// Invalid source. At least one character consumed for each error token.
    Error,
    Eof,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

impl Token {
    /// No copy or allocation of source lexemes is needed.
    pub fn text(self, source: &str) -> Option<&str> {
        self.span.text(source)
    }
}
