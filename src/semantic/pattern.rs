use super::{analyzer::{Analyzer,Decl,Flow},model::*};
use crate::{ast::*,token::Span};
use std::collections::{HashMap,HashSet};
use SemanticErrorKind as E;
use SemanticType as T;

#[derive(Clone,Copy,PartialEq,Eq,Hash)]
enum Cover{All,Bool(bool),Variant(SymbolId)}
type Bindings=HashMap<String,(Name,T)>;

impl Analyzer<'_>{
    pub fn match_statement(&mut self,value:&Expr,arms:&[MatchArm],span:Span){
        let ty=self.expression(value,None,false).ty;
        let base=self.flow.clone();
        let mut merged:Option<Flow>=None;
        let mut covered=HashSet::new();
        for arm in arms{
            self.flow=base.clone();self.push_scope();
            let mut bindings=HashMap::new();
            let coverage=self.pattern(&arm.pattern,&ty,&mut bindings);
            let mut bindings:Vec<_>=bindings.into_values().collect();
            bindings.sort_by_key(|(name,_)|name.span.start.byte);
            let ids=bindings.into_iter().map(|(name,ty)|self.declare_local(&name,SymbolKind::PatternBinding,ty,false,true)).collect();
            self.output.pattern_bindings.insert(arm.pattern.span,ids);
            if let Some(guard)=&arm.guard{
                let actual=self.expression(guard,Some(&T::BOOL),false).ty;self.require(&T::BOOL,&actual,guard.span,"match guard");
                self.refine(guard,true);
            }else{covered.extend(coverage);}
            match &arm.body{
                ArmBody::Block(b)=>self.block(b),
                ArmBody::Expression(e)=>{self.expression(e,None,false);}
            }
            self.pop_scope();
            let now=self.flow.clone();
            merged=Some(if let Some(old)=merged{Flow::merge(old,now)}else{now});
        }
        let exhaustive=covered.contains(&Cover::All)
            || ty==T::BOOL&&covered.contains(&Cover::Bool(true))&&covered.contains(&Cover::Bool(false))
            || matches!(ty,T::Named{id,..} if self.output.symbols[id.0].kind==SymbolKind::Enum
                && self.decls.iter().enumerate().filter(|(_,d)|matches!(d,Some(Decl::Variant(parent,_)) if *parent==id))
                   .all(|(i,_)|covered.contains(&Cover::Variant(SymbolId(i)))));
        if !exhaustive&&!ty.is_error(){self.error(E::NonExhaustiveMatch,span,"match must cover all values (add a wildcard arm)","match");}
        self.flow=if let Some(merged)=merged{if exhaustive{merged}else{Flow::merge(base,merged)}}else{base};
    }
    fn add_binding(&mut self,name:&Name,ty:&T,bindings:&mut Bindings){
        if bindings.contains_key(&name.kind){self.pattern_error(name.span,format!("duplicate pattern binding {}",name.kind));}
        else{bindings.insert(name.kind.clone(),(name.clone(),ty.clone()));}
    }
    fn pattern(&mut self,pattern:&Pattern,ty:&T,bindings:&mut Bindings)->Vec<Cover>{
        match &pattern.kind{
            PatternKind::Wildcard=>vec![Cover::All],
            PatternKind::Name(path) if path.kind.len()==1=>{self.add_binding(&path.kind[0],ty,bindings);vec![Cover::All]}
            PatternKind::Name(path)=>self.variant_pattern(path,&[],ty,bindings,pattern.span,false),
            PatternKind::Variant{path,fields}=>self.variant_pattern(path,fields,ty,bindings,pattern.span,true),
            PatternKind::Literal(l)|PatternKind::Negative(l)=>{
                let negative=matches!(&pattern.kind,PatternKind::Negative(_));
                let actual=self.literal_type(l,Some(ty),pattern.span,negative);
                self.require(ty,&actual,pattern.span,"pattern");
                if let LiteralKind::Boolean(b)=l.kind{vec![Cover::Bool(b)]}else{Vec::new()}
            }
            PatternKind::Tuple(fields)=>{
                let T::Tuple(ts)=ty else{
                    if !ty.is_error(){self.pattern_error(pattern.span,format!("tuple pattern cannot match {ty}"));}
                    for p in fields{self.pattern(p,&T::Error,bindings);}return Vec::new();
                };
                if ts.len()!=fields.len(){self.pattern_error(pattern.span,"tuple pattern arity mismatch");}
                let mut all=fields.len()==ts.len();
                for (i,p) in fields.iter().enumerate(){all &= self.pattern(p,ts.get(i).unwrap_or(&T::Error),bindings).contains(&Cover::All);}
                if all{vec![Cover::All]}else{Vec::new()}
            }
            PatternKind::Or(alternatives)=>{
                let mut covers=Vec::new();
                let mut first:Option<Bindings>=None;
                for p in alternatives{
                    let mut current=HashMap::new();
                    covers.extend(self.pattern(p,ty,&mut current));
                    if let Some(previous)=&first{
                        if previous.len()!=current.len()||previous.iter().any(|(name,(_,ty))|current.get(name).map_or(true,|(_,other)|other!=ty)){
                            self.pattern_error(p.span,"all alternatives must bind the same names with the same types");
                        }
                    }else{first=Some(current);}
                }
                if let Some(first)=first{for (_, (name,ty)) in first{self.add_binding(&name,&ty,bindings);}}
                covers
            }
        }
    }
    fn variant_pattern(&mut self,path:&Path,fields:&[Pattern],ty:&T,bindings:&mut Bindings,span:Span,tuple_syntax:bool)->Vec<Cover>{
        let Some(id)=self.lookup(&self.module.clone(),path,E::UnknownName)else{return Vec::new();};
        let Some(Decl::Variant(parent,v))=self.decls[id.0]else{
            self.pattern_error(path.span,"expected an enum variant");return Vec::new();
        };
        self.output.pattern_variants.insert(span,id);
        let expected=self.resolve_decl(parent);
        self.require(&expected,ty,span,"enum pattern");
        let params=match &v.payload{
            VariantPayload::Unit if !tuple_syntax=>Vec::new(),
            VariantPayload::Tuple(_) if tuple_syntax=>match self.resolve_decl(id){T::Function(f)=>f.params,_=>Vec::new()},
            _=>{self.pattern_error(span,"variant pattern payload form does not match declaration");return Vec::new();}
        };
        if params.len()!=fields.len(){self.pattern_error(span,"variant pattern arity mismatch");}
        let mut all=params.len()==fields.len();
        for (i,p) in fields.iter().enumerate(){all &= self.pattern(p,params.get(i).unwrap_or(&T::Error),bindings).contains(&Cover::All);}
        if all{vec![Cover::Variant(id)]}else{Vec::new()}
    }
}
