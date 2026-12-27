//! Semantic analysis: declaration collection, resolution, strict static
//! typing, nullability contracts, and conservative control-flow validation.
mod analyzer;
mod constant;
mod expr;
mod model;
mod nullability;
mod pattern;
mod resolve;
mod stmt;
mod types;

pub use analyzer::{analyze,analyze_with_options};
pub use model::*;
pub(crate) use types::nullability_diff;
pub use nullability::{check_nullability,NullabilityDiagnostic,NullabilityErrorKind};

use crate::{parse,ParseOutput};
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct CheckOutput{
    pub syntax:ParseOutput,
    /// Backward-compatible view containing only nullability diagnostics.
    pub diagnostics:Vec<NullabilityDiagnostic>,
    /// Complete typed semantic model and semantic diagnostics.
    pub semantic:SemanticOutput,
}
impl CheckOutput{
    pub fn is_ok(&self)->bool{self.syntax.is_ok()&&self.semantic.is_ok()}
}
pub fn check(source:&str)->CheckOutput{check_with_options(source,SemanticOptions::default())}
pub fn check_with_options(source:&str,options:SemanticOptions)->CheckOutput{
    let expanded=if options.pointer_bits==64 {crate::stdlib::expand_linux_std(source)} else {std::borrow::Cow::Borrowed(source)};
    let syntax=parse(&expanded);
    let semantic=if syntax.is_ok(){analyze_with_options(&syntax.program,options)}else{SemanticOutput::default()};
    let diagnostics=nullability::extract(&semantic);
    CheckOutput{syntax,diagnostics,semantic}
}
