//! Static initializer evaluation and relocation-aware data emission.
use super::layout::*;
use crate::{ast::{BinaryOp as B,UnaryOp as U},backend::{BackendDiagnostic,BackendErrorKind,Result},ir::*,semantic::{SemanticType as T,SymbolId},PrimitiveType as P};
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Debug,Clone)]
enum Value{Scalar(Constant),Aggregate(Vec<Value>),Function(SymbolId),Constructor(SymbolId),Variant(SymbolId)}
fn unsupported(m:impl Into<String>)->BackendDiagnostic{BackendDiagnostic::new(BackendErrorKind::Unsupported,m)}
fn as_scalar(v:Value)->Result<Constant>{if let Value::Scalar(c)=v{Ok(c)}else{Err(unsupported("constant operation requires scalar operands"))}}
fn sc(c:Constant)->Value{Value::Scalar(c)}
fn cmp(op:B,ord:Option<std::cmp::Ordering>)->Option<Constant>{
    use std::cmp::Ordering::{Less,Equal,Greater};
    Some(Constant::Bool(match op{
        B::Equal=>ord==Some(Equal),B::NotEqual=>ord!=Some(Equal),B::Less=>ord==Some(Less),B::LessEqual=>matches!(ord,Some(Less|Equal)),
        B::Greater=>ord==Some(Greater),B::GreaterEqual=>matches!(ord,Some(Greater|Equal)),_=>return None,
    }))
}
fn unary(op:U,v:Constant,t:&T)->Result<Constant>{
    Ok(match (op,v){
        (U::Positive,c)=>c,(U::Not,Constant::Bool(b))=>Constant::Bool(!b),
        (U::BitNot,Constant::Integer(n))=>Constant::Integer(!n&mask(int_info(t).unwrap().0)),
        (U::Negative,Constant::Integer(n))=>Constant::Integer(0u128.wrapping_sub(n)&mask(int_info(t).unwrap().0)),
        (U::Negative,Constant::Float32(n))=>Constant::Float32(n^(1<<31)),(U::Negative,Constant::Float64(n))=>Constant::Float64(n^(1<<63)),
        _=>return Err(unsupported("unsupported global unary initializer"))
    })
}
fn binary(op:B,a:Constant,b:Constant,t:&T)->Result<Constant>{
    use B::*;
    let bad=||unsupported(format!("invalid or unsupported global {op:?} initializer"));
    Ok(match (a,b){
        (Constant::Integer(a),Constant::Integer(b))=>{
            let (w,s)=int_info(t).unwrap_or((64,false));let x=signed(a,w);let y=signed(b,w);
            if let Some(c)=cmp(op,Some(if s{x.cmp(&y)}else{a.cmp(&b)})){return Ok(c);}
            let n=match op{
                Add=>a.wrapping_add(b),Subtract=>a.wrapping_sub(b),Multiply=>a.wrapping_mul(b),
                BitAnd=>a&b,BitOr=>a|b,BitXor=>a^b,
                ShiftLeft|ShiftRight=>{if b>=w as u128{return Err(bad());}let n=b as u32;if op==ShiftLeft{a<<n}else if s{(x>>n) as u128}else{a>>n}}
                Divide|Remainder=>{
                    if b==0{return Err(bad());}
                    if s{
                        let min=if w==128{i128::MIN}else{-(1i128<<(w-1))};
                        if x==min&&y==-1{return Err(bad());}
                        if op==Divide{(x/y) as u128}else{(x%y) as u128}
                    }else if op==Divide{a/b}else{a%b}
                }
                _=>return Err(bad())
            };Constant::Integer(n&mask(w))
        }
        (Constant::Float32(a),Constant::Float32(b))=>{
            let (a,b)=(f32::from_bits(a),f32::from_bits(b));
            if let Some(c)=cmp(op,a.partial_cmp(&b)){return Ok(c);}
            Constant::Float32(match op{Add=>a+b,Subtract=>a-b,Multiply=>a*b,Divide=>a/b,_=>return Err(bad())}.to_bits())
        }
        (Constant::Float64(a),Constant::Float64(b))=>{
            let (a,b)=(f64::from_bits(a),f64::from_bits(b));
            if let Some(c)=cmp(op,a.partial_cmp(&b)){return Ok(c);}
            Constant::Float64(match op{Add=>a+b,Subtract=>a-b,Multiply=>a*b,Divide=>a/b,_=>return Err(bad())}.to_bits())
        }
        (Constant::Bool(a),Constant::Bool(b))=>match op{LogicalAnd=>Constant::Bool(a&&b),LogicalOr=>Constant::Bool(a||b),_=>cmp(op,Some(a.cmp(&b))).ok_or_else(bad)?},
        (Constant::Char(a),Constant::Char(b))=>cmp(op,Some(a.cmp(&b))).ok_or_else(bad)?,
        (Constant::String(a),Constant::String(b))=>cmp(op,Some(a.cmp(&b))).ok_or_else(bad)?,
        (Constant::Null,Constant::Null)=>cmp(op,Some(std::cmp::Ordering::Equal)).ok_or_else(bad)?,
        (Constant::Null,Constant::Integer(n))=>cmp(op,Some(0u128.cmp(&n))).ok_or_else(bad)?,
        (Constant::Integer(n),Constant::Null)=>cmp(op,Some(n.cmp(&0u128))).ok_or_else(bad)?,
        _=>return Err(bad())
    })
}
fn cast(v:Value,from:&T,to:&T)->Result<Value>{
    if from==to{return Ok(v);}
    let bad=||unsupported(format!("unsupported global cast {from} to {to}"));
    match v{
        Value::Aggregate(_) if matches!(to,T::Array{..}|T::Tuple(_))=>Ok(v),
        Value::Scalar(Constant::Null) if to.is_pointer()=>Ok(sc(Constant::Null)),
        Value::Scalar(Constant::Null) if int_info(to).is_some()=>Ok(sc(Constant::Integer(0))),
        Value::Scalar(Constant::Char(c)) if *to==T::Primitive(P::U32)=>Ok(sc(Constant::Integer(c as u32 as u128))),
        Value::Scalar(Constant::Integer(n))=>{
            let (sw,ss)=int_info(from).unwrap_or((64,false));let wide=if ss{signed(n,sw) as u128}else{n};
            if let Some((w,_))=int_info(to){Ok(sc(Constant::Integer(wide&mask(w))))}
            else if to.is_pointer(){Ok(sc(Constant::Integer(wide&mask(64))))}
            else if *to==T::Primitive(P::F32){Ok(sc(Constant::Float32((if ss{signed(n,sw) as f32}else{n as f32}).to_bits())))}
            else if *to==T::Primitive(P::F64){Ok(sc(Constant::Float64((if ss{signed(n,sw) as f64}else{n as f64}).to_bits())))}
            else{Err(bad())}
        }
        Value::Scalar(c@Constant::Float32(_))|Value::Scalar(c@Constant::Float64(_))=>{
            let f=match c{Constant::Float32(n)=>f32::from_bits(n) as f64,Constant::Float64(n)=>f64::from_bits(n),_=>unreachable!()};
            if *to==T::Primitive(P::F32){return Ok(sc(Constant::Float32((f as f32).to_bits())));}
            if *to==T::Primitive(P::F64){return Ok(sc(Constant::Float64(f.to_bits())));}
            if let Some((w,s))=int_info(to){
                let n=f.trunc();let limit=2.0f64.powi(if s{w as i32-1}else{w as i32});
                if !n.is_finite()||n>=limit||n<(if s{-limit}else{0.0}){return Err(bad());}
                return Ok(sc(Constant::Integer((if s{(n as i128) as u128}else{n as u128})&mask(w))));
            }Err(bad())
        }
        other if from.is_pointer()&&to.is_pointer()=>Ok(other),
        _=>Err(bad())
    }
}
fn eval(dl:&mut DataLayout<'_>,c:&ConstExpr,depth:usize)->Result<Value>{
    if depth>=128{return Err(unsupported("constant initializer nesting/cycle exceeds limit"));}
    let d=depth+1;
    Ok(match &c.kind{
        ConstKind::Literal(x)=>sc(x.clone()),
        ConstKind::Global(id)=>{
            let g=dl.module().global(*id).ok_or_else(||unsupported("unknown global initializer reference"))?;
            if g.mutable||g.storage!=crate::ast::Storage::Const{return Err(unsupported("mutable global is not a constant expression"));}
            let init=g.initializer.clone();eval(dl,&init,d)?
        }
        ConstKind::Function(id)=>Value::Function(*id),ConstKind::EnumConstructor(id)=>Value::Constructor(*id),ConstKind::EnumUnit(id)=>Value::Variant(*id),
        ConstKind::Aggregate(xs)=>Value::Aggregate(xs.iter().map(|x|eval(dl,x,d)).collect::<Result<Vec<_>>>()?),
        ConstKind::Unary{op,value}=>sc(unary(*op,as_scalar(eval(dl,value,d)?)?,&value.ty)?),
        ConstKind::Binary{op,left,right}=>{
            let a=as_scalar(eval(dl,left,d)?)?;
            if (*op==B::LogicalAnd&&a==Constant::Bool(false))||(*op==B::LogicalOr&&a==Constant::Bool(true)){return Ok(sc(a));}
            let b=as_scalar(eval(dl,right,d)?)?;
            if matches!(op,B::Range|B::RangeInclusive){Value::Aggregate(vec![sc(a),sc(b),sc(Constant::Bool(*op==B::RangeInclusive))])}
            else{sc(binary(*op,a,b,&left.ty)?)}
        }
        ConstKind::Cast{value,..}=>cast(eval(dl,value,d)?,&value.ty,&c.ty)?,
        ConstKind::SizeOf(t)=>sc(Constant::Integer(dl.of(t)?.size as u128)),ConstKind::AlignOf(t)=>sc(Constant::Integer(dl.of(t)?.align as u128)),
    })
}
#[derive(Default)]
pub(super) struct Strings{pub bytes:Vec<Vec<u8>>}
impl Strings{
    pub fn intern(&mut self,s:&str)->String{
        let bytes=s.as_bytes();
        let id=if let Some(i)=self.bytes.iter().position(|v|v==bytes){i}else{let i=self.bytes.len();self.bytes.push(bytes.to_vec());i};
        format!(".Lflint_str_{id}")
    }
    pub fn emit(&self,out:&mut String){
        if self.bytes.is_empty(){return;}
        writeln!(out,".section .rodata").unwrap();
        for (i,bytes) in self.bytes.iter().enumerate(){writeln!(out,".Lflint_str_{i}:").unwrap();emit_bytes(out,bytes);writeln!(out,"  .byte 0").unwrap();}
    }
}
struct Image{bytes:Vec<u8>,relocs:Vec<(usize,String)>}
impl Image{
    fn number(&mut self,offset:u64,size:u64,bits:u128)->Result<()>{
        let o=offset as usize;let n=size as usize;
        if n>16||o.checked_add(n).map_or(true,|end|end>self.bytes.len()){return Err(fail("initializer exceeds object layout"));}
        self.bytes[o..o+n].copy_from_slice(&bits.to_le_bytes()[..n]);Ok(())
    }
    fn relocation(&mut self,offset:u64,symbol:String)->Result<()>{
        self.number(offset,8,0)?;self.relocs.push((offset as usize,symbol));Ok(())
    }
}
fn encode(dl:&mut DataLayout<'_>,value:Value,t:&T,img:&mut Image,base:u64,names:&HashMap<SymbolId,String>,strings:&mut Strings)->Result<()>{
    let l=dl.of(t)?;
    match value{
        Value::Scalar(Constant::Integer(n))=>img.number(base,l.size,n)?,
        Value::Scalar(Constant::Float32(n))=>img.number(base,4,n as u128)?,
        Value::Scalar(Constant::Float64(n))=>img.number(base,8,n as u128)?,
        Value::Scalar(Constant::Bool(b))=>img.number(base,1,b as u128)?,
        Value::Scalar(Constant::Char(c))=>img.number(base,4,c as u32 as u128)?,
        Value::Scalar(Constant::Null)=>img.number(base,8,0)?,
        Value::Scalar(Constant::String(s))=>{img.relocation(base,strings.intern(&s))?;img.number(base+8,8,s.len() as u128)?;}
        Value::Function(id)=>img.relocation(base,names.get(&id).cloned().ok_or_else(||unsupported("unknown function relocation"))?)?,
        Value::Constructor(id)=>img.relocation(base,format!(".Lflint_ctor_{}",id.0))?,
        Value::Variant(id)=>{let (e,v)=dl.variant(id)?;img.number(base,e.tag.size,v.discriminant as u128)?;}
        Value::Aggregate(xs)=>{
            let (ts,offsets)=match t{
                T::Array{element,..}=>{let stride=dl.of(element)?.size;let len=xs.len();(vec![(**element).clone();len],(0..len).map(|i|i as u64*stride).collect::<Vec<_>>())}
                T::Tuple(ts)=>(ts.clone(),dl.record(ts)?.offsets),
                T::Range(t)=>{let ts=vec![(**t).clone(),(**t).clone(),T::BOOL];let r=dl.record(&ts)?;(ts,r.offsets)}
                _=>return Err(unsupported("invalid aggregate initializer type"))
            };
            if ts.len()!=xs.len(){return Err(unsupported("aggregate initializer arity mismatch"));}
            for ((v,t),offset) in xs.into_iter().zip(ts).zip(offsets){encode(dl,v,&t,img,base+offset,names,strings)?;}
        }
    }Ok(())
}
fn emit_bytes(out:&mut String,bytes:&[u8]){
    let mut offset=0;
    while offset<bytes.len(){
        if bytes[offset]==0{let n=bytes[offset..].iter().take_while(|b|**b==0).count();writeln!(out,"  .zero {n}").unwrap();offset+=n;}
        else{let end=(offset+16).min(bytes.len());write!(out,"  .byte ").unwrap();
            for (i,b) in bytes[offset..end].iter().enumerate(){if i!=0{out.push_str(", ");}write!(out,"{b}").unwrap();}
            out.push('\n');offset=end;}
    }
}
pub(super) fn emit_global(out:&mut String,dl:&mut DataLayout<'_>,g:&Global,names:&HashMap<SymbolId,String>,strings:&mut Strings)->Result<()>{
    let layout=dl.of(&g.ty)?;
    if layout.size>64*1024*1024{return Err(fail("static object exceeds backend 64 MiB limit"));}
    let mut img=Image{bytes:vec![0;layout.size as usize],relocs:vec![]};
    let v=eval(dl,&g.initializer,0)?;encode(dl,v,&g.ty,&mut img,0,names,strings)?;
    let name=&names[&g.symbol];
    writeln!(out,".section {}",if g.mutable{".data"}else{".rodata"}).unwrap();
    if g.visibility==crate::ast::Visibility::Public&&!name.starts_with(".L"){writeln!(out,".globl {name}").unwrap();}else{writeln!(out,".local {name}").unwrap();}
    writeln!(out,".p2align {}\n.type {name}, @object\n{name}:",layout.align.trailing_zeros()).unwrap();
    img.relocs.sort_by_key(|x|x.0);let mut start=0;
    for (o,s) in img.relocs{if o<start||o+8>img.bytes.len(){return Err(fail("overlapping static relocations"));}
        emit_bytes(out,&img.bytes[start..o]);writeln!(out,"  .quad {s}").unwrap();start=o+8;
    }
    emit_bytes(out,&img.bytes[start..]);if layout.size==0{writeln!(out,"  .byte 0").unwrap();}
    writeln!(out,".size {name}, {}",layout.size).unwrap();Ok(())
}
