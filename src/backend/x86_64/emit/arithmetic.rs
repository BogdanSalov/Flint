use super::*;
use crate::ast::{BinaryOp as B,UnaryOp as U};

fn condition(op:B,signed:bool)->Option<&'static str>{
    use B::*;Some(match op{
        Equal=>"e",NotEqual=>"ne",Less=>if signed{"l"}else{"b"},LessEqual=>if signed{"le"}else{"be"},
        Greater=>if signed{"g"}else{"a"},GreaterEqual=>if signed{"ge"}else{"ae"},_=>return None
    })
}
impl FnGen<'_,'_>{
    pub(super) fn unary(&mut self,op:U,v:ValueId,result:ValueId)->Result<()>{
        let t=self.ty(v);let s=self.val(v);let d=self.val(result);
        if op==U::Positive{self.copy(&s.at(0),&d.at(0),s.size);return Ok(());}
        if t.is_float(){
            if op!=U::Negative{return Err(unsupported("invalid float unary operation"));}
            if s.size==4{self.ins(format!("mov eax, DWORD PTR {}",s.at(0)));self.ins("xor eax, 0x80000000");}
            else{self.ins(format!("mov rax, QWORD PTR {}",s.at(0)));self.imm("rcx",1u64<<63);self.ins("xor rax, rcx");}
            self.save_int(result,"rax");return Ok(());
        }
        if s.size==16{
            self.ins(format!("mov rax, QWORD PTR {}",s.at(0)));self.ins(format!("mov rdx, QWORD PTR {}",s.at(8)));
            match op{U::Negative=>{self.ins("neg rax");self.ins("adc rdx, 0");self.ins("neg rdx");},U::BitNot=>{self.ins("not rax");self.ins("not rdx");},_=>return Err(unsupported("invalid i128 unary operation"))}
            self.ins(format!("mov QWORD PTR {}, rax",d.at(0)));self.ins(format!("mov QWORD PTR {}, rdx",d.at(8)));return Ok(());
        }
        self.load_int(v,"rax")?;
        match op{U::Negative=>self.ins("neg rax"),U::BitNot=>self.ins("not rax"),U::Not=>{self.ins("test al, al");self.ins("sete al");},_=>return Err(unsupported("invalid unary operation"))}
        self.save_int(result,"rax");Ok(())
    }
    pub(super) fn binary(&mut self,op:B,left:ValueId,right:ValueId,result:ValueId)->Result<()>{
        let t=self.ty(left);
        if t.is_float(){return self.float_binary(op,left,right,result);}
        if t==T::Primitive(P::Str){return self.string_binary(op,left,right,result);}
        if int_info(&t).is_some_and(|(w,_)|w==128){return self.wide_binary(op,left,right,result);}
        self.load_int(left,"rax")?;self.load_int(right,"rcx")?;
        let signed=int_info(&t).is_some_and(|(_,s)|s);
        if let Some(cc)=condition(op,signed){
            self.ins("cmp rax, rcx");self.ins(format!("set{cc} al"));
        }else{
            use B::*;
            match op{
                Add=>self.ins("add rax, rcx"),Subtract=>self.ins("sub rax, rcx"),Multiply=>self.ins("imul rax, rcx"),
                BitAnd|LogicalAnd=>self.ins("and rax, rcx"),BitOr|LogicalOr=>self.ins("or rax, rcx"),BitXor=>self.ins("xor rax, rcx"),
                ShiftLeft|ShiftRight=>{
                    let (bits,signed)=int_info(&t).unwrap();self.ins(format!("cmp rcx, {bits}"));self.ins(format!("jae {}",self.trap()));
                    self.ins(format!("{} rax, cl",if op==ShiftLeft{"shl"}else if signed{"sar"}else{"shr"}));
                }
                Divide|Remainder=>{
                    self.ins("test rcx, rcx");self.ins(format!("jz {}",self.trap()));
                    if signed{
                        let bits=int_info(&t).unwrap().0;let min=if bits==64{i64::MIN}else{-(1i64<<(bits-1))};
                        let ok=self.fresh();self.ins("cmp rcx, -1");self.ins(format!("jne {ok}"));self.imm("rdx",min as u64);self.ins("cmp rax, rdx");self.ins(format!("je {}",self.trap()));self.label(ok);
                        self.ins("cqo");self.ins("idiv rcx");
                    }else{self.ins("xor edx, edx");self.ins("div rcx");}
                    if op==Remainder{self.ins("mov rax, rdx");}
                }
                _=>return Err(unsupported("unsupported scalar binary operation"))
            }
        }
        self.save_int(result,"rax");Ok(())
    }
    fn wide_binary(&mut self,op:B,left:ValueId,right:ValueId,result:ValueId)->Result<()>{
        use B::*;
        let l=self.val(left);let r=self.val(right);let d=self.val(result);let signed=int_info(&self.ty(left)).unwrap().1;
        self.ins(format!("mov rax, QWORD PTR {}",l.at(0)));self.ins(format!("mov rcx, QWORD PTR {}",r.at(0)));
        self.ins(format!("mov r10, QWORD PTR {}",l.at(8)));self.ins(format!("mov r11, QWORD PTR {}",r.at(8)));
        if let Some(high)=condition(op,signed){
            let unequal=self.fresh();let done=self.fresh();let low=condition(op,false).unwrap();
            self.ins("cmp r10, r11");self.ins(format!("jne {unequal}"));self.ins("cmp rax, rcx");self.ins(format!("set{low} al"));self.ins(format!("jmp {done}"));
            self.label(unequal);self.ins(format!("set{high} al"));self.label(done);self.save_int(result,"rax");return Ok(());
        }
        match op{
            Add=>{self.ins("add rax, rcx");self.ins("adc r10, r11");}
            Subtract=>{self.ins("sub rax, rcx");self.ins("sbb r10, r11");}
            BitAnd=>{self.ins("and rax, rcx");self.ins("and r10, r11");}
            BitOr=>{self.ins("or rax, rcx");self.ins("or r10, r11");}
            BitXor=>{self.ins("xor rax, rcx");self.ins("xor r10, r11");}
            Multiply=>{
                self.ins("imul r10, rcx");self.ins(format!("imul r11, QWORD PTR {}",l.at(0)));
                self.ins("mul rcx");self.ins("add r10, r11");self.ins("add r10, rdx");
            }
            ShiftLeft|ShiftRight=>{
                self.ins("test r11, r11");self.ins(format!("jnz {}",self.trap()));self.ins("cmp rcx, 128");self.ins(format!("jae {}",self.trap()));
                let wide=self.fresh();let done=self.fresh();self.ins("cmp rcx, 64");self.ins(format!("jae {wide}"));
                if op==ShiftLeft{self.ins("shld r10, rax, cl");self.ins("shl rax, cl");}
                else{self.ins("shrd rax, r10, cl");self.ins(if signed{"sar r10, cl"}else{"shr r10, cl"});}
                self.ins(format!("jmp {done}"));self.label(wide);self.ins("sub rcx, 64");
                if op==ShiftLeft{self.ins("mov r10, rax");self.ins("shl r10, cl");self.ins("xor eax, eax");}
                else{self.ins("mov rax, r10");self.ins(if signed{"sar rax, cl"}else{"shr rax, cl"});self.ins(if signed{"sar r10, 63"}else{"xor r10d, r10d"});}
                self.label(done);
            }
            Divide|Remainder=>self.wide_division(op,signed),
            _=>return Err(unsupported("unsupported i128 binary operation")),
        }
        self.ins(format!("mov QWORD PTR {}, rax",d.at(0)));self.ins(format!("mov QWORD PTR {}, r10",d.at(8)));Ok(())
    }
    // Restoring binary division, using two 64-bit limbs and only caller-saved
    // registers. r10:rax holds dividend/quotient, r11:rcx divisor, r9:r8
    // remainder. No libgcc or compiler-rt dependency is needed.
    fn wide_division(&mut self,op:B,signed:bool){
        let nonzero=self.fresh();self.ins("test r11, r11");self.ins(format!("jnz {nonzero}"));self.ins("test rcx, rcx");self.ins(format!("jz {}",self.trap()));self.label(nonzero);
        if signed{
            let safe=self.fresh();self.ins("cmp r11, -1");self.ins(format!("jne {safe}"));self.ins("cmp rcx, -1");self.ins(format!("jne {safe}"));self.ins("test rax, rax");self.ins(format!("jne {safe}"));self.imm("r8",1u64<<63);self.ins("cmp r10, r8");self.ins(format!("je {}",self.trap()));self.label(safe);
            // Retain dividend sign and quotient sign; magnitudes are unsigned.
            self.ins("mov rsi, r10");self.ins("shr rsi, 63");self.ins("mov rdx, r11");self.ins("shr rdx, 63");self.ins("xor rdx, rsi");
            let pos=self.fresh();self.ins("test rsi, rsi");self.ins(format!("jz {pos}"));self.ins("neg rax");self.ins("adc r10, 0");self.ins("neg r10");self.label(pos);
            let pos=self.fresh();self.ins("test r11, r11");self.ins(format!("jns {pos}"));self.ins("neg rcx");self.ins("adc r11, 0");self.ins("neg r11");self.label(pos);
        }
        let again=self.fresh();let sub=self.fresh();let skip=self.fresh();
        self.ins("xor r8d, r8d");self.ins("xor r9d, r9d");self.ins("mov edi, 128");self.label(&again);
        self.ins("shl rax, 1");self.ins("rcl r10, 1");self.ins("rcl r8, 1");self.ins("rcl r9, 1");
        // Carry is the 129th remainder bit, which makes subtraction mandatory.
        self.ins(format!("jc {sub}"));self.ins("cmp r9, r11");self.ins(format!("ja {sub}"));self.ins(format!("jb {skip}"));self.ins("cmp r8, rcx");self.ins(format!("jb {skip}"));
        self.label(sub);self.ins("sub r8, rcx");self.ins("sbb r9, r11");self.ins("or rax, 1");
        self.label(skip);self.ins("dec edi");self.ins(format!("jnz {again}"));
        if op==B::Remainder{self.ins("mov rax, r8");self.ins("mov r10, r9");}
        if signed{
            let done=self.fresh();self.ins(if op==B::Divide{"test rdx, rdx"}else{"test rsi, rsi"});self.ins(format!("jz {done}"));self.ins("neg rax");self.ins("adc r10, 0");self.ins("neg r10");self.label(done);
        }
    }
    fn float_binary(&mut self,op:B,left:ValueId,right:ValueId,result:ValueId)->Result<()>{
        use B::*;
        let suffix=if self.val(left).size==4{"ss"}else{"sd"};self.load_float(left,"xmm0");self.load_float(right,"xmm1");
        match op{
            Add|Subtract|Multiply|Divide=>{
                let op=match op{Add=>"add",Subtract=>"sub",Multiply=>"mul",Divide=>"div",_=>unreachable!()};
                self.ins(format!("{op}{suffix} xmm0, xmm1"));self.save_float(result,"xmm0");
            }
            Equal|NotEqual|Less|LessEqual|Greater|GreaterEqual=>{
                self.ins(format!("ucomi{suffix} xmm0, xmm1"));
                match op{
                    Equal=>{self.ins("sete al");self.ins("setnp dl");self.ins("and al, dl");}
                    NotEqual=>{self.ins("setne al");self.ins("setp dl");self.ins("or al, dl");}
                    Less|LessEqual=>{self.ins(if op==Less{"setb al"}else{"setbe al"});self.ins("setnp dl");self.ins("and al, dl");}
                    Greater=>self.ins("seta al"),GreaterEqual=>self.ins("setae al"),_=>unreachable!()
                }self.save_int(result,"rax");
            }
            _=>return Err(unsupported("unsupported floating operation")),
        }Ok(())
    }
    fn string_binary(&mut self,op:B,left:ValueId,right:ValueId,result:ValueId)->Result<()>{
        if !matches!(op,B::Equal|B::NotEqual){return Err(unsupported("strings only support equality"));}
        let l=self.val(left);let r=self.val(right);let no=self.fresh();let done=self.fresh();
        self.ins(format!("mov rcx, QWORD PTR {}",l.at(8)));self.ins(format!("cmp rcx, QWORD PTR {}",r.at(8)));self.ins(format!("jne {no}"));
        self.ins(format!("mov rsi, QWORD PTR {}",l.at(0)));self.ins(format!("mov rdi, QWORD PTR {}",r.at(0)));self.ins("cld");self.ins("repe cmpsb");self.ins("sete al");self.ins(format!("jmp {done}"));
        self.label(no);self.ins("xor eax, eax");self.label(done);
        if op==B::NotEqual{self.ins("xor al, 1");}self.save_int(result,"rax");Ok(())
    }
    pub(super) fn cast(&mut self,kind:CastKind,value:ValueId,result:ValueId)->Result<()>{
        let from=self.ty(value);let to=self.ty(result);let s=self.val(value);let d=self.val(result);
        if from==to||kind==CastKind::Coerce||kind==CastKind::AssumeNonNull||from.is_pointer()&&to.is_pointer()||from==T::Null&&to.is_pointer(){
            if s.size!=d.size{return Err(unsupported("coercion changes native layout"));}
            self.copy(&s.at(0),&d.at(0),s.size);return Ok(());
        }
        if from.is_float()&&to.is_float(){
            self.load_float(value,"xmm0");self.ins(if s.size==4{"cvtss2sd xmm0, xmm0"}else{"cvtsd2ss xmm0, xmm0"});self.save_float(result,"xmm0");return Ok(());
        }
        if from.is_float()&&to.is_integer(){return self.float_to_int(value,result);}
        if from.is_integer()&&to.is_float(){return self.int_to_float(value,result);}
        if (from.is_integer()||from.is_pointer()||from==T::Null||from==T::Primitive(P::Char))&&(to.is_integer()||to.is_pointer()){
            if s.size==16{self.ins(format!("mov rax, QWORD PTR {}",s.at(0)));}else{self.load_int(value,"rax")?;}
            if d.size==16{
                self.ins(format!("mov QWORD PTR {}, rax",d.at(0)));
                if s.size==16{self.ins(format!("mov rdx, QWORD PTR {}",s.at(8)));}
                else if int_info(&from).is_some_and(|(_,s)|s){self.ins("cqo");}
                else{self.ins("xor edx, edx");}
                self.ins(format!("mov QWORD PTR {}, rdx",d.at(8)));
            }else{self.save_int(result,"rax");}
            return Ok(());
        }
        Err(unsupported(format!("native cast {from} to {to} not supported")))
    }
    fn int_to_float(&mut self,value:ValueId,result:ValueId)->Result<()>{
        let (bits,signed)=int_info(&self.ty(value)).unwrap();if bits==128{return Err(unsupported("runtime i128/u128 to float conversion is not implemented"));}
        let suffix=if self.val(result).size==4{"ss"}else{"sd"};self.load_int(value,"rax")?;
        if bits==64&&!signed{
            let low=self.fresh();let done=self.fresh();self.ins("test rax, rax");self.ins(format!("jns {low}"));
            self.ins("mov rcx, rax");self.ins("and ecx, 1");self.ins("shr rax, 1");self.ins("or rax, rcx");
            self.ins(format!("cvtsi2{suffix} xmm0, rax"));self.ins(format!("add{suffix} xmm0, xmm0"));self.ins(format!("jmp {done}"));
            self.label(low);self.ins(format!("cvtsi2{suffix} xmm0, rax"));self.label(done);
        }else{self.ins(format!("cvtsi2{suffix} xmm0, rax"));}
        self.save_float(result,"xmm0");Ok(())
    }
    fn compare_float_bound(&mut self,n:f64,jump:&str){
        self.imm("r10",n.to_bits());self.ins("movq xmm1, r10");self.ins("ucomisd xmm0, xmm1");self.ins(format!("j{jump} {}",self.trap()));
    }
    fn float_to_int(&mut self,value:ValueId,result:ValueId)->Result<()>{
        let (bits,signed)=int_info(&self.ty(result)).unwrap();if bits==128{return Err(unsupported("runtime float to i128/u128 conversion is not implemented"));}
        self.load_float(value,"xmm0");if self.val(value).size==4{self.ins("cvtss2sd xmm0, xmm0");}
        self.ins("ucomisd xmm0, xmm0");self.ins(format!("jp {}",self.trap()));
        if bits==64&&signed{
            self.compare_float_bound(-9223372036854775808.0,"b");self.compare_float_bound(9223372036854775808.0,"ae");self.ins("cvttsd2si rax, xmm0");
        }else if bits==64{
            self.compare_float_bound(-1.0,"be");self.compare_float_bound(18446744073709551616.0,"ae");
            let low=self.fresh();let done=self.fresh();self.imm("r10",9223372036854775808.0f64.to_bits());self.ins("movq xmm1, r10");self.ins("ucomisd xmm0, xmm1");self.ins(format!("jb {low}"));
            self.ins("subsd xmm0, xmm1");self.ins("cvttsd2si rax, xmm0");self.imm("rcx",1u64<<63);self.ins("or rax, rcx");self.ins(format!("jmp {done}"));
            self.label(low);self.ins("cvttsd2si rax, xmm0");self.label(done);
        }else{
            // Convert into i64, then range-check the truncated integer. The
            // hardware invalid sentinel is out of range for all narrow types.
            self.ins("cvttsd2si rax, xmm0");
            let min=if signed{-(1i64<<(bits-1))}else{0};let max=if signed{(1u64<<(bits-1))-1}else{(1u64<<bits)-1};
            self.imm("rcx",min as u64);self.ins("cmp rax, rcx");self.ins(format!("jl {}",self.trap()));
            self.imm("rcx",max);self.ins("cmp rax, rcx");self.ins(format!("jg {}",self.trap()));
        }self.save_int(result,"rax");Ok(())
    }
}
