use flint::{build_ir,build_ir_with_options,SemanticOptions,SemanticType as T,PrimitiveType as P};
use flint::ir::*;
fn good(src:&str)->IrModule{
    let r=build_ir(src);
    assert!(r.is_ok(),"lex={:?}\nparse={:?}\nsemantic={:?}\nIR={:?}",r.checked.syntax.lexical_diagnostics,r.checked.syntax.diagnostics,r.checked.semantic.diagnostics,r.diagnostics);
    r.module.unwrap()
}
fn body<'a>(m:&'a IrModule,name:&str)->&'a Body{m.functions.iter().find(|f|f.name==name).unwrap().body.as_ref().unwrap()}
fn instructions(b:&Body)->impl Iterator<Item=&Instruction>{b.blocks.iter().flat_map(|b|&b.instructions)}
#[test]
fn examples_lower_and_verify(){
    for src in [include_str!("../examples/hello.flint"),include_str!("../examples/systems.flint"),include_str!("../examples/nullability.flint")]{
        let m=good(src);assert!(verify(&m).is_empty());assert_eq!(m.to_string(),good(src).to_string());
    }
}
#[test]
fn invalid_program_stops_before_lowering(){
    let r=build_ir("fn f() -> u8 { return true; }");
    assert!(!r.is_ok());assert!(r.module.is_none());assert!(!r.checked.semantic.is_ok());assert!(r.diagnostics.is_empty());
}
#[test]
fn arithmetic_and_direct_call(){
    let m=good("fn add(a:u32,b:u32)->u32{return a+b;} fn f()->u32{return add(1,2);}");
    let b=body(&m,"add");
    assert_eq!(b.params.len(),2);assert!(instructions(b).any(|i| matches!(i.kind,Inst::Binary{op:flint::ast::BinaryOp::Add,..})));
    assert!(instructions(body(&m,"f")).any(|i| matches!(i.kind,Inst::Call{callee:Callee::Direct(_),..})));
}
#[test]
fn function_value_and_indirect_call(){
    let m=good("fn add(a:u32)->u32{return a+1;} fn f()->u32{let g:fn(u32)->u32=add;return g(2);}");
    assert!(instructions(body(&m,"f")).any(|i|matches!(i.kind,Inst::Call{callee:Callee::Indirect(_),..})));
}
#[test]
fn short_circuit_uses_block_parameter(){
    let m=good("extern fn rhs()->bool; fn f(a:bool)->bool{return a && rhs();}");
    let b=body(&m,"f");
    assert!(b.blocks.iter().any(|b|b.params.len()==1));
    assert!(b.blocks.iter().any(|b|matches!(b.terminator,Some(Terminator::Branch{..}))));
    assert_eq!(b.blocks.iter().filter(|b|b.instructions.iter().any(|i|matches!(i.kind,Inst::Call{..}))).count(),1);
}
#[test]
fn branch_and_infinite_loop(){
    let m=good("fn f(b:bool)->u8{if b{return 1;}else{return 2;}} fn infinite()->u8{loop{}}");
    assert_eq!(body(&m,"f").blocks.iter().filter(|b|matches!(b.terminator,Some(Terminator::Return(_)))).count(),2);
    assert!(body(&m,"infinite").blocks.iter().any(|b|matches!(b.terminator,Some(Terminator::Jump{target,..}) if target==b.id)));
}
#[test]
fn nullable_cast_and_memory_store(){
    let m=good(include_str!("../examples/nullability.flint"));
    let b=body(&m,"demo");
    assert!(instructions(b).any(|i|matches!(i.kind,Inst::Cast{kind:CastKind::AssumeNonNull,..})));
    assert!(instructions(b).any(|i|matches!(i.kind,Inst::Cast{kind:CastKind::Coerce,..})));
    assert!(instructions(b).any(|i|matches!(&i.kind,Inst::Store{place:Place{base:PlaceBase::Deref(_),..},..})));
}
#[test]
fn assembly_is_opaque_and_volatile_memory(){
    let m=good("unsafe fn f(p:*mut u8)->u8{asm{ nop } volatile *p=1u8;return volatile *p;}");
    let b=body(&m,"f");
    assert!(instructions(b).any(|i|matches!(&i.kind,Inst::InlineAsm{body} if body.contains("nop"))));
    assert!(instructions(b).any(|i|matches!(i.kind,Inst::Load{volatile:true,..})));
    assert!(instructions(b).any(|i|matches!(i.kind,Inst::Store{volatile:true,..})));
}
#[test]
fn literal_bits_and_symbolic_layout(){
    let m=good("fn f()->void{let x:i8=-128;let a=sizeof(u32);let b=alignof(u64);}");
    let b=body(&m,"f");
    assert!(instructions(b).any(|i|matches!(i.kind,Inst::Const(Constant::Integer(128)))&&b.value_type(i.result.unwrap())==Some(&T::Primitive(P::I8))));
    assert!(instructions(b).any(|i|matches!(i.kind,Inst::SizeOf(_))));
    assert!(instructions(b).any(|i|matches!(i.kind,Inst::AlignOf(_))));
}
#[test]
fn constant_and_static_storage(){
    let m=good("const N:usize=2+2; fn f()->usize{const M:usize=N;static x:usize=4;return M+x;}");
    assert_eq!(m.globals.len(),3);
    assert!(m.globals.iter().any(|g|g.storage==flint::ast::Storage::Static));
    assert!(instructions(body(&m,"f")).any(|i|matches!(&i.kind,Inst::Load{place:Place{base:PlaceBase::Global(_),..},..})));
}
#[test]
fn enum_match_payload_and_discriminants(){
    let m=good("enum E{A=4,B(u32)} fn f(e:E)->u32{match e{E::A=>{return 0;} E::B(x)=>{return x;}}}");
    let NominalKind::Enum(v)=&m.nominals[0].kind else{panic!()};
    assert_eq!(v.iter().map(|v|v.discriminant).collect::<Vec<_>>(),vec![4,5]);
    assert!(instructions(body(&m,"f")).any(|i|matches!(i.kind,Inst::EnumPayload{..})));
}
#[test]
fn range_loop_and_array_loop(){
    let m=good("fn f()->u32{let mut sum:u32=0;for i in 254u8..=255u8{if i==254u8{continue;}sum+=i as u32;}for x in [1u32,2u32]{sum+=x;}return sum;}");
    let b=body(&m,"f");
    assert!(instructions(b).any(|i|matches!(i.kind,Inst::RangeInclusive{..})));
    assert!(instructions(b).any(|i|matches!(i.kind,Inst::Element{..})));
    assert!(b.blocks.iter().any(|b|b.label=="for.latch"&&matches!(b.terminator,Some(Terminator::Branch{..}))));
}
#[test]
fn defer_lifo_before_return(){
    let m=good("extern fn a()->void;extern fn b()->void;fn f()->u8{defer a();defer b();return 1;}");
    let ids:Vec<_>=instructions(body(&m,"f")).filter_map(|i|if let Inst::Call{callee:Callee::Direct(id),..}=i.kind{Some(id)}else{None}).collect();
    assert_eq!(ids,vec![m.functions[1].symbol,m.functions[0].symbol]);
}
#[test]
fn defer_on_break_and_continue(){
    let m=good("extern fn clean()->void;fn f(b:bool)->void{loop{defer clean();if b{break;}else{continue;}}}");
    assert_eq!(instructions(body(&m,"f")).filter(|i|matches!(i.kind,Inst::Call{..})).count(),2);
}
#[test]
fn target_width_carried_into_module(){
    let r=build_ir_with_options("fn f()->usize{return 65535;}",SemanticOptions{pointer_bits:16});
    assert!(r.is_ok(),"{:?}",r.diagnostics);assert_eq!(r.module.unwrap().options.pointer_bits,16);
}
#[test]
fn verifier_rejects_bad_target_and_missing_terminator(){
    let mut m=good("fn f()->void{}");
    m.functions[0].body.as_mut().unwrap().blocks[0].terminator=Some(Terminator::Jump{target:BlockId(999),args:vec![]});
    assert!(!verify(&m).is_empty());
    m.functions[0].body.as_mut().unwrap().blocks[0].terminator=None;
    assert!(!verify(&m).is_empty());
}
#[test]
fn verifier_rejects_wrong_types_and_use_before_definition(){
    let mut m=good("fn f()->u8{return 1+2;}");
    let b=m.functions[0].body.as_mut().unwrap();
    let ins=&mut b.blocks[0].instructions;
    ins.swap(0,2);
    assert!(verify(&m).iter().any(|d|d.message.contains("before definition")));
    m.functions[0].body.as_mut().unwrap().values[0]=T::BOOL;
    assert!(verify(&m).iter().any(|d|d.message.contains("invalid instruction")));
}
#[test]
fn verifier_rejects_wrong_jump_arguments(){
    let mut m=good("fn f(a:bool,b:bool)->bool{return a && b;}");
    for b in &mut m.functions[0].body.as_mut().unwrap().blocks{if let Some(Terminator::Jump{args,..})=&mut b.terminator{if !args.is_empty(){args.clear();break;}}}
    assert!(verify(&m).iter().any(|d|d.message.contains("jump arguments")));
}
#[test]
fn verifier_rejects_non_dominating_definition(){
    let mut m=good("fn f(a:bool)->u8{if a{return 1;}else{return 2;}}");
    let b=m.functions[0].body.as_mut().unwrap();
    let yes=b.blocks.iter().find(|b|b.label=="if.then").unwrap();
    let Some(Terminator::Return(Some(v)))=yes.terminator else{panic!()};
    let no=b.blocks.iter_mut().find(|b|b.label=="if.else").unwrap();
    no.terminator=Some(Terminator::Return(Some(v)));
    assert!(verify(&m).iter().any(|d|d.message.contains("does not dominate")));
}
#[test]
fn refined_pointer_borrow_keeps_declared_slot_type(){
    let m=good("fn f(p:?*mut u8)->void{if p!=null{let slot:&?*mut u8=&p;let safe:*mut u8=p;let slot2:&*mut u8=&safe;}}");
    let b=body(&m,"f");
    let types:Vec<_>=instructions(b).filter_map(|i|if matches!(i.kind,Inst::AddressOf{..}){b.value_type(i.result.unwrap())}else{None}).map(ToString::to_string).collect();
    assert_eq!(types,vec!["&?*mut u8","&*mut u8"]);
}
#[test]
fn tuple_or_patterns_and_guards(){
    let m=good("fn f(t:(u8,bool))->u8{match t{(x,true)|(x,false) if x>0u8=>{return x;}_=>{return 0;}}}");
    let b=body(&m,"f");
    assert!(instructions(b).any(|i|matches!(i.kind,Inst::TupleGet{..})));
    assert!(b.blocks.iter().any(|b|b.label=="pattern.or.next"));
    assert!(b.blocks.iter().any(|b|b.label=="match.guard.pass"));
}
#[test]
fn verifier_rejects_nested_nullability_cast(){
    use flint::ast::Nullability;
    let mut m=good("fn f(p:*const *const u8)->void{let v=p as *const *const u8;}");
    let b=m.functions[0].body.as_mut().unwrap();
    let v=b.blocks.iter().flat_map(|b|&b.instructions).find(|i|matches!(i.kind,Inst::Cast{kind:CastKind::Explicit,..})).unwrap().result.unwrap();
    let T::Pointer{target,..}=&mut b.values[v.0] else{panic!()};
    let T::Pointer{nullability,..}=target.as_mut() else{panic!()};
    *nullability=Nullability::Nullable;
    assert!(verify(&m).iter().any(|d|d.message.contains("invalid instruction type/result: Cast")));
}
