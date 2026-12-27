//! Semantic passes: declaration collection, resolution, type checking and flow.
use super::{model::*, NullabilityErrorKind as N};
use crate::{ast::*, token::Span};
use std::collections::{HashMap, HashSet};

pub(super) type Qname=Vec<String>;
#[derive(Clone, Copy)]
pub(super) enum Decl<'a>{
    Module, Import(&'a Path), Function(&'a Function), TraitMethod(&'a Function),
    Global(&'a Binding), Alias(&'a Type), Aggregate, Enum(&'a [Variant]),
    Variant(SymbolId,&'a Variant), Field(&'a Field), Trait,
}
type PendingImpl<'a>=(Qname,Option<&'a Type>,&'a Type,&'a [Item],Span);

#[derive(Debug, Clone, Default)]
pub(super) struct Flow {
    pub initialized:HashSet<SymbolId>,
    pub maybe_initialized:HashSet<SymbolId>,
    pub refined:HashSet<SymbolId>,
    pub reachable:bool,
}
impl Flow {
    pub fn new()->Self{Self{reachable:true,..Self::default()}}
    pub fn initialize(&mut self,id:SymbolId){self.initialized.insert(id);self.maybe_initialized.insert(id);}
    pub fn merge(a:Self,b:Self)->Self{
        if !a.reachable{return b;}
        if !b.reachable{return a;}
        Self {
            initialized:a.initialized.intersection(&b.initialized).copied().collect(),
            maybe_initialized:a.maybe_initialized.union(&b.maybe_initialized).copied().collect(),
            refined:a.refined.intersection(&b.refined).copied().collect(),
            reachable:true,
        }
    }
}
pub(super) struct LocalScope{
    pub id:ScopeId,
    pub names:HashMap<String,SymbolId>,
}

pub(super) struct Analyzer<'a> {
    pub output:SemanticOutput,
    pub options:SemanticOptions,
    pub names:HashMap<Qname,SymbolId>,
    pub decls:Vec<Option<Decl<'a>>>,
    pub modules:Vec<Qname>,
    pub explicit_modules:HashSet<SymbolId>,
    pub import_targets:HashMap<SymbolId,SymbolId>,
    pub fields:HashMap<SymbolId,Vec<SymbolId>>,
    pub trait_methods:HashMap<SymbolId,Vec<SymbolId>>,
    pub pending_impls:Vec<PendingImpl<'a>>,
    pub resolving:HashSet<SymbolId>,
    pub module:Qname,
    pub scopes:Vec<LocalScope>,
    pub flow:Flow,
    pub local_loop_depth:HashMap<SymbolId,usize>,
    pub local_constants:HashMap<SymbolId,i128>,
    pub loop_stack:Vec<bool>,
    pub return_type:Option<SemanticType>,
    pub unsafe_depth:usize,
    pub defer_loop_floors:Vec<usize>,
}

pub fn analyze(program:&Program)->SemanticOutput{analyze_with_options(program,SemanticOptions::default())}
pub fn analyze_with_options(program:&Program,options:SemanticOptions)->SemanticOutput{
    let mut a=Analyzer{
        output:SemanticOutput::default(),options,names:HashMap::new(),decls:Vec::new(),modules:Vec::new(),
        explicit_modules:HashSet::new(),import_targets:HashMap::new(),fields:HashMap::new(),trait_methods:HashMap::new(),
        pending_impls:Vec::new(),resolving:HashSet::new(),module:Vec::new(),scopes:Vec::new(),flow:Flow::new(),
        local_loop_depth:HashMap::new(),local_constants:HashMap::new(),loop_stack:Vec::new(),return_type:None,unsafe_depth:0,defer_loop_floors:Vec::new(),
    };
    if !matches!(options.pointer_bits,16|32|64|128){
        a.error(SemanticErrorKind::InvalidType,program.span,"target pointer width must be 16, 32, 64 or 128","target");
        a.options=SemanticOptions::default();
    }
    a.output.options=a.options;
    a.collect(&program.items,&[]);
    a.validate_imports();
    // Resolve declarations independently of source order.
    for i in 0..a.decls.len(){a.resolve_decl(SymbolId(i));}
    a.register_impls();
    for i in 0..a.decls.len(){a.resolve_decl(SymbolId(i));}
    a.validate_layouts();
    let declarations=a.decls.len();
    for i in 0..declarations{
        let id=SymbolId(i);
        match a.decls[i] {
            Some(Decl::Function(f)|Decl::TraitMethod(f))=>a.check_function(id,f),
            Some(Decl::Global(b))=>a.check_global(id,b),
            Some(Decl::Enum(variants))=>a.check_enum(id,variants),
            _=>{}
        }
    }
    a.output
}

