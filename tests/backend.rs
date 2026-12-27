use flint::{build_ir,optimize,OptimizationOptions,OptimizationLevel,SemanticType as T,PrimitiveType as P};
use flint::ir::IrModule;
use flint::backend::x86_64::*;
fn raw(src:&str)->IrModule{
    let r=build_ir(src);assert!(r.is_ok(),"lex={:?}\nparse={:?}\nsemantic={:?}\nIR={:?}",r.checked.syntax.lexical_diagnostics,r.checked.syntax.diagnostics,r.checked.semantic.diagnostics,r.diagnostics);r.module.unwrap()
}
fn assembly(src:&str,level:OptimizationLevel,start:bool)->String{
    let m=raw(src);let o=optimize(&m,OptimizationOptions{level,..Default::default()}).unwrap();
    emit_assembly(&o.module,X86Options{linux_start:start}).unwrap_or_else(|e|panic!("{e:?}"))
}
#[test]
fn natural_layout_and_tagged_enum(){
    let m=raw("struct R{a:u8,b:u64,c:u16} union U{x:u64,y:u8} enum E{A=-1,B(u64)}");
    let mut dl=DataLayout::new(&m).unwrap();
    let r=dl.nominal(m.nominals[0].symbol).unwrap();assert_eq!(r.layout,Layout{size:24,align:8});
    let flint::ir::NominalKind::Struct(fs)=&m.nominals[0].kind else{panic!()};
    assert_eq!(fs.iter().map(|f|r.fields[&f.symbol]).collect::<Vec<_>>(),vec![0,8,16]);
    let u=dl.nominal(m.nominals[1].symbol).unwrap();assert_eq!(u.layout,Layout{size:8,align:8});assert!(u.fields.values().all(|v|*v==0));
    let n=dl.nominal(m.nominals[2].symbol).unwrap();assert_eq!(n.layout,Layout{size:16,align:8});
    let e=n.enumeration.unwrap();assert_eq!(e.tag.size,1);assert_eq!(e.payload_offset,8);assert_eq!(e.variants[0].discriminant,-1);
}
#[test]
fn scalar_and_aggregate_abi(){
    let m=raw("fn f()->void{}");let mut dl=DataLayout::new(&m).unwrap();
    let u=T::Primitive(P::U64);let f=T::Primitive(P::F64);
    assert_eq!(classify(&mut dl,&T::Tuple(vec![u.clone(),f.clone()])).unwrap(),Classification::Registers(vec![Class::Integer,Class::Sse]));
    assert_eq!(classify(&mut dl,&T::Tuple(vec![u.clone();3])).unwrap(),Classification::Memory);
    let args=vec![u.clone();8];let a=call_layout(&mut dl,&args,&u).unwrap();
    assert_eq!(a.arguments[5],Argument::Registers(vec![Register::Gp(5)]));assert_eq!(a.arguments[6],Argument::Stack{offset:0});assert_eq!(a.arguments[7],Argument::Stack{offset:8});assert_eq!(a.stack_size,16);
    let a=call_layout(&mut dl,&[u.clone()],&T::Tuple(vec![u;3])).unwrap();assert!(a.hidden_result);assert_eq!(a.arguments[0],Argument::Registers(vec![Register::Gp(1)]));
}
#[test]
fn target_and_invalid_ir_rejected(){
    let r=flint::build_ir_with_options("fn f()->void{}",flint::SemanticOptions{pointer_bits:32});
    assert!(emit_assembly(&r.module.unwrap(),Default::default()).is_err());
    let mut m=raw("fn f()->void{}");m.functions[0].body.as_mut().unwrap().blocks[0].terminator=None;
    assert!(emit_assembly(&m,Default::default()).is_err());
}
#[test]
fn unsupported_abi_and_startup_signature_diagnosed(){
    let m=raw("fn main(x:u32)->u32{return x;}");
    assert!(emit_assembly(&m,X86Options{linux_start:true}).is_err());
    let m=raw("extern \"unknown\" fn f()->u32;");
    assert!(emit_assembly(&m,Default::default()).is_err());
}
#[test]
fn unsupported_wide_float_cast_diagnostic_not_silent_miscompile(){
    let m=raw("fn f(a:u128)->f64{return a as f64;}");
    assert!(emit_assembly(&m,Default::default()).unwrap_err()[0].message.contains("conversion"));
}
#[test]
fn all_existing_examples_emit_assembly(){
    for source in [include_str!("../examples/hello.flint"),include_str!("../examples/systems.flint"),include_str!("../examples/nullability.flint"),include_str!("../examples/optimizer.flint"),include_str!("../examples/native.flint")]{
        for level in [OptimizationLevel::O0,OptimizationLevel::O2]{let code=assembly(source,level,false);assert!(code.contains(".intel_syntax noprefix"));assert!(code.contains(".note.GNU-stack"));}
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native{
    use super::*;
    use flint::backend::{ArtifactKind,write_artifact};
    use std::{fs,path::PathBuf,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp{fn new()->Self{loop{let p=std::env::temp_dir().join(format!("flint-native-test-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));match fs::create_dir(&p){Ok(())=>return Self(p),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>{},Err(e)=>panic!("{e}")}}}}
    impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn run(src:&str,level:OptimizationLevel)->std::process::ExitStatus{
        let code=assembly(src,level,true);let temp=Temp::new();let bin=temp.0.join("test");
        write_artifact(&code,ArtifactKind::LinuxExecutable,&bin).unwrap_or_else(|e|panic!("{e}\n{code}"));
        let elf=fs::read(&bin).unwrap();assert_eq!(&elf[..4],b"\x7fELF");assert_eq!(elf[4],2);assert_eq!(u16::from_le_bytes([elf[18],elf[19]]),62);
        Command::new(&bin).current_dir(&temp.0).status().unwrap()
    }
    fn both(src:&str,expected:i32){for level in [OptimizationLevel::O0,OptimizationLevel::O2]{assert_eq!(run(src,level).code(),Some(expected),"{level:?}");}}
    fn c_harness(src:&str,c:&str){
        for level in [OptimizationLevel::O0,OptimizationLevel::O2]{
            let code=assembly(src,level,false);let temp=Temp::new();let object=temp.0.join("unit.o");let harness=temp.0.join("harness.c");let exe=temp.0.join("harness");
            write_artifact(&code,ArtifactKind::Object,&object).unwrap_or_else(|e|panic!("{e}\n{code}"));
            fs::write(&harness,c).unwrap();
            let link=Command::new("cc").args(["-m64","-no-pie","-O2","-o"]).arg(&exe).arg(&harness).arg(&object).output().unwrap();
            assert!(link.status.success(),"{}\n{code}",String::from_utf8_lossy(&link.stderr));
            assert_eq!(Command::new(&exe).status().unwrap().code(),Some(0),"{level:?}");
        }
    }
    #[test]
    fn freestanding_native_example_executes(){both(include_str!("../examples/native.flint"),42);}
    #[test]
    fn ssa_loop_parameters_and_parallel_edges(){
        both("fn count(n:u32)->u32{let mut x:u32=0;let mut y:u32=1;let mut i:u32=0;while i<n{let tmp=x;x=y;y=tmp+y;i+=1;}return x;} fn main()->i32{return count(10) as i32;}",55);
    }
    #[test]
    fn direct_indirect_calls_and_stack_arguments(){
        both("fn f(a:u64,b:u64,c:u64,d:u64,e:u64,f:u64,g:u64,h:u64)->u64{return a+b+c+d+e+f+g+h;} fn main()->i32{let g:fn(u64,u64,u64,u64,u64,u64,u64,u64)->u64=f;return g(1,2,3,4,5,6,7,8) as i32;}",36);
    }
    #[test]
    fn mutable_globals_layout_and_raw_pointer(){
        both("struct R{a:u8,b:u64,c:u16} const SIZE:usize=sizeof(R); static mut X:u32=10; fn main()->i32{let mut a:[u8;3]=[1,2,3];a[1]=7;let p:&mut u8=&mut a[0];let q:*mut u8=p as *mut u8;*q=5; X+=a[0] as u32;return (SIZE+X as usize+a[1] as usize) as i32;}",46);
    }
    #[test]
    fn enum_payload_and_constructor_function(){
        both("enum E{A,B(u32)} fn main()->i32{let g:fn(u32)->E=E::B;let x=g(42);match x{E::A=>{return 0;} E::B(v)=>{return v as i32;}}}",42);
    }
    #[test]
    fn for_ranges_arrays_and_match(){
        both("fn main()->i32{let mut sum:u32=0;for i in 1u32..=5u32{sum+=i;}for x in [1u32,2u32,3u32]{sum+=x;}match sum{21=>{return 42;}_=>{return 1;}}}",42);
    }
    #[test]
    fn string_data_and_float_operations(){
        both("const A:str=\"Flint\";fn f(a:f64,b:f64)->f64{return a*b+0.5f64;}fn main()->i32{let s:str=\"Flint\";if s==A && s!=\"flint\"{return f(10.0f64,4.2f64) as i32;}return 1;}",42);
    }
    #[test]
    fn wrapping_shifts_signed_and_wide_arithmetic(){
        both("fn f(a:i8,b:i8)->i8{return a+b;} fn main()->i32{let x:i8=f(127i8,1i8);if x!=-128i8{return 1;} let n:u128=1u128<<80u128;let m:u128=n*3u128;let wide:u128=m>>80u128;return (wide as i32)*14;}",42);
    }
    #[test]
    fn bounds_and_divide_by_zero_trap(){
        let status=run("fn index(i:usize)->u8{let a:[u8;2]=[1,2];return a[i];}fn main()->i32{return index(9) as i32;}",OptimizationLevel::O2);assert!(!status.success());
        let status=run("fn div(a:i32,b:i32)->i32{return a/b;}fn main()->i32{return div(1,0);}",OptimizationLevel::O2);assert!(!status.success());
    }
    #[test]
    fn c_abi_gp_sse_mixed_and_memory_return(){
        c_harness(r#"
pub fn eight(a:u64,b:u64,c:u64,d:u64,e:u64,f:u64,g:u64,h:u64)->u64{return a+b+c+d+e+f+g+h;}
pub fn nine(a:f64,b:f64,c:f64,d:f64,e:f64,f:f64,g:f64,h:f64,i:f64)->f64{return a+b+c+d+e+f+g+h+i;}
pub fn swap(t:(u64,f64))->(f64,u64){match t{(x,y)=>{return (y,x);}}}
pub fn rotate(t:(u64,u64,u64))->(u64,u64,u64){match t{(a,b,c)=>{return (b,c,a);}}}
"#,r#"
#include <stdint.h>
typedef struct { uint64_t a; double b; } Mix;
typedef struct { double a; uint64_t b; } Out;
typedef struct { uint64_t a,b,c; } Big;
extern uint64_t eight(uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,uint64_t);
extern double nine(double,double,double,double,double,double,double,double,double);
extern Out swap(Mix);
extern Big rotate(Big);
int main(void) {
  if(eight(1,2,3,4,5,6,7,8)!=36) return 1;
  if(nine(1,2,3,4,5,6,7,8,9)!=45.0) return 2;
  Out x=swap((Mix){123,4.25}); if(x.a!=4.25||x.b!=123) return 3;
  Big b=rotate((Big){1,2,3}); if(b.a!=2||b.b!=3||b.c!=1) return 4;
  return 0;
}
"#);
    }
    #[test]
    fn calls_c_with_variadic_sse_and_aggregate_return(){
        c_harness(r#"
extern "C" fn c_variadic(n:i32,...)->i32;
extern "C" fn c_big(a:u64)->(u64,u64,u64);
pub fn use_c()->i32{let n=c_variadic(2,1.25f64,2.75f64);let b=c_big(7u64);match b{(x,y,z)=>{return n+(x+y+z) as i32;}}}
"#,r#"
#include <stdarg.h>
#include <stdint.h>
typedef struct { uint64_t a,b,c; } Big;
int c_variadic(int n,...) {va_list ap;va_start(ap,n);double sum=0;for(int i=0;i<n;i++)sum+=va_arg(ap,double);va_end(ap);return (int)sum;}
Big c_big(uint64_t x) { return (Big){x,x+1,x+2}; }
extern int use_c(void);
int main(void) {return use_c()==28?0:1;}
"#);
    }
    #[test]
    fn c_slice_descriptor_and_layout(){
        c_harness(r#"
pub fn sum_slice(s:[u8])->u32{let mut n:u32=0;for x in s{n+=x as u32;}return n;}
pub fn sum_ref(s:&[u8])->u32{let mut n:u32=0;for x in s{n+=x as u32;}return n;}
"#,r#"
#include <stdint.h>
#include <stddef.h>
typedef struct { const uint8_t *p; size_t n; } Slice;
extern uint32_t sum_slice(Slice);
extern uint32_t sum_ref(const Slice *);
int main(void){uint8_t a[]={1,2,3,4};Slice s={a,4};return sum_slice(s)==10&&sum_ref(&s)==10?0:1;}
"#);
    }
    #[test]
    fn assemble_existing_examples_without_linking_externs(){
        let temp=Temp::new();
        for (i,src) in [include_str!("../examples/hello.flint"),include_str!("../examples/systems.flint"),include_str!("../examples/nullability.flint"),include_str!("../examples/optimizer.flint")].into_iter().enumerate(){
            let asm=assembly(src,OptimizationLevel::O2,false);let p=temp.0.join(format!("{i}.o"));
            write_artifact(&asm,ArtifactKind::Object,&p).unwrap_or_else(|e|panic!("{e}\n{asm}"));
            let data=fs::read(p).unwrap();assert_eq!(&data[..4],b"\x7fELF");assert_eq!(u16::from_le_bytes([data[16],data[17]]),1);
        }
    }
    #[test]
    fn wide_integer_abi_division_and_remainder(){
        c_harness(r#"
pub fn ud(a:u128,b:u128)->u128{return a/b;}
pub fn ur(a:u128,b:u128)->u128{return a%b;}
pub fn sd(a:i128,b:i128)->i128{return a/b;}
pub fn sr(a:i128,b:i128)->i128{return a%b;}
pub fn spill(a:u64,b:u64,c:u64,d:u64,e:u64,w:u128,f:u64)->u128{return w+(a+b+c+d+e+f) as u128;}
"#,r#"
#include <stdint.h>
typedef unsigned __int128 U;
typedef __int128 S;
extern U ud(U,U), ur(U,U);
extern S sd(S,S), sr(S,S);
extern U spill(uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,U,uint64_t);
int main(void){
    U p=((U)1<<127), max=~(U)0;
    U nums[]={0,1,7,(U)1<<64,((U)1<<92)+123,p,p+7,max};
    for(unsigned i=0;i<8;i++)for(unsigned j=1;j<8;j++)
        if(ud(nums[i],nums[j])!=nums[i]/nums[j]||ur(nums[i],nums[j])!=nums[i]%nums[j])return 1;
    S ss[]={0,1,-1,7,-7,(S)((U)1<<92),-(S)((U)1<<92),(S)p,(S)(p-1)};
    for(unsigned i=0;i<9;i++)for(unsigned j=1;j<9;j++){
        if(ss[i]==(S)p&&ss[j]==-1)continue;
        if(sd(ss[i],ss[j])!=ss[i]/ss[j]||sr(ss[i],ss[j])!=ss[i]%ss[j])return 2;
    }
    if(spill(1,2,3,4,5,p,6)!=p+21)return 3;
    return 0;
}
"#);
    }
    #[test]
    fn float_casts_and_unordered_comparisons(){
        c_harness(r#"
pub fn to_u(a:f64)->u64{return a as u64;}
pub fn to_i(a:f64)->i64{return a as i64;}
pub fn to_n(a:f32)->u32{return a as u32;}
pub fn from_u(a:u64)->f64{return a as f64;}
pub fn equal(a:f64,b:f64)->bool{return a==b;}
pub fn not_equal(a:f64,b:f64)->bool{return a!=b;}
pub fn less(a:f64,b:f64)->bool{return a<b;}
"#,r#"
#include <stdint.h>
#include <stdbool.h>
#include <math.h>
extern uint64_t to_u(double);
extern int64_t to_i(double);
extern uint32_t to_n(float);
extern double from_u(uint64_t);
extern bool equal(double,double),not_equal(double,double),less(double,double);
int main(void){
    if(to_u(9223372036854775808.0)!=(UINT64_C(1)<<63))return 1;
    if(to_u(-0.75)!=0||to_n(42.875f)!=42||to_i(-42.875)!=-42)return 2;
    if(from_u(UINT64_MAX)!=(double)UINT64_MAX)return 3;
    if(equal(NAN,NAN)||!not_equal(NAN,NAN)||less(NAN,0))return 4;
    return 0;
}
"#);
    }
    #[test]
    fn wide_division_traps(){
        let status=run("fn f(a:i128,b:i128)->i128{return a/b;}fn main()->i32{return f(-170141183460469231731687303715884105728i128,-1i128) as i32;}",OptimizationLevel::O2);
        assert!(!status.success());
    }

}
