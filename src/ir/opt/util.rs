use super::*;
use std::collections::{HashMap,HashSet};

pub(super) fn map_place(p:&mut Place,f:&mut impl FnMut(&mut ValueId)){
    match &mut p.base{PlaceBase::Deref(v)=>f(v),PlaceBase::PointerIndex{value,index}=>{f(value);f(index)},_=>{}}
    for p in &mut p.projections{if let Projection::Index(v)=p{f(v);}}
}
pub(super) fn map_inst(i:&mut Inst,f:&mut impl FnMut(&mut ValueId)){
    match i{
        Inst::Load{place,..}|Inst::AddressOf{place,..}=>map_place(place,f),
        Inst::Store{place,value,..}=>{map_place(place,f);f(value);}
        Inst::Unary{value,..}|Inst::Cast{value,..}|Inst::TupleGet{value,..}|Inst::IsVariant{value,..}|Inst::EnumPayload{value,..}|
        Inst::Length{value}|Inst::RangeStart{value}|Inst::RangeEnd{value}|Inst::RangeInclusive{value}=>f(value),
        Inst::Binary{left,right,..}=>{f(left);f(right);}
        Inst::Aggregate{values}|Inst::EnumConstruct{args:values,..}=>for v in values{f(v);},
        Inst::Call{callee,args}=>{if let Callee::Indirect(v)=callee{f(v);}for v in args{f(v);}}
        Inst::Element{value,index}=>{f(value);f(index);}
        Inst::Const(_)|Inst::FunctionRef(_)|Inst::EnumConstructorRef(_)|Inst::SizeOf(_)|Inst::AlignOf(_)|Inst::InlineAsm{..}=>{}
    }
}
pub(super) fn map_term(t:&mut Terminator,f:&mut impl FnMut(&mut ValueId)){
    match t{Terminator::Jump{args,..}=>for v in args{f(v);},Terminator::Branch{condition,..}=>f(condition),Terminator::Return(Some(v))=>f(v),_=>{}}
}
pub(super) fn uses(i:&Inst)->Vec<ValueId>{
    // Avoid cloning large constants and opaque assembly strings.
    fn place(p:&Place,out:&mut Vec<ValueId>){
        match p.base{PlaceBase::Deref(v)=>out.push(v),PlaceBase::PointerIndex{value,index}=>out.extend([value,index]),_=>{}}
        out.extend(p.projections.iter().filter_map(|p|if let Projection::Index(v)=p{Some(*v)}else{None}));
    }
    match i{
        Inst::Load{place:p,..}|Inst::AddressOf{place:p,..}=>{let mut v=vec![];place(p,&mut v);v}
        Inst::Store{place:p,value,..}=>{let mut v=vec![*value];place(p,&mut v);v}
        Inst::Unary{value,..}|Inst::Cast{value,..}|Inst::TupleGet{value,..}|Inst::IsVariant{value,..}|Inst::EnumPayload{value,..}|
        Inst::Length{value}|Inst::RangeStart{value}|Inst::RangeEnd{value}|Inst::RangeInclusive{value}=>vec![*value],
        Inst::Binary{left,right,..}|Inst::Element{value:left,index:right}=>vec![*left,*right],
        Inst::Aggregate{values}|Inst::EnumConstruct{args:values,..}=>values.clone(),
        Inst::Call{callee,args}=>{let mut v=args.clone();if let Callee::Indirect(x)=callee{v.push(*x);}v}
        _=>vec![]
    }
}
pub(super) fn resolve(mut v:ValueId,aliases:&HashMap<ValueId,ValueId>)->ValueId{
    // Aliases arise only from dominating definitions, so cannot form cycles.
    for _ in 0..=aliases.len(){match aliases.get(&v){Some(&next) if next!=v=>v=next,_=>return v;}}
    panic!("cyclic optimization alias");
}
pub(super) fn replace_uses(body:&mut Body,aliases:&HashMap<ValueId,ValueId>){
    if aliases.is_empty(){return;}
    for b in &mut body.blocks{
        for i in &mut b.instructions{map_inst(&mut i.kind,&mut |v|*v=resolve(*v,aliases));}
        if let Some(t)=&mut b.terminator{map_term(t,&mut |v|*v=resolve(*v,aliases));}
    }
}
pub(super) fn compact_values(body:&mut Body){
    let mut retained=vec![false;body.values.len()];
    for v in &body.params{retained[v.0]=true;}
    for b in &body.blocks{for v in &b.params{retained[v.0]=true;}for i in &b.instructions{if let Some(v)=i.result{retained[v.0]=true;}}}
    let mut map=vec![None;body.values.len()];let mut types=vec![];
    for (i,t) in std::mem::take(&mut body.values).into_iter().enumerate(){if retained[i]{map[i]=Some(ValueId(types.len()));types.push(t);}}
    let mut remap=|v:&mut ValueId|*v=map[v.0].expect("retained SSA definition");
    for v in &mut body.params{remap(v);}
    for b in &mut body.blocks{
        for v in &mut b.params{remap(v);}
        for i in &mut b.instructions{if let Some(v)=&mut i.result{remap(v);}map_inst(&mut i.kind,&mut remap);}
        if let Some(t)=&mut b.terminator{map_term(t,&mut remap);}
    }
    body.values=types;
}
pub(super) fn place(i:&Inst)->Option<&Place>{match i{Inst::Load{place,..}|Inst::Store{place,..}|Inst::AddressOf{place,..}=>Some(place),_=>None}}
fn place_mut(i:&mut Inst)->Option<&mut Place>{match i{Inst::Load{place,..}|Inst::Store{place,..}|Inst::AddressOf{place,..}=>Some(place),_=>None}}
pub(super) fn compact_locals(body:&mut Body,remove:&HashSet<LocalId>){
    if remove.is_empty(){return;}
    let mut map=vec![None;body.locals.len()];let mut slots=vec![];
    for mut l in std::mem::take(&mut body.locals){if !remove.contains(&l.id){let id=LocalId(slots.len());map[l.id.0]=Some(id);l.id=id;slots.push(l);}}
    for b in &mut body.blocks{for i in &mut b.instructions{if let Some(p)=place_mut(&mut i.kind){if let PlaceBase::Local(l)=&mut p.base{*l=map[l.0].expect("retained slot");}}}}
    body.locals=slots;
}
pub(super) fn has_asm(body:&Body)->bool{body.blocks.iter().any(|b|b.instructions.iter().any(|i|matches!(i.kind,Inst::InlineAsm{..})))}