impl<'a> Analyzer<'a>{
    pub fn error(&mut self,kind:SemanticErrorKind,span:Span,message:impl Into<String>,context:impl Into<String>){
        self.output.diagnostics.push(SemanticDiagnostic{kind,span,message:message.into(),context:context.into()});
    }
    pub fn null_error(&mut self,kind:N,span:Span,context:impl Into<String>){
        self.error(SemanticErrorKind::Nullability(kind),span,kind.message(),context);
    }
    pub fn add_symbol(&mut self,name:String,qualified_name:String,kind:SymbolKind,visibility:Visibility,mutable:bool,span:Span,scope:Option<ScopeId>)->SymbolId{
        let id=SymbolId(self.output.symbols.len());
        self.output.symbols.push(Symbol{id,name,qualified_name,kind,visibility,mutable,span,scope,ty:None});
        id
    }

    pub fn push_scope(&mut self){
        let id=ScopeId(self.output.scopes.len());
        self.output.scopes.push(Scope{id,parent:self.scopes.last().map(|s|s.id),symbols:Vec::new()});
        self.scopes.push(LocalScope{id,names:HashMap::new()});
    }
    pub fn pop_scope(&mut self){
        if let Some(scope)=self.scopes.pop(){
            for id in scope.names.values(){
                self.flow.initialized.remove(id);self.flow.maybe_initialized.remove(id);self.flow.refined.remove(id);self.local_constants.remove(id);
            }
        }
    }
    pub fn local(&self,name:&str)->Option<SymbolId>{
        self.scopes.iter().rev().find_map(|scope|scope.names.get(name).copied())
    }
    pub fn declare_local(&mut self,name:&Name,kind:SymbolKind,ty:SemanticType,mutable:bool,initialized:bool)->SymbolId{
        let scope_id=self.scopes.last().expect("local scope").id;
        let duplicate=self.scopes.last().unwrap().names.contains_key(&name.kind);
        if duplicate{self.error(SemanticErrorKind::DuplicateSymbol,name.span,format!("duplicate local {}",name.kind),"local scope");}
        let id=self.add_symbol(name.kind.clone(),format!("{}#{}",name.kind,scope_id.0),kind,Visibility::Private,mutable,name.span,Some(scope_id));
        self.decls.push(None);self.modules.push(self.module.clone());
        self.output.symbols[id.0].ty=Some(ty);
        self.output.scopes[scope_id.0].symbols.push(id);
        if !duplicate{self.scopes.last_mut().unwrap().names.insert(name.kind.clone(),id);}
        if initialized{self.flow.initialize(id);}
        self.local_loop_depth.insert(id,self.loop_stack.len());
        id
    }
    pub fn symbol_type(&self,id:SymbolId)->SemanticType{
        self.output.symbols[id.0].ty.clone().unwrap_or(SemanticType::Error)
    }

