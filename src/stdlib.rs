//! Bundled target-specific std interfaces. Implementations compile as Flint.
use std::borrow::Cow;
use crate::{lex,TokenKind as T,Keyword as K,Symbol as S};
pub const LINUX_SYS_SOURCE:&str=include_str!("../stdlib/sys/linux/x86_64/sys.flint");
pub const LINUX_SYS_API:&str=include_str!("../stdlib/sys/linux/x86_64/api.flint");
pub const LINUX_SYSCALL_ASM:&str=include_str!("../stdlib/sys/linux/x86_64/syscall.s");

/// Load the bundled Linux/x86-64 interface on a reference to std::sys or
/// import std. Preserve all original source offsets by appending it.
pub fn expand_linux_std(source:&str)->Cow<'_,str>{
    let tokens=lex(source).tokens;
    let ident=|i:usize,s:&str| tokens.get(i).is_some_and(|t|t.kind==T::Identifier&&t.text(source)==Some(s));
    let kind=|i:usize,k:T|tokens.get(i).is_some_and(|t|t.kind==k);
    // Explicit module std declarations (including the bundled implementation)
    // own their namespace and are compiled without automatic injection.
    if (0..tokens.len()).any(|i|kind(i,T::Keyword(K::Module))&&ident(i+1,"std")){return Cow::Borrowed(source);}
    let needed=(0..tokens.len()).any(|i|
        (ident(i,"std")&&kind(i+1,T::Symbol(S::Scope))&&ident(i+2,"sys"))
        ||(kind(i,T::Keyword(K::Import))&&ident(i+1,"std")&&(kind(i+2,T::Symbol(S::Semicolon))||kind(i+2,T::Keyword(K::As)))));
    if needed{Cow::Owned(format!("{source}\n{LINUX_SYS_API}"))}else{Cow::Borrowed(source)}
}
