//! SSA mark-and-sweep including phi edge operands, not just leaf use counts.
//! Potentially trapping instructions are considered live unless a previous
//! pass has proved them safe and replaced them with a pure expression.
use super::{util::*,*};
use crate::{ast::{BinaryOp as B,UnaryOp as U},semantic::SemanticType as T,PrimitiveType as P};
use std::collections::HashSet;

fn removable(i:&Inst,types:&[T])->bool{
    match i{
        Inst::Const(_)|Inst::FunctionRef(_)|Inst::EnumConstructorRef(_)|Inst::Aggregate{..}|Inst::TupleGet{..}|
        Inst::EnumConstruct{..}|Inst::IsVariant{..}|Inst::SizeOf(_)|Inst::AlignOf(_)|
        Inst::RangeStart{..}|Inst::RangeEnd{..}|Inst::RangeInclusive{..}=>true,
        Inst::AddressOf{place,..}=>place.projections.is_empty()&&matches!(place.base,PlaceBase::Local(_)|PlaceBase::Global(_)),
        Inst::Unary{op:U::Positive|U::Not|U::BitNot,..}=>true,
        Inst::Binary{op,left,..}=>match op{
            B::BitAnd|B::BitOr|B::BitXor|B::LogicalAnd|B::LogicalOr|B::Range|B::RangeInclusive=>true,
            B::Equal|B::NotEqual|B::Less|B::LessEqual|B::Greater|B::GreaterEqual=>
                types[left.0].is_integer()||matches!(types[left.0],T::Primitive(P::Bool|P::Char)|T::Pointer{..}|T::Reference{..}|T::Null),
            _=>false,
        },
        Inst::Cast{kind:CastKind::Coerce|CastKind::AssumeNonNull,..}=>true,
        Inst::Length{value}=>matches!(types[value.0],T::Array{..}),
        // Calls, asm, all remaining loads/stores, possible traps (division,
        // overflow, out-of-bounds, invalid tag, explicit casts) are retained.
        _=>false,
    }
}
#[derive(Clone,Copy)]
enum Def{FunctionParam,BlockParam(usize,usize),Instruction(usize,usize)}
pub(super) fn run(body:&mut Body,s:&mut OptimizationStats)->bool{
    let mut definitions=vec![None;body.values.len()];let pred=predecessors(body);
    for &v in &body.params{definitions[v.0]=Some(Def::FunctionParam);}
    for (b,block) in body.blocks.iter().enumerate(){
        for (i,&v) in block.params.iter().enumerate(){definitions[v.0]=Some(Def::BlockParam(b,i));}
        for (i,ins) in block.instructions.iter().enumerate(){if let Some(v)=ins.result{definitions[v.0]=Some(Def::Instruction(b,i));}}
    }
    let mut needed=vec![false;body.values.len()];let mut work=vec![];
    for b in &body.blocks{
        for ins in &b.instructions{
            if !removable(&ins.kind,&body.values)||ins.result.is_none(){
                if let Some(v)=ins.result{work.push(v);}else{work.extend(uses(&ins.kind));}
            }
        }
        match b.terminator.as_ref().unwrap(){
            Terminator::Branch{condition,..}=>work.push(*condition),Terminator::Return(Some(v))=>work.push(*v),
            // Jump args are live only when the associated block parameter is live.
            _=>{}
        }
    }
    while let Some(v)=work.pop(){
        if needed[v.0]{continue;}needed[v.0]=true;
        match definitions[v.0].unwrap(){
            Def::FunctionParam=>{},
            Def::BlockParam(b,i)=>for p in &pred[b]{if let Some(Terminator::Jump{args,..})=&body.blocks[p.0].terminator{work.push(args[i]);}},
            Def::Instruction(b,i)=>work.extend(uses(&body.blocks[b].instructions[i].kind)),
        }
    }
    let mut removed=0;
    for b in &mut body.blocks{let prior=b.instructions.len();b.instructions.retain(|i|i.result.map_or(true,|v|needed[v.0]));removed+=prior-b.instructions.len();}
    let remove:Vec<Vec<bool>>=body.blocks.iter().map(|b|b.params.iter().map(|v|!needed[v.0]).collect()).collect();
    let params=remove.iter().flatten().filter(|x|**x).count();
    if params>0{remove_params(body,&remove);}
    if removed+params>0{compact_values(body);}
    s.dead_instructions+=removed;s.dead_params+=params;
    // Slots referenced by remaining places are retained; raw asm may observe
    // slots invisibly, so never discard locals in such a function.
    let mut locals=0;
    if !has_asm(body){
        let used:HashSet<_>=body.blocks.iter().flat_map(|b|&b.instructions).filter_map(|i|match place(&i.kind)?.base{PlaceBase::Local(id)=>Some(id),_=>None}).collect();
        let unused:HashSet<_>=body.locals.iter().filter(|l|!used.contains(&l.id)).map(|l|l.id).collect();
        locals=unused.len();s.unused_locals+=locals;compact_locals(body,&unused);
    }
    removed+params+locals>0
}
