use super::*;
use crate::{ast::{ExprKind as E,UnaryOp as U,BinaryOp as B,AssignOp as A,Nullability},semantic::ValueCategory};

impl Builder<'_,'_>{
    pub(super) fn value(&mut self,e:&a::Expr)->R<ValueId>{self.expression(e)?.ok_or_else(||err(e.span,"void expression cannot supply a value"))}
    fn symbol_of(&self,e:&a::Expr)->R<SymbolId>{self.cx.info(e)?.symbol.ok_or_else(||err(e.span,"missing resolved name"))}
    fn base_place(&mut self,e:&a::Expr)->R<(Place,T,bool)>{
        if matches!(self.cx.info(e)?.category,ValueCategory::Place{..}){self.place(e)}
        else{let v=self.value(e)?;Ok((self.temporary(v,e.span),self.ty(v),false))}
    }
    pub(super) fn place(&mut self,e:&a::Expr)->R<(Place,T,bool)>{
        let ty=self.cx.info(e)?.ty.clone();
        match &e.kind{
            E::Name(_)=>{let id=self.symbol_of(e)?;let t=self.cx.ty(self.cx.symbol(id,e.span)?)?;Ok((self.slot(id,e.span)?,t,false))}
            E::Group(x)=>self.place(x),
            E::Unary{op:U::Dereference,operand}=>{let v=self.value(operand)?;Ok((Place::deref(v),ty,false))}
            E::Unary{op:U::Volatile,operand}=>{let (p,t,_)=self.place(operand)?;Ok((p,t,true))}
            E::Member{base,..}=>{
                let field=self.symbol_of(e)?;
                let (p,_,volatile)=if self.cx.info(base)?.ty.is_pointer(){
                    let v=self.value(base)?; (Place::deref(v),self.ty(v),false)
                }else{self.base_place(base)?};
                Ok((p.projected(Projection::Field(field)),ty,volatile))
            }
            E::Index{base,index}=>{
                let bt=self.cx.info(base)?.ty.clone();
                if bt.is_pointer(){
                    let v=self.value(base)?;let i=self.value(index)?;
                    if matches!(&bt,T::Reference{target,..} if matches!(target.as_ref(),T::Array{..}|T::Slice(_))){
                        Ok((Place::deref(v).projected(Projection::Index(i)),ty,false))
                    }else{Ok((Place::pointer_index(v,i),ty,false))}
                }else{
                    let (p,_,volatile)=self.base_place(base)?;let i=self.value(index)?;
                    Ok((p.projected(Projection::Index(i)),ty,volatile))
                }
            }
            _=>Err(err(e.span,"expression is not an addressable place")),
        }
    }
    fn read(&mut self,e:&a::Expr)->R<ValueId>{
        let (p,stored,volatile)=self.place(e)?;
        let ty=self.cx.info(e)?.ty.clone();
        let v=self.load(p,stored.clone(),volatile,e.span);
        if ty==stored{Ok(v)}
        else if matches!((&stored,&ty),(T::Pointer{nullability:Nullability::Nullable,mutable:a,target:x},T::Pointer{nullability:Nullability::NonNull,mutable:b,target:y}) if a==b&&x==y){
            Ok(self.val(Inst::Cast{kind:CastKind::AssumeNonNull,value:v},ty,e.span))
        }else{Ok(self.convert(v,ty,e.span))}
    }
    pub(super) fn binary(&mut self,op:B,l:ValueId,r:ValueId,t:T,s:Span)->ValueId{self.val(Inst::Binary{op,left:l,right:r},t,s)}
    fn short_circuit(&mut self,op:B,l:&a::Expr,r:&a::Expr,s:Span)->R<ValueId>{
        let left=self.value(l)?;let rhs=self.new_block("logical.rhs");let skip=self.new_block("logical.skip");let join=self.new_block("logical.join");
        let result=self.parameter(join,T::BOOL);
        if op==B::LogicalAnd{self.branch(left,rhs,skip)}else{self.branch(left,skip,rhs)}
        self.set(skip);self.finish(Terminator::Jump{target:join,args:vec![left]});
        self.set(rhs);let right=self.value(r)?;self.finish(Terminator::Jump{target:join,args:vec![right]});
        self.set(join);let _=s;Ok(result)
    }
    pub(super) fn expression(&mut self,e:&a::Expr)->R<Option<ValueId>>{
        let ty=self.cx.info(e)?.ty.clone();
        let v=match &e.kind{
            E::Literal(l)=>self.val(Inst::Const(self.cx.literal(l,&ty,false,e.span)?),ty,e.span),
            E::Name(_)=>{
                let id=self.symbol_of(e)?;
                match self.cx.symbol(id,e.span)?.kind{
                    K::Function|K::Method=>self.val(Inst::FunctionRef(id),ty,e.span),
                    K::EnumVariant=>if matches!(ty,T::Function(_)){self.val(Inst::EnumConstructorRef(id),ty,e.span)}else{self.val(Inst::EnumConstruct{variant:id,args:vec![]},ty,e.span)},
                    _=>self.read(e)?,
                }
            }
            E::Group(x)=>return self.expression(x),
            E::Tuple(xs)|E::Array(xs)=>{
                let ts=aggregate_types(&ty,xs.len(),e.span)?;
                let mut values=vec![];for (x,t) in xs.iter().zip(ts){let v=self.value(x)?;values.push(self.convert(v,t,x.span));}
                self.val(Inst::Aggregate{values},ty,e.span)
            }
            E::Unary{op:U::Negative,operand} if matches!(&operand.kind,E::Literal(l) if matches!(l.kind,a::LiteralKind::Integer{..}))=>{
                let E::Literal(l)=&operand.kind else{unreachable!()};
                self.val(Inst::Const(self.cx.literal(l,&ty,true,e.span)?),ty,e.span)
            }
            E::Unary{op:U::AddressOf|U::AddressOfMut,operand}=>{
                let (place,stored,_)=self.place(operand)?;
                let T::Reference{mutable,target}=&ty else{return Err(err(e.span,"address-of has invalid reference type"));};
                if **target!=stored{return Err(err(e.span,"cannot take an address of flow-refined pointer storage; copy the pointer value first"));}
                self.val(Inst::AddressOf{place,mutable:*mutable},ty,e.span)
            }
            E::Unary{op:U::Dereference|U::Volatile,..}|E::Index{..}|E::Member{..}=>self.read(e)?,
            E::Unary{op,operand}=>{let value=self.value(operand)?;self.val(Inst::Unary{op:*op,value},ty,e.span)}
            E::Binary{op:B::LogicalAnd|B::LogicalOr,left,right}=>{
                let E::Binary{op,..}=&e.kind else{unreachable!()};self.short_circuit(*op,left,right,e.span)?
            }
            E::Binary{op,left,right}=>{let l=self.value(left)?;let r=self.value(right)?;self.binary(*op,l,r,ty,e.span)}
            E::Assign{op,target,value}=>{
                let (p,t,volatile)=self.place(target)?;
                let v=if *op==A::Assign{let rhs=self.value(value)?;self.convert(rhs,t.clone(),value.span)}
                    else{let old=self.load(p.clone(),t.clone(),volatile,target.span);let rhs=self.value(value)?;
                        let bin=match op{A::Add=>B::Add,A::Subtract=>B::Subtract,A::Multiply=>B::Multiply,A::Divide=>B::Divide,A::Remainder=>B::Remainder,A::BitAnd=>B::BitAnd,A::BitOr=>B::BitOr,A::BitXor=>B::BitXor,A::ShiftLeft=>B::ShiftLeft,A::ShiftRight=>B::ShiftRight,A::Assign=>unreachable!()};
                        self.binary(bin,old,rhs,t.clone(),e.span)};
                self.store(p,v,volatile,e.span);self.convert(v,ty,e.span)
            }
            E::Cast{value,..}=>{let v=self.value(value)?;self.val(Inst::Cast{kind:CastKind::Explicit,value:v},ty,e.span)}
            E::Call{callee,args}=>{
                let info=self.cx.info(callee)?;
                let T::Function(sig)=info.ty.clone() else{return Err(err(callee.span,"callee lacks function type"));};
                let direct=info.symbol.and_then(|id|self.cx.sem.symbol(id)).filter(|s|matches!(s.kind,K::Function|K::Method|K::EnumVariant)).map(|s|(s.id,s.kind));
                let indirect=if direct.is_none(){Some(self.value(callee)?)}else{None};
                let mut av=vec![];for (i,a) in args.iter().enumerate(){let v=self.value(a)?;av.push(if let Some(t)=sig.params.get(i){self.convert(v,t.clone(),a.span)}else{v});}
                let inst=match direct{Some((id,K::EnumVariant))=>Inst::EnumConstruct{variant:id,args:av},Some((id,_))=>Inst::Call{callee:Callee::Direct(id),args:av},None=>Inst::Call{callee:Callee::Indirect(indirect.unwrap()),args:av}};
                if ty==T::VOID{self.effect(inst,e.span);return Ok(None);}
                self.val(inst,ty,e.span)
            }
            E::SizeOf(t)=>self.val(Inst::SizeOf(self.cx.syntax_type(t)?),ty,e.span),
            E::AlignOf(t)=>self.val(Inst::AlignOf(self.cx.syntax_type(t)?),ty,e.span),
        };Ok(Some(v))
    }
}
