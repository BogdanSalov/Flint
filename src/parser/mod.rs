//! Recursive-descent parser for declarations/statements/types with a Pratt
//! expression parser. Lexical diagnostics and syntax diagnostics are separate.

mod expr;
mod item;
mod stmt;
mod types;

use crate::ast::{Item, Name, Node, Path, Program};
use crate::lexer::{lex, Diagnostic as LexDiagnostic};
use crate::token::{Keyword as K, Position, PrimitiveType as P, Span, Symbol as S, Token, TokenKind as T};
use std::fmt;

const MAX_NESTING: usize = 64;
const MAX_CHAIN: usize = 128;

pub(super) type PResult<T> = Result<T, ParseDiagnostic>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseErrorKind {
    Expected(&'static str),
    Invalid(&'static str),
    NestingLimit,
    ExpressionChainLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseDiagnostic {
    pub kind: ParseErrorKind,
    pub found: T,
    pub span: Span,
}

impl fmt::Display for ParseDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: ", self.span.start.line, self.span.start.column)?;
        match self.kind {
            ParseErrorKind::Expected(s) => write!(f, "expected {s}, found {}", describe(self.found)),
            ParseErrorKind::Invalid(s) => f.write_str(s),
            ParseErrorKind::NestingLimit => f.write_str("syntax nesting limit exceeded"),
            ParseErrorKind::ExpressionChainLimit => f.write_str("expression chain limit exceeded"),
        }
    }
}
impl std::error::Error for ParseDiagnostic {}

fn describe(kind: T) -> &'static str {
    match kind {
        T::Keyword(k) => k.spelling(), T::Symbol(s) => s.spelling(),
        T::Primitive(p) => p.spelling(), T::Identifier => "identifier",
        T::Integer {..} => "integer", T::Float {..} => "float",
        T::Boolean(_) => "boolean", T::String => "string", T::Character => "character",
        T::AsmBlock {..} => "assembly block", T::Error => "invalid token", T::Eof => "end of file",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseOutput {
    pub program: Program,
    pub lexical_diagnostics: Vec<LexDiagnostic>,
    pub diagnostics: Vec<ParseDiagnostic>,
}

impl ParseOutput {
    pub fn is_ok(&self) -> bool {
        self.lexical_diagnostics.is_empty() && self.diagnostics.is_empty()
    }
}

pub fn parse(source: &str) -> ParseOutput { Parser::new(source).parse() }

pub struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    cursor: usize,
    nesting: usize,
    lexical_diagnostics: Vec<LexDiagnostic>,
    diagnostics: Vec<ParseDiagnostic>,
}

impl<'a> Parser<'a> {
    pub fn new(source: &'a str) -> Self {
        let result = lex(source);
        Self {
            source, tokens: result.tokens, cursor: 0, nesting: 0,
            lexical_diagnostics: result.diagnostics, diagnostics: Vec::new(),
        }
    }

    pub fn parse(mut self) -> ParseOutput {
        let items = self.items(false, false);
        let program = Program {
            items,
            span: Span { start: Position { byte: 0, line: 1, column: 1 }, end: self.current().span.end },
        };
        ParseOutput { program, lexical_diagnostics: self.lexical_diagnostics, diagnostics: self.diagnostics }
    }

    fn current(&self) -> Token { self.tokens[self.cursor] }
    fn kind(&self) -> T { self.current().kind }
    fn start(&self) -> Position { self.current().span.start }
    fn text(&self, token: Token) -> String {
        token.text(self.source).expect("tokens originate from the same source").to_owned()
    }
    fn at(&self, kind: T) -> bool { self.kind() == kind }
    fn at_sym(&self, symbol: S) -> bool { self.at(T::Symbol(symbol)) }
    fn at_kw(&self, keyword: K) -> bool { self.at(T::Keyword(keyword)) }
    fn at_eof(&self) -> bool { self.at(T::Eof) }

    fn bump(&mut self) -> Token {
        let token = self.current();
        if !self.at_eof() { self.cursor += 1; }
        token
    }
    fn eat(&mut self, kind: T) -> Option<Token> {
        if self.at(kind) { Some(self.bump()) } else { None }
    }
    fn eat_sym(&mut self, symbol: S) -> bool { self.eat(T::Symbol(symbol)).is_some() }
    fn eat_kw(&mut self, keyword: K) -> bool { self.eat(T::Keyword(keyword)).is_some() }
    fn expect_sym(&mut self, symbol: S) -> PResult<Token> {
        self.eat(T::Symbol(symbol)).ok_or_else(|| self.expected(symbol.spelling()))
    }
    fn expect_kw(&mut self, keyword: K) -> PResult<Token> {
        self.eat(T::Keyword(keyword)).ok_or_else(|| self.expected(keyword.spelling()))
    }

    fn error(&self, kind: ParseErrorKind) -> ParseDiagnostic {
        ParseDiagnostic { kind, found: self.kind(), span: self.current().span }
    }
    fn expected(&self, what: &'static str) -> ParseDiagnostic {
        self.error(ParseErrorKind::Expected(what))
    }
    fn invalid(&self, what: &'static str) -> ParseDiagnostic {
        self.error(ParseErrorKind::Invalid(what))
    }
    fn span(&self, start: Position) -> Span {
        let end = if self.cursor == 0 { start } else { self.tokens[self.cursor - 1].span.end };
        Span { start, end: if end.byte >= start.byte { end } else { start } }
    }
    fn node<U>(&self, start: Position, kind: U) -> Node<U> {
        Node::new(kind, self.span(start))
    }

    fn name(&mut self) -> PResult<Name> {
        let token = self.eat(T::Identifier).ok_or_else(|| self.expected("identifier"))?;
        Ok(Node::new(self.text(token), token.span))
    }
    fn qualified_str(&self) -> bool {
        self.kind() == T::Primitive(P::Str) && self.tokens.get(self.cursor+1).is_some_and(|t|t.kind==T::Symbol(S::Scope))
    }
    fn path_segment(&mut self) -> PResult<Name> {
        if self.kind()==T::Primitive(P::Str) {
            let token=self.bump();
            Ok(Node::new(self.text(token),token.span))
        } else { self.name() }
    }
    fn path(&mut self) -> PResult<Path> {
        let start = self.start();
        let mut segments = vec![if self.qualified_str(){self.path_segment()?}else{self.name()?}];
        while self.eat_sym(S::Scope) { segments.push(self.path_segment()?); }
        Ok(self.node(start, segments))
    }

    fn nested<U>(&mut self, parse: impl FnOnce(&mut Self) -> PResult<U>) -> PResult<U> {
        if self.nesting >= MAX_NESTING {
            return Err(self.error(ParseErrorKind::NestingLimit));
        }
        self.nesting += 1;
        let result = parse(self);
        self.nesting -= 1;
        result
    }

    /// Parse a comma-separated list after its opening delimiter, consuming the
    /// closing delimiter. Empty lists and trailing commas are accepted.
    fn comma_list<U>(&mut self, close: S, mut parse: impl FnMut(&mut Self) -> PResult<U>) -> PResult<Vec<U>> {
        let mut list = Vec::new();
        if self.eat_sym(close) { return Ok(list); }
        loop {
            list.push(parse(self)?);
            if self.eat_sym(close) { return Ok(list); }
            self.expect_sym(S::Comma)?;
            if self.eat_sym(close) { return Ok(list); }
        }
    }

    fn items(&mut self, stop_at_brace: bool, prototypes: bool) -> Vec<Item> {
        let mut items = Vec::new();
        while !(self.at_eof() || stop_at_brace && self.at_sym(S::RightBrace)) {
            let before = self.cursor;
            match self.item(prototypes) {
                Ok(item) => items.push(item),
                Err(err) => {
                    self.diagnostics.push(err);
                    self.recover(before, stop_at_brace, true);
                }
            }
        }
        items
    }

    fn item_start(&self) -> bool {
        matches!(self.kind(), T::Keyword(K::Pub | K::Fn | K::Extern | K::Unsafe | K::Struct
            | K::Union | K::Enum | K::Type | K::Module | K::Import | K::Impl | K::Trait
            | K::Const | K::Static))
    }

    fn statement_start(&self) -> bool {
        matches!(self.kind(), T::Keyword(K::Let | K::Const | K::Static | K::Return
            | K::If | K::While | K::For | K::Loop | K::Match | K::Break | K::Continue
            | K::Unsafe | K::Defer | K::Asm)) || self.at_sym(S::LeftBrace)
    }

    /// Synchronize at semicolons, scope endings, or likely starts of the next
    /// item/statement. At least one token is consumed unless the caller already
    /// advanced or the caller owns the closing brace.
    fn recover(&mut self, before: usize, stop_at_brace: bool, item: bool) {
        let mut depth = 0usize;
        while !self.at_eof() {
            if depth == 0 {
                if stop_at_brace && self.at_sym(S::RightBrace) { return; }
                if self.eat_sym(S::Semicolon) { return; }
                if self.cursor > before && (if item { self.item_start() } else { self.statement_start() }) { return; }
            }
            if self.eat_sym(S::LeftBrace) { depth += 1; }
            else if self.eat_sym(S::RightBrace) {
                if depth == 0 { return; }
                depth -= 1;
                if depth == 0 { return; }
            } else { self.bump(); }
        }
    }
}
