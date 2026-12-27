use super::{util::*,*};
use crate::{ast::{BinaryOp as B,UnaryOp as U},semantic::SemanticType as T,PrimitiveType as P};
use std::collections::HashMap;

enum Replacement{Alias(ValueId),Const(Constant)}
pub(super) fn algebraic(body:&mut Body,s:&mut OptimizationStats)->bool{
    // Snapshot original definitions. Aliases are applied transitively afterward.
    let defs:HashMap<_,_>=body.blocks.iter().flat_map(|b|&b.instructions).filter_map(|i|i.result.map(|v|(v,i.kind.clone()))).collect();
    let mut aliases=HashMap::new();let mut changed=false;
    for b in &mut body.blocks{for ins in &mut b.instructions{
        let Some(result)=ins.result else{continue};
        let replacement=match &ins.kind{
            Inst::Unary{op:U::Positive,value}=>Some(Replacement::Alias(*value)),
            Inst::Cast{kind,value} if *kind!=CastKind::AssumeNonNull&&body.values[value.0]==body.values[result.0]=>Some(Replacement::Alias(*value)),
            Inst::Binary{op,left,right}=>binary(*op,*left,*right,&body.values[left.0],&defs),
            Inst::TupleGet{value,index}=>match defs.get(value){Some(Inst::Aggregate{values})=>values.get(*index).copied().map(Replacement::Alias),_=>None},
            Inst::EnumPayload{value,variant,index}=>match defs.get(value){Some(Inst::EnumConstruct{variant:id,args}) if id==variant=>args.get(*index).copied().map(Replacement::Alias),_=>None},
            Inst::IsVariant{value,variant}=>match defs.get(value){Some(Inst::EnumConstruct{variant:id,..})=>Some(Replacement::Const(Constant::Bool(id==variant))),_=>None},
            Inst::RangeStart{value}=>match defs.get(value){Some(Inst::Binary{op:B::Range|B::RangeInclusive,left,..})=>Some(Replacement::Alias(*left)),_=>None},
            Inst::RangeEnd{value}=>match defs.get(value){Some(Inst::Binary{op:B::Range|B::RangeInclusive,right,..})=>Some(Replacement::Alias(*right)),_=>None},
            Inst::RangeInclusive{value}=>match defs.get(value){Some(Inst::Binary{op:B::Range,..})=>Some(Replacement::Const(Constant::Bool(false))),Some(Inst::Binary{op:B::RangeInclusive,..})=>Some(Replacement::Const(Constant::Bool(true))),_=>None},
            Inst::Element{value,index}=>match (defs.get(value),defs.get(index)){
                (Some(Inst::Aggregate{values}),Some(Inst::Const(Constant::Integer(n)))) if matches!(body.values[index.0],T::Primitive(P::U8|P::U16|P::U32|P::U64|P::U128|P::Usize))=>usize::try_from(*n).ok().and_then(|i|values.get(i)).copied().map(Replacement::Alias),_=>None},
            _=>None,
        };
        if let Some(r)=replacement{match r{
            Replacement::Alias(v) if v!=result&&body.values[v.0]==body.values[result.0]=>{aliases.insert(result,v);}
            Replacement::Const(c)=>ins.kind=Inst::Const(c),
            _=>continue,
        }s.algebraic_simplifications+=1;changed=true;}
    }}
    if !aliases.is_empty(){
        replace_uses(body,&aliases);
        for b in &mut body.blocks{b.instructions.retain(|i|!i.result.is_some_and(|v|aliases.contains_key(&v)));}
        compact_values(body);
    }changed
}
fn binary(op:B,l:ValueId,r:ValueId,t:&T,defs:&HashMap<ValueId,Inst>)->Option<Replacement>{
    use B::*;use Replacement::{Alias,Const};
    let get=|v|match defs.get(&v){Some(Inst::Const(c))=>Some(c),_=>None};
    if t.is_integer(){
        let l0=get(l)==Some(&Constant::Integer(0));let r0=get(r)==Some(&Constant::Integer(0));
        let l1=get(l)==Some(&Constant::Integer(1));let r1=get(r)==Some(&Constant::Integer(1));
        return match op{
            Add|BitOr|BitXor if l0=>Some(Alias(r)),
            Add|Subtract|BitOr|BitXor if r0=>Some(Alias(l)),
            ShiftLeft|ShiftRight if r0&&matches!(t,T::Primitive(P::U8|P::U16|P::U32|P::U64|P::U128|P::Usize))=>Some(Alias(l)),
            Multiply if l1=>Some(Alias(r)),
            Multiply|Divide if r1=>Some(Alias(l)),
            Multiply|BitAnd if l0||r0=>Some(Const(Constant::Integer(0))),
            Remainder if r1=>Some(Const(Constant::Integer(0))),
            Subtract|BitXor if l==r=>Some(Const(Constant::Integer(0))),
            BitAnd|BitOr if l==r=>Some(Alias(l)),
            Equal|LessEqual|GreaterEqual if l==r=>Some(Const(Constant::Bool(true))),
            NotEqual|Less|Greater if l==r=>Some(Const(Constant::Bool(false))),
            _=>None,
        };
    }
    if *t==T::BOOL{
        let lf=get(l)==Some(&Constant::Bool(false));let rf=get(r)==Some(&Constant::Bool(false));
        let lt=get(l)==Some(&Constant::Bool(true));let rt=get(r)==Some(&Constant::Bool(true));
        return match op{
            LogicalAnd if lf||rf=>Some(Const(Constant::Bool(false))),
            LogicalAnd if lt=>Some(Alias(r)),LogicalAnd if rt=>Some(Alias(l)),
            LogicalOr if lt||rt=>Some(Const(Constant::Bool(true))),
            LogicalOr if lf=>Some(Alias(r)),LogicalOr if rf=>Some(Alias(l)),
            LogicalAnd|LogicalOr if l==r=>Some(Alias(l)),
            Equal if l==r=>Some(Const(Constant::Bool(true))),NotEqual if l==r=>Some(Const(Constant::Bool(false))),_=>None,
        }
    }None
}

