use flint::{build_ir,optimize,OptimizationLevel as L,OptimizationOptions};
use flint::ir::*;
use flint::ast::{BinaryOp as B,UnaryOp as U};
fn raw(source:&str)->IrModule{
    let r=build_ir(source);assert!(r.is_ok(),"lex={:?}\nparse={:?}\nsem={:?}\nIR={:?}",r.checked.syntax.lexical_diagnostics,r.checked.syntax.diagnostics,r.checked.semantic.diagnostics,r.diagnostics);r.module.unwrap()
}
fn opt(m:&IrModule,level:L)->OptimizationOutput{
    let r=optimize(m,OptimizationOptions{level,..Default::default()}).unwrap_or_else(|e|panic!("{e:?}"));
    assert!(verify(&r.module).is_empty());r
}
fn body<'a>(m:&'a IrModule,name:&str)->&'a Body{m.functions.iter().find(|f|f.name==name).unwrap().body.as_ref().unwrap()}
fn insts(b:&Body)->impl Iterator<Item=&Instruction>{b.blocks.iter().flat_map(|b|&b.instructions)}
fn constant_return(m:&IrModule,name:&str)->Constant{
    let b=body(m,name);
    let v=b.blocks.iter().find_map(|b|if let Some(Terminator::Return(Some(v)))=b.terminator{Some(v)}else{None}).unwrap();
    insts(b).find_map(|i|if i.result==Some(v){if let Inst::Const(c)=&i.kind{Some(c.clone())}else{None}}else{None}).expect("constant return")
}
#[test]
fn all_examples_and_levels_verify(){
    for source in [
        include_str!("../examples/hello.flint"),
        include_str!("../examples/systems.flint"),
        include_str!("../examples/nullability.flint"),
        include_str!("../examples/optimizer.flint"),
    ]{
        let m=raw(source);let original=m.clone();
        assert_eq!(opt(&m,L::O0).module,m);
        let _=opt(&m,L::O1);let output=opt(&m,L::O2);assert_eq!(m,original);
        assert!(output.stats.converged,"{}",output.stats);
        assert_eq!(output.module,opt(&m,L::O2).module);
        assert_eq!(output.module,opt(&output.module,L::O2).module);
    }
}
#[test]
fn o0_and_iteration_limit_are_explicit(){
    let m=raw("fn f()->u32{let x=2u32+3u32;return x;}");
    let r=opt(&m,L::O0);assert_eq!(r.module,m);assert_eq!(r.stats.rounds,0);assert_eq!(r.stats.before,r.stats.after);
    let r=optimize(&m,OptimizationOptions{level:L::O2,max_rounds:0}).unwrap();assert_eq!(r.module,m);assert!(!r.stats.converged);
    let r=optimize(&m,OptimizationOptions{level:L::O2,max_rounds:1}).unwrap();assert_eq!(r.stats.rounds,1);assert!(verify(&r.module).is_empty());
}
#[test]
fn mem2reg_removes_parameter_and_local_traffic(){
    let m=raw("fn f(a:u32)->u32{let b=a;let mut x=b;x+=1u32;return x;}");
    let o=opt(&m,L::O2);
    let b=body(&o.module,"f");assert!(b.locals.is_empty());assert_eq!(o.stats.promoted_locals,3);
    assert_eq!(o.stats.after.loads,0);assert_eq!(o.stats.after.stores,0);
    assert!(insts(b).any(|i|matches!(i.kind,Inst::Binary{op:B::Add,..})));
    assert!(opt(&m,L::O1).stats.after.loads>0);
}
#[test]
fn mem2reg_diamond_and_loop_parameters(){
    let m=raw(include_str!("../examples/optimizer.flint"));let o=opt(&m,L::O2);
    for name in ["choose","count"]{let b=body(&o.module,name);assert!(b.locals.is_empty());assert!(b.blocks.iter().any(|b|!b.params.is_empty()));}
    assert!(o.stats.ssa_params_added>=3);
}
#[test]
fn mem2reg_splits_critical_edges(){
    let m=raw("fn f(a:bool,b:bool)->u32{let mut x:u32=1;if a{x=2;}if b{x=3;}return x;}");
    let o=opt(&m,L::O2);
    assert!(o.stats.edges_split>0,"{}",o.stats);
    assert!(body(&o.module,"f").locals.is_empty());
}
#[test]
fn constant_folding_and_global_propagation(){
    let m=raw("const C:u32=2u32*3u32; const D:u32=C+1u32; fn f()->u32{let x=D+3u32;return x*2u32;}");
    let o=opt(&m,L::O2);
    assert_eq!(constant_return(&o.module,"f"),Constant::Integer(20));assert!(o.stats.global_loads_folded>0);assert!(o.stats.constants_folded>0);
}
#[test]
fn signed_integer_and_bool_folding(){
    let m=raw("fn f()->i8{return -5i8+2i8;} fn g()->bool{return -5i8 < -2i8;} fn h()->bool{return !false;}");
    let o=opt(&m,L::O2);
    assert_eq!(constant_return(&o.module,"f"),Constant::Integer(253));
    assert_eq!(constant_return(&o.module,"g"),Constant::Bool(true));
    assert_eq!(constant_return(&o.module,"h"),Constant::Bool(true));
}
#[test]
fn overflow_division_and_invalid_shift_not_folded(){
    let m=raw("fn f()->void{255u8+1u8; 1u8/0u8; 1u8<<8u8; -128i8 / -1i8; -128i8 % -1i8;}");
    let o=opt(&m,L::O2);
    assert_eq!(insts(body(&o.module,"f")).filter(|i|matches!(i.kind,Inst::Binary{..})).count(),5);
}
#[test]
fn float_arithmetic_not_reassociated_or_folded(){
    let m=raw("fn f(x:f64)->f64{let y=1.5f64+2.0f64;return x+0.0f64+y;}");
    let o=opt(&m,L::O2);assert_eq!(insts(body(&o.module,"f")).filter(|i|matches!(i.kind,Inst::Binary{op:B::Add,..})).count(),3);
}
#[test]
fn cfg_prunes_dead_effects_and_short_circuit(){
    let m=raw("extern fn effect()->bool; fn f()->bool{if false{effect();} return false && effect();}");
    let o=opt(&m,L::O2);
    assert_eq!(constant_return(&o.module,"f"),Constant::Bool(false));
    assert!(!insts(body(&o.module,"f")).any(|i|matches!(i.kind,Inst::Call{..})));
    assert!(o.stats.blocks_removed>0&&o.stats.branches_simplified>0);
}
#[test]
fn asm_and_volatile_memory_barriers(){
    let m=raw("unsafe fn f(p:*mut u8)->u8{let mut x:u8=1;asm{nop}volatile *p=x;return volatile *p;}");let o=opt(&m,L::O2);let b=body(&o.module,"f");
    assert_eq!(o.stats.promoted_locals,0);assert_eq!(b.locals.len(),2);
    assert!(insts(b).any(|i|matches!(&i.kind,Inst::InlineAsm{body} if body.contains("nop"))));
    assert!(insts(b).any(|i|matches!(i.kind,Inst::Load{volatile:true,..})));
    assert!(insts(b).any(|i|matches!(i.kind,Inst::Store{volatile:true,..})));
}
#[test]
fn escaping_and_projected_slots_are_retained(){
    let m=raw("extern fn use_ref(p:&mut u8)->void; fn f()->u8{let mut x:u8=1;use_ref(&mut x);let a:[u8;2]=[2,3];return x+a[0];}");let o=opt(&m,L::O2);
    let b=body(&o.module,"f");
    assert!(b.locals.iter().any(|l|l.name=="x"));assert!(b.locals.iter().any(|l|l.name=="a"));
    assert!(insts(b).any(|i|matches!(i.kind,Inst::Call{..})));
}
#[test]
fn calls_and_deferred_effects_are_preserved(){
    let m=raw("extern fn a()->void;extern fn b()->void;fn f()->u8{defer a();defer b();return 2+3;}");
    let o=opt(&m,L::O2);let calls:Vec<_>=insts(body(&o.module,"f")).filter_map(|i|match i.kind{Inst::Call{callee:Callee::Direct(id),..}=>Some(id),_=>None}).collect();
    assert_eq!(calls,vec![m.functions[1].symbol,m.functions[0].symbol]);assert_eq!(constant_return(&o.module,"f"),Constant::Integer(5));
}
#[test]
fn cse_and_integer_identities(){
    let m=raw("fn f(a:u32,b:u32)->u32{let x=a+b;let y=b+a;return (x+y)+0u32;}");let o=opt(&m,L::O2);
    assert_eq!(insts(body(&o.module,"f")).filter(|i|matches!(i.kind,Inst::Binary{op:B::Add,..})).count(),2);
    assert!(o.stats.common_subexpressions>0);assert!(o.stats.algebraic_simplifications>0);
}
#[test]
fn cse_does_not_cross_sibling_branches(){
    let m=raw("fn f(a:u32,b:u32,c:bool)->u32{if c{return a+b;}else{return a+b;}}");let o=opt(&m,L::O2);
    assert_eq!(insts(body(&o.module,"f")).filter(|i|matches!(i.kind,Inst::Binary{op:B::Add,..})).count(),2);
}
#[test]
fn dead_pure_values_and_local_stores_removed(){
    let m=raw("fn f(a:u32)->u32{let x=2u32+3u32;let y=a&1u32;return a;}");let o=opt(&m,L::O2);
    assert_eq!(o.stats.after.instructions,0);assert_eq!(o.stats.after.locals,0);assert!(o.stats.dead_instructions>0);
}
#[test]
fn nullable_coercions_and_refinement_remain_valid(){
    let m=raw(include_str!("../examples/nullability.flint"));let o=opt(&m,L::O2);
    assert!(insts(body(&o.module,"demo")).any(|i|matches!(i.kind,Inst::Cast{kind:CastKind::AssumeNonNull,..})));
    assert!(insts(body(&o.module,"demo")).any(|i|matches!(&i.kind,Inst::Store{place:Place{base:PlaceBase::Deref(_),..},..})));
}
#[test]
fn invalid_input_is_rejected(){
    let mut m=raw("fn f()->void{}");m.functions[0].body.as_mut().unwrap().blocks[0].terminator=None;
    assert!(optimize(&m,Default::default()).is_err());
}
#[test]
fn symbolic_layout_is_not_guessed(){
    let m=raw("fn f()->usize{return sizeof(u32)+alignof(u32);}");let o=opt(&m,L::O2);
    assert!(insts(body(&o.module,"f")).any(|i|matches!(i.kind,Inst::SizeOf(_))));
    assert!(insts(body(&o.module,"f")).any(|i|matches!(i.kind,Inst::AlignOf(_))));
}

