//! Flint compiler front end.
#![forbid(unsafe_code)]

pub mod ast;
pub mod lexer;
pub mod parser;
pub mod token;

pub use lexer::{lex, Diagnostic, ErrorKind, LexOutput, Lexer};
pub use token::{Keyword, Position, PrimitiveType, Radix, Span, Symbol, Token, TokenKind};

pub use parser::{parse, ParseDiagnostic, ParseErrorKind, ParseOutput, Parser};

pub mod semantic;
pub use semantic::{check, check_nullability, CheckOutput, NullabilityDiagnostic, NullabilityErrorKind};
