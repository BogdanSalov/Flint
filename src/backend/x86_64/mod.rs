//! x86-64 SysV AMD64 native backend with GNU Intel-syntax assembly emission.
mod layout;
mod abi;
mod emit;
mod data;
pub use layout::{DataLayout,Layout,RecordLayout,NominalLayout,EnumLayout,VariantLayout};
pub use abi::{classify,call_layout,Classification,Class,Argument,Register,CallLayout};
pub use emit::{emit_assembly,X86Options};
