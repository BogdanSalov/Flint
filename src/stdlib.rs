//! Bundled std interfaces. Implementations compile as Flint.
use std::borrow::Cow;
use crate::{lex,TokenKind as T,Keyword as K,Symbol as S};
pub const LINUX_SYS_SOURCE:&str=include_str!("../stdlib/sys/linux/x86_64/sys.flint");
pub const LINUX_SYS_API:&str=include_str!("../stdlib/sys/linux/x86_64/api.flint");
pub const LINUX_SYSCALL_ASM:&str=include_str!("../stdlib/sys/linux/x86_64/syscall.s");
pub const MEM_SOURCE:&str=include_str!("../stdlib/mem/mem.flint");
pub const MEM_API:&str=include_str!("../stdlib/mem/api.flint");
pub const LINUX_ALLOC_SOURCE:&str=include_str!("../stdlib/alloc/linux/x86_64/alloc.flint");
pub const LINUX_ALLOC_API:&str=include_str!("../stdlib/alloc/linux/x86_64/api.flint");
pub const STR_SOURCE:&str=include_str!("../stdlib/str/str.flint");
pub const IO_SOURCE:&str=include_str!("../stdlib/io/io.flint");
pub const IO_API:&str=include_str!("../stdlib/io/api.flint");
pub const STR_API:&str=include_str!("../stdlib/str/api.flint");

/// Load bundled interfaces by qualified reference/import; append them to
/// preserve original source offsets. mem is not OS-dependent.
pub fn expand_std(source:&str,linux_sys:bool)->Cow<'_,str>{
    let tokens=lex(source).tokens;
    let ident=|i:usize,s:&str| tokens.get(i).is_some_and(|t|t.kind==T::Identifier&&t.text(source)==Some(s));
    let kind=|i:usize,k:T|tokens.get(i).is_some_and(|t|t.kind==k);
    // An explicit std module owns its namespace, including bundled sources.
    if (0..tokens.len()).any(|i|kind(i,T::Keyword(K::Module))&&ident(i+1,"std")){return Cow::Borrowed(source);}
    let root=(0..tokens.len()).any(|i|kind(i,T::Keyword(K::Import))&&ident(i+1,"std")&&kind(i+2,T::Keyword(K::As)));
    let uses=|module:&str| (0..tokens.len()).any(|i|ident(i,"std")&&kind(i+1,T::Symbol(S::Scope))&&(ident(i+2,module)||(module=="str"&&kind(i+2,T::Primitive(crate::PrimitiveType::Str)))));
    let sys=linux_sys&&(root||uses("sys"));
    let mem=root||uses("mem");
    let alloc=linux_sys&&(root||uses("alloc"));
    let strings=linux_sys&&(root||uses("str"));
    let io=linux_sys&&(root||uses("io"));
    if !(sys||mem||alloc||strings||io){return Cow::Borrowed(source);}
    let mut expanded=source.to_owned();
    if sys{expanded.push('\n');expanded.push_str(LINUX_SYS_API);}
    if mem{expanded.push('\n');expanded.push_str(MEM_API);}
    if alloc{expanded.push('\n');expanded.push_str(LINUX_ALLOC_API);}
    if strings{expanded.push('\n');expanded.push_str(STR_API);}
    if io{expanded.push('\n');expanded.push_str(IO_API);}
    Cow::Owned(expanded)
}
pub fn expand_linux_std(source:&str)->Cow<'_,str>{expand_std(source,true)}
