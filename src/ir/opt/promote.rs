//! Pruned SSA construction for non-escaping, non-volatile slots. Liveness
//! selects joins requiring a block parameter; a forward must-initialization
//! analysis rejects any slot that might be read before a reaching store.
use super::{util::*,*};
use std::collections::{HashMap,HashSet};

pub(super) fn run(body:&mut Body,s:&mut OptimizationStats)->bool{
    // Raw assembly has no clobber/operand contract yet. Preserve the physical
    // slot model of the entire function instead of assuming it cannot see it.
    if has_asm(body){return false;}
    let pred=predecessors(body);let n=body.blocks.len();
    let succ:Vec<_>=body.blocks.iter().map(successors).collect();
    let mut eligible=vec![true;body.locals.len()];
    for b in &body.blocks{for i in &b.instructions{
        if let Some(p)=place(&i.kind){if let PlaceBase::Local(id)=p.base{
            if !p.projections.is_empty()||!matches!(i.kind,Inst::Load{volatile:false,..}|Inst::Store{volatile:false,..}){eligible[id.0]=false;}
        }}
    }}
    let mut aliases=HashMap::new();let mut removed=HashSet::new();let mut slots=HashSet::new();
    let mut edge_args:HashMap<(BlockId,BlockId),Vec<ValueId>>=HashMap::new();
    for local in &body.locals{
        let id=local.id;if !eligible[id.0]{continue;}
        let mut last=vec![None;n];let mut read_before_store=vec![false;n];let mut accessed=false;
        for b in &body.blocks{for i in &b.instructions{
            match &i.kind{
                Inst::Store{place,value,..} if place.base==PlaceBase::Local(id)=>{last[b.id.0]=Some(*value);accessed=true;},
                Inst::Load{place,..} if place.base==PlaceBase::Local(id)=>{read_before_store[b.id.0]|=last[b.id.0].is_none();accessed=true;},
                _=>{}
            }
        }}
        if !accessed{continue;}
        // Greatest fixed point for definite initialization, entry is false
        // even if a loop branches back into the entry block.
        let mut initialized=vec![true;n];initialized[body.entry.0]=false;
        loop{
            let mut changed=false;for b in &body.blocks{
                let i=b.id.0;if b.id==body.entry{continue;}
                let value=!pred[i].is_empty()&&pred[i].iter().all(|p|initialized[p.0]||last[p.0].is_some());
                if initialized[i]!=value{initialized[i]=value;changed=true;}
            }if !changed{break;}
        }
        if (0..n).any(|i|read_before_store[i]&&!initialized[i]){continue;}
        // Least fixed point for liveness at block entry.
        let mut live=vec![false;n];
        loop{
            let mut changed=false;for i in (0..n).rev(){
                let value=read_before_store[i]||(last[i].is_none()&&succ[i].iter().any(|b|live[b.0]));
                if live[i]!=value{live[i]=value;changed=true;}
            }if !changed{break;}
        }
        if (0..n).any(|i|live[i]&&!initialized[i]){continue;}
        let mut phi=vec![None;n];
        for b in &mut body.blocks{
            if b.id!=body.entry&&live[b.id.0]&&pred[b.id.0].len()>1{
                let v=ValueId(body.values.len());body.values.push(local.ty.clone());b.params.push(v);phi[b.id.0]=Some(v);s.ssa_params_added+=1;
            }
        }
        // Along a single-predecessor chain, the current definition is the
        // nearest store or previously allocated join parameter.
        let outgoing=|mut b:BlockId|->Option<ValueId>{
            for _ in 0..=n{
                if let Some(v)=last[b.0].or(phi[b.0]){return Some(v);}
                if b==body.entry||pred[b.0].len()!=1{return None;}
                b=pred[b.0][0];
            }None
        };
        for b in &body.blocks{
            let idx=b.id.0;
            let mut current=phi[idx].or_else(||if live[idx]&&pred[idx].len()==1{outgoing(pred[idx][0])}else{None});
            for (i,ins) in b.instructions.iter().enumerate(){
                match &ins.kind{
                    Inst::Store{place,value,..} if place.base==PlaceBase::Local(id)=>{current=Some(*value);removed.insert((idx,i));s.promoted_stores+=1;}
                    Inst::Load{place,..} if place.base==PlaceBase::Local(id)=>{
                        let v=current.expect("definite reaching definition");aliases.insert(ins.result.unwrap(),v);removed.insert((idx,i));s.promoted_loads+=1;
                    }
                    _=>{}
                }
            }
            if phi[idx].is_some(){for &p in &pred[idx]{
                edge_args.entry((p,b.id)).or_default().push(outgoing(p).expect("initialized join edge"));
            }}
        }
        slots.insert(id);s.promoted_locals+=1;
    }
    if slots.is_empty(){return false;}
    for b in &mut body.blocks{
        let mut i=0;b.instructions.retain(|_|{let keep=!removed.contains(&(b.id.0,i));i+=1;keep});
    }
    let mut extra=vec![];
    for b in &mut body.blocks{
        let split=|target:&mut BlockId,extra:&mut Vec<BasicBlock>,s:&mut OptimizationStats,edge_args:&mut HashMap<(BlockId,BlockId),Vec<ValueId>>|{
            if let Some(args)=edge_args.remove(&(b.id,*target)){
                let id=BlockId(n+extra.len());
                extra.push(BasicBlock{id,label:"ssa.edge".into(),params:vec![],instructions:vec![],terminator:Some(Terminator::Jump{target:*target,args})});
                *target=id;s.edges_split+=1;
            }
        };
        match b.terminator.as_mut().unwrap(){
            Terminator::Jump{target,args}=>if let Some(new)=edge_args.remove(&(b.id,*target)){args.extend(new);},
            Terminator::Branch{then_block,else_block,..}=>{
                if *then_block==*else_block{
                    split(then_block,&mut extra,s,&mut edge_args);*else_block=*then_block;
                }else{split(then_block,&mut extra,s,&mut edge_args);split(else_block,&mut extra,s,&mut edge_args);}
            }
            _=>{}
        }
    }
    debug_assert!(edge_args.is_empty());
    body.blocks.extend(extra);
    replace_uses(body,&aliases);compact_values(body);compact_locals(body,&slots);true
}
