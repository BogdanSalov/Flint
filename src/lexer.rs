//! A dependency-free, single-pass lexer with recoverable diagnostics.

use crate::token::{Keyword, Position, PrimitiveType, Radix, Span, Symbol, Token, TokenKind};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    UnexpectedCharacter(char),
    UnterminatedComment,
    InvalidNumber,
    InvalidEscape,
    UnterminatedString,
    UnterminatedCharacter,
    InvalidCharacterLength,
    ExpectedAsmBlock,
    UnterminatedAsmBlock,
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedCharacter(c) => write!(f, "unexpected character {c:?}"),
            Self::UnterminatedComment => f.write_str("unterminated block comment"),
            Self::InvalidNumber => f.write_str("malformed numeric literal or suffix"),
            Self::InvalidEscape => f.write_str("invalid escape sequence"),
            Self::UnterminatedString => f.write_str("unterminated string literal"),
            Self::UnterminatedCharacter => f.write_str("unterminated character literal"),
            Self::InvalidCharacterLength => f.write_str("character literal must contain exactly one scalar"),
            Self::ExpectedAsmBlock => f.write_str("expected '{' after 'asm'"),
            Self::UnterminatedAsmBlock => f.write_str("unterminated inline assembly block"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Diagnostic {
    pub kind: ErrorKind,
    pub span: Span,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.span.start.line, self.span.start.column, self.kind)
    }
}

impl std::error::Error for Diagnostic {}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct LexOutput {
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<Diagnostic>,
}

impl LexOutput {
    pub fn is_ok(&self) -> bool {
        self.diagnostics.is_empty()
    }
}

pub fn lex(source: &str) -> LexOutput {
    Lexer::new(source).tokenize()
}

pub struct Lexer<'a> {
    source: &'a str,
    pos: Position,
    previous_cr: bool,
    pending_asm: bool,
    output: LexOutput,
}

