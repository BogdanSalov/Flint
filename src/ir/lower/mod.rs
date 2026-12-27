use super::*;
use crate::{ast as a, semantic::{SemanticOutput, SemanticType as T, Symbol as S, SymbolId, SymbolKind as K, ExpressionInfo, FunctionType}, Span};
use std::collections::{HashMap,HashSet};
mod expr;
mod stmt;
type R<T> = Result<T,IrDiagnostic>;
fn err(s:Span,m:impl Into<String>)->IrDiagnostic{IrDiagnostic::lower(s,m)}
struct Context<'a>{sem:&'a SemanticOutput}
impl Context<'_>{
    fn symbol(&self,id:SymbolId,s:Span)->R<&S>{self.sem.symbol(id).ok_or_else(||err(s,"missing resolved symbol"))}
    fn decl(&self,n:&a::Name,kinds:&[K])->R<&S>{self.sem.symbols.iter().find(|s|s.span==n.span&&kinds.contains(&s.kind)).ok_or_else(||err(n.span,format!("missing declaration {}",n.kind)))}
    fn ty(&self,s:&S)->R<T>{s.ty.clone().ok_or_else(||err(s.span,"missing symbol type"))}
    fn info(&self,e:&a::Expr)->R<&ExpressionInfo>{self.sem.expression(e.span).ok_or_else(||err(e.span,"missing checked expression"))}
    fn syntax_type(&self,t:&a::Type)->R<T>{self.sem.types.get(&t.span).cloned().ok_or_else(||err(t.span,"missing resolved type"))}
    fn field(&self,f:&a::Field)->R<Field>{let s=self.decl(&f.name,&[K::Field])?;Ok(Field{symbol:s.id,name:s.name.clone(),ty:self.ty(s)?,visibility:f.visibility})}
    fn literal(&self,l:&a::Literal,t:&T,negative:bool,s:Span)->R<Constant>{super::literal::decode(l,t,self.sem.options.pointer_bits,negative,s)}
    fn constant(&self,e:&a::Expr)->R<ConstExpr>{
        use a::ExprKind as E;
        let t=self.info(e)?.ty.clone();
        let kind=match &e.kind{
            E::Literal(l)=>ConstKind::Literal(self.literal(l,&t,false,e.span)?),
            E::Name(_)=>{let s=self.symbol(self.info(e)?.symbol.ok_or_else(||err(e.span,"unresolved constant name"))?,e.span)?;
                match s.kind{K::Function|K::Method=>ConstKind::Function(s.id),K::EnumVariant=>if matches!(t,T::Function(_)){ConstKind::EnumConstructor(s.id)}else{ConstKind::EnumUnit(s.id)},_=>ConstKind::Global(s.id)}}
            E::Group(x)=>return self.constant(x),
            E::Tuple(xs)|E::Array(xs)=>{
                let types=aggregate_types(&t,xs.len(),e.span)?;
                ConstKind::Aggregate(xs.iter().zip(types).map(|(x,ty)|self.constant(x).map(|c|coerce_const(c,ty))).collect::<R<Vec<_>>>()?)
            }
            E::Unary{op:a::UnaryOp::Negative,operand} if matches!(&operand.kind,E::Literal(l) if matches!(l.kind,a::LiteralKind::Integer{..}))=>{
                let E::Literal(l)=&operand.kind else{unreachable!()};ConstKind::Literal(self.literal(l,&t,true,e.span)?)
            }
            E::Unary{op,operand}=>ConstKind::Unary{op:*op,value:Box::new(self.constant(operand)?)},
            E::Binary{op,left,right}=>ConstKind::Binary{op:*op,left:Box::new(self.constant(left)?),right:Box::new(self.constant(right)?)},
            E::Cast{value,..}=>ConstKind::Cast{kind:CastKind::Explicit,value:Box::new(self.constant(value)?)},
            E::SizeOf(x)=>ConstKind::SizeOf(self.syntax_type(x)?),E::AlignOf(x)=>ConstKind::AlignOf(self.syntax_type(x)?),
            _=>return Err(err(e.span,"expression cannot be represented in a constant initializer")),
        };Ok(ConstExpr{ty:t,kind})
    }
    fn global(&self,b:&a::Binding)->R<Global>{
        let s=self.decl(&b.name,&[K::Global,K::Constant,K::Local])?;let ty=self.ty(s)?;
        let e=b.initializer.as_ref().ok_or_else(||err(b.span,"static/constant requires initializer"))?;
        Ok(Global{symbol:s.id,name:if s.scope.is_some(){format!("{}@{}",s.qualified_name,s.id.0)}else{s.qualified_name.clone()},ty:ty.clone(),mutable:s.mutable,visibility:s.visibility,storage:b.storage,initializer:coerce_const(self.constant(e)?,ty),span:b.span})
    }
}
fn coerce_const(c:ConstExpr,ty:T)->ConstExpr{if c.ty==ty{c}else{ConstExpr{ty,kind:ConstKind::Cast{kind:CastKind::Coerce,value:Box::new(c)}}}}
fn aggregate_types(t:&T,n:usize,s:Span)->R<Vec<T>>{match t{T::Tuple(ts) if ts.len()==n=>Ok(ts.clone()),T::Array{element,length} if *length==n as u128=>Ok(vec![(**element).clone();n]),_=>Err(err(s,"invalid aggregate type"))}}
pub fn lower(program:&a::Program,semantic:&SemanticOutput)->R<IrModule>{
    if !semantic.is_ok(){return Err(err(program.span,"cannot lower a semantically invalid program"));}
    let cx=Context{sem:semantic};
    let mut module=IrModule{options:semantic.options,nominals:vec![],globals:vec![],functions:vec![]};
    items(&cx,&program.items,&mut module)?;
    Ok(module)
}
fn items<'a>(cx:&'a Context<'a>,items_:&'a [a::Item],m:&mut IrModule)->R<()>{
    for item in items_{
        match &item.kind{
            a::ItemKind::Struct{visibility,name,fields}|a::ItemKind::Union{visibility,name,fields}=>{
                let s=cx.decl(name,&[K::Struct,K::Union])?;
                let fields=fields.iter().map(|f|cx.field(f)).collect::<R<Vec<_>>>()?;
                m.nominals.push(Nominal{symbol:s.id,name:s.qualified_name.clone(),visibility:*visibility,kind:if s.kind==K::Struct{NominalKind::Struct(fields)}else{NominalKind::Union(fields)}});
            }
            a::ItemKind::Enum{visibility,name,variants}=>{
                let s=cx.decl(name,&[K::Enum])?;
                let vs=variants.iter().map(|v|{
                    let vs=cx.decl(&v.name,&[K::EnumVariant])?;
                    let payload=match &v.payload{a::VariantPayload::Unit=>Payload::Unit,a::VariantPayload::Tuple(ts)=>Payload::Tuple(ts.iter().map(|t|cx.syntax_type(t)).collect::<R<Vec<_>>>()?),a::VariantPayload::Record(fs)=>Payload::Record(fs.iter().map(|f|cx.field(f)).collect::<R<Vec<_>>>()?)};
                    Ok(Variant{symbol:vs.id,name:vs.name.clone(),discriminant:*cx.sem.enum_discriminants.get(&vs.id).ok_or_else(||err(v.span,"missing enum discriminant"))?,payload})
                }).collect::<R<Vec<_>>>()?;
                m.nominals.push(Nominal{symbol:s.id,name:s.qualified_name.clone(),visibility:*visibility,kind:NominalKind::Enum(vs)});
            }
            a::ItemKind::Global{binding,..}=>m.globals.push(cx.global(binding)?),
            a::ItemKind::Function(f)=>{
                if f.body.is_none()&&f.foreign.is_none(){continue;}
                let s=cx.decl(&f.name,&[K::Function,K::Method])?;
                let T::Function(signature)=cx.ty(s)? else{return Err(err(item.span,"invalid function signature"));};
                let foreign_abi=f.foreign.as_ref().map(|foreign|foreign.abi.as_ref().map(|abi|super::literal::quoted(&abi.kind).ok_or_else(||err(abi.span,"invalid ABI string"))).transpose()).transpose()?;
                let body=if let Some(block)=&f.body{
                    let mut b=Builder::new(cx,&signature,&mut m.globals);
                    for (p,t) in f.params.iter().zip(&signature.params){
                        let id=cx.decl(&p.name,&[K::Parameter])?.id;
                        let value=b.fresh(t.clone());b.body.params.push(value);
                        let slot=b.slot(id,p.span)?;b.effect(Inst::Store{place:slot,value,volatile:false},p.span);
                    }
                    b.block(block)?;
                    if b.current.is_some(){
                        if *signature.result==T::VOID{b.finish(Terminator::Return(None));}
                        else if b.reachable(b.current.unwrap()){return Err(err(block.span,"non-void function fell through during lowering"));}
                        else{b.finish(Terminator::Unreachable);}
                    }
                    for block in &mut b.body.blocks{if block.terminator.is_none(){block.terminator=Some(Terminator::Unreachable);}}
                    Some(b.body)
                }else{None};
                m.functions.push(Function{symbol:s.id,name:s.qualified_name.clone(),signature,visibility:f.visibility,foreign_abi,span:item.span,body});
            }
            a::ItemKind::Module{items:Some(xs),..}|a::ItemKind::Trait{items:xs,..}|a::ItemKind::Impl{items:xs,..}=>items(cx,xs,m)?,
            _=>{}
        }
    }Ok(())
}
#[derive(Clone,Copy)]
struct LoopFrame{exit:BlockId,again:BlockId,depth:usize}
struct Builder<'a,'b>{
    cx:&'a Context<'a>,signature:&'b FunctionType,globals:&'b mut Vec<Global>,
    body:Body,current:Option<BlockId>,slots:HashMap<SymbolId,LocalId>,global_slots:HashSet<SymbolId>,
    loops:Vec<LoopFrame>,cleanups:Vec<Vec<&'a a::Stmt>>,
}
impl<'a,'b> Builder<'a,'b>{
    fn new(cx:&'a Context<'a>,signature:&'b FunctionType,globals:&'b mut Vec<Global>)->Self{
        let entry=BlockId(0);
        Self{cx,signature,globals,body:Body{entry,params:vec![],locals:vec![],values:vec![],blocks:vec![BasicBlock{id:entry,label:"entry".into(),params:vec![],instructions:vec![],terminator:None}]},current:Some(entry),slots:HashMap::new(),global_slots:HashSet::new(),loops:vec![],cleanups:vec![]}
    }
    fn fresh(&mut self,t:T)->ValueId{let id=ValueId(self.body.values.len());self.body.values.push(t);id}
    fn ty(&self,v:ValueId)->T{self.body.values[v.0].clone()}
    fn new_block(&mut self,label:&str)->BlockId{let id=BlockId(self.body.blocks.len());self.body.blocks.push(BasicBlock{id,label:label.into(),params:vec![],instructions:vec![],terminator:None});id}
    fn parameter(&mut self,b:BlockId,t:T)->ValueId{let v=self.fresh(t);self.body.blocks[b.0].params.push(v);v}
    fn set(&mut self,b:BlockId){self.current=Some(b)}
    fn finish(&mut self,t:Terminator){if let Some(b)=self.current.take(){self.body.blocks[b.0].terminator=Some(t);}}
    fn jump(&mut self,b:BlockId){self.finish(Terminator::Jump{target:b,args:vec![]});}
    fn branch(&mut self,v:ValueId,y:BlockId,n:BlockId){self.finish(Terminator::Branch{condition:v,then_block:y,else_block:n});}
    fn reachable(&self,b:BlockId)->bool{let mut seen=HashSet::new();let mut work=vec![self.body.entry];while let Some(id)=work.pop(){if id==b{return true;}if seen.insert(id){if let Some(t)=&self.body.blocks[id.0].terminator{work.extend(t.successors());}}}false}
    fn join(&mut self,b:BlockId){if self.reachable(b){self.set(b)}else{self.set(b);self.finish(Terminator::Unreachable)}}
    fn emit(&mut self,kind:Inst,result:Option<ValueId>,span:Span){let b=self.current.expect("lowering into open block");self.body.blocks[b.0].instructions.push(Instruction{result,kind,span});}
    fn val(&mut self,kind:Inst,t:T,s:Span)->ValueId{let v=self.fresh(t);self.emit(kind,Some(v),s);v}
    fn effect(&mut self,kind:Inst,s:Span){self.emit(kind,None,s)}
    fn local(&mut self,symbol:Option<SymbolId>,name:String,ty:T,mutable:bool)->LocalId{
        let id=LocalId(self.body.locals.len());self.body.locals.push(Local{id,symbol,name,ty,mutable});id
    }
    fn slot(&mut self,id:SymbolId,span:Span)->R<Place>{
        let s=self.cx.symbol(id,span)?;
        if s.scope.is_none()||s.kind==K::Constant||self.global_slots.contains(&id){return Ok(Place::global(id));}
        if let Some(slot)=self.slots.get(&id){return Ok(Place::local(*slot));}
        let slot=self.local(Some(id),s.name.clone(),self.cx.ty(s)?,s.mutable);
        self.slots.insert(id,slot);Ok(Place::local(slot))
    }
    fn temporary(&mut self,v:ValueId,s:Span)->Place{
        let l=self.local(None,"temporary".into(),self.ty(v),false);let p=Place::local(l);
        self.effect(Inst::Store{place:p.clone(),value:v,volatile:false},s);p
    }
    fn convert(&mut self,v:ValueId,t:T,s:Span)->ValueId{
        if self.ty(v)==t{v}else{self.val(Inst::Cast{kind:CastKind::Coerce,value:v},t,s)}
    }
    fn load(&mut self,place:Place,t:T,volatile:bool,s:Span)->ValueId{self.val(Inst::Load{place,volatile},t,s)}
    fn store(&mut self,place:Place,value:ValueId,volatile:bool,s:Span){self.effect(Inst::Store{place,value,volatile},s)}
}
