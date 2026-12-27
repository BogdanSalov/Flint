use super::analyzer::{Analyzer, Decl, Qname};
use super::model::{SemanticErrorKind as E, SymbolId, SymbolKind as K};
use crate::{ast::*, token::Span};
use std::collections::HashSet;

pub(super) fn path_names(path: &Path) -> Qname { path.kind.iter().map(|x| x.kind.clone()).collect() }
pub(super) fn qualified(module: &[String], name: &str) -> Qname {
    let mut out = module.to_vec();
    out.push(name.to_owned());
    out
}

impl<'a> Analyzer<'a> {
    pub(super) fn register(
        &mut self, key: Qname, module: Qname, kind: K, visibility: Visibility,
        span: Span, mutable: bool, decl: Decl<'a>, indexed: bool,
    ) -> Option<SymbolId> {
        if indexed && self.names.contains_key(&key) {
            self.error(E::DuplicateSymbol, span, format!("duplicate declaration of {}", key.join("::")), "declaration");
            return None;
        }
        let name = key.last().cloned().unwrap_or_default();
        let id = self.add_symbol(name, key.join("::"), kind, visibility, mutable, span, None);
        self.decls.push(Some(decl));
        self.modules.push(module);
        if indexed { self.names.insert(key, id); }
        Some(id)
    }

    fn module_path(&mut self, parent: &[String], path: &Path, visibility: Visibility) -> Option<Qname> {
        let mut key = parent.to_vec();
        for (i, segment) in path.kind.iter().enumerate() {
            let final_segment = i + 1 == path.kind.len();
            // A multi-segment module declaration belongs to its lexical
            // declaring module, not to a synthetic intermediate namespace.
            let declaring = if final_segment { parent.to_vec() } else { key.clone() };
            key.push(segment.kind.clone());
            if let Some(&id) = self.names.get(&key) {
                if self.output.symbols[id.0].kind != K::Module {
                    self.error(E::DuplicateSymbol, segment.span, format!("{} is not a module", key.join("::")), "module");
                    return None;
                }
                if final_segment && !self.explicit_modules.insert(id) {
                    self.error(E::DuplicateSymbol, segment.span, format!("duplicate module {}", key.join("::")), "module");
                    return None;
                }
                if final_segment { self.output.symbols[id.0].visibility = visibility; self.modules[id.0] = declaring; }
            } else {
                let id = self.register(key.clone(), declaring, K::Module, visibility, segment.span, false, Decl::Module, true)?;
                if final_segment { self.explicit_modules.insert(id); }
            }
        }
        Some(key)
    }

    pub(super) fn collect(&mut self, items: &'a [Item], module: &[String]) {
        for item in items {
            match &item.kind {
                ItemKind::Function(f) => {
                    self.register(qualified(module,&f.name.kind), module.to_vec(), K::Function, f.visibility, f.name.span, false, Decl::Function(f), true);
                }
                ItemKind::Global {visibility,binding} => {
                    let kind = if binding.storage == Storage::Const {K::Constant} else {K::Global};
                    self.register(qualified(module,&binding.name.kind),module.to_vec(),kind,*visibility,binding.name.span,binding.mutable,Decl::Global(binding),true);
                }
                ItemKind::Struct {visibility,name,fields} | ItemKind::Union {visibility,name,fields} => {
                    let kind = if matches!(&item.kind,ItemKind::Struct {..}) {K::Struct} else {K::Union};
                    if let Some(parent) = self.register(qualified(module,&name.kind),module.to_vec(),kind,*visibility,name.span,false,Decl::Aggregate,true) {
                        self.collect_fields(parent,fields,module);
                    }
                }
                ItemKind::Enum {visibility,name,variants} => {
                    let key = qualified(module,&name.kind);
                    if let Some(parent) = self.register(key.clone(),module.to_vec(),K::Enum,*visibility,name.span,false,Decl::Enum(variants),true) {
                        for v in variants {
                            if let Some(id) = self.register(qualified(&key,&v.name.kind),module.to_vec(),K::EnumVariant,*visibility,v.name.span,false,Decl::Variant(parent,v),true) {
                                if let VariantPayload::Record(fields) = &v.payload {self.collect_fields(id,fields,module);}
                            }
                        }
                    }
                }
                ItemKind::TypeAlias {visibility,name,target} => {
                    self.register(qualified(module,&name.kind),module.to_vec(),K::TypeAlias,*visibility,name.span,false,Decl::Alias(target),true);
                }
                ItemKind::Module {visibility,path,items} => if let Some(key) = self.module_path(module,path,*visibility) {
                    if let Some(items) = items { self.collect(items,&key); }
                }
                ItemKind::Import {visibility,path,alias} => {
                    if let Some(name) = alias.as_ref().or_else(|| path.kind.last()) {
                        self.register(qualified(module,&name.kind),module.to_vec(),K::Import,*visibility,name.span,false,Decl::Import(path),true);
                    }
                }
                ItemKind::Trait {visibility,name,items} => {
                    if let Some(id) = self.register(qualified(module,&name.kind),module.to_vec(),K::Trait,*visibility,name.span,false,Decl::Trait,true) {
                        let key = qualified(module,&name.kind);
                        let mut methods = Vec::new();
                        for m in items {
                            if let ItemKind::Function(f) = &m.kind {
                                if let Some(method) = self.register(qualified(&key,&f.name.kind),module.to_vec(),K::Method,*visibility,f.name.span,false,Decl::TraitMethod(f),true) {methods.push(method);}
                            } else { self.error(E::InvalidTrait,m.span,"only function members are supported in traits","trait"); }
                        }
                        self.trait_methods.insert(id,methods);
                    }
                }
                ItemKind::Impl {trait_type,target,items} => self.pending_impls.push((module.to_vec(),trait_type.as_ref(),target,items,item.span)),
            }
        }
    }

