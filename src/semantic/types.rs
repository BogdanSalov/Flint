use super::{analyzer::{Analyzer,Decl,Qname}, model::*, NullabilityErrorKind as N};
use crate::{ast::*, token::{PrimitiveType as P,Span}};
use std::collections::HashSet;
use SemanticErrorKind as E;
use SemanticType as T;

impl Analyzer<'_>{
    fn named(&self,id:SymbolId)->T{T::Named{id,name:self.output.symbols[id.0].qualified_name.clone()}}
    pub fn resolve_decl(&mut self,id:SymbolId)->T{
        if let Some(ty)=self.output.symbols[id.0].ty.clone(){return ty;}
        if self.resolving.len()>=64 {self.error(E::InvalidType,self.output.symbols[id.0].span,"type alias chain exceeds limit","type");return T::Error;}
        if !self.resolving.insert(id){
            self.error(E::AliasCycle,self.output.symbols[id.0].span,"cyclic type alias","type resolution");
            return T::Error;
        }
        let module=self.modules[id.0].clone();
        let result=match self.decls[id.0]{
            Some(Decl::Alias(target))=>self.resolve_type(target,&module),
            Some(Decl::Aggregate(_)|Decl::Enum(_))=>self.named(id),
            Some(Decl::Field(field))=>{let ty=self.resolve_type(&field.ty,&module);self.value_type(&ty,field.ty.span);ty}
            Some(Decl::Global(b))=>b.ty.as_ref().map(|t|{let ty=self.resolve_type(t,&module);self.value_type(&ty,t.span);ty}).unwrap_or(T::Error),
            Some(Decl::Function(f)|Decl::TraitMethod(f))=>{
                let mut params=Vec::new();let mut names=HashSet::new();
                for p in &f.params{
                    if !names.insert(&p.name.kind){self.error(E::DuplicateSymbol,p.name.span,format!("duplicate parameter {}",p.name.kind),"signature");}
                    let ty=self.resolve_type(&p.ty,&module);
                    self.value_type(&ty,p.ty.span);params.push(ty);
                }
                let result=self.resolve_type(&f.return_type,&module);
                T::Function(FunctionType{params,result:Box::new(result),variadic:f.variadic,is_unsafe:f.is_unsafe})
            }
            Some(Decl::Variant(parent,v))=>{
                let result=self.named(parent);
                match &v.payload{
                    VariantPayload::Unit=>result,
                    VariantPayload::Tuple(ts)=>{
                        let params=ts.iter().map(|t|{let ty=self.resolve_type(t,&module);self.value_type(&ty,t.span);ty}).collect();
                        T::Function(FunctionType{params,result:Box::new(result),variadic:false,is_unsafe:false})
                    }
                    VariantPayload::Record(_)=>result,
                }
            }
            Some(Decl::Import(_))=>{
                if let Some(&target)=self.import_targets.get(&id){self.resolve_decl(target)}else{T::Error}
            }
            _=>T::Error,
        };
        self.resolving.remove(&id);
        self.output.symbols[id.0].ty=Some(result.clone());
        result
    }
    pub fn value_type(&mut self,ty:&T,span:Span){
        if *ty==T::VOID{self.error(E::InvalidType,span,"void is not a value type","type");}
    }
    pub fn resolve_type(&mut self,ty:&Type,module:&[String])->T{
        self.resolve_type_inner(ty,module,0)
    }
    fn resolve_type_inner(&mut self,ty:&Type,module:&[String],depth:usize)->T{
        if depth>=64{self.error(E::InvalidType,ty.span,"type nesting exceeds limit","type");return T::Error;}
        let result=match &ty.kind{
            TypeKind::Primitive(p)=>T::Primitive(*p),
            TypeKind::Named(path)=>match self.lookup(module,path,E::UnknownType){
                Some(id) if matches!(self.output.symbols[id.0].kind,SymbolKind::Struct|SymbolKind::Union|SymbolKind::Enum|SymbolKind::TypeAlias)=>self.resolve_decl(id),
                Some(id)=>{self.error(E::InvalidType,ty.span,format!("{} is not a type",self.output.symbols[id.0].name),"type");T::Error}
                None=>T::Error
            },
            TypeKind::Pointer{mutable,nullability,target}=>T::Pointer{mutable:*mutable,nullability:*nullability,target:Box::new(self.resolve_type_inner(target,module,depth+1))},
            TypeKind::Reference{mutable,target}=>{
                let child=self.resolve_type_inner(target,module,depth+1);self.value_type(&child,target.span);T::Reference{mutable:*mutable,target:Box::new(child)}
            }
            TypeKind::Array{element,length}=>{
                let elem=self.resolve_type_inner(element,module,depth+1);self.value_type(&elem,element.span);
                let saved=std::mem::replace(&mut self.module,module.to_vec());
                let length_ty=self.expression(length,Some(&T::Primitive(P::Usize)),false).ty;
                self.module=saved;
                if !length_ty.is_integer()&&!length_ty.is_error(){self.error(E::InvalidConstant,length.span,"array length must have integer type","array type");}
                let max=if self.options.pointer_bits==128{u128::MAX}else{(1u128<<self.options.pointer_bits)-1};
                match self.const_int(length,module,&mut HashSet::new(),0){
                    Some(n) if n>=0 && n as u128<=max=>T::Array{element:Box::new(elem),length:n as u128},
                    _=>{self.error(E::InvalidConstant,length.span,"array length must be a nonnegative target-size integer constant","array type");T::Error}
                }
            }
            TypeKind::Slice(element)=>{let child=self.resolve_type_inner(element,module,depth+1);self.value_type(&child,element.span);T::Slice(Box::new(child))}
            TypeKind::Tuple(ts)=>T::Tuple(ts.iter().map(|t|{let v=self.resolve_type_inner(t,module,depth+1);self.value_type(&v,t.span);v}).collect()),
            TypeKind::Function{params,result}=>{
                let params=params.iter().map(|t|{let v=self.resolve_type_inner(t,module,depth+1);self.value_type(&v,t.span);v}).collect();
                T::Function(FunctionType{params,result:Box::new(self.resolve_type_inner(result,module,depth+1)),variadic:false,is_unsafe:false})
            }
        };
        self.output.types.insert(ty.span,result.clone());result
    }

    pub fn require(&mut self,expected:&T,actual:&T,span:Span,context:&str)->bool{
        if expected.is_error()||actual.is_error(){return false;}
        if expected==actual{return true;}
        match (expected,actual){
            (T::Pointer{nullability:Nullability::Nullable,..},T::Null)=>true,
            (_,T::Null)=>{self.null_error(N::NullNotAllowed,span,context);false}
            (T::Pointer{nullability:Nullability::NonNull,..}|T::Reference{..},T::Pointer{nullability:Nullability::Nullable,..})=>{
                self.null_error(N::NullableToNonNull,span,context);false
            }
            (T::Pointer{mutable:em,target:et,..},T::Pointer{mutable:am,target:at,..})|
            (T::Reference{mutable:em,target:et},T::Reference{mutable:am,target:at})=>{
                if et!=at && nullability_diff(et,at) { self.null_error(N::NestedNullabilityMismatch,span,context); false }
                else if et==at && (!*em||*am){true}
                else{self.mismatch(expected,actual,span,context);false}
            }
            (T::Tuple(a),T::Tuple(b)) if a.len()==b.len()=>{
                let mut ok=true;for (a,b) in a.iter().zip(b){ok &= self.require(a,b,span,context);}ok
            }
            (T::Array{element:a,length:al},T::Array{element:b,length:bl}) if al==bl=>{
                // Arrays and tuples are by-value aggregates; per-element widening
                // is allowed when copying the aggregate, not behind a pointer.
                self.require(a,b,span,context)
            }
            _=>{self.mismatch(expected,actual,span,context);false}
        }
    }
    pub fn mismatch(&mut self,expected:&T,actual:&T,span:Span,context:&str){
        if !expected.is_error()&&!actual.is_error(){self.error(E::TypeMismatch,span,format!("expected {expected}, found {actual}"),context);}
    }
    pub fn validate_layouts(&mut self){
        // DFS by-value nominal dependencies only. Pointer/reference/slice/
        // function types are indirections, which may be recursive.
        let ids:Vec<_>=self.output.symbols.iter().filter(|s|matches!(s.kind,SymbolKind::Struct|SymbolKind::Union|SymbolKind::Enum)).map(|s|s.id).collect();
        let mut visiting=HashSet::new();let mut done=HashSet::new();
        for id in ids{self.layout_visit(id,&mut visiting,&mut done);}
    }
    fn layout_visit(&mut self,id:SymbolId,visiting:&mut HashSet<SymbolId>,done:&mut HashSet<SymbolId>){
        if done.contains(&id){return;}
        if !visiting.insert(id){
            self.error(E::RecursiveLayout,self.output.symbols[id.0].span,"recursive type has infinite by-value layout; use a pointer or reference","layout");return;
        }
        let mut deps=Vec::new();
        if let Some(fields)=self.fields.get(&id){for &field in fields{nominals(&self.symbol_type(field),&mut deps);}}
        if let Some(Decl::Enum(_))=self.decls[id.0]{
            for i in 0..self.decls.len(){
                if matches!(self.decls[i],Some(Decl::Variant(parent,_)) if parent==id){
                    let variant=SymbolId(i);
                    if let T::Function(sig)=self.symbol_type(variant){for t in sig.params{nominals(&t,&mut deps);}}
                    if let Some(fs)=self.fields.get(&variant){for &field in fs{nominals(&self.symbol_type(field),&mut deps);}}
                }
            }
        }
        // Avoid recursive traversal of very long chains causing stack exhaustion.
        if visiting.len()>=128 {self.error(E::InvalidType,self.output.symbols[id.0].span,"aggregate layout nesting exceeds limit","layout");}
        else{for child in deps{self.layout_visit(child,visiting,done);}}
        visiting.remove(&id);done.insert(id);
    }
}
fn nominals(ty:&T,out:&mut Vec<SymbolId>){
    match ty {T::Named{id,..}=>out.push(*id),T::Array{element,..}=>nominals(element,out),T::Tuple(xs)=>for x in xs{nominals(x,out)},_=>{}}
}
pub(super) fn nullability_diff(a:&T,b:&T)->bool{
    match (a,b){
        (T::Pointer{nullability:a,target:at,..},T::Pointer{nullability:b,target:bt,..})=>a!=b||nullability_diff(at,bt),
        (T::Reference{target:a,..},T::Reference{target:b,..})=>nullability_diff(a,b),
        (T::Array{element:a,..},T::Array{element:b,..})|(T::Slice(a),T::Slice(b))=>nullability_diff(a,b),
        (T::Tuple(a),T::Tuple(b))=>a.iter().zip(b).any(|(x,y)|nullability_diff(x,y)),
        (T::Function(a),T::Function(b))=>nullability_diff(&a.result,&b.result)||a.params.iter().zip(&b.params).any(|(x,y)|nullability_diff(x,y)),
        _=>a.contains_pointer()!=b.contains_pointer(),
    }
}
