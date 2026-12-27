use super::{K, MAX_CHAIN, PResult, ParseErrorKind, Parser, S, T};
use crate::ast::*;

enum Infix { Binary(BinaryOp), Assign(AssignOp) }

/// Left/right binding power; equal powers are right-associative.
fn infix(kind: T) -> Option<(u8, u8, Infix)> {
    use AssignOp as A;
    use BinaryOp as B;
    let T::Symbol(sym) = kind else { return None; };
    let op = match sym {
        S::Equal => A::Assign, S::PlusEqual => A::Add, S::MinusEqual => A::Subtract,
        S::StarEqual => A::Multiply, S::SlashEqual => A::Divide, S::PercentEqual => A::Remainder,
        S::AndEqual => A::BitAnd, S::OrEqual => A::BitOr, S::XorEqual => A::BitXor,
        S::ShiftLeftEqual => A::ShiftLeft, S::ShiftRightEqual => A::ShiftRight,
        _ => {
            let (p, b) = match sym {
                S::Range => (2, B::Range), S::RangeInclusive => (2, B::RangeInclusive),
                S::LogicalOr => (3, B::LogicalOr), S::LogicalAnd => (4, B::LogicalAnd),
                S::Or => (5, B::BitOr), S::Xor => (6, B::BitXor), S::And => (7, B::BitAnd),
                S::EqualEqual => (8, B::Equal), S::NotEqual => (8, B::NotEqual),
                S::Less => (9, B::Less), S::LessEqual => (9, B::LessEqual),
                S::Greater => (9, B::Greater), S::GreaterEqual => (9, B::GreaterEqual),
                S::ShiftLeft => (10, B::ShiftLeft), S::ShiftRight => (10, B::ShiftRight),
                S::Plus => (11, B::Add), S::Minus => (11, B::Subtract),
                S::Star => (12, B::Multiply), S::Slash => (12, B::Divide),
                S::Percent => (12, B::Remainder),
                _ => return None,
            };
            return Some((p, p + 1, Infix::Binary(b)));
        }
    };
    Some((1, 1, Infix::Assign(op)))
}

impl Parser<'_> {
    pub(super) fn expr(&mut self) -> PResult<Expr> { self.expr_bp(1) }

    fn expr_bp(&mut self, min: u8) -> PResult<Expr> {
        self.nested(|p| p.expr_inner(min))
    }

    fn expr_inner(&mut self, min: u8) -> PResult<Expr> {
        let mut left = self.prefix()?;
        let mut chain = 0;
        loop {
            let start = left.span.start;
            let postfix = min <= 15 && matches!(self.kind(),
                T::Symbol(S::LeftParen | S::LeftBracket | S::Dot));
            let cast = min <= 13 && self.at_kw(K::As);
            let operator = infix(self.kind()).filter(|(lb, _, _)| *lb >= min);
            if !postfix && !cast && operator.is_none() { break; }
            if chain >= MAX_CHAIN { return Err(self.error(ParseErrorKind::ExpressionChainLimit)); }
            chain += 1;
            let kind = if postfix {
                match self.bump().kind {
                    T::Symbol(S::LeftParen) => {
                        let args = self.comma_list(S::RightParen, Self::expr)?;
                        ExprKind::Call { callee: Box::new(left), args }
                    }
                    T::Symbol(S::LeftBracket) => {
                        let index = Box::new(self.expr()?);
                        self.expect_sym(S::RightBracket)?;
                        ExprKind::Index { base: Box::new(left), index }
                    }
                    _ => {
                        let name = self.name()?;
                        ExprKind::Member { base: Box::new(left), name }
                    }
                }
            } else if cast {
                self.bump();
                ExprKind::Cast { value: Box::new(left), target: self.ty()? }
            } else {
                let (_, rb, operator) = operator.expect("infix already checked");
                self.bump();
                let right = Box::new(self.expr_bp(rb)?);
                match operator {
                    Infix::Binary(op) => ExprKind::Binary { op, left: Box::new(left), right },
                    Infix::Assign(op) => ExprKind::Assign { op, target: Box::new(left), value: right },
                }
            };
            left = self.node(start, kind);
        }
        Ok(left)
    }

    pub(super) fn literal(&mut self) -> Option<Literal> {
        let kind = match self.kind() {
            T::Integer {radix, suffix} => LiteralKind::Integer {radix, suffix},
            T::Float {suffix} => LiteralKind::Float {suffix},
            T::Boolean(b) => LiteralKind::Boolean(b),
            T::Character => LiteralKind::Character,
            T::String => LiteralKind::String,
            T::Keyword(K::Null) => LiteralKind::Null,
            _ => return None,
        };
        let token = self.bump();
        Some(Literal { kind, text: self.text(token) })
    }

    fn prefix(&mut self) -> PResult<Expr> {
        let start = self.start();
        if let Some(literal) = self.literal() { return Ok(self.node(start, ExprKind::Literal(literal))); }
        let unary = match self.kind() {
            T::Symbol(S::Plus) => Some(UnaryOp::Positive),
            T::Symbol(S::Minus) => Some(UnaryOp::Negative),
            T::Symbol(S::Bang) => Some(UnaryOp::Not),
            T::Symbol(S::Tilde) => Some(UnaryOp::BitNot),
            T::Symbol(S::Star) => Some(UnaryOp::Dereference),
            T::Symbol(S::And) => Some(UnaryOp::AddressOf),
            T::Keyword(K::Volatile) => Some(UnaryOp::Volatile),
            _ => None,
        };
        if let Some(mut op) = unary {
            self.bump();
            if op == UnaryOp::AddressOf && self.eat_kw(K::Mut) { op = UnaryOp::AddressOfMut; }
            let operand = Box::new(self.expr_bp(14)?);
            return Ok(self.node(start, ExprKind::Unary { op, operand }));
        }
        let kind = match self.kind() {
            T::Identifier => ExprKind::Name(self.path()?),
            T::Primitive(_) if self.qualified_str() => ExprKind::Name(self.path()?),
            T::Symbol(S::LeftParen) => {
                self.bump();
                if self.eat_sym(S::RightParen) { ExprKind::Tuple(Vec::new()) }
                else {
                    let first = self.expr()?;
                    if self.eat_sym(S::Comma) {
                        let mut elements = vec![first];
                        elements.extend(self.comma_list(S::RightParen, Self::expr)?);
                        ExprKind::Tuple(elements)
                    } else {
                        self.expect_sym(S::RightParen)?;
                        ExprKind::Group(Box::new(first))
                    }
                }
            }
            T::Symbol(S::LeftBracket) => {
                self.bump();
                ExprKind::Array(self.comma_list(S::RightBracket, Self::expr)?)
            }
            T::Keyword(K::Sizeof | K::Alignof) => {
                let size = self.bump().kind == T::Keyword(K::Sizeof);
                self.expect_sym(S::LeftParen)?;
                let ty = self.ty()?;
                self.expect_sym(S::RightParen)?;
                if size { ExprKind::SizeOf(ty) } else { ExprKind::AlignOf(ty) }
            }
            _ => return Err(self.expected("expression")),
        };
        Ok(self.node(start, kind))
    }
}
