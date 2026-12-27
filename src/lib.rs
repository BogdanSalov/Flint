//! Flint compiler front end.
#![forbid(unsafe_code)]

pub mod lexer;
pub mod token;

pub use lexer::{lex, Diagnostic, ErrorKind, LexOutput, Lexer};
pub use token::{Keyword, Position, PrimitiveType, Radix, Span, Symbol, Token, TokenKind};