fn key_kind(i:&Inst,types:&[T])->Option<Inst>{
    let mut key=match i{
        Inst::Const(_)|Inst::FunctionRef(_)|Inst::EnumConstructorRef(_)|Inst::SizeOf(_)|Inst::AlignOf(_)|
        Inst::Aggregate{..}|Inst::TupleGet{..}|Inst::EnumConstruct{..}|Inst::IsVariant{..}|
        Inst::RangeStart{..}|Inst::RangeEnd{..}|Inst::RangeInclusive{..}=>i.clone(),
        Inst::Unary{value,..} if types[value.0].is_integer()||types[value.0]==T::BOOL=>i.clone(),
        Inst::Binary{left,..} if types[left.0].is_integer()||matches!(types[left.0],T::Primitive(P::Bool|P::Char))=>i.clone(),
        Inst::Cast{kind:CastKind::Coerce,..}=>i.clone(),
        // No memory CSE, floating arithmetic, unproven pointer manipulation,
        // calls, assembly or potentially invalid dynamic aggregate access.
        _=>return None,
    };
    if let Inst::Binary{op,left,right}=&mut key{
        if matches!(op,B::Add|B::Multiply|B::BitAnd|B::BitOr|B::BitXor|B::Equal|B::NotEqual|B::LogicalAnd|B::LogicalOr)&&*right<*left{std::mem::swap(left,right);}
    }
    Some(key)
}
type Available=HashMap<(T,Inst),ValueId>;
pub(super) fn cse(body:&mut Body,s:&mut OptimizationStats)->bool{
    let asm=has_asm(body);
    let n=body.blocks.len();
    let mut children=vec![vec![];n];let mut work:Vec<(BlockId,Available)>=vec![];
    if asm{
        // Restrict availability to a single block in functions with opaque asm.
        work.extend(body.blocks.iter().rev().map(|b|(b.id,HashMap::new())));
    }else{
        let pred=predecessors(body);let dom=dominators(body,&pred);
        for b in &body.blocks{if b.id!=body.entry{
            if let Some(parent)=dom[b.id.0].iter().filter(|x|**x!=b.id).max_by_key(|x|dom[x.0].len()){children[parent.0].push(b.id);}
        }}
        work.push((body.entry,HashMap::new()));
    }
    let mut aliases=HashMap::new();
    while let Some((id,mut available))=work.pop(){
        for ins in &mut body.blocks[id.0].instructions{
            map_inst(&mut ins.kind,&mut |v|*v=resolve(*v,&aliases));
            if matches!(ins.kind,Inst::InlineAsm{..}){available.clear();continue;}
            let Some(v)=ins.result else{continue};
            let Some(key)=key_kind(&ins.kind,&body.values) else{continue};
            let key=(body.values[v.0].clone(),key);
            if let Some(&old)=available.get(&key){aliases.insert(v,old);s.common_subexpressions+=1;}
            else{available.insert(key,v);}
        }
        for &child in children[id.0].iter().rev(){work.push((child,available.clone()));}
    }
    if aliases.is_empty(){return false;}
    replace_uses(body,&aliases);
    for b in &mut body.blocks{b.instructions.retain(|i|!i.result.is_some_and(|v|aliases.contains_key(&v)));}
    compact_values(body);true
}
