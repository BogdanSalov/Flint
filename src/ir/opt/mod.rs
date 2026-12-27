//! Verified, target-independent optimization pipeline.
mod util;
mod cfg;
mod promote;
mod constant;
mod simplify;
mod dce;
use super::*;
use std::fmt;

#[derive(Debug,Clone,Copy,PartialEq,Eq,Default)]
pub enum OptimizationLevel{O0,O1,#[default] O2}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub struct OptimizationOptions{
    pub level:OptimizationLevel,
    /// Limit iterations of the pass pipeline. Zero means no optimization.
    pub max_rounds:usize,
}
impl Default for OptimizationOptions{fn default()->Self{Self{level:OptimizationLevel::O2,max_rounds:12}}}

#[derive(Debug,Clone,Copy,Default,PartialEq,Eq)]
pub struct IrMetrics{
    pub functions:usize,pub blocks:usize,pub locals:usize,pub values:usize,pub instructions:usize,
    pub loads:usize,pub stores:usize,pub block_params:usize,
}
impl IrMetrics{
    pub fn measure(module:&IrModule)->Self{
        let mut m=Self::default();
        for f in &module.functions{if let Some(b)=&f.body{
            m.functions+=1;m.blocks+=b.blocks.len();m.locals+=b.locals.len();m.values+=b.values.len();
            for bb in &b.blocks{m.block_params+=bb.params.len();m.instructions+=bb.instructions.len();
                for i in &bb.instructions{match i.kind{Inst::Load{..}=>m.loads+=1,Inst::Store{..}=>m.stores+=1,_=>{}}}
            }
        }}m
    }
}
#[derive(Debug,Clone,Default,PartialEq,Eq)]
pub struct OptimizationStats{
    pub before:IrMetrics,pub after:IrMetrics,pub rounds:usize,pub converged:bool,
    pub promoted_locals:usize,pub promoted_loads:usize,pub promoted_stores:usize,pub ssa_params_added:usize,pub edges_split:usize,
    pub constants_folded:usize,pub global_loads_folded:usize,pub constant_params:usize,pub algebraic_simplifications:usize,
    pub common_subexpressions:usize,pub branches_simplified:usize,pub edges_threaded:usize,pub blocks_removed:usize,pub blocks_merged:usize,
    pub redundant_params:usize,pub dead_params:usize,pub dead_instructions:usize,pub unused_locals:usize,
}
impl fmt::Display for OptimizationStats{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
        writeln!(f,"IR optimization: {} rounds (converged={})",self.rounds,self.converged)?;
        writeln!(f,"metric                 before -> after")?;
        for (label,a,b) in [
            ("functions",self.before.functions,self.after.functions),("blocks",self.before.blocks,self.after.blocks),
            ("locals",self.before.locals,self.after.locals),("SSA values",self.before.values,self.after.values),
            ("instructions",self.before.instructions,self.after.instructions),("loads",self.before.loads,self.after.loads),
            ("stores",self.before.stores,self.after.stores),("block parameters",self.before.block_params,self.after.block_params),
        ]{writeln!(f,"{label:21} {a:6} -> {b}")?;}
        writeln!(f,"mem2reg: {} locals, {} loads, {} stores, {} new block params, {} split edges",self.promoted_locals,self.promoted_loads,self.promoted_stores,self.ssa_params_added,self.edges_split)?;
        writeln!(f,"constants: {} folded instructions, {} global loads, {} block parameters",self.constants_folded,self.global_loads_folded,self.constant_params)?;
        writeln!(f,"simplification: {} algebraic, {} common subexpressions",self.algebraic_simplifications,self.common_subexpressions)?;
        writeln!(f,"CFG: {} branches, {} threaded edges, {} removed blocks, {} merged blocks",self.branches_simplified,self.edges_threaded,self.blocks_removed,self.blocks_merged)?;
        writeln!(f,"DCE: {} instructions, {} dead block params, {} redundant params, {} unused locals",self.dead_instructions,self.dead_params,self.redundant_params,self.unused_locals)
    }
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct OptimizationOutput{pub module:IrModule,pub stats:OptimizationStats}

/// Optimize a copy of verified IR. Never modify the input; verify all changed
/// passes before exposing their output. The caller may inspect O0 and O2 side by side.
pub fn optimize(module:&IrModule,options:OptimizationOptions)->Result<OptimizationOutput,Vec<IrDiagnostic>>{
    checked(module,"input")?;
    let mut module=module.clone();
    let before=IrMetrics::measure(&module);
    let mut stats=OptimizationStats{before,after:before,..Default::default()};
    if options.level==OptimizationLevel::O0||options.max_rounds==0{
        stats.converged=options.level==OptimizationLevel::O0;
        return Ok(OptimizationOutput{module,stats});
    }
    let globals=constant::global_constants(&module);
    let pointer_bits=module.options.pointer_bits;
    for round in 0..options.max_rounds{
        stats.rounds=round+1;
        let mut changed=false;
        changed|=pass(&mut module,&mut stats,"CFG cleanup",|b,s,_|cfg::simplify(b,s))?;
        if options.level==OptimizationLevel::O2{
            changed|=pass(&mut module,&mut stats,"Mem2Reg",|b,s,_|promote::run(b,s))?;
        }
        changed|=pass(&mut module,&mut stats,"constant propagation",|b,s,span|constant::run(b,s,span,pointer_bits,&globals))?;
        changed|=pass(&mut module,&mut stats,"algebraic simplification",|b,s,_|simplify::algebraic(b,s))?;
        if options.level==OptimizationLevel::O2{
            changed|=pass(&mut module,&mut stats,"CSE",|b,s,_|simplify::cse(b,s))?;
        }
        changed|=pass(&mut module,&mut stats,"CFG simplification",|b,s,_|cfg::simplify(b,s))?;
        changed|=pass(&mut module,&mut stats,"DCE",|b,s,_|dce::run(b,s))?;
        if !changed{stats.converged=true;break;}
    }
    checked(&module,"output")?;
    stats.after=IrMetrics::measure(&module);
    Ok(OptimizationOutput{module,stats})
}
fn pass(module:&mut IrModule,stats:&mut OptimizationStats,name:&str,mut run:impl FnMut(&mut Body,&mut OptimizationStats,crate::Span)->bool)->Result<bool,Vec<IrDiagnostic>>{
    let mut changed=false;
    for f in &mut module.functions{if let Some(b)=&mut f.body{changed|=run(b,stats,f.span);}}
    if changed{checked(module,name)?;}
    Ok(changed)
}
fn checked(module:&IrModule,stage:&str)->Result<(),Vec<IrDiagnostic>>{
    let mut errors=verify(module);
    if errors.is_empty(){Ok(())}else{for d in &mut errors{d.message=format!("{stage}: {}",d.message);}Err(errors)}
}
