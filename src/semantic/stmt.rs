use super::{analyzer::{Analyzer,Flow},model::*,NullabilityErrorKind as N};
use crate::{ast::*,token::Span};
use std::collections::HashSet;
use SemanticType as T;
use SemanticErrorKind as E;

impl Analyzer<'_>{
    pub fn block_in_scope(&mut self,block:&Block){
        for statement in &block.kind {self.statement(statement);}
    }
    pub fn block(&mut self,block:&Block){
        self.push_scope();self.block_in_scope(block);self.pop_scope();
    }
    fn local_binding(&mut self,b:&Binding){
        let expected=b.ty.as_ref().map(|t|self.resolve_type(t,&self.module.clone()));
        let actual=b.initializer.as_ref().map(|e|self.expression(e,expected.as_ref(),false).ty);
        if let (Some(e),Some(expected),Some(actual))=(&b.initializer,&expected,&actual){self.require(expected,actual,e.span,"initializer");}
        let mut ty=expected.or(actual).unwrap_or(T::Error);
        if ty==T::Null{
            self.null_error(N::UntypedNull,b.span,"initializer");ty=T::Error;
        }
        self.value_type(&ty,b.span);
        let kind=if b.storage==Storage::Const{SymbolKind::Constant}else{SymbolKind::Local};
        let mut constant=None;
        if b.storage!=Storage::Let{
            if let Some(e)=&b.initializer{
                if !self.is_constant(e,&self.module.clone(),&mut HashSet::new(),0){
                    self.error(E::InvalidConstant,e.span,"const/static initializer must be a constant expression","binding");
                }
                if b.storage==Storage::Const&&ty.is_integer(){constant=self.const_int(e,&self.module.clone(),&mut HashSet::new(),0);}
            }
        }
        let id=self.declare_local(&b.name,kind,ty,b.mutable,b.initializer.is_some());
        if let Some(value)=constant{self.local_constants.insert(id,value);}
    }
    fn condition(&mut self,e:&Expr){
        let ty=self.expression(e,Some(&T::BOOL),false).ty;self.require(&T::BOOL,&ty,e.span,"condition");
    }

    pub(super) fn statement(&mut self,s:&Stmt){
        match &s.kind{
            StmtKind::Binding(b)=>self.local_binding(b),
            StmtKind::Expression(e)=>{self.expression(e,None,false);}
            StmtKind::Block(b)=>self.block(b),
            StmtKind::Unsafe(b)=>{self.unsafe_depth+=1;self.block(b);self.unsafe_depth-=1;}
            StmtKind::Asm(_)=>self.require_unsafe(s.span,"inline assembly"),
            StmtKind::Return(value)=>{
                if !self.defer_loop_floors.is_empty(){self.error(E::InvalidControlFlow,s.span,"return is not allowed inside defer","defer");}
                let ty=self.return_type.clone().unwrap_or(T::Error);
                if let Some(e)=value{
                    let actual=self.expression(e,Some(&ty),false).ty;
                    if ty==T::VOID{self.error(E::TypeMismatch,e.span,"void function cannot return a value","return");}
                    else{self.require(&ty,&actual,e.span,"return value");}
                }else if ty!=T::VOID&&!ty.is_error(){self.error(E::TypeMismatch,s.span,format!("return requires a value of type {ty}"),"return");}
                self.flow.reachable=false;
            }
            StmtKind::If{condition,then_block,else_branch}=>{
                self.condition(condition);
                let base=self.flow.clone();
                self.refine(condition,true);self.block(then_block);
                let yes=self.flow.clone();
                self.flow=base;
                self.refine(condition,false);
                if let Some(other)=else_branch{self.statement(other);}
                self.flow=Flow::merge(yes,self.flow.clone());
            }
            StmtKind::While{condition,body}=>{
                self.condition(condition);
                let base=self.flow.clone();self.loop_stack.push(false);
                self.refine(condition,true);self.block(body);
                self.loop_stack.pop();
                self.finish_loop(base,true);
            }
            StmtKind::Loop(body)=>{
                let base=self.flow.clone();self.loop_stack.push(false);
                self.block(body);
                let has_break=self.loop_stack.pop().unwrap_or(false);
                self.finish_loop(base,has_break);
            }
            StmtKind::For{name,iterable,body}=>{
                let ty=self.expression(iterable,None,false).ty;
                let elem=match ty{
                    T::Range(t)|T::Array{element:t,..}|T::Slice(t)=>*t,
                    T::Reference{target,..}=>match *target{T::Array{element,..}|T::Slice(element)=>*element,_=>{self.error(E::InvalidType,iterable.span,"for requires an integer range, array or slice","for");T::Error}},
                    T::Error=>T::Error,
                    t=>{self.error(E::InvalidType,iterable.span,format!("{t} is not iterable"),"for");T::Error}
                };
                let base=self.flow.clone();self.loop_stack.push(false);self.push_scope();
                self.declare_local(name,SymbolKind::Local,elem,false,true);
                self.block(body);self.pop_scope();self.loop_stack.pop();self.finish_loop(base,true);
            }
            StmtKind::Break|StmtKind::Continue=>{
                let floor=self.defer_loop_floors.last().copied().unwrap_or(0);
                if self.loop_stack.len()<=floor{self.error(E::InvalidControlFlow,s.span,"break/continue require a loop in the current control-flow context","loop");}
                else if matches!(&s.kind,StmtKind::Break)&&self.flow.reachable{
                    *self.loop_stack.last_mut().unwrap()=true;
                }
                self.flow.reachable=false;
            }
            StmtKind::Match{value,arms}=>self.match_statement(value,arms,s.span),
            StmtKind::Defer(inner)=>{
                let saved=self.flow.clone();self.defer_loop_floors.push(self.loop_stack.len());
                self.push_scope();self.statement(inner);self.pop_scope();
                self.defer_loop_floors.pop();self.flow=saved;
            }
            StmtKind::Empty=>{}
        }
    }
    // A loop may execute zero times; even a breaking path is not guaranteed
    // to initialize a local. Propagate possible initialization conservatively.
    fn finish_loop(&mut self,mut base:Flow,can_exit:bool){
        base.maybe_initialized.extend(self.flow.maybe_initialized.iter().copied());
        if !can_exit{base.reachable=false;}
        self.flow=base;
    }

    pub fn pattern_error(&mut self,span:Span,message:impl Into<String>){self.error(E::InvalidPattern,span,message,"match pattern");}
}