pub(super) fn successors(b:&BasicBlock)->Vec<BlockId>{b.terminator.as_ref().unwrap().successors()}
pub(super) fn predecessors(body:&Body)->Vec<Vec<BlockId>>{
    let mut p=vec![vec![];body.blocks.len()];
    for b in &body.blocks{for dest in successors(b){if !p[dest.0].contains(&b.id){p[dest.0].push(b.id);}}}p
}
pub(super) fn reachable(body:&Body)->HashSet<BlockId>{
    let mut set=HashSet::new();let mut work=vec![body.entry];
    while let Some(b)=work.pop(){if set.insert(b){work.extend(successors(&body.blocks[b.0]));}}set
}
pub(super) fn dominators(body:&Body,pred:&[Vec<BlockId>])->Vec<HashSet<BlockId>>{
    let reach=reachable(body);
    let mut dom:Vec<_>=body.blocks.iter().map(|b|if b.id==body.entry||!reach.contains(&b.id){HashSet::from([b.id])}else{reach.clone()}).collect();
    loop{
        let mut changed=false;
        for b in &body.blocks{
            if b.id==body.entry||!reach.contains(&b.id){continue;}
            let mut d=reach.clone();
            for p in &pred[b.id.0]{if reach.contains(p){d.retain(|x|dom[p.0].contains(x));}}
            d.insert(b.id);
            if d!=dom[b.id.0]{dom[b.id.0]=d;changed=true;}
        }
        if !changed{return dom;}
    }
}
/// Remove only blocks with no incoming edges from retained blocks. Caller has
/// redirected all edges first. Renumber block and value tables deterministically.
pub(super) fn compact_blocks(body:&mut Body,keep:&HashSet<BlockId>){
    let mut map=vec![None;body.blocks.len()];let mut blocks=vec![];
    for mut b in std::mem::take(&mut body.blocks){if keep.contains(&b.id){let id=BlockId(blocks.len());map[b.id.0]=Some(id);b.id=id;blocks.push(b);}}
    let remap=|b:&mut BlockId|*b=map[b.0].expect("retained CFG target");
    remap(&mut body.entry);
    for b in &mut blocks{match b.terminator.as_mut().unwrap(){
        Terminator::Jump{target,..}=>remap(target),Terminator::Branch{then_block,else_block,..}=>{remap(then_block);remap(else_block);},_=>{}}}
    body.blocks=blocks;compact_values(body);
}
/// Remove block parameter positions and corresponding incoming arguments.
pub(super) fn remove_params(body:&mut Body,remove:&[Vec<bool>]){
    for b in &mut body.blocks{
        let mut n=0;b.params.retain(|_|{let keep=!remove[b.id.0][n];n+=1;keep});
        if let Some(Terminator::Jump{target,args})=&mut b.terminator{
            let mut n=0;args.retain(|_|{let keep=!remove[target.0][n];n+=1;keep});
        }
    }
}
