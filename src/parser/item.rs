use super::{K, PResult, Parser, S, T};
use crate::ast::*;

impl Parser<'_> {
    pub(super) fn item(&mut self, prototypes: bool) -> PResult<Item> {
        self.nested(|p| p.item_inner(prototypes))
    }

    fn visibility(&mut self) -> Visibility {
        if self.eat_kw(K::Pub) { Visibility::Public } else { Visibility::Private }
    }

    fn item_inner(&mut self, prototypes: bool) -> PResult<Item> {
        let start = self.start();
        let visibility = self.visibility();
        let mut is_unsafe = false;
        let mut foreign = None;
        loop {
            if self.eat_kw(K::Unsafe) {
                if is_unsafe { return Err(self.invalid("duplicate unsafe modifier")); }
                is_unsafe = true;
            } else if self.eat_kw(K::Extern) {
                if foreign.is_some() { return Err(self.invalid("duplicate extern modifier")); }
                let abi = self.eat(T::String).map(|t| Node::new(self.text(t), t.span));
                foreign = Some(Foreign { abi });
            } else { break; }
        }

        let kind = if self.eat_kw(K::Fn) {
            ItemKind::Function(self.function(visibility, is_unsafe, foreign, prototypes)?)
        } else {
            if is_unsafe || foreign.is_some() { return Err(self.expected("fn")); }
            match self.kind() {
                T::Keyword(K::Const | K::Static) => ItemKind::Global { visibility, binding: self.binding()? },
                T::Keyword(K::Struct | K::Union) => {
                    let union = self.bump().kind == T::Keyword(K::Union);
                    let name = self.name()?;
                    let fields = self.fields()?;
                    if union { ItemKind::Union { visibility, name, fields } }
                    else { ItemKind::Struct { visibility, name, fields } }
                }
                T::Keyword(K::Enum) => {
                    self.bump();
                    let name = self.name()?;
                    self.expect_sym(S::LeftBrace)?;
                    let variants = self.comma_list(S::RightBrace, Self::variant)?;
                    ItemKind::Enum { visibility, name, variants }
                }
                T::Keyword(K::Type) => {
                    self.bump();
                    let name = self.name()?;
                    self.expect_sym(S::Equal)?;
                    let target = self.ty()?;
                    self.expect_sym(S::Semicolon)?;
                    ItemKind::TypeAlias { visibility, name, target }
                }
                T::Keyword(K::Module) => {
                    self.bump();
                    let path = self.path()?;
                    let items = if self.eat_sym(S::Semicolon) { None }
                        else { Some(self.item_block(false)?) };
                    ItemKind::Module { visibility, path, items }
                }
                T::Keyword(K::Import) => {
                    self.bump();
                    let path = self.path()?;
                    let alias = if self.eat_kw(K::As) { Some(self.name()?) } else { None };
                    self.expect_sym(S::Semicolon)?;
                    ItemKind::Import { visibility, path, alias }
                }
                T::Keyword(K::Trait) => {
                    self.bump();
                    let name = self.name()?;
                    let items = self.item_block(true)?;
                    ItemKind::Trait { visibility, name, items }
                }
                T::Keyword(K::Impl) => {
                    if visibility == Visibility::Public { return Err(self.invalid("impl cannot have a pub modifier")); }
                    self.bump();
                    let first = self.ty()?;
                    let (trait_type, target) = if self.eat_kw(K::For) {
                        (Some(first), self.ty()?)
                    } else { (None, first) };
                    let items = self.item_block(false)?;
                    ItemKind::Impl { trait_type, target, items }
                }
                _ => return Err(self.expected("item declaration")),
            }
        };
        Ok(self.node(start, kind))
    }

    fn item_block(&mut self, prototypes: bool) -> PResult<Vec<Item>> {
        self.expect_sym(S::LeftBrace)?;
        let items = self.items(true, prototypes);
        self.expect_sym(S::RightBrace)?;
        Ok(items)
    }

    fn function(&mut self, visibility: Visibility, is_unsafe: bool, foreign: Option<Foreign>, prototypes: bool) -> PResult<Function> {
        let name = self.name()?;
        self.expect_sym(S::LeftParen)?;
        let mut params = Vec::new();
        let mut variadic = false;
        if !self.eat_sym(S::RightParen) {
            loop {
                if self.eat_sym(S::Ellipsis) {
                    if foreign.is_none() { return Err(self.invalid("variadic parameters require an extern function")); }
                    variadic = true;
                    self.expect_sym(S::RightParen)?;
                    break;
                }
                let start = self.start();
                let mutable = self.eat_kw(K::Mut);
                let name = self.name()?;
                self.expect_sym(S::Colon)?;
                let ty = self.ty()?;
                params.push(Param { name, mutable, ty, span: self.span(start) });
                if self.eat_sym(S::RightParen) { break; }
                self.expect_sym(S::Comma)?;
                if self.eat_sym(S::RightParen) { break; }
            }
        }
        self.expect_sym(S::Arrow)?;
        let return_type = self.ty()?;
        let body = if foreign.is_some() {
            self.expect_sym(S::Semicolon)?;
            None
        } else if prototypes && self.eat_sym(S::Semicolon) {
            None
        } else {
            Some(self.block()?)
        };
        Ok(Function { visibility, name, is_unsafe, foreign, params, variadic, return_type, body })
    }

    fn fields(&mut self) -> PResult<Vec<Field>> {
        self.expect_sym(S::LeftBrace)?;
        self.comma_list(S::RightBrace, |p| {
            let start = p.start();
            let visibility = p.visibility();
            let name = p.name()?;
            p.expect_sym(S::Colon)?;
            let ty = p.ty()?;
            Ok(Field { visibility, name, ty, span: p.span(start) })
        })
    }

    fn variant(&mut self) -> PResult<Variant> {
        let start = self.start();
        let name = self.name()?;
        let payload = if self.eat_sym(S::LeftParen) {
            VariantPayload::Tuple(self.comma_list(S::RightParen, Self::ty)?)
        } else if self.at_sym(S::LeftBrace) {
            VariantPayload::Record(self.fields()?)
        } else { VariantPayload::Unit };
        let discriminant = if self.eat_sym(S::Equal) {
            if !matches!(&payload, VariantPayload::Unit) {
                return Err(self.invalid("only unit variants can have explicit discriminants"));
            }
            Some(self.expr()?)
        } else { None };
        Ok(Variant { name, payload, discriminant, span: self.span(start) })
    }

    pub(super) fn binding(&mut self) -> PResult<Binding> {
        let start = self.start();
        let storage = match self.kind() {
            T::Keyword(K::Let) => Storage::Let,
            T::Keyword(K::Const) => Storage::Const,
            T::Keyword(K::Static) => Storage::Static,
            _ => return Err(self.expected("binding")),
        };
        self.bump();
        let mutable = self.eat_kw(K::Mut);
        if mutable && storage == Storage::Const { return Err(self.invalid("const cannot be mutable")); }
        let name = self.name()?;
        let ty = if self.eat_sym(S::Colon) { Some(self.ty()?) } else { None };
        let initializer = if self.eat_sym(S::Equal) { Some(self.expr()?) } else { None };
        if storage != Storage::Let && (ty.is_none() || initializer.is_none()) {
            return Err(self.invalid("const/static require an explicit type and initializer"));
        }
        if ty.is_none() && initializer.is_none() {
            return Err(self.invalid("let requires a type annotation or initializer"));
        }
        self.expect_sym(S::Semicolon)?;
        Ok(Binding { storage, mutable, name, ty, initializer, span: self.span(start) })
    }
}
