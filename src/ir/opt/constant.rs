//! Conservative scalar constant propagation. Integer overflow, division by zero,
//! invalid shifts, narrowing outside the representable range, floating arithmetic,
//! and target layout are intentionally not folded until their policies are fixed.
use super::{util::*,*};
use crate::{ast::{BinaryOp as B,UnaryOp as U,Nullability,Storage},semantic::{SemanticType as T,SymbolId},PrimitiveType as P,Span};
use std::collections::{HashMap,HashSet};
use std::cmp::Ordering;

fn int(t:&T,pointer:u32)->Option<(u32,bool)>{
    let T::Primitive(p)=t else{return None};
    let w=super::super::literal::integer_width(*p,pointer)?;
    Some((w,matches!(p,P::I8|P::I16|P::I32|P::I64|P::I128|P::Isize)))
}
fn mask(w:u32)->u128{super::super::literal::mask(w)}
fn signed(bits:u128,w:u32)->i128{if w==128{bits as i128}else{((bits<<(128-w)) as i128)>>(128-w)}}
fn signed_bounds(w:u32)->(i128,i128){if w==128{(i128::MIN,i128::MAX)}else{let x=1i128<<(w-1);(-x,x-1)}}
fn encode_signed(n:i128,w:u32)->Option<Constant>{let (min,max)=signed_bounds(w);if n<min||n>max{None}else{Some(Constant::Integer((n as u128)&mask(w)))}}
fn encode_unsigned(n:u128,w:u32)->Option<Constant>{(n<=mask(w)).then_some(Constant::Integer(n))}
fn compare(op:B,ordering:Ordering)->Option<Constant>{use B::*;Some(Constant::Bool(match op{
    Equal=>ordering==Ordering::Equal,NotEqual=>ordering!=Ordering::Equal,Less=>ordering==Ordering::Less,
    LessEqual=>ordering!=Ordering::Greater,Greater=>ordering==Ordering::Greater,GreaterEqual=>ordering!=Ordering::Less,_=>return None
}))}
fn unary(op:U,c:&Constant,t:&T,pointer:u32)->Option<Constant>{
    match (op,c){
        (U::Positive,Constant::Integer(_)|Constant::Float32(_)|Constant::Float64(_))=>Some(c.clone()),
        (U::Not,Constant::Bool(b))=>Some(Constant::Bool(!b)),
        (U::BitNot,Constant::Integer(n))=>Some(Constant::Integer(!n&mask(int(t,pointer)?.0))),
        (U::Negative,Constant::Integer(n))=>{let (w,s)=int(t,pointer)?;if !s{return None;}encode_signed(signed(*n,w).checked_neg()?,w)},
        (U::Negative,Constant::Float32(n))=>Some(Constant::Float32(n^(1u32<<31))),
        (U::Negative,Constant::Float64(n))=>Some(Constant::Float64(n^(1u64<<63))),
        _=>None,
    }
}
fn binary(op:B,l:&Constant,r:&Constant,t:&T,pointer:u32)->Option<Constant>{
    use B::*;
    match (l,r){
        (Constant::Integer(a),Constant::Integer(b))=>{
            let (w,s)=int(t,pointer)?;
            if let Some(c)=compare(op,if s{signed(*a,w).cmp(&signed(*b,w))}else{a.cmp(b)}){return Some(c);}
            match op{BitAnd=>return Some(Constant::Integer(a&b)),BitOr=>return Some(Constant::Integer(a|b)),BitXor=>return Some(Constant::Integer(a^b)),_=>{}}
            if s{
                let x=signed(*a,w);let y=signed(*b,w);
                let n=match op{
                    Add=>x.checked_add(y)?,Subtract=>x.checked_sub(y)?,Multiply=>x.checked_mul(y)?,
                    Divide=>x.checked_div(y)?,Remainder=>{
                        // Signed MIN % -1 may share the division fault.
                        if x==signed_bounds(w).0&&y==-1{return None;}x.checked_rem(y)?
                    }
                    ShiftLeft=>{let shift=u32::try_from(y).ok()?;if shift>=w||x<0{return None;}let v=x.checked_shl(shift)?;if v<0||v>>shift!=x{return None;}v}
                    ShiftRight=>{let shift=u32::try_from(y).ok()?;if shift>=w||x<0{return None;}x>>shift}
                    _=>return None,
                };encode_signed(n,w)
            }else{
                let n=match op{
                    Add=>a.checked_add(*b)?,Subtract=>a.checked_sub(*b)?,Multiply=>a.checked_mul(*b)?,Divide=>a.checked_div(*b)?,Remainder=>a.checked_rem(*b)?,
                    ShiftLeft=>{let shift=u32::try_from(*b).ok()?;if shift>=w||*a>mask(w)>>shift{return None;}a<<shift}
                    ShiftRight=>{let shift=u32::try_from(*b).ok()?;if shift>=w{return None;}a>>shift}
                    _=>return None,
                };encode_unsigned(n,w)
            }
        }
        (Constant::Bool(a),Constant::Bool(b))=>match op{LogicalAnd=>Some(Constant::Bool(*a&&*b)),LogicalOr=>Some(Constant::Bool(*a||*b)),Equal|NotEqual=>compare(op,a.cmp(b)),_=>None},
        (Constant::Char(a),Constant::Char(b))=>compare(op,a.cmp(b)),
        (Constant::Float32(a),Constant::Float32(b))=>compare(op,f32::from_bits(*a).partial_cmp(&f32::from_bits(*b))?),
        (Constant::Float64(a),Constant::Float64(b))=>compare(op,f64::from_bits(*a).partial_cmp(&f64::from_bits(*b))?),
        (Constant::Null,Constant::Null)=>match op{Equal=>Some(Constant::Bool(true)),NotEqual=>Some(Constant::Bool(false)),_=>None},
        _=>None,
    }
}
fn cast(kind:CastKind,c:&Constant,from:&T,to:&T,pointer:u32)->Option<Constant>{
    if kind==CastKind::AssumeNonNull{return None;}
    if from==to{return Some(c.clone());}
    match c{
        Constant::Integer(n)=>{
            let (sw,ss)=int(from,pointer)?;let (dw,ds)=int(to,pointer)?;
            if ss{let x=signed(*n,sw);if ds{encode_signed(x,dw)}else{encode_unsigned(u128::try_from(x).ok()?,dw)}}
            else if ds{encode_signed(i128::try_from(*n).ok()?,dw)}else{encode_unsigned(*n,dw)}
        }
        Constant::Null if matches!(to,T::Pointer{nullability:Nullability::Nullable,..})=>Some(Constant::Null),
        Constant::Char(c) if *to==T::Primitive(P::U32)=>Some(Constant::Integer(*c as u32 as u128)),
        _=>None,
    }
}
fn global_expr(expr:&ConstExpr,globals:&HashMap<SymbolId,Constant>,pointer:u32,depth:usize)->Option<Constant>{
    if depth>=128{return None;}
    let d=depth+1;
    match &expr.kind{
        ConstKind::Literal(c)=>Some(c.clone()),ConstKind::Global(id)=>globals.get(id).cloned(),
        ConstKind::Unary{op,value}=>unary(*op,&global_expr(value,globals,pointer,d)?,&value.ty,pointer),
        ConstKind::Binary{op,left,right}=>{
            let l=global_expr(left,globals,pointer,d)?;
            if (*op==B::LogicalAnd&&l==Constant::Bool(false))||(*op==B::LogicalOr&&l==Constant::Bool(true)){return Some(l);}
            binary(*op,&l,&global_expr(right,globals,pointer,d)?,&left.ty,pointer)
        }
        ConstKind::Cast{kind,value}=>cast(*kind,&global_expr(value,globals,pointer,d)?,&value.ty,&expr.ty,pointer),
        _=>None,
    }
}
pub(super) fn global_constants(m:&IrModule)->HashMap<SymbolId,Constant>{
    let mut known=HashMap::new();
    // Cycles or symbolic initializers remain unresolved; bounded by the number
    // of definitions rather than recursively following global references.
    loop{let mut changed=false;for g in &m.globals{
        if g.storage==Storage::Const&&!g.mutable&&!known.contains_key(&g.symbol){
            if let Some(c)=global_expr(&g.initializer,&known,m.options.pointer_bits,0){known.insert(g.symbol,c);changed=true;}
        }
    }if !changed{return known;}}
}
#[derive(Clone,PartialEq,Eq)]
enum Lattice{Unknown,Known(Constant),Many}
impl Lattice{
    fn join(&self,other:&Self)->Self{
        match (self,other){(Self::Unknown,x)|(x,Self::Unknown)=>x.clone(),(Self::Known(a),Self::Known(b)) if a==b=>self.clone(),_=>Self::Many}
    }
    fn update(&mut self,next:Self)->bool{let next=self.join(&next);if *self==next{false}else{*self=next;true}}
    fn known(&self)->Option<&Constant>{if let Self::Known(c)=self{Some(c)}else{None}}
}
fn evaluate(ins:&Inst,result:&T,types:&[T],state:&[Lattice],bits:u32,globals:&HashMap<SymbolId,Constant>,asm:bool)->Lattice{
    use Lattice::*;
    match ins{
        Inst::Const(c)=>return Known(c.clone()),
        Inst::Load{place:Place{base:PlaceBase::Global(id),projections},volatile:false} if projections.is_empty()&&!asm=>return globals.get(id).cloned().map_or(Many,Known),
        Inst::Length{value}=>if let T::Array{length,..}=&types[value.0]{return encode_unsigned(*length,bits).map_or(Many,Known)},
        _=>{}
    }
    if !matches!(ins,Inst::Unary{..}|Inst::Binary{..}|Inst::Cast{..}){return Many;}
    let operands=uses(ins);
    if operands.iter().any(|v|state[v.0]==Many){return Many;}
    if operands.iter().any(|v|state[v.0]==Unknown){return Unknown;}
    let c=match ins{
        Inst::Unary{op,value}=>unary(*op,state[value.0].known().unwrap(),&types[value.0],bits),
        Inst::Binary{op,left,right}=>binary(*op,state[left.0].known().unwrap(),state[right.0].known().unwrap(),&types[left.0],bits),
        Inst::Cast{kind,value}=>cast(*kind,state[value.0].known().unwrap(),&types[value.0],result,bits),
        _=>None,
    };c.map_or(Many,Known)
}
pub(super) fn run(body:&mut Body,s:&mut OptimizationStats,span:Span,bits:u32,globals:&HashMap<SymbolId,Constant>)->bool{
    let mut state=vec![Lattice::Unknown;body.values.len()];
    for v in &body.params{state[v.0]=Lattice::Many;}
    let asm=has_asm(body);let pred=predecessors(body);
    // Monotone lattice: each SSA value changes at most twice. Consider all
    // current reachable predecessors, not guessed branch outcomes.
    loop{
        let mut changed=false;
        for b in &body.blocks{
            for (i,v) in b.params.iter().enumerate(){
                let mut next=Lattice::Unknown;
                for p in &pred[b.id.0]{
                    if let Some(Terminator::Jump{args,..})=&body.blocks[p.0].terminator{next=next.join(&state[args[i].0]);}
                }
                changed|=state[v.0].update(next);
            }
            for ins in &b.instructions{if let Some(v)=ins.result{
                let next=evaluate(&ins.kind,&body.values[v.0],&body.values,&state,bits,globals,asm);
                changed|=state[v.0].update(next);
            }}
        }if !changed{break;}
    }
    let mut changed=false;
    for b in &mut body.blocks{for ins in &mut b.instructions{
        if let Some(v)=ins.result{if let Lattice::Known(c)=&state[v.0]{
            if !matches!(&ins.kind,Inst::Const(_)){
                if matches!(ins.kind,Inst::Load{..}){s.global_loads_folded+=1;}else{s.constants_folded+=1;}
                ins.kind=Inst::Const(c.clone());changed=true;
            }
        }}
    }}
    // Materialize a constant at the block entry and discard its phi parameter.
    // This allows return/branch uses to benefit too, not just folds of arithmetic.
    let mut aliases=HashMap::new();let mut remove:Vec<_>=body.blocks.iter().map(|b|vec![false;b.params.len()]).collect();
    let mut used=HashSet::new();
    for b in &body.blocks{for ins in &b.instructions{used.extend(uses(&ins.kind));}let mut t=b.terminator.clone().unwrap();map_term(&mut t,&mut |v|{used.insert(*v);});}
    for b in &mut body.blocks{
        let mut prefix=vec![];
        for (i,&v) in b.params.iter().enumerate(){
            if let Lattice::Known(c)=&state[v.0]{
                if !used.contains(&v){continue;}
                let new=ValueId(body.values.len());body.values.push(body.values[v.0].clone());
                prefix.push(Instruction{result:Some(new),kind:Inst::Const(c.clone()),span});
                aliases.insert(v,new);remove[b.id.0][i]=true;s.constant_params+=1;changed=true;
            }
        }
        if !prefix.is_empty(){prefix.append(&mut b.instructions);b.instructions=prefix;}
    }
    if !aliases.is_empty(){replace_uses(body,&aliases);remove_params(body,&remove);compact_values(body);}
    changed
}