    fn collect_fields(&mut self, parent: SymbolId, fields: &'a [Field], module: &[String]) {
        let mut names = HashSet::new();
        let mut ids = Vec::new();
        let key: Qname = self.output.symbols[parent.0].qualified_name.split("::").map(str::to_owned).collect();
        for field in fields {
            if !names.insert(&field.name.kind) {
                self.error(E::DuplicateSymbol,field.name.span,format!("duplicate field {}",field.name.kind),"field");
            } else if let Some(id) = self.register(qualified(&key,&field.name.kind),module.to_vec(),K::Field,field.visibility,field.name.span,true,Decl::Field(field),false) {
                ids.push(id);
            }
        }
        self.fields.insert(parent,ids);
    }

    pub(super) fn visible(&self,id:SymbolId,from:&[String])->bool {
        self.output.symbols[id.0].visibility == Visibility::Public || from.starts_with(&self.modules[id.0])
    }

    pub(super) fn lookup(&mut self, module:&[String], path:&Path, kind:E) -> Option<SymbolId> {
        let names = path_names(path);
        match self.lookup_inner(module,&names,module,&mut HashSet::new(),0) {
            Ok(id) => Some(id),
            Err(error) => {
                let code = if error == E::UnknownName {kind} else {error};
                self.error(code,path.span,format!("{}: {}",match code {
                    E::PrivateSymbol=>"private symbol",E::ImportCycle=>"cyclic import",E::UnknownType=>"unknown type",_=>"unknown name"
                },names.join("::")),"name resolution");
                None
            }
        }
    }
    fn lookup_inner(&self, module:&[String], path:&[String], caller:&[String], visiting:&mut HashSet<SymbolId>, depth:usize)->Result<SymbolId,E> {
        if depth>=64 {return Err(E::ImportCycle);}
        let Some(first)=path.first() else{return Err(E::UnknownName);};
        let Some(id)=(0..=module.len()).rev().find_map(|size|self.names.get(&qualified(&module[..size],first)).copied()) else{return Err(E::UnknownName);};
        let mut id=self.expand_import(id,caller,visiting,depth)?;
        for segment in &path[1..] {
            let key:Qname=self.output.symbols[id.0].qualified_name.split("::").map(str::to_owned).collect();
            let next=self.names.get(&qualified(&key,segment)).copied().ok_or(E::UnknownName)?;
            id=self.expand_import(next,caller,visiting,depth)?;
        }
        Ok(id)
    }
    fn expand_import(&self,id:SymbolId,caller:&[String],visiting:&mut HashSet<SymbolId>,depth:usize)->Result<SymbolId,E>{
        if !self.visible(id,caller){return Err(E::PrivateSymbol);}
        if let Some(Decl::Import(path))=self.decls[id.0] {
            if !visiting.insert(id){return Err(E::ImportCycle);}
            let result=self.lookup_inner(&self.modules[id.0],&path_names(path),&self.modules[id.0],visiting,depth+1);
            visiting.remove(&id);
            let target=result?;
            if !self.visible(target,caller){return Err(E::PrivateSymbol);}
            Ok(target)
        } else {Ok(id)}
    }

    pub(super) fn validate_imports(&mut self) {
        let list:Vec<_>=self.decls.iter().enumerate().filter_map(|(i,d)|if let Some(Decl::Import(p))=d{Some((i,*p))}else{None}).collect();
        for (i,path) in list {
            let module=self.modules[i].clone();
            // Resolve the declaration itself so alias cycles are diagnosed.
            let id=SymbolId(i);
            let result=self.expand_import(id,&module,&mut HashSet::new(),0);
            match result {
                Ok(target) => {self.import_targets.insert(id,target);}
                Err(kind)=>self.error(kind,path.span,format!("cannot resolve import {}",path_names(path).join("::")),"import")
            }
        }
    }
}
