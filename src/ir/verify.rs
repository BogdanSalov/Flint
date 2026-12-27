//! Verify structural and type invariants before consumers can use the IR.
use super::*;
use crate::{ast::{BinaryOp as B, UnaryOp as U,Nullability as N},semantic::{SemanticType as T,FunctionType,SymbolId},PrimitiveType as P,Span};
use std::collections::{HashMap,HashSet};

pub fn verify(module:&IrModule)->Vec<IrDiagnostic>{
    let mut errors=vec![];
    let mut symbols=HashSet::new();
    if !matches!(module.options.pointer_bits,16|32|64|128){errors.push(IrDiagnostic::verification(None,"invalid target pointer width"));}
    for n in &module.nominals{
        if !symbols.insert(n.symbol){errors.push(IrDiagnostic::verification(None,"duplicate nominal symbol"));}
        match &n.kind{
            NominalKind::Struct(fs)|NominalKind::Union(fs)=>for f in fs{if !symbols.insert(f.symbol)||!valid_type(&f.ty,false){errors.push(IrDiagnostic::verification(None,"invalid nominal field"));}},
            NominalKind::Enum(vs)=>{let mut tags=HashSet::new();for v in vs{if !symbols.insert(v.symbol)||!tags.insert(v.discriminant){errors.push(IrDiagnostic::verification(None,"duplicate enum variant or tag"));}
                match &v.payload{Payload::Unit=>{},Payload::Tuple(ts)=>if ts.iter().any(|t|!valid_type(t,false)){errors.push(IrDiagnostic::verification(None,"invalid enum payload"));},Payload::Record(fs)=>for f in fs{if !symbols.insert(f.symbol)||!valid_type(&f.ty,false){errors.push(IrDiagnostic::verification(None,"invalid enum field"));}}}}}
        }
    }
    for g in &module.globals{
        if !symbols.insert(g.symbol)||!valid_type(&g.ty,false)||g.ty!=g.initializer.ty||!constant_expr(module,&g.initializer){errors.push(IrDiagnostic::verification(Some(g.span),format!("invalid global {}",g.name)));}
    }
    for f in &module.functions{
        if !symbols.insert(f.symbol)||!signature_valid(&f.signature){errors.push(IrDiagnostic::verification(Some(f.span),format!("invalid function declaration {}",f.name)));}
        if let Some(body)=&f.body{Verifier::new(module,f,body,&mut errors).run();}
        else if f.foreign_abi.is_none(){errors.push(IrDiagnostic::verification(Some(f.span),"non-extern function has no body"));}
    }
    errors
}
fn signature_valid(s:&FunctionType)->bool{s.params.iter().all(|t|valid_type(t,false))&&valid_type(&s.result,true)}
fn valid_type(t:&T,void:bool)->bool{match t{
    T::Error=>false,T::Primitive(P::Void)=>void,T::Pointer{target,..}|T::Reference{target,..}=>valid_type(target,true),
    T::Array{element,..}|T::Slice(element)=>valid_type(element,false),T::Range(element)=>element.is_integer(),
    T::Tuple(ts)=>ts.iter().all(|t|valid_type(t,false)),T::Function(s)=>signature_valid(s),_=>true}}
