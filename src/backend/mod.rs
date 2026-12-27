//! Native code generation and object/executable emission.
pub mod x86_64;
mod artifact;
pub mod runtime;
pub use artifact::{write_artifact, write_linux_runtime_objects, ArtifactKind, RuntimeObjects};
use crate::Span;
use std::fmt;

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum BackendErrorKind{InvalidIr,Layout,Unsupported,Tool,Io}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct BackendDiagnostic{pub kind:BackendErrorKind,pub span:Option<Span>,pub message:String}
impl BackendDiagnostic{
    pub(crate) fn new(kind:BackendErrorKind,message:impl Into<String>)->Self{Self{kind,span:None,message:message.into()}}
    pub(crate) fn at(mut self,span:Span)->Self{self.span=Some(span);self}
}
impl fmt::Display for BackendDiagnostic{
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
        if let Some(s)=self.span{write!(f,"{}:{}: ",s.start.line,s.start.column)?;}
        write!(f,"backend {:?}: {}",self.kind,self.message)
    }
}
impl std::error::Error for BackendDiagnostic{}
pub(crate) type Result<T>=std::result::Result<T,BackendDiagnostic>;
