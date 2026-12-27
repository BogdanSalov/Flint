use super::*;
use crate::ast::{BinaryOp as B,UnaryOp as U};

impl FnGen<'_,'_>{
    // r11 is an address, rax/rcx/r10 are scratch. Raw pointer arithmetic
    // is unchecked; indexing an array or slice is bounds-checked.
    fn scaled_index(&mut self,index:ValueId,stride:u64,bound:Option<u64>,slice:bool)->Result<()>{
        let t=self.ty(index);
        if int_info(&t).is_some_and(|(w,_)|w==128){
            // A 128-bit index is accepted only if it fits an unsigned 64-bit
            // index. Raw pointers use their low address-width bits instead.
            if bound.is_some()||slice{
                self.ins(format!("cmp QWORD PTR {}, 0",self.val(index).at(8)));self.ins(format!("jne {}",self.trap()));
            }
            self.ins(format!("mov rax, QWORD PTR {}",self.val(index).at(0)));
        }else{self.load_int(index,"rax")?;}
        if let Some(n)=bound{self.imm("rcx",n);self.ins("cmp rax, rcx");self.ins(format!("jae {}",self.trap()));}
        if slice{self.ins("cmp rax, QWORD PTR [r11+8]");self.ins(format!("jae {}",self.trap()));self.ins("mov r11, QWORD PTR [r11]");}
        if stride!=1{self.imm("rcx",stride);self.ins("imul rax, rcx");}
        self.ins("add r11, rax");Ok(())
    }
    fn address(&mut self,p:&Place)->Result<T>{
        let mut t=match p.base{
            PlaceBase::Local(id)=>{self.ins(format!("lea r11, {}",self.frame.locals[id.0].at(0)));self.body.locals[id.0].ty.clone()}
            PlaceBase::Global(id)=>{self.ins(format!("lea r11, [rip+{}]",self.g.names[&id]));self.g.m.global(id).ok_or_else(||unsupported("unknown global"))?.ty.clone()}
            PlaceBase::Deref(v)=>{self.ins(format!("mov r11, QWORD PTR {}",self.val(v).at(0)));match self.ty(v){T::Pointer{target,..}|T::Reference{target,..}=>*target,_=>return Err(unsupported("dereference needs pointer"))}}
            PlaceBase::PointerIndex{value,index}=>{
                self.ins(format!("mov r11, QWORD PTR {}",self.val(value).at(0)));
                let t=match self.ty(value){T::Pointer{target,..}|T::Reference{target,..}=>*target,_=>return Err(unsupported("pointer index requires pointer"))};
                let stride=self.layout(&t)?.size;self.scaled_index(index,stride,None,false)?;t
            }
        };
        for proj in &p.projections{
            t=match (t,proj){
                (T::Named{id,..},Projection::Field(field))=>{
                    let l=self.g.dl.nominal(id)?;let offset=*l.fields.get(field).ok_or_else(||unsupported("invalid field projection"))?;
                    if offset!=0{self.imm("rax",offset);self.ins("add r11, rax");}
                    let n=self.g.m.nominal(id).unwrap();let fields=match &n.kind{NominalKind::Struct(fs)|NominalKind::Union(fs)=>fs,_=>return Err(unsupported("field projection needs a record"))};
                    fields.iter().find(|f|f.symbol==*field).unwrap().ty.clone()
                }
                (T::Array{element,length},Projection::Index(index))=>{
                    let n=u64::try_from(length).map_err(|_|fail("array index length overflow"))?;
                    let stride=self.layout(&element)?.size;self.scaled_index(*index,stride,Some(n),false)?;*element
                }
                (T::Slice(element),Projection::Index(index))=>{let stride=self.layout(&element)?.size;self.scaled_index(*index,stride,None,true)?;*element}
                _=>return Err(unsupported("unsupported memory projection")),
            };
        }Ok(t)
    }
    fn sequence(&mut self,v:ValueId,index:Option<ValueId>)->Result<Option<u64>>{
        let mut t=self.ty(v);
        if let T::Reference{target,..}=t{t=*target;self.ins(format!("mov r11, QWORD PTR {}",self.val(v).at(0)));}
        else{self.ins(format!("lea r11, {}",self.val(v).at(0)));}
        match t{
            T::Array{element,length}=>{
                let n=u64::try_from(length).map_err(|_|fail("array length overflow"))?;
                if let Some(index)=index{let stride=self.layout(&element)?.size;self.scaled_index(index,stride,Some(n),false)?;}
                Ok(Some(n))
            }
            T::Slice(element)=>{
                if let Some(index)=index{let stride=self.layout(&element)?.size;self.scaled_index(index,stride,None,true)?;}
                else{self.ins("mov rax, QWORD PTR [r11+8]");}
                Ok(None)
            }
            _=>Err(unsupported("sequence operation requires array or slice")),
        }
    }
    fn constant(&mut self,v:ValueId,c:&Constant)->Result<()>{
        let s=self.val(v);
        match c{
            Constant::Integer(n)=>self.write_bits(s,0,s.size,*n),
            Constant::Float32(n)=>self.write_bits(s,0,4,*n as u128),Constant::Float64(n)=>self.write_bits(s,0,8,*n as u128),
            Constant::Bool(b)=>self.write_bits(s,0,1,*b as u128),Constant::Char(c)=>self.write_bits(s,0,4,*c as u32 as u128),
            Constant::Null=>self.write_bits(s,0,8,0),
            Constant::String(text)=>{let label=self.g.strings.intern(text);self.ins(format!("lea rax, [rip+{label}]"));self.ins(format!("mov QWORD PTR {}, rax",s.at(0)));self.write_bits(s,8,8,text.len() as u128);}
        }Ok(())
    }
    fn aggregate(&mut self,v:ValueId,values:&[ValueId])->Result<()>{
        let s=self.val(v);self.zero(s);
        let offsets=match self.ty(v){
            T::Tuple(ts)=>self.g.dl.record(&ts)?.offsets,
            T::Array{element,..}=>{let stride=self.layout(&element)?.size;(0..values.len()).map(|i|i as u64*stride).collect()}
            _=>return Err(unsupported("aggregate needs tuple or array")),
        };
        for (&x,o) in values.iter().zip(offsets){let source=self.val(x);self.copy(&source.at(0),&s.at(o),source.size);}
        Ok(())
    }
    fn tag_test(&mut self,value:ValueId,variant:SymbolId,fail_label:&str)->Result<()>{
        let (e,v)=self.g.dl.variant(variant)?;let s=self.val(value);let bits=v.discriminant as u128;
        if e.tag.size==16{
            self.imm("rax",bits as u64);self.ins(format!("cmp QWORD PTR {}, rax",s.at(0)));self.ins(format!("jne {fail_label}"));
            self.imm("rax",(bits>>64) as u64);self.ins(format!("cmp QWORD PTR {}, rax",s.at(8)));self.ins(format!("jne {fail_label}"));
        }else{
            self.imm("rax",bits as u64);self.ins(format!("cmp {} {}, {}",width(e.tag.size),s.at(0),part("rax",e.tag.size)));self.ins(format!("jne {fail_label}"));
        }Ok(())
    }
    fn enum_construct(&mut self,result:ValueId,variant:SymbolId,args:&[ValueId])->Result<()>{
        let (e,v)=self.g.dl.variant(variant)?;let s=self.val(result);self.zero(s);self.write_bits(s,0,e.tag.size,v.discriminant as u128);
        for (&arg,offset) in args.iter().zip(v.payload.offsets){let src=self.val(arg);self.copy(&src.at(0),&s.at(e.payload_offset+offset),src.size);}Ok(())
    }
    fn range_offsets(&mut self,t:&T)->Result<Vec<u64>>{
        let T::Range(t)=t else{return Err(unsupported("expected range value"))};
        Ok(self.g.dl.record(&[(**t).clone(),(**t).clone(),T::BOOL])?.offsets)
    }
    pub(super) fn instruction(&mut self,i:&Instruction)->Result<()>{
        let result=||i.result.expect("verified IR result");
        match &i.kind{
            Inst::Const(c)=>self.constant(result(),c)?,
            Inst::FunctionRef(id)=>{self.ins(format!("lea rax, [rip+{}]",self.g.names[id]));self.save_int(result(),"rax");}
            Inst::EnumConstructorRef(id)=>{self.ins(format!("lea rax, [rip+.Lflint_ctor_{}]",id.0));self.save_int(result(),"rax");}
            Inst::Load{place,..}=>{
                self.address(place)?;let s=self.val(result());self.copy("[r11]",&s.at(0),s.size);
            }
            Inst::Store{place,value,..}=>{
                self.address(place)?;let s=self.val(*value);self.copy(&s.at(0),"[r11]",s.size);
            }
            Inst::AddressOf{place,..}=>{self.address(place)?;self.save_int(result(),"r11");}
            Inst::Unary{op,value}=>self.unary(*op,*value,result())?,
            Inst::Binary{op:B::Range|B::RangeInclusive,left,right}=>{
                let d=self.val(result());let offsets=self.range_offsets(&self.ty(result()))?;self.zero(d);
                for (v,o) in [(*left,offsets[0]),(*right,offsets[1])]{let s=self.val(v);self.copy(&s.at(0),&d.at(o),s.size);}
                self.write_bits(d,offsets[2],1,matches!(i.kind,Inst::Binary{op:B::RangeInclusive,..}) as u128);
            }
            Inst::Binary{op,left,right}=>self.binary(*op,*left,*right,result())?,
            Inst::Cast{kind,value}=>self.cast(*kind,*value,result())?,
            Inst::Aggregate{values}=>self.aggregate(result(),values)?,
            Inst::TupleGet{value,index}=>{
                let T::Tuple(ts)=self.ty(*value) else{return Err(unsupported("invalid tuple extraction"));};
                let offset=self.g.dl.record(&ts)?.offsets[*index];let d=self.val(result());self.copy(&self.val(*value).at(offset),&d.at(0),d.size);
            }
            Inst::EnumConstruct{variant,args}=>self.enum_construct(result(),*variant,args)?,
            Inst::IsVariant{value,variant}=>{
                let no=self.fresh();let done=self.fresh();self.tag_test(*value,*variant,&no)?;self.ins("mov eax, 1");self.ins(format!("jmp {done}"));self.label(no);self.ins("xor eax, eax");self.label(done);self.save_int(result(),"rax");
            }
            Inst::EnumPayload{value,variant,index}=>{
                self.tag_test(*value,*variant,&self.trap())?;
                let (e,v)=self.g.dl.variant(*variant)?;let d=self.val(result());self.copy(&self.val(*value).at(e.payload_offset+v.payload.offsets[*index]),&d.at(0),d.size);
            }
            Inst::Call{callee,args}=>self.call(*callee,args,i.result)?,
            Inst::SizeOf(t)|Inst::AlignOf(t)=>{
                let l=self.layout(t)?;let n=if matches!(i.kind,Inst::SizeOf(_)){l.size}else{l.align};self.write_bits(self.val(result()),0,8,n as u128);
            }
            Inst::Length{value}=>{if let Some(n)=self.sequence(*value,None)?{self.imm("rax",n);}self.save_int(result(),"rax");}
            Inst::Element{value,index}=>{self.sequence(*value,Some(*index))?;let d=self.val(result());self.copy("[r11]",&d.at(0),d.size);}
            Inst::RangeStart{value}|Inst::RangeEnd{value}|Inst::RangeInclusive{value}=>{
                let offsets=self.range_offsets(&self.ty(*value))?;
                let offset=if matches!(i.kind,Inst::RangeStart{..}){offsets[0]}else if matches!(i.kind,Inst::RangeEnd{..}){offsets[1]}else{offsets[2]};
                let d=self.val(result());self.copy(&self.val(*value).at(offset),&d.at(0),d.size);
            }
            Inst::InlineAsm{body}=>{
                // All SSA homes are in memory. The unsafe author controls raw
                // Intel/GNU asm and must preserve the frame/callee-saved state.
                self.g.out.push_str("  # begin Flint asm\n");self.g.out.push_str(body);self.g.out.push_str("\n  # end Flint asm\n");
            }
        }Ok(())
    }
}