fn coercible(from:&T,to:&T)->bool{
    if from==to{return true;}
    match (from,to){
        (T::Null,T::Pointer{nullability:N::Nullable,..})=>true,
        (T::Pointer{mutable:a,nullability:x,target:t},T::Pointer{mutable:b,nullability:y,target:u})=>t==u&&(!*b||*a)&&(*x==*y||*y==N::Nullable),
        (T::Reference{mutable:a,target:t},T::Reference{mutable:b,target:u})=>t==u&&(!*b||*a),
        (T::Tuple(a),T::Tuple(b))=>a.len()==b.len()&&a.iter().zip(b).all(|(a,b)|coercible(a,b)),
        (T::Array{element:a,length:x},T::Array{element:b,length:y})=>x==y&&coercible(a,b),_=>false,
    }
}
fn cast(kind:CastKind,a:&T,b:&T)->bool{
    if kind==CastKind::Coerce{return coercible(a,b);}
    if kind==CastKind::AssumeNonNull{return matches!((a,b),(T::Pointer{mutable:x,nullability:N::Nullable,target:t},T::Pointer{mutable:y,nullability:N::NonNull,target:u}) if x==y&&t==u);}
    if coercible(a,b)||a.is_number()&&b.is_number()||*a==T::Primitive(P::Char)&&*b==T::Primitive(P::U32){return true;}
    match (a,b){
        (t,T::Pointer{nullability:N::Nullable,..}) if t.is_integer()=>true,
        (T::Pointer{..}|T::Reference{..},T::Primitive(P::Usize|P::Isize))=>true,
        (T::Pointer{nullability:N::Nullable,..},T::Pointer{nullability:N::NonNull,..})=>false,
        (T::Pointer{mutable:a,target:x,..}|T::Reference{mutable:a,target:x},T::Pointer{mutable:b,target:y,..})=>(!*b||*a)&&!crate::semantic::nullability_diff(x,y),
        _=>false,
    }
}
fn literal(m:&IrModule,c:&Constant,t:&T)->bool{match(c,t){
    (Constant::Integer(n),T::Primitive(p))=>super::literal::integer_width(*p,m.options.pointer_bits).is_some_and(|w|matches!(w,8|16|32|64|128)&&*n<=super::literal::mask(w)),
    (Constant::Float32(n),T::Primitive(P::F32))=>f32::from_bits(*n).is_finite(),(Constant::Float64(n),T::Primitive(P::F64))=>f64::from_bits(*n).is_finite(),
    (Constant::Bool(_),T::Primitive(P::Bool))|(Constant::Char(_),T::Primitive(P::Char))|(Constant::String(_),T::Primitive(P::Str))|(Constant::Null,T::Null|T::Pointer{nullability:N::Nullable,..})=>true,_=>false}}