// Small independent interpreter for the integer/boolean CFG subset used in
// differential tests. Execute original and optimized IR, including simultaneous
// block argument assignment. Not a general Flint runtime.
fn execute(m:&IrModule,name:&str,args:&[u128])->u128{
    let b=body(m,name);let mut values=vec![None;b.values.len()];let mut locals=vec![None;b.locals.len()];
    for (&v,&a) in b.params.iter().zip(args){values[v.0]=Some(a);}
    let mut next=b.entry;
    for _ in 0..10000{
        let bb=&b.blocks[next.0];
        for i in &bb.instructions{
            let get=|v:ValueId|values[v.0].unwrap();
            let value=match &i.kind{
                Inst::Const(Constant::Integer(n))=>Some(*n),Inst::Const(Constant::Bool(n))=>Some(*n as u128),
                Inst::Load{place:Place{base:PlaceBase::Local(l),projections},volatile:false} if projections.is_empty()=>locals[l.0],
                Inst::Store{place:Place{base:PlaceBase::Local(l),projections},value,volatile:false} if projections.is_empty()=>{locals[l.0]=Some(get(*value));None},
                Inst::Binary{op,left,right}=>{
                    let (a,c)=(get(*left),get(*right));Some(match op{
                        B::Add=>a+c,B::Subtract=>a-c,B::Multiply=>a*c,B::Divide=>a/c,B::Remainder=>a%c,
                        B::Equal=>(a==c) as u128,B::NotEqual=>(a!=c) as u128,B::Less=>(a<c) as u128,B::LessEqual=>(a<=c) as u128,
                        B::Greater=>(a>c) as u128,B::GreaterEqual=>(a>=c) as u128,B::BitAnd|B::LogicalAnd=>a&c,B::BitOr|B::LogicalOr=>a|c,B::BitXor=>a^c,B::ShiftLeft=>a<<c,B::ShiftRight=>a>>c,
                        _=>panic!("unsupported test op {op:?}")
                    })
                }
                Inst::Unary{op:U::Not,value}=>Some((get(*value)==0) as u128),
                Inst::Cast{value,..}=>Some(get(*value)),
                _=>panic!("unsupported test instruction {:?}",i.kind),
            };
            if let Some(v)=i.result{values[v.0]=Some(value.unwrap());}
        }
        match bb.terminator.as_ref().unwrap(){
            Terminator::Return(Some(v))=>return values[v.0].unwrap(),
            Terminator::Branch{condition,then_block,else_block}=>next=if values[condition.0].unwrap()!=0{*then_block}else{*else_block},
            Terminator::Jump{target,args}=>{
                let incoming:Vec<_>=args.iter().map(|v|values[v.0].unwrap()).collect();
                for (&param,v) in b.blocks[target.0].params.iter().zip(incoming){values[param.0]=Some(v);}
                next=*target;
            }
            x=>panic!("unsupported test terminator {x:?}"),
        }
    }panic!("test interpreter exceeded step budget")
}
#[test]
fn differential_control_flow_and_loop_execution(){
    let m=raw("fn f(n:u32,b:bool)->u32{let mut x:u32=1;let mut y:u32=2;if b{x=3;} while x<n{let tmp=x;x=y+1;y=tmp+1;}if b{return x+y;} else{return x*2+y;}}");
    let o=opt(&m,L::O2);
    for n in 0..30{for b in 0..=1{assert_eq!(execute(&m,"f",&[n,b]),execute(&o.module,"f",&[n,b]),"n={n}, b={b}");}}
}
#[test]
fn differential_loop_break_continue_and_diamonds(){
    let m=raw("fn f(n:u32)->u32{let mut i:u32=0;let mut sum:u32=0;loop{if i>=n{break;}i+=1;if i%2u32==0u32{continue;}sum+=i;}return sum;}");
    let o=opt(&m,L::O2);
    for n in 0..40{assert_eq!(execute(&m,"f",&[n]),execute(&o.module,"f",&[n]),"n={n}");}
}
#[test]
fn constant_join_and_dead_phi_chain(){
    let m=raw("fn f(a:bool)->u32{let x:u32;if a{x=7;}else{x=7;}return x;}");
    let o=opt(&m,L::O2);assert_eq!(constant_return(&o.module,"f"),Constant::Integer(7));
    assert!(o.stats.constant_params>0);
}
#[test]
fn optimizer_does_not_treat_uninitialized_slot_as_ssa(){
    // Structural IR verifier deliberately does not re-prove initialization.
    let mut m=raw("fn f(a:u32)->u32{return a;}");
    let b=m.functions[0].body.as_mut().unwrap();b.blocks[0].instructions.retain(|i|!matches!(i.kind,Inst::Store{..}));
    assert!(verify(&m).is_empty());
    let o=opt(&m,L::O2);
    assert_eq!(o.stats.promoted_locals,0);
    assert!(insts(body(&o.module,"f")).any(|i|matches!(i.kind,Inst::Load{..})));
}
#[test]
fn mutable_static_and_volatile_local_not_propagated(){
    let m=raw("static mut N:u32=1;unsafe fn f()->u32{let mut x:u32=3;volatile x=4;N=2;return volatile x+N;}");
    let o=opt(&m,L::O2);
    assert!(body(&o.module,"f").locals.iter().any(|l|l.name=="x"));
    assert!(insts(body(&o.module,"f")).any(|i|matches!(&i.kind,Inst::Load{place:Place{base:PlaceBase::Global(_),..},..})));
}
#[test]
fn target_width_is_respected(){
    let r=flint::build_ir_with_options("fn f()->usize{return 65535usize+1usize;} fn g()->usize{return 32768usize+1usize;}",flint::SemanticOptions{pointer_bits:16});
    assert!(r.is_ok());let o=opt(&r.module.unwrap(),L::O2);
    assert!(insts(body(&o.module,"f")).any(|i|matches!(i.kind,Inst::Binary{op:B::Add,..})));
    assert_eq!(constant_return(&o.module,"g"),Constant::Integer(32769));
}
