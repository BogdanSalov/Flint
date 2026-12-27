use super::{K, PResult, Parser, S, T};
use crate::ast::{Nullability, Type, TypeKind};

impl Parser<'_> {
    pub(super) fn ty(&mut self) -> PResult<Type> {
        self.nested(Self::type_inner)
    }

    fn type_inner(&mut self) -> PResult<Type> {
        let start = self.start();
        let kind = match self.kind() {
            T::Primitive(_) if self.qualified_str() => TypeKind::Named(self.path()?),
            T::Primitive(primitive) => { self.bump(); TypeKind::Primitive(primitive) }
            T::Identifier => TypeKind::Named(self.path()?),
            T::Symbol(S::Star | S::Question) => {
                let nullability = if self.eat_sym(S::Question) {
                    self.expect_sym(S::Star)?;
                    Nullability::Nullable
                } else {
                    self.bump();
                    Nullability::NonNull
                };
                let mutable = if self.eat_kw(K::Mut) { true }
                    else { self.expect_kw(K::Const)?; false };
                TypeKind::Pointer { mutable, nullability, target: Box::new(self.ty()?) }
            }
            T::Symbol(S::And) => {
                self.bump();
                let mutable = self.eat_kw(K::Mut);
                TypeKind::Reference { mutable, target: Box::new(self.ty()?) }
            }
            // The lexer uses maximal munch for &&. In a type that denotes
            // two immutable reference prefixes; the inner one keeps an
            // accurate span starting at the second ASCII '&'.
            T::Symbol(S::LogicalAnd) => {
                let amp = self.bump();
                let mut inner_start = amp.span.start;
                inner_start.byte += 1;
                inner_start.column += 1;
                let mutable = self.eat_kw(K::Mut);
                let inner = self.ty()?;
                let inner = self.node(inner_start, TypeKind::Reference {
                    mutable, target: Box::new(inner),
                });
                TypeKind::Reference { mutable: false, target: Box::new(inner) }
            }
            T::Symbol(S::LeftBracket) => {
                self.bump();
                let element = Box::new(self.ty()?);
                if self.eat_sym(S::Semicolon) {
                    let length = Box::new(self.expr()?);
                    self.expect_sym(S::RightBracket)?;
                    TypeKind::Array { element, length }
                } else {
                    self.expect_sym(S::RightBracket)?;
                    TypeKind::Slice(element)
                }
            }
            T::Symbol(S::LeftParen) => {
                self.bump();
                if self.eat_sym(S::RightParen) { TypeKind::Tuple(Vec::new()) }
                else {
                    let first = self.ty()?;
                    if self.eat_sym(S::Comma) {
                        let mut elements = vec![first];
                        elements.extend(self.comma_list(S::RightParen, Self::ty)?);
                        TypeKind::Tuple(elements)
                    } else {
                        self.expect_sym(S::RightParen)?;
                        return Ok(self.node(start, first.kind));
                    }
                }
            }
            T::Keyword(K::Fn) => {
                self.bump();
                self.expect_sym(S::LeftParen)?;
                let params = self.comma_list(S::RightParen, Self::ty)?;
                self.expect_sym(S::Arrow)?;
                let result = Box::new(self.ty()?);
                TypeKind::Function { params, result }
            }
            _ => return Err(self.expected("type")),
        };
        Ok(self.node(start, kind))
    }
}
