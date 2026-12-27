use crate::{ast::Program, token::Span};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NullabilityErrorKind {
    NullNotAllowed, NullableToNonNull, NestedNullabilityMismatch,
    NullableDereference, CannotProveNonNull, InvalidPointerValue,
    UntypedNull, UnresolvedPointerCall, MutableBorrowOfImmutablePointer,
}
impl NullabilityErrorKind {
    pub const fn message(self)->&'static str {
        match self{
            Self::NullNotAllowed=>"null is not allowed here",
            Self::NullableToNonNull=>"nullable pointer cannot be used as a non-null pointer",
            Self::NestedNullabilityMismatch=>"nested pointer nullability must match",
            Self::NullableDereference=>"nullable pointer must be proven non-null before accessing its target",
            Self::CannotProveNonNull=>"cannot prove that the value is a non-null pointer",
            Self::InvalidPointerValue=>"value is not a compatible pointer or reference",
            Self::UntypedNull=>"null requires an explicit nullable pointer type",
            Self::UnresolvedPointerCall=>"cannot determine the nullability contract of this call",
            Self::MutableBorrowOfImmutablePointer=>"cannot mutably borrow an immutable pointer binding",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NullabilityDiagnostic {
    pub kind: NullabilityErrorKind,
    pub span: Span,
    pub context: String,
}
impl fmt::Display for NullabilityDiagnostic {
    fn fmt(&self,f:&mut fmt::Formatter<'_>)->fmt::Result{
        write!(f,"{}:{}: {} ({})",self.span.start.line,self.span.start.column,self.kind.message(),self.context)
    }
}
impl std::error::Error for NullabilityDiagnostic {}

pub(super) fn extract(output:&super::SemanticOutput)->Vec<NullabilityDiagnostic>{
    output.diagnostics.iter().filter_map(|d|match d.kind{
        super::SemanticErrorKind::Nullability(kind)=>Some(NullabilityDiagnostic{kind,span:d.span,context:d.context.clone()}),
        _=>None,
    }).collect()
}
/// Compatibility view of the unified semantic analyzer's pointer diagnostics.
pub fn check_nullability(program:&Program)->Vec<NullabilityDiagnostic>{extract(&super::analyze(program))}