fn unary(op:U,t:&T)->bool{match op{U::Positive=>t.is_number(),U::Negative=>t.is_float()||matches!(t,T::Primitive(P::I8|P::I16|P::I32|P::I64|P::I128|P::Isize)),U::Not=>*t==T::BOOL,U::BitNot=>t.is_integer(),_=>false}}
fn binary(op:B,a:&T,b:&T)->Option<T>{
    use B::*;
    let same=a==b;let number=same&&a.is_number();let integer=same&&a.is_integer();
    match op{
        Add|Subtract|Multiply|Divide if number=>Some(a.clone()),
        Remainder|BitAnd|BitOr|BitXor|ShiftLeft|ShiftRight if integer=>Some(a.clone()),
        Less|LessEqual|Greater|GreaterEqual if number||same&&*a==T::Primitive(P::Char)=>Some(T::BOOL),
        Equal|NotEqual if (same&&(a.is_number()||matches!(a,T::Primitive(P::Bool|P::Char|P::Str)|T::Pointer{..}|T::Reference{..})))
            ||matches!((a,b),(T::Pointer{..},T::Null)|(T::Null,T::Pointer{..}))
            ||matches!((a,b),(T::Pointer{target:x,..},T::Pointer{target:y,..}) if x==y)=>Some(T::BOOL),
        LogicalAnd|LogicalOr if same&&*a==T::BOOL=>Some(T::BOOL),
        Range|RangeInclusive if integer=>Some(T::Range(Box::new(a.clone()))),
        _=>None,
    }
}
fn nominal_type(n:&Nominal)->T{T::Named{id:n.symbol,name:n.name.clone()}}
fn variant_sig(m:&IrModule,id:SymbolId)->Option<FunctionType>{
    let (n,v)=m.variant(id)?;let params=match &v.payload{Payload::Unit=>vec![],Payload::Tuple(ts)=>ts.clone(),Payload::Record(_)=>return None};
    Some(FunctionType{params,result:Box::new(nominal_type(n)),variadic:false,is_unsafe:false})
}
fn aggregate(t:&T,ts:&[T])->bool{match t{T::Tuple(v)=>v==ts,T::Array{element,length}=>*length==ts.len() as u128&&ts.iter().all(|t|t==element.as_ref()),_=>false}}
fn constant_expr(m:&IrModule,c:&ConstExpr)->bool{
    match &c.kind{
        ConstKind::Literal(v)=>literal(m,v,&c.ty),
        ConstKind::Global(id)=>m.global(*id).is_some_and(|g|g.ty==c.ty&&g.storage==crate::ast::Storage::Const),
        ConstKind::Function(id)=>m.function(*id).is_some_and(|f|c.ty==T::Function(f.signature.clone())),
        ConstKind::EnumUnit(id)=>m.variant(*id).is_some_and(|(n,v)|matches!(v.payload,Payload::Unit)&&c.ty==nominal_type(n)),
        ConstKind::EnumConstructor(id)=>variant_sig(m,*id).is_some_and(|s|c.ty==T::Function(s)),
        ConstKind::Aggregate(xs)=>xs.iter().all(|c|constant_expr(m,c))&&aggregate(&c.ty,&xs.iter().map(|c|c.ty.clone()).collect::<Vec<_>>()),
        ConstKind::Unary{op,value}=>constant_expr(m,value)&&unary(*op,&value.ty)&&c.ty==value.ty,
        ConstKind::Binary{op,left,right}=>constant_expr(m,left)&&constant_expr(m,right)&&binary(*op,&left.ty,&right.ty)==Some(c.ty.clone()),
        ConstKind::Cast{kind,value}=>constant_expr(m,value)&&*kind!=CastKind::AssumeNonNull&&cast(*kind,&value.ty,&c.ty),
        ConstKind::SizeOf(t)|ConstKind::AlignOf(t)=>valid_type(t,false)&&c.ty==T::Primitive(P::Usize),
    }
}
#[derive(Clone,Copy)]
enum Def{Param,At(BlockId,usize)}
struct Verifier<'a,'b>{
    module:&'a IrModule,f:&'a Function,body:&'a Body,errors:&'b mut Vec<IrDiagnostic>,
    defs:HashMap<ValueId,Def>,reachable:HashSet<BlockId>,dom:HashMap<BlockId,HashSet<BlockId>>,
    block:BlockId,index:usize,span:Span,
}
impl<'a,'b> Verifier<'a,'b>{
    fn new(module:&'a IrModule,f:&'a Function,body:&'a Body,errors:&'b mut Vec<IrDiagnostic>)->Self{Self{module,f,body,errors,defs:HashMap::new(),reachable:HashSet::new(),dom:HashMap::new(),block:body.entry,index:0,span:f.span}}
    fn error(&mut self,msg:impl Into<String>){self.errors.push(IrDiagnostic::verification(Some(self.span),format!("{} bb{}: {}",self.f.name,self.block.0,msg.into())));}
    fn define(&mut self,v:ValueId,d:Def){if self.body.value_type(v).is_none()||self.defs.insert(v,d).is_some(){self.error(format!("invalid or duplicate definition %v{}",v.0));}}
    fn get(&mut self,v:ValueId)->Option<T>{
        let Some(t)=self.body.value_type(v).cloned() else{self.error(format!("unknown value %v{}",v.0));return None};
        match self.defs.get(&v).copied(){
            None=>self.error(format!("undefined value %v{}",v.0)),
            Some(Def::Param)=>{},
            Some(Def::At(b,i))=>{
                if b==self.block&&i>self.index{self.error(format!("value %v{} used before definition",v.0));}
                else if b!=self.block&&self.reachable.contains(&self.block)&&!self.dom.get(&self.block).is_some_and(|ds|ds.contains(&b)){self.error(format!("definition of %v{} does not dominate use",v.0));}
            }
        }Some(t)
    }
    fn run(&mut self){
        let body=self.body;
        if body.entry.0>=body.blocks.len(){self.error("invalid entry block");return;}
        if !body.blocks[body.entry.0].params.is_empty(){self.error("entry block must not have block parameters");}
        if body.params.len()!=self.f.signature.params.len(){self.error("function parameter count mismatch");}
        for (i,&v) in body.params.iter().enumerate(){self.define(v,Def::Param);if body.value_type(v)!=self.f.signature.params.get(i){self.error("function parameter type mismatch");}}
        for (i,l) in body.locals.iter().enumerate(){if l.id.0!=i||!valid_type(&l.ty,false){self.error("invalid local slot");}}
        for t in &body.values{if !valid_type(t,false){self.error("invalid SSA value type");}}
        for (i,b) in body.blocks.iter().enumerate(){
            self.block=BlockId(i);
            if b.id.0!=i{self.error("block id does not match its index");}
            for &v in &b.params{self.define(v,Def::At(self.block,0));}
            for (i,ins) in b.instructions.iter().enumerate(){self.span=ins.span;if let Some(v)=ins.result{self.define(v,Def::At(self.block,i+1));}}
            if let Some(t)=&b.terminator{for target in t.successors(){if target.0>=body.blocks.len(){self.error("branch target out of bounds");}}}else{self.error("block has no terminator");}
        }
        if self.defs.len()!=body.values.len(){self.error("SSA value table contains undefined entries");}
        let mut work=vec![body.entry];let mut pred:HashMap<BlockId,Vec<BlockId>>=HashMap::new();
        while let Some(b)=work.pop(){
            if b.0>=body.blocks.len()||!self.reachable.insert(b){continue;}
            if let Some(t)=&body.blocks[b.0].terminator{for next in t.successors(){if next.0<body.blocks.len(){pred.entry(next).or_default().push(b);work.push(next);}}}
        }
        for &b in &self.reachable{self.dom.insert(b,if b==body.entry{HashSet::from([b])}else{self.reachable.clone()});}
        loop{let mut changed=false;for &b in &self.reachable{if b==body.entry{continue;}
            let mut d=self.reachable.clone();for p in pred.get(&b).into_iter().flatten(){d.retain(|i|self.dom[p].contains(i));}d.insert(b);
            if d!=self.dom[&b]{self.dom.insert(b,d);changed=true;}
        }if !changed{break;}}
        for (i,b) in body.blocks.iter().enumerate(){
            self.block=BlockId(i);
            for (j,ins) in b.instructions.iter().enumerate(){self.index=j;self.span=ins.span;self.instruction(ins);}
            self.index=b.instructions.len();self.span=self.f.span;
            if let Some(t)=&b.terminator{self.terminator(t);}
        }
    }
    fn place(&mut self,p:&Place)->Option<T>{
        let mut ty=match p.base{
            PlaceBase::Local(id)=>self.body.locals.get(id.0).map(|l|l.ty.clone()),
            PlaceBase::Global(id)=>self.module.global(id).map(|g|g.ty.clone()),
            PlaceBase::Deref(v)=>match self.get(v)?{T::Pointer{nullability:N::NonNull,target,..}|T::Reference{target,..}=>Some(*target),_=>None},
            PlaceBase::PointerIndex{value,index}=>{let i=self.get(index)?;if !i.is_integer(){self.error("pointer index is not integer");}match self.get(value)?{T::Pointer{nullability:N::NonNull,target,..}|T::Reference{target,..}=>Some(*target),_=>None}}
        };
        for projection in &p.projections{
            ty=match (ty?,projection){
                (T::Named{id,..},Projection::Field(field))=>self.module.nominal(id).and_then(|n|match &n.kind{NominalKind::Struct(fs)|NominalKind::Union(fs)=>fs.iter().find(|f|f.symbol==*field).map(|f|f.ty.clone()),_=>None}),
                (T::Array{element,..}|T::Slice(element),Projection::Index(i))=>{if !self.get(*i)?.is_integer(){self.error("array index is not integer");}Some(*element)},
                _=>None,
            };
        }ty
    }
    fn types(&mut self,vs:&[ValueId])->Option<Vec<T>>{vs.iter().map(|v|self.get(*v)).collect()}
    fn call_type(&mut self,s:FunctionType,args:&[ValueId])->Option<Option<T>>{
        let ts=self.types(args)?;
        if ts.len()<s.params.len()||(!s.variadic&&ts.len()!=s.params.len())||!ts.iter().zip(&s.params).all(|(a,b)|a==b)||ts.iter().any(|t|*t==T::Null){return None;}
        Some(if *s.result==T::VOID{None}else{Some(*s.result)})
    }
    fn instruction(&mut self,ins:&Instruction){
        let actual=ins.result.and_then(|v|self.body.value_type(v)).cloned();
        let expected=self.expected(&ins.kind,actual.as_ref());
        if expected.is_none()||expected!=Some(actual.clone()){self.error(format!("invalid instruction type/result: {:?} -> {:?}",ins.kind,actual));}
    }
    // Outer None = invalid instruction; inner None = effect-only instruction.
    fn expected(&mut self,ins:&Inst,result:Option<&T>)->Option<Option<T>>{
        let t=match ins{
            Inst::Const(c)=>{let t=result?;if !literal(self.module,c,t){return None;}t.clone()},
            Inst::FunctionRef(id)=>T::Function(self.module.function(*id)?.signature.clone()),
            Inst::EnumConstructorRef(id)=>{if !matches!(&self.module.variant(*id)?.1.payload,Payload::Tuple(_)){return None;}T::Function(variant_sig(self.module,*id)?)},
            Inst::Load{place,..}=>self.place(place)?,
            Inst::Store{place,value,..}=>{if self.place(place)?!=self.get(*value)?{return None;}return Some(None)},
            Inst::AddressOf{place,mutable}=>T::Reference{mutable:*mutable,target:Box::new(self.place(place)?)},
            Inst::Unary{op,value}=>{let t=self.get(*value)?;if !unary(*op,&t){return None;}t},
            Inst::Binary{op,left,right}=>{let l=self.get(*left)?;let r=self.get(*right)?;binary(*op,&l,&r)?},
            Inst::Cast{kind,value}=>{let a=self.get(*value)?;let b=result?;if !cast(*kind,&a,b){return None;}b.clone()},
            Inst::Aggregate{values}=>{let t=result?;if !aggregate(t,&self.types(values)?){return None;}t.clone()},
            Inst::TupleGet{value,index}=>match self.get(*value)?{T::Tuple(ts)=>ts.get(*index)?.clone(),_=>return None},
            Inst::EnumConstruct{variant,args}=>return self.call_type(variant_sig(self.module,*variant)?,args),
            Inst::IsVariant{value,variant}=>{let (n,_)=self.module.variant(*variant)?;if self.get(*value)?!=nominal_type(n){return None;}T::BOOL},
            Inst::EnumPayload{value,variant,index}=>{let sig=variant_sig(self.module,*variant)?;if self.get(*value)?!=*sig.result{return None;}sig.params.get(*index)?.clone()},
            Inst::Call{callee,args}=>{let sig=match callee{Callee::Direct(id)=>self.module.function(*id)?.signature.clone(),Callee::Indirect(v)=>match self.get(*v)?{T::Function(sig)=>sig,_=>return None}};return self.call_type(sig,args)},
            Inst::SizeOf(t)|Inst::AlignOf(t)=>{if !valid_type(t,false){return None;}T::Primitive(P::Usize)},
            Inst::Length{value}=>{if element(self.get(*value)?).is_none(){return None;}T::Primitive(P::Usize)},
            Inst::Element{value,index}=>{if !self.get(*index)?.is_integer(){return None;}element(self.get(*value)?)?},
            Inst::RangeStart{value}|Inst::RangeEnd{value}=>match self.get(*value)?{T::Range(t)=>*t,_=>return None},
            Inst::RangeInclusive{value}=>{if !matches!(self.get(*value)?,T::Range(_)){return None;}T::BOOL},
            Inst::InlineAsm{..}=>return Some(None),
        };Some(Some(t))
    }
    fn terminator(&mut self,t:&Terminator){
        match t{
            Terminator::Jump{target,args}=>{
                let ts=self.types(args);
                if let Some(b)=self.body.blocks.get(target.0){
                    let expected=b.params.iter().map(|v|self.body.value_type(*v).cloned()).collect::<Option<Vec<_>>>();
                    if ts.is_none()||ts!=expected{self.error("jump arguments do not match block parameters");}
                }
            }
            Terminator::Branch{condition,then_block,else_block}=>{
                if self.get(*condition)!=Some(T::BOOL){self.error("branch condition must be bool");}
                for t in [then_block,else_block]{if self.body.blocks.get(t.0).is_some_and(|b|!b.params.is_empty()){self.error("branch target must not have block parameters");}}
            }
            Terminator::Return(v)=>{let ty=v.and_then(|v|self.get(v));let expected=if *self.f.signature.result==T::VOID{None}else{Some((*self.f.signature.result).clone())};if ty!=expected||v.is_some()&&ty.is_none(){self.error("return type does not match function signature");}}
            Terminator::Unreachable=>{}
        }
    }
}
fn element(t:T)->Option<T>{match t{T::Array{element,..}|T::Slice(element)=>Some(*element),T::Reference{target,..}=>match *target{T::Array{element,..}|T::Slice(element)=>Some(*element),_=>None},_=>None}}
