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
pub use semantic::{analyze, analyze_with_options, check, check_with_options, check_nullability,
    CheckOutput, NullabilityDiagnostic, NullabilityErrorKind,
    SemanticDiagnostic, SemanticErrorKind, SemanticOptions, SemanticOutput, SemanticType,
    ExpressionInfo, FunctionType, Scope, ScopeId, SymbolId, SymbolKind, ValueCategory};

pub mod ir;
pub use ir::{build_ir, build_ir_with_options, IrModule, IrOutput, IrDiagnostic, IrErrorKind};

pub use ir::{optimize, OptimizationOptions, OptimizationLevel, OptimizationOutput, OptimizationStats, IrMetrics};

pub mod backend;

pub mod stdlib;
