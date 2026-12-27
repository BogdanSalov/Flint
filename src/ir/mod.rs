//! Flint's machine-independent control-flow intermediate representation.
mod model;
mod literal;
mod lower;
mod verify;
mod display;
mod opt;
pub use model::*;
pub use lower::lower;
pub use verify::verify;
pub use opt::{optimize, OptimizationOptions, OptimizationLevel, OptimizationOutput, OptimizationStats, IrMetrics};

use crate::{check,check_with_options,CheckOutput,SemanticOptions,Span};
use std::fmt;

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum IrErrorKind{Lowering,Verification}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct IrDiagnostic{pub kind:IrErrorKind,pub span:Option<Span>,pub message:String}
impl IrDiagnostic{
    pub(crate) fn lower(span:Span,message:impl Into<String>)->Self{Self{kind:IrErrorKind::Lowering,span:Some(span),message:message.into()}}
    pub(crate) fn verification(span:Option<Span>,message:impl Into<String>)->Self{Self{kind:IrErrorKind::Verification,span,message:message.into()}}
}
impl fmt::Display for IrDiagnostic{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
        if let Some(s)=self.span{write!(f,"{}:{}: ",s.start.line,s.start.column)?;}
        write!(f,"IR {:?}: {}",self.kind,self.message)
    }
}
impl std::error::Error for IrDiagnostic{}

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct IrOutput{pub checked:CheckOutput,pub module:Option<IrModule>,pub diagnostics:Vec<IrDiagnostic>}
impl IrOutput{pub fn is_ok(&self)->bool{self.checked.is_ok()&&self.module.is_some()&&self.diagnostics.is_empty()}}
pub fn build_ir(source:&str)->IrOutput{from_check(check(source))}
pub fn build_ir_with_options(source:&str,options:SemanticOptions)->IrOutput{from_check(check_with_options(source,options))}
fn from_check(checked:CheckOutput)->IrOutput{
    if !checked.is_ok(){return IrOutput{checked,module:None,diagnostics:Vec::new()};}
    match lower(&checked.syntax.program,&checked.semantic){
        Ok(module)=>{
            let diagnostics=verify(&module);
            let module=if diagnostics.is_empty(){Some(module)}else{None};
            IrOutput{checked,module,diagnostics}
        }
        Err(diagnostic)=>IrOutput{checked,module:None,diagnostics:vec![diagnostic]},
    }
}
