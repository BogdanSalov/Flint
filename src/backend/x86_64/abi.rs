//! SysV AMD64 INTEGER/SSE eightbyte classification for naturally aligned
//! Flint types (no vectors, packed records, x87 or complex long double).
use super::layout::*;
use crate::{backend::Result,ir::{NominalKind,Payload},semantic::SemanticType as T,PrimitiveType as P};

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Class{Integer,Sse,Padding}
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Classification{Registers(Vec<Class>),Memory}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Register{Gp(usize),Sse(usize),Padding}
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Argument{Registers(Vec<Register>),Stack{offset:u64}}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct CallLayout{
    pub arguments:Vec<Argument>,pub result:Classification,pub stack_size:u64,pub sse_count:usize,pub hidden_result:bool,
}
fn mark(classes:&mut [Option<Class>],offset:u64,size:u64,class:Class)->Result<()>{
    if size==0{return Ok(());}
    for i in offset/8..=(offset+size-1)/8{
        let c=classes.get_mut(i as usize).ok_or_else(||fail("eightbyte exceeds classified layout"))?;
        *c=Some(if *c==Some(Class::Integer)||class==Class::Integer{Class::Integer}else{Class::Sse});
    }Ok(())
}
fn classify_at(dl:&mut DataLayout<'_>,t:&T,offset:u64,out:&mut [Option<Class>])->Result<()>{
    let size=dl.of(t)?.size;
    if size==0{return Ok(());}
    match t{
        T::Primitive(P::F32|P::F64)=>mark(out,offset,size,Class::Sse),
        T::Array{element,length}=>{
            let l=dl.of(element)?;if l.size!=0{for i in 0..u64::try_from(*length).map_err(|_|fail("array length overflow"))?{classify_at(dl,element,offset+i*l.size,out)?;}}Ok(())
        }
        T::Tuple(ts)=>{
            let r=dl.record(ts)?;for (t,o) in ts.iter().zip(r.offsets){classify_at(dl,t,offset+o,out)?;}Ok(())
        }
        T::Range(t)=>classify_at(dl,&T::Tuple(vec![(**t).clone(),(**t).clone(),T::BOOL]),offset,out),
        T::Named{id,..}=>{
            let kind=dl.module().nominal(*id).ok_or_else(||fail("unknown nominal in ABI"))?.kind.clone();
            let layout=dl.nominal(*id)?;
            match kind{
                NominalKind::Struct(fs)|NominalKind::Union(fs)=>{
                    for f in fs{classify_at(dl,&f.ty,offset+layout.fields[&f.symbol],out)?;}Ok(())
                }
                NominalKind::Enum(vs)=>{
                    let e=layout.enumeration.unwrap();mark(out,offset,e.tag.size,Class::Integer)?;
                    for v in vs{
                        let vl=e.variants.iter().find(|x|x.symbol==v.symbol).unwrap();
                        let ts=match v.payload{Payload::Unit=>vec![],Payload::Tuple(ts)=>ts,Payload::Record(fs)=>fs.into_iter().map(|f|f.ty).collect()};
                        for (t,o) in ts.iter().zip(&vl.payload.offsets){classify_at(dl,t,offset+e.payload_offset+*o,out)?;}
                    }Ok(())
                }
            }
        }
        _=>mark(out,offset,size,Class::Integer),
    }
}
pub fn classify(dl:&mut DataLayout<'_>,t:&T)->Result<Classification>{
    let l=dl.of(t)?;
    if l.size>16{return Ok(Classification::Memory);}
    if l.size==0{return Ok(Classification::Registers(vec![]));}
    let mut classes=vec![None;((l.size+7)/8) as usize];
    classify_at(dl,t,0,&mut classes)?;
    Ok(Classification::Registers(classes.into_iter().map(|x|x.unwrap_or(Class::Padding)).collect()))
}
pub fn call_layout(dl:&mut DataLayout<'_>,params:&[T],result:&T)->Result<CallLayout>{
    let result=classify(dl,result)?;let hidden_result=result==Classification::Memory;
    let mut gp=usize::from(hidden_result);let mut sse=0;let mut stack=0;let mut arguments=vec![];
    for t in params{
        let l=dl.of(t)?;let c=classify(dl,t)?;
        if let Classification::Registers(classes)=c{
            let g=classes.iter().filter(|c|**c==Class::Integer).count();let x=classes.iter().filter(|c|**c==Class::Sse).count();
            if gp+g<=6&&sse+x<=8{
                arguments.push(Argument::Registers(classes.into_iter().map(|c|match c{
                    Class::Integer=>{let n=gp;gp+=1;Register::Gp(n)},Class::Sse=>{let n=sse;sse+=1;Register::Sse(n)},Class::Padding=>Register::Padding
                }).collect()));continue;
            }
        }
        stack=align_up(stack,l.align.max(8))?;arguments.push(Argument::Stack{offset:stack});
        stack=stack.checked_add(align_up(l.size,8)?).ok_or_else(||fail("ABI stack argument area overflow"))?;
    }
    Ok(CallLayout{arguments,result,stack_size:align_up(stack,16)?,sse_count:sse,hidden_result})
}
