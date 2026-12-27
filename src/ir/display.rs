use super::*;
use crate::semantic::SemanticType;
use std::fmt::{self,Write};
fn values(f:&mut fmt::Formatter<'_>,vs:&[ValueId])->fmt::Result{for (i,v) in vs.iter().enumerate(){if i>0{f.write_str(", ")?;}write!(f,"%v{}",v.0)?;}Ok(())}
impl fmt::Display for Place{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
        match self.base{PlaceBase::Local(id)=>write!(f,"%l{}",id.0)?,PlaceBase::Global(id)=>write!(f,"@#{}",id.0)?,PlaceBase::Deref(v)=>write!(f,"*%v{}",v.0)?,PlaceBase::PointerIndex{value,index}=>write!(f,"*%v{}[%v{}]",value.0,index.0)?}
        for p in &self.projections{match p{Projection::Field(id)=>write!(f,".#{}",id.0)?,Projection::Index(v)=>write!(f,"[%v{}]",v.0)?}}Ok(())
    }
}
impl fmt::Display for Constant{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{match self{Self::Integer(n)=>write!(f,"0x{n:x}"),Self::Float32(n)=>write!(f,"{}",f32::from_bits(*n)),Self::Float64(n)=>write!(f,"{}",f64::from_bits(*n)),Self::Bool(b)=>write!(f,"{b}"),Self::Char(c)=>write!(f,"{c:?}"),Self::String(s)=>write!(f,"{s:?}"),Self::Null=>f.write_str("null")}}
}
impl fmt::Display for Inst{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
        match self{
            Self::Const(c)=>write!(f,"const {c}"),Self::FunctionRef(id)=>write!(f,"function_ref @#{}",id.0),Self::EnumConstructorRef(id)=>write!(f,"enum_constructor @#{}",id.0),
            Self::Load{place,volatile}=>write!(f,"load{} {place}",if *volatile{".volatile"}else{""}),
            Self::Store{place,value,volatile}=>write!(f,"store{} {place}, %v{}",if *volatile{".volatile"}else{""},value.0),
            Self::AddressOf{place,mutable}=>write!(f,"address_of{} {place}",if *mutable{".mut"}else{""}),
            Self::Unary{op,value}=>write!(f,"{op:?} %v{}",value.0),Self::Binary{op,left,right}=>write!(f,"{op:?} %v{}, %v{}",left.0,right.0),
            Self::Cast{kind,value}=>write!(f,"cast.{kind:?} %v{}",value.0),
            Self::Aggregate{values:vs}=>{f.write_str("aggregate (")?;values(f,vs)?;f.write_char(')')},
            Self::TupleGet{value,index}=>write!(f,"tuple_get %v{}, {index}",value.0),
            Self::EnumConstruct{variant,args}=>{write!(f,"enum @#{}(",variant.0)?;values(f,args)?;f.write_char(')')},
            Self::IsVariant{value,variant}=>write!(f,"is_variant %v{}, @#{}",value.0,variant.0),
            Self::EnumPayload{value,variant,index}=>write!(f,"enum_payload %v{}, @#{}, {index}",value.0,variant.0),
            Self::Call{callee,args}=>{match callee{Callee::Direct(id)=>write!(f,"call @#{}(",id.0)?,Callee::Indirect(v)=>write!(f,"call %v{}(",v.0)?};values(f,args)?;f.write_char(')')},
            Self::SizeOf(t)=>write!(f,"sizeof {t}"),Self::AlignOf(t)=>write!(f,"alignof {t}"),
            Self::Length{value}=>write!(f,"length %v{}",value.0),Self::Element{value,index}=>write!(f,"element %v{}, %v{}",value.0,index.0),
            Self::RangeStart{value}=>write!(f,"range_start %v{}",value.0),Self::RangeEnd{value}=>write!(f,"range_end %v{}",value.0),Self::RangeInclusive{value}=>write!(f,"range_inclusive %v{}",value.0),
            Self::InlineAsm{body}=>write!(f,"asm {body:?}"),
        }
    }
}
impl fmt::Display for Terminator{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{match self{
        Self::Jump{target,args}=>{write!(f,"jump bb{}(",target.0)?;values(f,args)?;f.write_char(')')},
        Self::Branch{condition,then_block,else_block}=>write!(f,"branch %v{}, bb{}, bb{}",condition.0,then_block.0,else_block.0),
        Self::Return(Some(v))=>write!(f,"return %v{}",v.0),Self::Return(None)=>f.write_str("return"),Self::Unreachable=>f.write_str("unreachable"),
    }}
}
impl fmt::Display for IrModule{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
        writeln!(f,"flint.ir pointer_bits={}",self.options.pointer_bits)?;
        for n in &self.nominals{writeln!(f,"type @#{} {} = {:?}",n.symbol.0,n.name,n.kind)?;}
        for g in &self.globals{writeln!(f,"{:?} @#{} {}: {} = {:?}",g.storage,g.symbol.0,g.name,g.ty,g.initializer.kind)?;}
        for fun in &self.functions{
            write!(f,"\nfn @#{} {}: {}",fun.symbol.0,fun.name,SemanticType::Function(fun.signature.clone()))?;
            if let Some(abi)=&fun.foreign_abi{write!(f," extern {abi:?}")?;}
            let Some(b)=&fun.body else{writeln!(f,";")?;continue;};
            writeln!(f," {{")?;
            for l in &b.locals{writeln!(f,"  local %l{} {}: {}{}",l.id.0,l.name,l.ty,if l.mutable{" mut"}else{""})?;}
            write!(f,"  params ")?;values(f,&b.params)?;writeln!(f,"; entry bb{}",b.entry.0)?;
            for block in &b.blocks{
                write!(f,"bb{} [{}](",block.id.0,block.label)?;
                for (i,v) in block.params.iter().enumerate(){if i>0{f.write_str(", ")?;}write!(f,"%v{}: {}",v.0,b.value_type(*v).unwrap_or(&SemanticType::Error))?;}
                writeln!(f,"):")?;
                for ins in &block.instructions{f.write_str("  ")?;if let Some(v)=ins.result{write!(f,"%v{}: {} = ",v.0,b.value_type(v).unwrap_or(&SemanticType::Error))?;}writeln!(f,"{}",ins.kind)?;}
                if let Some(t)=&block.terminator{writeln!(f,"  {t}")?;}else{writeln!(f,"  <missing terminator>")?;}
            }
            writeln!(f,"}}")?;
        }Ok(())
    }
}
