use super::{abi::*,data::{self,Strings},layout::*};
use crate::{ast::Visibility,backend::{BackendDiagnostic,BackendErrorKind,Result},ir::*,semantic::{SemanticType as T,SymbolId,FunctionType},PrimitiveType as P};
use std::{collections::{HashMap,HashSet},fmt::Write};
mod value;
mod arithmetic;

#[derive(Debug,Clone,Copy,PartialEq,Eq,Default)]
pub struct X86Options{
    /// Emit only the user-main bridge for the separate Linux Flint runtime.
    /// The runtime objects supply _start when linked into an executable.
    pub linux_start:bool,
}
pub(super) fn unsupported(m:impl Into<String>)->BackendDiagnostic{BackendDiagnostic::new(BackendErrorKind::Unsupported,m)}
pub fn emit_assembly(m:&IrModule,options:X86Options)->std::result::Result<String,Vec<BackendDiagnostic>>{
    let diagnostics=verify(m);
    if !diagnostics.is_empty(){return Err(diagnostics.into_iter().map(|d|BackendDiagnostic{kind:BackendErrorKind::InvalidIr,span:d.span,message:d.message}).collect());}
    generate(m,options).map_err(|e|vec![e])
}
fn native_identifier(s:&str)->bool{!s.is_empty()&&s.bytes().enumerate().all(|(i,b)|b==b'_'||b.is_ascii_alphabetic()||i>0&&b.is_ascii_digit())}
fn hex(s:&str)->String{s.as_bytes().iter().map(|b|format!("{b:02x}")).collect()}
fn function_symbol(f:&Function)->Result<String>{
    if let Some(abi)=&f.foreign_abi{
        if abi.as_deref()==Some("flint"){
            if f.signature.variadic{return Err(unsupported("Flint ABI does not support variadic declarations").at(f.span));}
            return Ok(if native_identifier(&f.name){f.name.clone()}else{format!("__flint_fn_{}",hex(&f.name))});
        }
        if !matches!(abi.as_deref(),None|Some("C"|"sysv64")){return Err(unsupported(format!("unsupported foreign ABI {abi:?}")).at(f.span));}
        let name=f.name.rsplit("::").next().unwrap_or(&f.name);
        if !native_identifier(name){return Err(unsupported("external symbol must be an ASCII C identifier").at(f.span));}
        return Ok(name.to_owned());
    }
    Ok(if native_identifier(&f.name)&&(f.visibility==Visibility::Public||f.name=="main"){f.name.clone()}
        else if f.visibility==Visibility::Public{format!("__flint_fn_{}",hex(&f.name))}
        else{format!(".Lflint_fn_{}",f.symbol.0)})
}
fn global_symbol(g:&Global)->String{
    // Bundled constant declarations are repeated in each importing unit.
    if (g.name.starts_with("std::sys::")||g.name.starts_with("std::io::"))&&g.storage==crate::ast::Storage::Const{return format!(".Lflint_global_{}",g.symbol.0);}
    if g.visibility==Visibility::Public{if native_identifier(&g.name){g.name.clone()}else{format!("__flint_global_{}",hex(&g.name))}}
    else{format!(".Lflint_global_{}",g.symbol.0)}
}
fn generate(m:&IrModule,options:X86Options)->Result<String>{
    let mut names=HashMap::new();let mut unique=HashSet::new();
    for f in &m.functions{let name=function_symbol(f)?;if !unique.insert(name.clone()){return Err(unsupported(format!("duplicate native symbol {name}")).at(f.span));}names.insert(f.symbol,name);}
    for g in &m.globals{let name=global_symbol(g);if !unique.insert(name.clone()){return Err(unsupported(format!("duplicate native symbol {name}")).at(g.span));}names.insert(g.symbol,name);}
    let mut gen=Generator{m,dl:DataLayout::new(m)?,names,strings:Strings::default(),out:".intel_syntax noprefix\n".into(),labels:0};
    // Force all nominal layouts to be valid even if unused.
    for n in &m.nominals{gen.dl.nominal(n.symbol)?;}
    for g in &m.globals{data::emit_global(&mut gen.out,&mut gen.dl,g,&gen.names,&mut gen.strings).map_err(|e|e.at(g.span))?;}
    for f in &m.functions{
        let name=gen.names[&f.symbol].clone();
        if f.body.is_none(){writeln!(gen.out,".extern {name}").unwrap();continue;}
        gen.function(f,name,f.visibility==Visibility::Public||f.name=="main"||f.foreign_abi.is_some()).map_err(|e|if e.span.is_some(){e}else{e.at(f.span)})?;
    }
    // Tuple variants are first-class function values in IR. Give each a
    // private native constructor shim with the same ABI used by indirect calls.
    for n in &m.nominals{
        let NominalKind::Enum(vs)=&n.kind else{continue};
        for variant in vs{
            let Payload::Tuple(params)=&variant.payload else{continue};
            let result=T::Named{id:n.symbol,name:n.name.clone()};let sig=FunctionType{params:params.clone(),result:Box::new(result.clone()),variadic:false,is_unsafe:false};
            let values:Vec<_>=params.iter().cloned().chain(std::iter::once(result)).collect();let arguments:Vec<_>=(0..params.len()).map(ValueId).collect();let constructed=ValueId(params.len());
            let span=m.functions.first().map(|f|f.span).or_else(||m.globals.first().map(|g|g.span)).unwrap_or(crate::Span{start:crate::Position{byte:0,line:1,column:1},end:crate::Position{byte:0,line:1,column:1}});
            let f=Function{symbol:variant.symbol,name:format!("{}.{}",n.name,variant.name),signature:sig,visibility:Visibility::Private,foreign_abi:None,span,body:Some(Body{entry:BlockId(0),params:arguments.clone(),locals:vec![],values,blocks:vec![BasicBlock{id:BlockId(0),label:"constructor".into(),params:vec![],instructions:vec![Instruction{result:Some(constructed),kind:Inst::EnumConstruct{variant:variant.symbol,args:arguments},span}],terminator:Some(Terminator::Return(Some(constructed)))}]})};
            gen.function(&f,format!(".Lflint_ctor_{}",variant.symbol.0),false)?;
        }
    }
    if options.linux_start{
        use crate::backend::runtime::{argv_type,api_signature,reserved};
        // Prevent collisions with crt0 and check the exported runtime ABI.
        for f in &m.functions{
            let name=&gen.names[&f.symbol];
            if reserved(name){
                let valid=f.body.is_none()&&f.foreign_abi.is_some()&&api_signature(name).is_some_and(|(params,result)|
                    !f.signature.variadic&&f.signature.params==params&&*f.signature.result==result);
                if !valid{return Err(unsupported(format!("reserved runtime symbol or incompatible declaration: {name}")).at(f.span));}
            }
        }
        for g in &m.globals{if reserved(&gen.names[&g.symbol]){return Err(unsupported("global collides with reserved runtime symbol").at(g.span));}}
        let main=m.functions.iter().find(|f|f.name=="main"&&f.body.is_some()).ok_or_else(||unsupported("Linux executable requires fn main"))?;
        let p=&main.signature.params;let args=argv_type(false);
        let valid=p.is_empty()||p.as_slice()==[T::Primitive(P::Usize),args.clone()]||p.as_slice()==[T::Primitive(P::Usize),args.clone(),args];
        if !valid||main.signature.variadic||!matches!(*main.signature.result,T::Primitive(P::I32|P::U32|P::Void)){
            return Err(unsupported("Linux main must take no parameters, (usize, *const ?*const u8), or (usize, *const ?*const u8, *const ?*const u8), returning i32/u32/void").at(main.span));
        }
        // The CRT owns process entry and exit. This adapter only normalizes
        // main's arguments/result to the runtime's three-argument i32 contract.
        writeln!(gen.out,".text\n.globl __flint_rt_main\n.hidden __flint_rt_main\n.type __flint_rt_main, @function\n__flint_rt_main:").unwrap();
        if *main.signature.result==T::VOID{
            writeln!(gen.out,"  sub rsp, 8\n  call {}\n  add rsp, 8\n  xor eax, eax\n  ret",gen.names[&main.symbol]).unwrap();
        }else{
            writeln!(gen.out,"  jmp {}",gen.names[&main.symbol]).unwrap();
        }
        writeln!(gen.out,".size __flint_rt_main, .-__flint_rt_main").unwrap();
    }
    gen.strings.emit(&mut gen.out);gen.out.push_str(".section .note.GNU-stack,\"\",@progbits\n");Ok(gen.out)
}
struct Generator<'a>{m:&'a IrModule,dl:DataLayout<'a>,names:HashMap<SymbolId,String>,strings:Strings,out:String,labels:usize}
impl Generator<'_>{
    fn function(&mut self,f:&Function,name:String,export:bool)->Result<()>{
        let body=f.body.as_ref().unwrap();
        let abi=call_layout(&mut self.dl,&f.signature.params,&f.signature.result)?;
        let frame=Frame::new(&mut self.dl,body,abi.hidden_result)?;
        let mut x=FnGen{g:self,f,body,frame,abi,name};x.emit(export)
    }
}
#[derive(Clone,Copy,Debug)]
struct Slot{offset:u64,size:u64}
impl Slot{fn at(self,extra:u64)->String{if extra<=self.offset{format!("[rbp-{}]",self.offset-extra)}else{format!("[rbp+{}]",extra-self.offset)}}}
struct Frame{values:Vec<Slot>,locals:Vec<Slot>,edge:HashMap<ValueId,Slot>,sret:Option<Slot>,size:u64}
fn allocate(cursor:&mut u64,l:Layout)->Result<Slot>{
    let storage=align_up(l.size.max(1),8)?;
    *cursor=align_up(cursor.checked_add(storage).ok_or_else(||fail("frame overflow"))?,l.align.max(8))?;
    if *cursor>8*1024*1024{return Err(fail("stack frame exceeds backend 8 MiB limit"));}
    Ok(Slot{offset:*cursor,size:l.size})
}
impl Frame{
    fn new(dl:&mut DataLayout<'_>,b:&Body,sret:bool)->Result<Self>{
        let mut cursor=0;let mut values=vec![];let mut locals=vec![];let mut edge=HashMap::new();
        for t in &b.values{values.push(allocate(&mut cursor,dl.of(t)?)?);}
        for l in &b.locals{locals.push(allocate(&mut cursor,dl.of(&l.ty)?)?);}
        for bb in &b.blocks{for &v in &bb.params{edge.insert(v,allocate(&mut cursor,dl.of(&b.values[v.0])?)?);}}
        let sret=if sret{Some(allocate(&mut cursor,scalar(8))?)}else{None};
        Ok(Self{values,locals,edge,sret,size:align_up(cursor,16)?})
    }
}
const ARG_GP:[&str;6]=["rdi","rsi","rdx","rcx","r8","r9"];
const RET_GP:[&str;2]=["rax","rdx"];
fn displacement(reg:&str,offset:u64)->String{if offset==0{format!("[{reg}]")}else{format!("[{reg}+{offset}]")}}
fn width(size:u64)->&'static str{match size{1=>"BYTE PTR",2=>"WORD PTR",4=>"DWORD PTR",8=>"QWORD PTR",_=>panic!("invalid scalar memory width")}}
fn part(reg:&str,size:u64)->&'static str{
    match (reg,size){
        ("rax",1)=>"al",("rax",2)=>"ax",("rax",4)=>"eax",("rax",8)=>"rax",
        ("rcx",1)=>"cl",("rcx",2)=>"cx",("rcx",4)=>"ecx",("rcx",8)=>"rcx",
        ("rdx",1)=>"dl",("rdx",2)=>"dx",("rdx",4)=>"edx",("rdx",8)=>"rdx",
        ("r10",1)=>"r10b",("r10",2)=>"r10w",("r10",4)=>"r10d",("r10",8)=>"r10",
        ("r11",1)=>"r11b",("r11",2)=>"r11w",("r11",4)=>"r11d",("r11",8)=>"r11",
        _=>panic!("unsupported scratch register")
    }
}
struct FnGen<'a,'b>{g:&'b mut Generator<'a>,f:&'b Function,body:&'b Body,frame:Frame,abi:CallLayout,name:String}
impl FnGen<'_,'_>{
    fn ins(&mut self,x:impl AsRef<str>){writeln!(self.g.out,"  {}",x.as_ref()).unwrap();}
    fn label(&mut self,x:impl AsRef<str>){writeln!(self.g.out,"{}:",x.as_ref()).unwrap();}
    fn fresh(&mut self)->String{let id=self.g.labels;self.g.labels+=1;format!(".Lflint_tmp_{id}")}
    fn block(&self,id:BlockId)->String{format!(".Lflint_bb_{}_{}",self.f.symbol.0,id.0)}
    fn trap(&self)->String{format!(".Lflint_trap_{}",self.f.symbol.0)}
    fn val(&self,v:ValueId)->Slot{self.frame.values[v.0]}
    fn ty(&self,v:ValueId)->T{self.body.values[v.0].clone()}
    fn layout(&mut self,t:&T)->Result<Layout>{self.g.dl.of(t)}
    fn imm(&mut self,r:&str,n:u64){self.ins(format!("movabs {r}, 0x{n:016x}"));}
    fn copy(&mut self,src:&str,dst:&str,size:u64){
        if size==0{return;}
        self.ins(format!("lea rsi, {src}"));self.ins(format!("lea rdi, {dst}"));
        self.copy_ready(size);
    }
    fn copy_ready(&mut self,size:u64){
        if size<=32{
            let mut offset=0;
            for n in [8u64,4,2,1]{while size-offset>=n{
                let p=part("rax",n);let w=width(n);
                self.ins(format!("mov {p}, {w} {}",displacement("rsi",offset)));
                self.ins(format!("mov {w} {}, {p}",displacement("rdi",offset)));offset+=n;
            }}
        }else{self.imm("rcx",size);self.ins("cld");self.ins("rep movsb");}
    }
    fn zero(&mut self,slot:Slot){
        if slot.size==0{return;}
        self.ins(format!("lea rdi, {}",slot.at(0)));self.imm("rcx",slot.size);self.ins("xor eax, eax");self.ins("cld");self.ins("rep stosb");
    }
    fn write_bits(&mut self,slot:Slot,offset:u64,size:u64,bits:u128){
        if size==0{return;}
        if size==16{self.write_bits(slot,offset,8,bits);self.write_bits(slot,offset+8,8,bits>>64);return;}
        self.imm("rax",bits as u64);self.ins(format!("mov {} {}, {}",width(size),slot.at(offset),part("rax",size)));
    }
    fn load_int(&mut self,v:ValueId,reg:&str)->Result<()>{
        let t=self.ty(v);let size=self.val(v).size;let signed=int_info(&t).is_some_and(|(_,s)|s);
        if !matches!(size,1|2|4|8){return Err(unsupported(format!("expected integer/pointer scalar, found {t}")));}
        let loc=self.val(v).at(0);let w=width(size);
        match (size,signed){
            (8,_)=>self.ins(format!("mov {reg}, {w} {loc}")),
            (4,true)=>self.ins(format!("movsxd {reg}, {w} {loc}")),
            (4,false)=>self.ins(format!("mov {}, {w} {loc}",part(reg,4))),
            (_,true)=>self.ins(format!("movsx {reg}, {w} {loc}")),
            (_,false)=>self.ins(format!("movzx {}, {w} {loc}",part(reg,4))),
        }Ok(())
    }
    fn save_int(&mut self,v:ValueId,reg:&str){let slot=self.val(v);self.ins(format!("mov {} {}, {}",width(slot.size),slot.at(0),part(reg,slot.size)));}
    fn load_float(&mut self,v:ValueId,xmm:&str){let s=self.val(v);self.ins(format!("mov{} {xmm}, {} {}",if s.size==4{"ss"}else{"sd"},width(s.size),s.at(0)));}
    fn save_float(&mut self,v:ValueId,xmm:&str){let s=self.val(v);self.ins(format!("mov{} {} {}, {xmm}",if s.size==4{"ss"}else{"sd"},width(s.size),s.at(0)));}
    fn chunk_load(&mut self,slot:Slot,i:usize,reg:Register,gp:&[&str]){
        let offset=i as u64*8;let n=(slot.size-offset).min(8);
        let r=match reg{Register::Gp(i)=>gp[i],Register::Sse(_)=>"r10",Register::Padding=>return};
        self.ins(format!("mov {r}, QWORD PTR {}",slot.at(offset)));
        if n<8{let shift=(8-n)*8;self.ins(format!("shl {r}, {shift}"));self.ins(format!("shr {r}, {shift}"));}
        if let Register::Sse(x)=reg{self.ins(format!("movq xmm{x}, r10"));}
    }
    fn chunk_store(&mut self,slot:Slot,i:usize,reg:Register,gp:&[&str]){
        let mem=slot.at(i as u64*8);
        match reg{Register::Gp(i)=>self.ins(format!("mov QWORD PTR {mem}, {}",gp[i])),Register::Sse(i)=>self.ins(format!("movq QWORD PTR {mem}, xmm{i}")),Register::Padding=>{}}
    }
    fn emit(&mut self,export:bool)->Result<()>{
        let name=self.name.clone();writeln!(self.g.out,".text\n.p2align 4").unwrap();
        if export{writeln!(self.g.out,".globl {name}").unwrap();}
        writeln!(self.g.out,".type {name}, @function\n{name}:").unwrap();
        self.ins("push rbp");self.ins("mov rbp, rsp");
        if self.frame.size>0{self.ins(format!("sub rsp, {}",self.frame.size));}
        if let Some(s)=self.frame.sret{self.ins(format!("mov QWORD PTR {}, rdi",s.at(0)));}
        let args=self.abi.arguments.clone();
        for (&v,a) in self.body.params.iter().zip(&args){if let Argument::Registers(regs)=a{for (i,&r) in regs.iter().enumerate(){self.chunk_store(self.val(v),i,r,&ARG_GP);}}}
        for (&v,a) in self.body.params.iter().zip(&args){
            if let Argument::Stack{offset}=a{let s=self.val(v);self.copy(&displacement("rbp",16+offset),&s.at(0),s.size);}
        }
        self.ins(format!("jmp {}",self.block(self.body.entry)));
        for block in &self.body.blocks{
            self.label(self.block(block.id));
            for i in &block.instructions{self.instruction(i).map_err(|e|if e.span.is_some(){e}else{e.at(i.span)})?;}
            self.terminator(block.terminator.as_ref().unwrap())?;
        }
        self.label(self.trap());self.ins("ud2");writeln!(self.g.out,".size {name}, .-{name}").unwrap();Ok(())
    }
    fn return_regs(classes:&[Class])->Vec<Register>{
        let mut gp=0;let mut sse=0;classes.iter().map(|c|match c{Class::Integer=>{let i=gp;gp+=1;Register::Gp(i)},Class::Sse=>{let i=sse;sse+=1;Register::Sse(i)},Class::Padding=>Register::Padding}).collect()
    }
    fn terminator(&mut self,t:&Terminator)->Result<()>{
        match t{
            Terminator::Jump{target,args}=>{
                let params=&self.body.blocks[target.0].params;
                for (&arg,&param) in args.iter().zip(params){let a=self.val(arg);let e=self.frame.edge[&param];self.copy(&a.at(0),&e.at(0),e.size);}
                for &param in params{let e=self.frame.edge[&param];let p=self.val(param);self.copy(&e.at(0),&p.at(0),p.size);}
                self.ins(format!("jmp {}",self.block(*target)));
            }
            Terminator::Branch{condition,then_block,else_block}=>{
                self.load_int(*condition,"rax")?;self.ins("test al, al");self.ins(format!("jne {}",self.block(*then_block)));self.ins(format!("jmp {}",self.block(*else_block)));
            }
            Terminator::Return(v)=>{
                if let Some(v)=v{let slot=self.val(*v);match self.abi.result.clone(){
                    Classification::Registers(classes)=>for (i,r) in Self::return_regs(&classes).into_iter().enumerate(){self.chunk_load(slot,i,r,&RET_GP);},
                    Classification::Memory=>{
                        let s=self.frame.sret.unwrap();self.ins(format!("mov rdi, QWORD PTR {}",s.at(0)));self.ins(format!("lea rsi, {}",slot.at(0)));self.copy_ready(slot.size);
                        self.ins(format!("mov rax, QWORD PTR {}",s.at(0)));
                    }
                }}
                self.ins("leave");self.ins("ret");
            }
            Terminator::Unreachable=>self.ins("ud2"),
        }Ok(())
    }
    fn call(&mut self,callee:Callee,args:&[ValueId],result:Option<ValueId>)->Result<()>{
        let sig=match callee{
            Callee::Direct(id)=>self.g.m.function(id).ok_or_else(||unsupported("unknown direct call"))?.signature.clone(),
            Callee::Indirect(v)=>match self.ty(v){T::Function(s)=>s,_=>return Err(unsupported("invalid indirect call"))},
        };
        let types:Vec<_>=args.iter().map(|v|self.ty(*v)).collect();
        if sig.variadic{
            for t in types.iter().skip(sig.params.len()){
                if matches!(t,T::Primitive(P::Bool|P::I8|P::U8|P::I16|P::U16|P::F32)){return Err(unsupported("C variadic arguments must be explicitly promoted to i32/u32/f64"));}
            }
        }
        let abi=call_layout(&mut self.g.dl,&types,&sig.result)?;
        if abi.stack_size>8*1024*1024{return Err(fail("outgoing call frame exceeds 8 MiB"));}
        if abi.stack_size!=0{self.ins(format!("sub rsp, {}",abi.stack_size));}
        for (&v,a) in args.iter().zip(&abi.arguments){if let Argument::Stack{offset}=a{let s=self.val(v);self.copy(&s.at(0),&displacement("rsp",*offset),s.size);}}
        for (&v,a) in args.iter().zip(&abi.arguments){if let Argument::Registers(regs)=a{for (i,&r) in regs.iter().enumerate(){self.chunk_load(self.val(v),i,r,&ARG_GP);}}}
        if abi.hidden_result{self.ins(format!("lea rdi, {}",self.val(result.ok_or_else(||unsupported("missing call result"))?).at(0)));}
        if sig.variadic{self.ins(format!("mov eax, {}",abi.sse_count));}
        match callee{
            Callee::Direct(id)=>self.ins(format!("call {}",self.g.names[&id])),
            Callee::Indirect(v)=>{self.ins(format!("mov r11, QWORD PTR {}",self.val(v).at(0)));self.ins("call r11");}
        }
        if abi.stack_size!=0{self.ins(format!("add rsp, {}",abi.stack_size));}
        if let (Some(v),Classification::Registers(classes))=(result,abi.result){
            for (i,r) in Self::return_regs(&classes).into_iter().enumerate(){self.chunk_store(self.val(v),i,r,&RET_GP);}
        }Ok(())
    }
}
