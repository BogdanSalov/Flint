use super::{util::*,*};
use std::collections::{HashMap,HashSet};

pub(super) fn simplify(body:&mut Body,s:&mut OptimizationStats)->bool{
    let mut changed=false;
    let constants:HashMap<_,_>=body.blocks.iter().flat_map(|b|&b.instructions).filter_map(|i|match (&i.kind,i.result){
        (Inst::Const(Constant::Bool(x)),Some(v))=>Some((v,*x)),_=>None
    }).collect();
    for b in &mut body.blocks{
        let Some(Terminator::Branch{condition,then_block,else_block})=b.terminator.clone() else{continue};
        let target=if then_block==else_block{Some(then_block)}else{constants.get(&condition).map(|v|if *v{then_block}else{else_block})};
        if let Some(target)=target{b.terminator=Some(Terminator::Jump{target,args:vec![]});s.branches_simplified+=1;changed=true;}
    }
    changed|=prune(body,s);
    // Thread only parameter-free empty jump blocks. Do not collapse cyclic
    // empty jump chains into different loops or bypass a parameterized edge.
    let forwarding:Vec<_>=body.blocks.iter().map(|b|if b.params.is_empty()&&b.instructions.is_empty(){
        match &b.terminator{Some(Terminator::Jump{target,args}) if args.is_empty()&&*target!=b.id&&body.blocks[target.0].params.is_empty()=>Some(*target),_=>None}
    }else{None}).collect();
    let resolve_target=|start:BlockId|{let mut b=start;let mut seen=HashSet::new();
        while let Some(next)=forwarding[b.0]{if !seen.insert(b){return start;}b=next;}
        b
    };
    for b in &mut body.blocks{
        let mut thread=|target:&mut BlockId|{let next=resolve_target(*target);if next!=*target{*target=next;s.edges_threaded+=1;changed=true;}};
        match b.terminator.as_mut().unwrap(){Terminator::Jump{target,args} if args.is_empty()=>thread(target),Terminator::Branch{then_block,else_block,..}=>{thread(then_block);thread(else_block)},_=>{}}
    }
    changed|=prune(body,s);
    changed|=redundant_parameters(body,s);
    // Merge one linear edge at a time, rebuilding predecessors after renumbering.
    // Moving the destination instructions preserves their execution order.
    loop{
        let pred=predecessors(body);
        let pair=body.blocks.iter().find_map(|b|match b.terminator.as_ref().unwrap(){
            Terminator::Jump{target,args} if *target!=b.id&&*target!=body.entry&&pred[target.0].as_slice()==[b.id]=>Some((b.id,*target,args.clone())),_=>None});
        let Some((source,dest,args))=pair else{break};
        let params=std::mem::take(&mut body.blocks[dest.0].params);
        let aliases:HashMap<_,_>=params.into_iter().zip(args).collect();
        s.redundant_params+=aliases.len();
        replace_uses(body,&aliases);
        let mut tail=std::mem::take(&mut body.blocks[dest.0].instructions);
        let term=body.blocks[dest.0].terminator.take().unwrap();
        body.blocks[source.0].instructions.append(&mut tail);body.blocks[source.0].terminator=Some(term);
        let keep=body.blocks.iter().filter(|b|b.id!=dest).map(|b|b.id).collect();
        compact_blocks(body,&keep);s.blocks_merged+=1;changed=true;
    }
    changed
}
fn prune(body:&mut Body,s:&mut OptimizationStats)->bool{
    let keep=reachable(body);
    let removed=body.blocks.len()-keep.len();if removed==0{return false;}
    compact_blocks(body,&keep);s.blocks_removed+=removed;true
}
fn redundant_parameters(body:&mut Body,s:&mut OptimizationStats)->bool{
    let pred=predecessors(body);let dom=dominators(body,&pred);
    let mut defs=vec![None;body.values.len()];
    for b in &body.blocks{for v in &b.params{defs[v.0]=Some(b.id);}for i in &b.instructions{if let Some(v)=i.result{defs[v.0]=Some(b.id);}}}
    let mut remove:Vec<_>=body.blocks.iter().map(|b|vec![false;b.params.len()]).collect();
    let mut aliases=HashMap::new();
    for b in &body.blocks{
        if pred[b.id.0].is_empty(){continue;}
        for (i,&param) in b.params.iter().enumerate(){
            let mut common=None;let mut valid=true;
            for p in &pred[b.id.0]{
                let Some(Terminator::Jump{args,..})=&body.blocks[p.0].terminator else{valid=false;break};
                let arg=args[i];
                if arg==param{continue;}
                if common.is_some_and(|v|v!=arg){valid=false;break;}common=Some(arg);
            }
            // A replacement must dominate block entry, not merely one edge.
            if let Some(v)=common{
                if valid&&defs[v.0].map_or(true,|d|d!=b.id&&dom[b.id.0].contains(&d)){
                    aliases.insert(param,v);remove[b.id.0][i]=true;
                }
            }
        }
    }
    if aliases.is_empty(){return false;}
    s.redundant_params+=aliases.len();replace_uses(body,&aliases);remove_params(body,&remove);compact_values(body);true
}
