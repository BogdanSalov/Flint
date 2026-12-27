//! Little-endian x86-64 natural layout; declaration-order fields.
use crate::{backend::{BackendDiagnostic,BackendErrorKind,Result},ir::{IrModule,NominalKind,Payload},semantic::{SemanticType as T,SymbolId},PrimitiveType as P};
use std::collections::{HashMap,HashSet};

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub struct Layout{pub size:u64,pub align:u64}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct RecordLayout{pub layout:Layout,pub offsets:Vec<u64>}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct VariantLayout{pub symbol:SymbolId,pub discriminant:i128,pub payload:RecordLayout}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct EnumLayout{pub tag:Layout,pub payload_offset:u64,pub variants:Vec<VariantLayout>}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct NominalLayout{pub layout:Layout,pub fields:HashMap<SymbolId,u64>,pub enumeration:Option<EnumLayout>}
pub struct DataLayout<'a>{module:&'a IrModule,cache:HashMap<SymbolId,NominalLayout>,active:HashSet<SymbolId>}
pub(super) fn fail(m:impl Into<String>)->BackendDiagnostic{BackendDiagnostic::new(BackendErrorKind::Layout,m)}
pub(super) fn align_up(n:u64,a:u64)->Result<u64>{
    if !a.is_power_of_two(){return Err(fail("invalid alignment"));}
    n.checked_add(a-1).map(|v|v&!(a-1)).ok_or_else(||fail("layout size overflow"))
}
pub(super) fn scalar(size:u64)->Layout{Layout{size,align:size.max(1)}}
pub(super) fn int_info(t:&T)->Option<(u32,bool)>{
    let T::Primitive(p)=t else{return None};
    Some(match p{
        P::I8=>(8,true),P::I16=>(16,true),P::I32=>(32,true),P::I64|P::Isize=>(64,true),P::I128=>(128,true),
        P::U8=>(8,false),P::U16=>(16,false),P::U32=>(32,false),P::U64|P::Usize=>(64,false),P::U128=>(128,false),
        _=>return None,
    })
}
pub(super) fn mask(bits:u32)->u128{if bits==128{u128::MAX}else{(1u128<<bits)-1}}
pub(super) fn signed(n:u128,bits:u32)->i128{if bits==128{n as i128}else{((n<<(128-bits)) as i128)>>(128-bits)}}
impl<'a> DataLayout<'a>{
    pub fn new(module:&'a IrModule)->Result<Self>{
        if module.options.pointer_bits!=64{return Err(fail("x86-64 requires a 64-bit target IR"));}
        Ok(Self{module,cache:HashMap::new(),active:HashSet::new()})
    }
    pub fn of(&mut self,t:&T)->Result<Layout>{
        Ok(match t{
            T::Primitive(P::Void)=>scalar(0),T::Primitive(P::Bool)=>scalar(1),
            T::Primitive(P::Char|P::F32)=>scalar(4),T::Primitive(P::F64)=>scalar(8),
            T::Primitive(P::Str)|T::Slice(_)=>Layout{size:16,align:8},
            T::Primitive(_) => scalar((int_info(t).ok_or_else(||fail(format!("unknown primitive {t}")))?.0/8) as u64),
            T::Null|T::Pointer{..}|T::Reference{..}|T::Function(_)=>scalar(8),
            T::Named{id,..}=>self.nominal(*id)?.layout,
            T::Array{element,length}=>{
                let l=self.of(element)?;let n=u64::try_from(*length).map_err(|_|fail("array length exceeds x86-64 address space"))?;
                Layout{size:l.size.checked_mul(n).ok_or_else(||fail("array byte size overflow"))?,align:l.align}
            }
            T::Tuple(ts)=>self.record(ts)?.layout,
            T::Range(t)=>self.record(&[(**t).clone(),(**t).clone(),T::BOOL])?.layout,
            T::Error=>return Err(fail("error type has no layout")),
        })
    }
    pub fn record(&mut self,ts:&[T])->Result<RecordLayout>{
        let mut size=0;let mut align=1;let mut offsets=vec![];
        for t in ts{let l=self.of(t)?;size=align_up(size,l.align)?;offsets.push(size);size=size.checked_add(l.size).ok_or_else(||fail("record size overflow"))?;align=align.max(l.align);}
        Ok(RecordLayout{layout:Layout{size:align_up(size,align)?,align},offsets})
    }
    pub fn nominal(&mut self,id:SymbolId)->Result<NominalLayout>{
        if let Some(l)=self.cache.get(&id){return Ok(l.clone());}
        if !self.active.insert(id){return Err(fail("recursive by-value layout"));}
        let nominal=self.module.nominal(id).ok_or_else(||fail("unknown nominal type"))?;
        let mut fields=HashMap::new();
        let (layout,enumeration)=match &nominal.kind{
            NominalKind::Struct(fs)=>{
                let ts:Vec<_>=fs.iter().map(|f|f.ty.clone()).collect();let r=self.record(&ts)?;
                for (f,&offset) in fs.iter().zip(&r.offsets){fields.insert(f.symbol,offset);}
                (r.layout,None)
            }
            NominalKind::Union(fs)=>{
                let mut size=0;let mut align=1;
                for f in fs{let l=self.of(&f.ty)?;size=size.max(l.size);align=align.max(l.align);fields.insert(f.symbol,0);}
                (Layout{size:align_up(size,align)?,align},None)
            }
            NominalKind::Enum(vs)=>{
                let min=vs.iter().map(|v|v.discriminant).min().unwrap_or(0);let max=vs.iter().map(|v|v.discriminant).max().unwrap_or(0);
                let width=[8u32,16,32,64,128].into_iter().find(|w|if *w==128{true}else if min<0{
                    let n=1i128<<(*w-1);min>=-n&&max<n
                }else{max as u128<=mask(*w)}).unwrap();
                let tag=scalar((width/8) as u64);let mut payload_size=0;let mut payload_align=1;let mut variants=vec![];
                for v in vs{
                    let ts=match &v.payload{Payload::Unit=>vec![],Payload::Tuple(ts)=>ts.clone(),Payload::Record(fs)=>fs.iter().map(|f|f.ty.clone()).collect()};
                    let r=self.record(&ts)?;payload_size=payload_size.max(r.layout.size);payload_align=payload_align.max(r.layout.align);
                    variants.push(VariantLayout{symbol:v.symbol,discriminant:v.discriminant,payload:r});
                }
                let payload_offset=align_up(tag.size,payload_align)?;let align=tag.align.max(payload_align);
                let size=align_up(payload_offset.checked_add(payload_size).ok_or_else(||fail("enum size overflow"))?,align)?;
                (Layout{size,align},Some(EnumLayout{tag,payload_offset,variants}))
            }
        };
        self.active.remove(&id);
        let result=NominalLayout{layout,fields,enumeration};self.cache.insert(id,result.clone());Ok(result)
    }
    pub fn variant(&mut self,id:SymbolId)->Result<(EnumLayout,VariantLayout)>{
        let (n,_)=self.module.variant(id).ok_or_else(||fail("unknown enum variant"))?;
        let e=self.nominal(n.symbol)?.enumeration.ok_or_else(||fail("variant parent is not enum"))?;
        let v=e.variants.iter().find(|v|v.symbol==id).cloned().ok_or_else(||fail("missing variant layout"))?;Ok((e,v))
    }
    pub(super) fn module(&self)->&IrModule{self.module}
}