impl<'a> Lexer<'a> {
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            pos: Position { byte: 0, line: 1, column: 1 },
            previous_cr: false,
            pending_asm: false,
            output: LexOutput::default(),
        }
    }

    pub fn tokenize(mut self) -> LexOutput {
        loop {
            self.skip_trivia();
            let start = self.pos;
            if self.pending_asm {
                self.pending_asm = false;
                if self.peek() == Some('{') {
                    let kind = self.asm_block(start);
                    self.emit(start, kind);
                    continue;
                }
                self.error(start, ErrorKind::ExpectedAsmBlock);
            }

            let Some(ch) = self.peek() else {
                self.emit(start, TokenKind::Eof);
                break;
            };
            let kind = match ch {
                c if is_ident_start(c) => self.identifier(start),
                '0'..='9' => self.number(start),
                '"' | '\'' => self.quoted(start, ch),
                _ => self.symbol(start),
            };
            self.emit(start, kind);
        }
        self.output
    }

    fn rest(&self) -> &'a str { &self.source[self.pos.byte..] }
    fn peek(&self) -> Option<char> { self.rest().chars().next() }
    fn peek_next(&self) -> Option<char> { self.rest().chars().nth(1) }
    fn starts(&self, s: &str) -> bool { self.rest().starts_with(s) }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos.byte += c.len_utf8();
        match c {
            '\r' => { self.pos.line += 1; self.pos.column = 1; }
            '\n' => {
                if !self.previous_cr { self.pos.line += 1; }
                self.pos.column = 1;
            }
            _ => self.pos.column += 1,
        }
        self.previous_cr = c == '\r';
        Some(c)
    }
    fn eat(&mut self, s: &str) -> bool {
        if !self.starts(s) { return false; }
        for _ in s.chars() { self.bump(); }
        true
    }
    fn span(&self, start: Position) -> Span { Span { start, end: self.pos } }
    fn emit(&mut self, start: Position, kind: TokenKind) {
        self.output.tokens.push(Token { kind, span: Span { start, end: self.pos } });
    }
    fn error(&mut self, start: Position, kind: ErrorKind) {
        self.output.diagnostics.push(Diagnostic { kind, span: Span { start, end: self.pos } });
    }
    fn consume_while(&mut self, pred: impl Fn(char) -> bool) {
        while let Some(c) = self.peek() {
            if !pred(c) { break; }
            self.bump();
        }
    }

    fn skip_trivia(&mut self) {
        // UTF-8 BOM is recognized only at the very beginning.
        if self.pos.byte == 0 && self.eat("\u{feff}") {
            self.pos.column = 1;
        }
        loop {
            self.consume_while(char::is_whitespace);
            if self.eat("//") {
                self.consume_while(|c| c != '\r' && c != '\n');
            } else if self.starts("/*") {
                let start = self.pos;
                if !self.block_comment() {
                    self.error(start, ErrorKind::UnterminatedComment);
                    self.emit(start, TokenKind::Error);
                }
            } else {
                break;
            }
        }
    }

    // Also used when scanning assembly. Opening delimiter is still unconsumed.
    fn block_comment(&mut self) -> bool {
        self.eat("/*");
        let mut depth = 1usize;
        while self.peek().is_some() {
            if self.eat("/*") { depth += 1; }
            else if self.eat("*/") {
                depth -= 1;
                if depth == 0 { return true; }
            } else { self.bump(); }
        }
        false
    }

    fn identifier(&mut self, start: Position) -> TokenKind {
        self.consume_while(is_ident_continue);
        let text = &self.source[start.byte..self.pos.byte];
        match text {
            "true" => TokenKind::Boolean(true),
            "false" => TokenKind::Boolean(false),
            _ => {
                if let Some(keyword) = Keyword::from_spelling(text) {
                    self.pending_asm = keyword == Keyword::Asm;
                    TokenKind::Keyword(keyword)
                } else if let Some(primitive) = PrimitiveType::from_spelling(text) {
                    TokenKind::Primitive(primitive)
                } else {
                    TokenKind::Identifier
                }
            }
        }
    }

    /// Scan a nonempty sequence of digits with optional single internal underscores.
    fn digits(&mut self, radix: Radix) -> bool {
        let mut seen = false;
        let mut previous_digit = false;
        let mut valid = true;
        while let Some(c) = self.peek() {
            if c.is_digit(radix.base()) {
                seen = true;
                previous_digit = true;
            } else if c == '_' {
                if !previous_digit { valid = false; }
                previous_digit = false;
            } else {
                break;
            }
            self.bump();
        }
        seen && previous_digit && valid
    }

    fn number(&mut self, start: Position) -> TokenKind {
        let radix = if self.eat("0x") || self.eat("0X") { Radix::Hexadecimal }
        else if self.eat("0o") || self.eat("0O") { Radix::Octal }
        else if self.eat("0b") || self.eat("0B") { Radix::Binary }
        else { Radix::Decimal };
        let mut valid = self.digits(radix);
        let mut is_float = false;
        if radix == Radix::Decimal {
            // A dot is fractional only when followed by a digit. This keeps
            // 1..2, 1..=2 and 1.member as separate tokens.
            if self.peek() == Some('.') && self.peek_next().is_some_and(|c| c.is_ascii_digit()) {
                self.bump();
                is_float = true;
                valid &= self.digits(Radix::Decimal);
            }
            if self.eat("e") || self.eat("E") {
                is_float = true;
                if !self.eat("+") { self.eat("-"); }
                valid &= self.digits(Radix::Decimal);
            }
        }
        let suffix_start = self.pos.byte;
        self.consume_while(is_ident_continue);
        let suffix_text = &self.source[suffix_start..self.pos.byte];
        let suffix = PrimitiveType::from_spelling(suffix_text);
        if !suffix_text.is_empty() {
            match suffix {
                Some(t) if t.is_integer() && !is_float => {}
                Some(t) if t.is_float() && radix == Radix::Decimal => { is_float = true; }
                _ => valid = false,
            }
        }
        if !valid {
            self.error(start, ErrorKind::InvalidNumber);
            TokenKind::Error
        } else if is_float {
            TokenKind::Float { suffix }
        } else {
            TokenKind::Integer { radix, suffix }
        }
    }

    /// Return whether the escape is a single valid Unicode scalar.
    /// The leading backslash is already consumed.
    fn escape(&mut self) -> bool {
        match self.peek() {
            Some('n' | 'r' | 't' | '0' | '\\' | '\'' | '"') => {
                self.bump(); true
            }
            Some('x') => {
                self.bump();
                for _ in 0..2 {
                    if !self.peek().is_some_and(|c| c.is_ascii_hexdigit()) { return false; }
                    self.bump();
                }
                true
            }
            Some('u') => {
                self.bump();
                if !self.eat("{") { return false; }
                let mut count = 0;
                let mut value = 0u32;
                while let Some(c) = self.peek() {
                    let Some(digit) = c.to_digit(16) else { break; };
                    self.bump();
                    count += 1;
                    if count <= 6 { value = value * 16 + digit; }
                }
                self.eat("}") && (1..=6).contains(&count) && char::from_u32(value).is_some()
            }
            Some('\r' | '\n') | None => false,
            Some(_) => { self.bump(); false }
        }
    }

    fn quoted(&mut self, start: Position, quote: char) -> TokenKind {
        self.bump();
        let mut count = 0usize;
        let mut valid = true;
        while let Some(c) = self.peek() {
            if c == quote {
                self.bump();
                if quote == '\'' && count != 1 {
                    self.error(start, ErrorKind::InvalidCharacterLength);
                    valid = false;
                }
                return if !valid { TokenKind::Error } else if quote == '\'' {
                    TokenKind::Character
                } else { TokenKind::String };
            }
            if c == '\n' || c == '\r' { break; }
            if c == '\\' {
                let escape_start = self.pos;
                self.bump();
                if !self.escape() {
                    self.error(escape_start, ErrorKind::InvalidEscape);
                    valid = false;
                }
            } else {
                self.bump();
            }
            count += 1;
        }
        let error = if quote == '\'' { ErrorKind::UnterminatedCharacter }
            else { ErrorKind::UnterminatedString };
        self.error(start, error);
        TokenKind::Error
    }

    fn asm_block(&mut self, start: Position) -> TokenKind {
        self.bump(); // {
        let body_start = self.pos;
        let mut depth = 1usize;
        while let Some(c) = self.peek() {
            if self.starts("/*") {
                if !self.block_comment() { break; }
            } else if self.eat("//") || self.eat(";") {
                self.consume_while(|c| c != '\n' && c != '\r');
            } else if c == '"' || c == '\'' {
                self.bump();
                // Preserve target-specific escape spelling; only skip quoted braces.
                while let Some(q) = self.bump() {
                    if q == c { break; }
                    if q == '\\' { self.bump(); }
                }
            } else if c == '{' {
                depth += 1;
                self.bump();
            } else if c == '}' {
                depth -= 1;
                let body_end = self.pos;
                self.bump();
                if depth == 0 {
                    return TokenKind::AsmBlock {
                        body: Span { start: body_start, end: body_end },
                    };
                }
            } else {
                self.bump();
            }
        }
        self.error(start, ErrorKind::UnterminatedAsmBlock);
        TokenKind::Error
    }

    fn symbol(&mut self, start: Position) -> TokenKind {
        // Longest match first (all symbol spellings are ASCII).
        for n in (1..=3).rev() {
            if let Some(text) = self.rest().get(..n) {
                if let Some(s) = Symbol::from_spelling(text) {
                    self.eat(s.spelling());
                    return TokenKind::Symbol(s);
                }
            }
        }
        let c = self.bump().expect("symbol requires a nonempty input");
        self.error(start, ErrorKind::UnexpectedCharacter(c));
        TokenKind::Error
    }
}

fn is_ident_start(c: char) -> bool { c == '_' || c.is_ascii_alphabetic() }
fn is_ident_continue(c: char) -> bool { is_ident_start(c) || c.is_ascii_digit() }
