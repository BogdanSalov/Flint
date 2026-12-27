//! First semantic pass: raw-pointer nullability contracts.
//! Full name resolution, general type compatibility and code generation are
//! separate future passes.

mod nullability;

pub use nullability::{check_nullability, NullabilityDiagnostic, NullabilityErrorKind};

use crate::{parse, ParseOutput};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckOutput {
    pub syntax: ParseOutput,
    pub diagnostics: Vec<NullabilityDiagnostic>,
}

impl CheckOutput {
    pub fn is_ok(&self) -> bool {
        self.syntax.is_ok() && self.diagnostics.is_empty()
    }
}

/// Run syntax analysis and the initial nullability pass. No semantic checks
/// run on a partial AST with syntax/lexical errors.
pub fn check(source: &str) -> CheckOutput {
    let syntax = parse(source);
    let diagnostics = if syntax.is_ok() { check_nullability(&syntax.program) } else { Vec::new() };
    CheckOutput { syntax, diagnostics }
}