    fn register_impls(&mut self){
        use super::resolve::qualified;
        use SemanticErrorKind as E;
        let mut seen=HashSet::new();
        let pending=std::mem::take(&mut self.pending_impls);
        for (module,trait_type,target,items,span) in pending{
            let target_ty=self.resolve_type(target,&module);
            let SemanticType::Named{id:owner,..}=target_ty else{
                if !target_ty.is_error(){self.error(E::InvalidTrait,target.span,"impl target must be a nominal struct, union or enum","impl");}continue;
            };
            let trait_id=if let Some(t)=trait_type {
                let TypeKind::Named(path)=&t.kind else{self.error(E::InvalidTrait,t.span,"expected a trait name","impl");continue;};
                let Some(id)=self.lookup(&module,path,E::UnknownType) else{continue;};
                if self.output.symbols[id.0].kind!=SymbolKind::Trait {self.error(E::InvalidTrait,t.span,"expected a trait","impl");continue;}
                if !seen.insert((owner,id)){self.error(E::DuplicateImplementation,span,"trait already implemented for this type","impl");continue;}
                Some(id)
            }else{None};
            let owner_key:Qname=self.output.symbols[owner.0].qualified_name.split("::").map(str::to_owned).collect();
            let mut added=HashMap::new();
            for item in items{
                let ItemKind::Function(f)=&item.kind else{self.error(E::InvalidTrait,item.span,"only functions are supported in impl blocks","impl");continue;};
                if added.contains_key(&f.name.kind){self.error(E::DuplicateSymbol,f.name.span,format!("duplicate method {}",f.name.kind),"impl");continue;}
                let mut key=owner_key.clone();
                if let Some(tr)=trait_id{key.push(format!("trait#{}",tr.0));}
                key=qualified(&key,&f.name.kind);
                if let Some(id)=self.register(key,module.clone(),SymbolKind::Method,f.visibility,f.name.span,false,Decl::Function(f),trait_id.is_none()){added.insert(f.name.kind.clone(),id);}
            }
            if let Some(tr)=trait_id {
                let requirements=self.trait_methods.get(&tr).cloned().unwrap_or_default();
                let mut required=HashSet::new();
                for req in requirements {
                    let name=self.output.symbols[req.0].name.clone();
                    required.insert(name.clone());
                    let signature=self.resolve_decl(req);
                    if let Some(&actual)=added.get(&name){
                        let actual_type=self.resolve_decl(actual);
                        if signature!=actual_type && !signature.is_error() && !actual_type.is_error(){
                            self.error(E::InvalidTrait,self.output.symbols[actual.0].span,format!("method {name}: expected {signature}, found {actual_type}"),"trait implementation");
                        }
                    }else if matches!(self.decls[req.0],Some(Decl::TraitMethod(f)) if f.body.is_none()){
                        self.error(E::InvalidTrait,span,format!("missing required method {name}"),"trait implementation");
                    }
                }
                for (name,id) in added {if !required.contains(&name){self.error(E::InvalidTrait,self.output.symbols[id.0].span,format!("{name} is not a member of the trait"),"trait implementation");}}
            }
        }
    }
    fn check_global(&mut self,id:SymbolId,b:&Binding){
        self.module=self.modules[id.0].clone(); self.flow=Flow::new();
        let ty=self.symbol_type(id);
        if let Some(value)=&b.initializer{
            let actual=self.expression(value,Some(&ty),false).ty;
            self.require(&ty,&actual,value.span,"global initializer");
            if !self.is_constant(value,&self.module.clone(),&mut HashSet::new(),0){self.error(SemanticErrorKind::InvalidConstant,value.span,"global initializer must be a constant expression","global");}
        }
    }
    fn check_function(&mut self,id:SymbolId,f:&Function){
        let Some(body)=&f.body else{return;};
        let SemanticType::Function(sig)=self.symbol_type(id) else{return;};
        self.module=self.modules[id.0].clone();self.flow=Flow::new();
        self.return_type=Some((*sig.result).clone());
        self.unsafe_depth=usize::from(f.is_unsafe);
        self.loop_stack.clear();self.defer_loop_floors.clear();
        self.push_scope();
        for (p,ty) in f.params.iter().zip(&sig.params){self.declare_local(&p.name,SymbolKind::Parameter,ty.clone(),p.mutable,true);}
        self.block_in_scope(body);
        if self.flow.reachable && *sig.result!=SemanticType::VOID && !sig.result.is_error(){
            self.error(SemanticErrorKind::MissingReturn,body.span,format!("function {} can reach its end without returning {}",f.name.kind,sig.result),"return analysis");
        }
        self.pop_scope();
        self.return_type=None;self.unsafe_depth=0;
    }
    fn check_enum(&mut self,id:SymbolId,variants:&[Variant]){
        self.module=self.modules[id.0].clone();self.flow=Flow::new();
        let mut values=HashSet::new();
        let mut next=Some(0i128);
        for variant in variants{
            let value=if let Some(expr)=&variant.discriminant {
                let actual=self.expression(expr,None,false).ty;
                if !actual.is_integer()&&!actual.is_error(){self.error(SemanticErrorKind::InvalidConstant,expr.span,"enum discriminant must be an integer constant","enum");}
                self.const_int(expr,&self.module.clone(),&mut HashSet::new(),0)
            }else{next};
            if let Some(value)=value {
                if !values.insert(value){self.error(SemanticErrorKind::InvalidConstant,variant.span,format!("duplicate enum discriminant {value}"),"enum");}
                if let Some(symbol)=self.output.symbols.iter().find(|s|s.kind==SymbolKind::EnumVariant && s.span==variant.name.span){
                    self.output.enum_discriminants.insert(symbol.id,value);
                }
                next=value.checked_add(1);
            }else{self.error(SemanticErrorKind::InvalidConstant,variant.span,"invalid or overflowing enum discriminant","enum");next=None;}
        }
    }
}
