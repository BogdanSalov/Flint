use super::{K, PResult, Parser, S, T};
use crate::ast::*;

impl Parser<'_> {
    pub(super) fn block(&mut self) -> PResult<Block> {
        self.nested(Self::block_inner)
    }
    fn block_inner(&mut self) -> PResult<Block> {
        let start = self.start();
        self.expect_sym(S::LeftBrace)?;
        let mut statements = Vec::new();
        while !self.at_eof() && !self.at_sym(S::RightBrace) {
            // Do not consume the next top-level declaration if a function's
            // closing brace was omitted. Nested declarations are not enabled.
            if matches!(self.kind(), T::Keyword(K::Fn | K::Pub | K::Extern | K::Struct
                | K::Union | K::Enum | K::Type | K::Module | K::Import | K::Impl | K::Trait)) {
                return Err(self.expected("}"));
            }
            let before = self.cursor;
            match self.stmt() {
                Ok(statement) => statements.push(statement),
                Err(err) => {
                    self.diagnostics.push(err);
                    self.recover(before, true, false);
                }
            }
        }
        self.expect_sym(S::RightBrace)?;
        Ok(self.node(start, statements))
    }

    fn stmt(&mut self) -> PResult<Stmt> { self.nested(Self::stmt_inner) }

    fn stmt_inner(&mut self) -> PResult<Stmt> {
        let start = self.start();
        let kind = match self.kind() {
            T::Keyword(K::Let | K::Const | K::Static) => StmtKind::Binding(self.binding()?),
            T::Keyword(K::Return) => {
                self.bump();
                let value = if self.at_sym(S::Semicolon) { None } else { Some(self.expr()?) };
                self.expect_sym(S::Semicolon)?;
                StmtKind::Return(value)
            }
            T::Keyword(K::If) => {
                self.bump();
                let condition = self.expr()?;
                let then_block = self.block()?;
                let else_branch = if self.eat_kw(K::Else) {
                    if !self.at_kw(K::If) && !self.at_sym(S::LeftBrace) {
                        return Err(self.expected("if or {"));
                    }
                    Some(Box::new(self.stmt()?))
                } else { None };
                StmtKind::If { condition, then_block, else_branch }
            }
            T::Keyword(K::While) => {
                self.bump();
                let condition = self.expr()?;
                StmtKind::While { condition, body: self.block()? }
            }
            T::Keyword(K::For) => {
                self.bump();
                let name = self.name()?;
                self.expect_kw(K::In)?;
                let iterable = self.expr()?;
                StmtKind::For { name, iterable, body: self.block()? }
            }
            T::Keyword(K::Loop) => { self.bump(); StmtKind::Loop(self.block()?) }
            T::Keyword(K::Match) => {
                self.bump();
                let value = self.expr()?;
                self.expect_sym(S::LeftBrace)?;
                let mut arms = Vec::new();
                while !self.at_sym(S::RightBrace) && !self.at_eof() {
                    let arm_start = self.start();
                    let pattern = self.pattern()?;
                    let guard = if self.eat_kw(K::If) { Some(self.expr()?) } else { None };
                    self.expect_sym(S::FatArrow)?;
                    let body = if self.at_sym(S::LeftBrace) { ArmBody::Block(self.block()?) }
                        else { ArmBody::Expression(self.expr()?) };
                    let block = matches!(&body, ArmBody::Block(_));
                    arms.push(MatchArm { pattern, guard, body, span: self.span(arm_start) });
                    if !self.eat_sym(S::Comma) && !block && !self.at_sym(S::RightBrace) {
                        return Err(self.expected(","));
                    }
                }
                self.expect_sym(S::RightBrace)?;
                StmtKind::Match { value, arms }
            }
            T::Keyword(K::Break) => { self.bump(); self.expect_sym(S::Semicolon)?; StmtKind::Break }
            T::Keyword(K::Continue) => { self.bump(); self.expect_sym(S::Semicolon)?; StmtKind::Continue }
            T::Keyword(K::Unsafe) => { self.bump(); StmtKind::Unsafe(self.block()?) }
            T::Keyword(K::Defer) => {
                self.bump();
                if self.at_sym(S::LeftBrace) || self.at_kw(K::Asm) {
                    StmtKind::Defer(Box::new(self.stmt()?))
                } else {
                    let expr_start = self.start();
                    let expr = self.expr()?;
                    self.expect_sym(S::Semicolon)?;
                    StmtKind::Defer(Box::new(self.node(expr_start, StmtKind::Expression(expr))))
                }
            }
            T::Keyword(K::Asm) => {
                self.bump();
                let T::AsmBlock { body } = self.kind() else { return Err(self.expected("assembly block")); };
                self.bump();
                self.eat_sym(S::Semicolon);
                let text = body.text(self.source).expect("assembly span originates from source").to_owned();
                StmtKind::Asm(Assembly { text, body_span: body })
            }
            T::Symbol(S::LeftBrace) => StmtKind::Block(self.block()?),
            T::Symbol(S::Semicolon) => { self.bump(); StmtKind::Empty }
            _ => {
                let expr = self.expr()?;
                self.expect_sym(S::Semicolon)?;
                StmtKind::Expression(expr)
            }
        };
        Ok(self.node(start, kind))
    }

    fn pattern(&mut self) -> PResult<Pattern> {
        self.nested(|p| {
            let start = p.start();
            let first = p.pattern_atom()?;
            if !p.eat_sym(S::Or) { return Ok(first); }
            let mut alternatives = vec![first];
            loop {
                alternatives.push(p.pattern_atom()?);
                if !p.eat_sym(S::Or) { break; }
            }
            Ok(p.node(start, PatternKind::Or(alternatives)))
        })
    }

    fn pattern_atom(&mut self) -> PResult<Pattern> {
        let start = self.start();
        let kind = if self.eat_sym(S::Minus) {
            if !matches!(self.kind(), T::Integer {..} | T::Float {..}) {
                return Err(self.expected("numeric literal"));
            }
            PatternKind::Negative(self.literal().expect("numeric literal already checked"))
        } else if let Some(literal) = self.literal() {
            PatternKind::Literal(literal)
        } else if self.at(T::Identifier) {
            let path = self.path()?;
            if path.kind.len() == 1 && path.kind[0].kind == "_" {
                PatternKind::Wildcard
            } else if self.eat_sym(S::LeftParen) {
                let fields = self.comma_list(S::RightParen, Self::pattern)?;
                PatternKind::Variant { path, fields }
            } else { PatternKind::Name(path) }
        } else if self.eat_sym(S::LeftParen) {
            PatternKind::Tuple(self.comma_list(S::RightParen, Self::pattern)?)
        } else { return Err(self.expected("pattern")); };
        Ok(self.node(start, kind))
    }
}
