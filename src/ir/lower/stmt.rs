use super::*;
use crate::{ast::{StmtKind as SKind, PatternKind as PKind,BinaryOp as B},PrimitiveType as P};
impl<'a> Builder<'a,'_>{
    pub(super) fn block(&mut self,b:&'a a::Block)->R<()>{
        self.cleanups.push(vec![]);
        for s in &b.kind{if self.current.is_none(){break;}self.statement(s)?;}
        if self.current.is_some(){let depth=self.cleanups.len()-1;self.cleanup(depth)?;}
        self.cleanups.pop();Ok(())
    }
    fn cleanup(&mut self,depth:usize)->R<()>{
        let deferred:Vec<_>=self.cleanups[depth..].iter().rev().flat_map(|xs|xs.iter().rev().copied()).collect();
        for s in deferred{
            if self.current.is_none(){break;}
            self.cleanups.push(vec![]);self.statement(s)?;
            if self.current.is_some(){let d=self.cleanups.len()-1;self.cleanup(d)?;}
            self.cleanups.pop();
        }Ok(())
    }
    fn statement(&mut self,s:&'a a::Stmt)->R<()>{
        match &s.kind{
            SKind::Binding(b)=>{
                let sym=self.cx.decl(&b.name,&[K::Local,K::Constant])?;let id=sym.id;let ty=self.cx.ty(sym)?;
                if b.storage!=a::Storage::Let{
                    self.global_slots.insert(id);
                    if !self.globals.iter().any(|g|g.symbol==id){self.globals.push(self.cx.global(b)?);}
                }else{
                    let slot=self.slot(id,b.span)?;
                    if let Some(e)=&b.initializer{let v=self.value(e)?;let v=self.convert(v,ty,e.span);self.store(slot,v,false,s.span);}
                }
            }
            SKind::Expression(e)=>{self.expression(e)?;}
            SKind::Block(b)|SKind::Unsafe(b)=>self.block(b)?,
            SKind::Asm(a)=>self.effect(Inst::InlineAsm{body:a.text.clone()},s.span),
            SKind::Return(e)=>{
                let value=if let Some(e)=e{let v=self.value(e)?;Some(self.convert(v,(*self.signature.result).clone(),e.span))}else{None};
                self.cleanup(0)?;self.finish(Terminator::Return(value));
            }
            SKind::If{condition,then_block,else_branch}=>{
                let c=self.value(condition)?;let yes=self.new_block("if.then");let no=self.new_block("if.else");let join=self.new_block("if.join");
                self.branch(c,yes,no);
                self.set(yes);self.block(then_block)?;self.jump(join);
                self.set(no);if let Some(other)=else_branch{self.statement(other)?;}self.jump(join);
                self.join(join);
            }
            SKind::While{condition,body}=>{
                let head=self.new_block("while.condition");let run=self.new_block("while.body");let exit=self.new_block("while.exit");self.jump(head);self.set(head);
                let c=self.value(condition)?;self.branch(c,run,exit);
                self.set(run);self.loops.push(LoopFrame{exit,again:head,depth:self.cleanups.len()});self.block(body)?;self.loops.pop();self.jump(head);self.join(exit);
            }
            SKind::Loop(body)=>{
                let head=self.new_block("loop.body");let exit=self.new_block("loop.exit");self.jump(head);self.set(head);
                self.loops.push(LoopFrame{exit,again:head,depth:self.cleanups.len()});self.block(body)?;self.loops.pop();self.jump(head);self.join(exit);
            }
            SKind::For{name,iterable,body}=>self.for_loop(name,iterable,body,s.span)?,
            SKind::Break|SKind::Continue=>{
                let frame=*self.loops.last().ok_or_else(||err(s.span,"loop exit outside loop"))?;
                self.cleanup(frame.depth)?;
                self.jump(if matches!(s.kind,SKind::Break){frame.exit}else{frame.again});
            }
            SKind::Match{value,arms}=>self.match_stmt(value,arms,s.span)?,
            SKind::Defer(inner)=>self.cleanups.last_mut().ok_or_else(||err(s.span,"defer outside scope"))?.push(inner),
            SKind::Empty=>{}
        }Ok(())
    }
    fn for_loop(&mut self,name:&a::Name,iterable:&a::Expr,body:&'a a::Block,s:Span)->R<()>{
        let input=self.value(iterable)?;let input_ty=self.ty(input);let id=self.cx.decl(name,&[K::Local])?.id;let slot=self.slot(id,s)?;
        let elem=self.cx.ty(self.cx.symbol(id,s)?)?;
        let head=self.new_block("for.condition");let run=self.new_block("for.body");let latch=self.new_block("for.latch");let advance=self.new_block("for.advance");let exit=self.new_block("for.exit");
        let (counter_ty,initial,end,inclusive)=if let T::Range(t)=input_ty{
            let t=*t;let start=self.val(Inst::RangeStart{value:input},t.clone(),s);let end=self.val(Inst::RangeEnd{value:input},t.clone(),s);let inc=self.val(Inst::RangeInclusive{value:input},T::BOOL,s);
            (t,start,end,Some(inc))
        }else{
            let t=T::Primitive(P::Usize);let zero=self.val(Inst::Const(Constant::Integer(0)),t.clone(),s);let len=self.val(Inst::Length{value:input},t.clone(),s);(t,zero,len,None)
        };
        let iterator=Place::local(self.local(None,"for.index".into(),counter_ty.clone(),true));
        self.store(iterator.clone(),initial,false,s);self.jump(head);self.set(head);
        let index=self.load(iterator.clone(),counter_ty.clone(),false,s);
        let less=self.binary(B::Less,index,end,T::BOOL,s);
        let cond=if let Some(inc)=inclusive{let equal=self.binary(B::Equal,index,end,T::BOOL,s);let last=self.binary(B::LogicalAnd,inc,equal,T::BOOL,s);self.binary(B::LogicalOr,less,last,T::BOOL,s)}else{less};
        self.branch(cond,run,exit);self.set(run);
        let v=if inclusive.is_some(){index}else{self.val(Inst::Element{value:input,index},elem,s)};
        self.store(slot,v,false,s);
        self.loops.push(LoopFrame{exit,again:latch,depth:self.cleanups.len()});self.block(body)?;self.loops.pop();self.jump(latch);
        if self.reachable(latch){
            self.set(latch);let i=self.load(iterator.clone(),counter_ty.clone(),false,s);
            // Stop after the last inclusive element before incrementing max(T).
            if inclusive.is_some(){let last=self.binary(B::Equal,i,end,T::BOOL,s);self.branch(last,exit,advance);}else{self.jump(advance);}
            self.set(advance);let one=self.val(Inst::Const(Constant::Integer(1)),counter_ty.clone(),s);let next=self.binary(B::Add,i,one,counter_ty,s);
            self.store(iterator,next,false,s);self.jump(head);
        }
        self.join(exit);Ok(())
    }
    fn match_stmt(&mut self,e:&a::Expr,arms:&'a [a::MatchArm],s:Span)->R<()>{
        let v=self.value(e)?;let join=self.new_block("match.join");
        for arm in arms{
            if self.current.is_none(){break;}
            let matched=self.new_block("match.matched");let next=self.new_block("match.next");
            let bindings=self.cx.sem.pattern_bindings.get(&arm.pattern.span).cloned().ok_or_else(||err(arm.span,"missing pattern bindings"))?;
            self.pattern(&arm.pattern,v,&bindings,matched,next)?;
            self.set(matched);
            if let Some(guard)=&arm.guard{let g=self.value(guard)?;let run=self.new_block("match.guard.pass");self.branch(g,run,next);self.set(run);}
            match &arm.body{a::ArmBody::Block(b)=>self.block(b)?,a::ArmBody::Expression(e)=>{self.expression(e)?;}}
            self.jump(join);
            if self.reachable(next){self.set(next)}else{self.current=None;}
        }
        self.finish(Terminator::Unreachable);self.join(join);let _=s;Ok(())
    }
    fn pattern(&mut self,p:&a::Pattern,v:ValueId,bindings:&[SymbolId],yes:BlockId,no:BlockId)->R<()>{
        match &p.kind{
            PKind::Wildcard=>self.jump(yes),
            PKind::Name(path) if path.kind.len()==1=>{
                let name=&path.kind[0].kind;
                let id=bindings.iter().copied().find(|id|self.cx.sem.symbol(*id).is_some_and(|s|s.name==*name)).ok_or_else(||err(p.span,"missing pattern binding"))?;
                let slot=self.slot(id,p.span)?;self.store(slot,v,false,p.span);self.jump(yes);
            }
            PKind::Literal(l)|PKind::Negative(l)=>{
                let ty=if l.kind==a::LiteralKind::Null{T::Null}else{self.ty(v)};
                let c=self.val(Inst::Const(self.cx.literal(l,&ty,matches!(p.kind,PKind::Negative(_)),p.span)?),ty,p.span);
                let cond=self.binary(B::Equal,v,c,T::BOOL,p.span);self.branch(cond,yes,no);
            }
            PKind::Tuple(ps)=>{
                let T::Tuple(ts)=self.ty(v) else{return Err(err(p.span,"invalid tuple pattern"));};
                if ps.is_empty(){self.jump(yes);}
                for (i,(pat,ty)) in ps.iter().zip(ts).enumerate(){
                    let next=if i+1==ps.len(){yes}else{self.new_block("pattern.tuple.next")};
                    let x=self.val(Inst::TupleGet{value:v,index:i},ty,pat.span);
                    self.pattern(pat,x,bindings,next,no)?;
                    if next!=yes{self.set(next);}
                }
            }
            PKind::Name(_)|PKind::Variant{..}=>{
                let id=*self.cx.sem.pattern_variants.get(&p.span).ok_or_else(||err(p.span,"unresolved variant pattern"))?;
                let ps=if let PKind::Variant{fields,..}=&p.kind{fields.as_slice()}else{&[]};
                let test=self.val(Inst::IsVariant{value:v,variant:id},T::BOOL,p.span);
                if ps.is_empty(){self.branch(test,yes,no);}
                else{
                    let T::Function(sig)=self.cx.ty(self.cx.symbol(id,p.span)?)? else{return Err(err(p.span,"invalid tuple variant"));};
                    let payload=self.new_block("pattern.payload");self.branch(test,payload,no);self.set(payload);
                    for (i,(pat,ty)) in ps.iter().zip(sig.params).enumerate(){
                        let next=if i+1==ps.len(){yes}else{self.new_block("pattern.payload.next")};
                        let x=self.val(Inst::EnumPayload{value:v,variant:id,index:i},ty,pat.span);
                        self.pattern(pat,x,bindings,next,no)?;if next!=yes{self.set(next);}
                    }
                }
            }
            PKind::Or(ps)=>{
                for (i,pat) in ps.iter().enumerate(){
                    let next=if i+1==ps.len(){no}else{self.new_block("pattern.or.next")};
                    self.pattern(pat,v,bindings,yes,next)?;
                    if next!=no{self.set(next);}
                }
                if ps.is_empty(){self.jump(no);}
            }
        }Ok(())
    }
}
