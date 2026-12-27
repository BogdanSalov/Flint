//! Build the bundled Linux/x86-64 CRT from its assembly and Flint sources.
//! The compiler's Rust code runs only at build time, never in a target ELF.
use super::{BackendDiagnostic,BackendErrorKind,Result,x86_64::{emit_assembly,X86Options}};
use crate::{build_ir,optimize,OptimizationOptions,PrimitiveType as P,SemanticType as T,ast::Nullability as N};

pub const CRT0_SOURCE:&str=include_str!("../../stdlib/rt/linux/x86_64/crt0.s");
pub const RUNTIME_SOURCE:&str=include_str!("../../stdlib/rt/linux/x86_64/start.flint");
pub const RUNTIME_API:&str=include_str!("../../stdlib/rt/linux/x86_64/api.flint");

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct RuntimeAssembly{
    pub crt0:&'static str,
    pub runtime:String,
}

/// Compile the actual standard-library startup unit with Flint, without
/// synthesizing a user entry bridge into the runtime itself.
pub fn compile_linux_runtime()->Result<RuntimeAssembly>{
    let r=build_ir(RUNTIME_SOURCE);
    let Some(module)=r.module else{
        let mut errors=vec![];
        errors.extend(r.checked.syntax.lexical_diagnostics.iter().map(ToString::to_string));
        errors.extend(r.checked.syntax.diagnostics.iter().map(ToString::to_string));
        errors.extend(r.checked.semantic.diagnostics.iter().map(ToString::to_string));
        errors.extend(r.diagnostics.iter().map(ToString::to_string));
        return Err(BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("bundled Flint runtime did not compile:\n{}",errors.join("\n"))));
    };
    let optimized=optimize(&module,OptimizationOptions::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("bundled runtime optimization failed: {es:?}")))?;
    let runtime=emit_assembly(&optimized.module,X86Options::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::Unsupported,format!("bundled runtime code generation failed: {es:?}")))?;
    Ok(RuntimeAssembly{crt0:CRT0_SOURCE,runtime})
}

pub(crate) fn argv_type(nullable:bool)->T{
    T::Pointer{mutable:false,nullability:if nullable{N::Nullable}else{N::NonNull},target:Box::new(T::Pointer{mutable:false,nullability:N::Nullable,target:Box::new(T::Primitive(P::U8))})}
}
pub(crate) fn auxv_type()->T{T::Pointer{mutable:false,nullability:N::Nullable,target:Box::new(T::Primitive(P::Usize))}}
/// The public runtime ABI is checked for declarations in an entry-bearing
/// program; internal names stay reserved for the CRT and compiler bridge.
pub(crate) fn api_signature(symbol:&str)->Option<(Vec<T>,T)>{
    Some(match symbol{
        "__flint_rt_argc"=>(vec![],T::Primitive(P::Usize)),
        "__flint_rt_argv"|"__flint_rt_envp"=>(vec![],argv_type(true)),
        "__flint_rt_auxv"=>(vec![],auxv_type()),
        "__flint_rt_exit"=>(vec![T::Primitive(P::I32)],T::VOID),
        _=>return None,
    })
}
pub(crate) fn reserved(symbol:&str)->bool{symbol=="_start"||symbol.starts_with("__flint_rt_")||symbol.starts_with("__flint_sys_")}

/// Compile the separately linkable std::sys implementation and its one
/// machine-specific register-shuffling gateway. No C code participates.
pub fn compile_linux_sys()->Result<String>{
    use crate::stdlib::{LINUX_SYS_SOURCE,LINUX_SYSCALL_ASM};
    let r=build_ir(LINUX_SYS_SOURCE);
    let Some(module)=r.module else{
        let errors:Vec<_>=r.checked.syntax.lexical_diagnostics.iter().map(ToString::to_string)
            .chain(r.checked.syntax.diagnostics.iter().map(ToString::to_string))
            .chain(r.checked.semantic.diagnostics.iter().map(ToString::to_string))
            .chain(r.diagnostics.iter().map(ToString::to_string)).collect();
        return Err(BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("bundled std::sys did not compile:\n{}",errors.join("\n"))));
    };
    let optimized=optimize(&module,OptimizationOptions::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("std::sys optimization failed: {es:?}")))?;
    let mut code=emit_assembly(&optimized.module,X86Options::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::Unsupported,format!("std::sys code generation failed: {es:?}")))?;
    code.push_str(LINUX_SYSCALL_ASM);
    Ok(code)
}

/// Compile OS-independent memory primitives through the ordinary Flint pipeline.
pub fn compile_mem()->Result<String>{
    let r=build_ir(crate::stdlib::MEM_SOURCE);
    let Some(module)=r.module else{
        let errors:Vec<_>=r.checked.syntax.lexical_diagnostics.iter().map(ToString::to_string)
            .chain(r.checked.syntax.diagnostics.iter().map(ToString::to_string))
            .chain(r.checked.semantic.diagnostics.iter().map(ToString::to_string))
            .chain(r.diagnostics.iter().map(ToString::to_string)).collect();
        return Err(BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("bundled std::mem did not compile:\n{}",errors.join("\n"))));
    };
    let optimized=optimize(&module,OptimizationOptions::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("std::mem optimization failed: {es:?}")))?;
    emit_assembly(&optimized.module,X86Options::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::Unsupported,format!("std::mem code generation failed: {es:?}")))
}

/// Compile the Flint heap against the separately linked sys and mem interfaces.
pub fn compile_linux_alloc()->Result<String>{
    use crate::stdlib::{LINUX_ALLOC_SOURCE,LINUX_SYS_API,MEM_API};
    let source=format!("{LINUX_ALLOC_SOURCE}\n{LINUX_SYS_API}\n{MEM_API}");
    let r=build_ir(&source);
    let Some(module)=r.module else{
        let errors:Vec<_>=r.checked.syntax.lexical_diagnostics.iter().map(ToString::to_string)
            .chain(r.checked.syntax.diagnostics.iter().map(ToString::to_string))
            .chain(r.checked.semantic.diagnostics.iter().map(ToString::to_string))
            .chain(r.diagnostics.iter().map(ToString::to_string)).collect();
        return Err(BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("bundled std::alloc did not compile:\n{}",errors.join("\n"))));
    };
    let optimized=optimize(&module,OptimizationOptions::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("std::alloc optimization failed: {es:?}")))?;
    emit_assembly(&optimized.module,X86Options::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::Unsupported,format!("std::alloc code generation failed: {es:?}")))
}

/// Compile the Flint UTF-8 library and owned string operations.
pub fn compile_str()->Result<String>{
    use crate::stdlib::{STR_SOURCE,LINUX_ALLOC_API,MEM_API};
    let source=format!("{STR_SOURCE}\n{LINUX_ALLOC_API}\n{MEM_API}");
    let r=build_ir(&source);
    let Some(module)=r.module else{
        let errors:Vec<_>=r.checked.syntax.lexical_diagnostics.iter().map(ToString::to_string)
            .chain(r.checked.syntax.diagnostics.iter().map(ToString::to_string))
            .chain(r.checked.semantic.diagnostics.iter().map(ToString::to_string))
            .chain(r.diagnostics.iter().map(ToString::to_string)).collect();
        return Err(BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("bundled std::str did not compile:\n{}",errors.join("\n"))));
    };
    let optimized=optimize(&module,OptimizationOptions::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("std::str optimization failed: {es:?}")))?;
    emit_assembly(&optimized.module,X86Options::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::Unsupported,format!("std::str code generation failed: {es:?}")))
}

/// Compile descriptor and buffered I/O using the bundled Flint libraries.
pub fn compile_io()->Result<String>{
    use crate::stdlib::{IO_SOURCE,LINUX_SYS_API,STR_API,LINUX_ALLOC_API,MEM_API};
    let source=format!("{IO_SOURCE}\n{LINUX_SYS_API}\n{STR_API}\n{LINUX_ALLOC_API}\n{MEM_API}");
    let r=build_ir(&source);
    let Some(module)=r.module else{
        let errors:Vec<_>=r.checked.syntax.lexical_diagnostics.iter().map(ToString::to_string)
            .chain(r.checked.syntax.diagnostics.iter().map(ToString::to_string))
            .chain(r.checked.semantic.diagnostics.iter().map(ToString::to_string))
            .chain(r.diagnostics.iter().map(ToString::to_string)).collect();
        return Err(BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("bundled std::io did not compile:\n{}",errors.join("\n"))));
    };
    let optimized=optimize(&module,OptimizationOptions::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::InvalidIr,format!("std::io optimization failed: {es:?}")))?;
    emit_assembly(&optimized.module,X86Options::default()).map_err(|es|BackendDiagnostic::new(BackendErrorKind::Unsupported,format!("std::io code generation failed: {es:?}")))
}
