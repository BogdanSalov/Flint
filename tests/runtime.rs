use flint::{build_ir,optimize,OptimizationOptions,OptimizationLevel};
use flint::backend::{runtime::{compile_linux_runtime,RUNTIME_API},x86_64::{emit_assembly,X86Options}};

fn assembly(source:&str,level:OptimizationLevel,entry:bool)->String{
    let r=build_ir(source);
    assert!(r.is_ok(),"lex={:?}\nparse={:?}\nsemantic={:?}\nIR={:?}",r.checked.syntax.lexical_diagnostics,r.checked.syntax.diagnostics,r.checked.semantic.diagnostics,r.diagnostics);
    let m=optimize(&r.module.unwrap(),OptimizationOptions{level,..Default::default()}).unwrap().module;
    emit_assembly(&m,X86Options{linux_start:entry}).unwrap()
}

#[test]
fn startup_is_separate_and_self_hosted(){
    let user=assembly("fn main()->i32{return 42;}",OptimizationLevel::O2,true);
    assert!(user.contains("__flint_rt_main:"));
    assert!(!user.lines().any(|s|s=="_start:"));
    assert!(!user.contains("syscall"));
    let rt=compile_linux_runtime().unwrap();
    assert!(rt.crt0.lines().any(|s|s=="_start:"));
    assert!(rt.crt0.contains("mov eax, 231"));
    for symbol in ["__flint_rt_start:","__flint_rt_argc:","__flint_rt_argv:","__flint_rt_envp:","__flint_rt_auxv:"]{
        assert!(rt.runtime.contains(symbol),"{symbol}");
    }
    assert!(!rt.runtime.lines().any(|s|s=="_start:"));
    assert!(build_ir(RUNTIME_API).is_ok());
}

#[test]
fn runtime_entry_contract_is_checked(){
    for source in [
        "fn main(x:usize)->i32{return 0;}",
        "fn main(x:usize,p:?*const ?*const u8)->i32{return 0;}",
        "fn main(x:usize,p:*const *const u8)->i32{return 0;}",
        "fn main()->u64{return 0;}",
        "pub fn _start()->void{} fn main()->i32{return 0;}",
        "pub fn __flint_rt_main()->i32{return 1;} fn main()->i32{return 0;}",
        "extern \"sysv64\" fn __flint_rt_argc()->u32; fn main()->i32{return 0;}",
    ]{
        let r=build_ir(source);assert!(r.is_ok(),"{source}: {:?}",r.checked.semantic.diagnostics);
        assert!(emit_assembly(&r.module.unwrap(),X86Options{linux_start:true}).is_err(),"{source}");
    }
    let raw=assembly("fn main()->i32{return 42;}",OptimizationLevel::O2,false);
    assert!(!raw.contains("__flint_rt_main"));
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod native{
    use super::*;
    use flint::backend::{write_artifact,write_linux_runtime_objects,ArtifactKind};
    use std::{fs,path::{Path,PathBuf},process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp{
        fn new()->Self{
            loop{
                let p=std::env::temp_dir().join(format!("flint-runtime-test-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
                match fs::create_dir(&p){Ok(())=>return Self(p),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>{},Err(e)=>panic!("{e}")}
            }
        }
    }
    impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn assert_static_elf(bin:&Path){
        let elf=fs::read(bin).unwrap();
        assert_eq!(&elf[..6],b"\x7fELF\x02\x01");
        let offset=u64::from_le_bytes(elf[32..40].try_into().unwrap()) as usize;
        let size=u16::from_le_bytes(elf[54..56].try_into().unwrap()) as usize;
        let count=u16::from_le_bytes(elf[56..58].try_into().unwrap()) as usize;
        for i in 0..count{
            let p=offset+i*size;
            let kind=u32::from_le_bytes(elf[p..p+4].try_into().unwrap());
            assert_ne!(kind,3,"ELF has PT_INTERP");
            assert_ne!(kind,2,"ELF has PT_DYNAMIC");
        }
        let nm=Command::new("nm").arg("-u").arg(bin).output().unwrap();
        assert!(nm.status.success());
        assert!(nm.stdout.is_empty(),"{}",String::from_utf8_lossy(&nm.stdout));
    }
    fn both(source:&str,expected:i32){
        for level in [OptimizationLevel::O0,OptimizationLevel::O2]{
            let t=Temp::new();let bin=t.0.join("program");
            write_artifact(&assembly(source,level,true),ArtifactKind::LinuxExecutable,&bin).unwrap();
            assert_static_elf(&bin);
            let status=Command::new(&bin).args(["A","B"]).env_clear().env("FLINT_RT_TEST","yes").status().unwrap();
            assert_eq!(status.code(),Some(expected),"{level:?}: {source}");
        }
    }
    #[test]
    fn main_return_types_and_two_arguments(){
        both("fn main()->i32{return 42;}",42);
        both("fn main()->u32{return 42;}",42);
        both("fn f()->i32{return 17;} fn main()->void{f();}",0);
        both("fn main(argc:usize,argv:*const ?*const u8)->i32{if argc==3usize{return 42;}return 1;}",42);
    }
    #[test]
    fn kernel_argument_and_environment_vectors(){
        both(r#"
fn main(argc:usize,argv:*const ?*const u8,envp:*const ?*const u8)->i32{
    if argc!=3usize{return 1;}
    if argv[argc]!=null{return 2;}
    let a=argv[1]; if a!=null{if a[0]!=65u8{return 3;}}else{return 4;}
    let b=argv[2]; if b!=null{if b[0]!=66u8{return 5;}}else{return 6;}
    let e=envp[0]; if e!=null{if e[0]!=70u8{return 7;}}else{return 8;}
    if envp[1]!=null{return 9;}
    return 42;
}
"#,42);
    }
    #[test]
    fn runtime_persists_process_state_and_auxv(){
        let source=format!("{RUNTIME_API}\n{}",r#"
fn main()->i32{
    if __flint_rt_argc()!=3usize{return 1;}
    let args=__flint_rt_argv();
    if args!=null{if args[3usize]!=null{return 2;}}else{return 3;}
    let env=__flint_rt_envp();
    if env!=null{if env[1usize]!=null{return 4;}}else{return 5;}
    let aux=__flint_rt_auxv();
    if aux!=null{
        let mut i:usize=0;
        while aux[i]!=0usize{
            if aux[i]==6usize{if aux[i+1usize]>0usize{return 42;}}
            i+=2usize;
        }
    }
    return 6;
}
"#);
        both(&source,42);
    }
    #[test]
    fn explicit_exit_uses_runtime(){
        both(&format!("{RUNTIME_API}\nfn main()->i32{{__flint_rt_exit(37);return 0;}}"),37);
    }
    #[test]
    fn separate_runtime_objects_link_without_libc(){
        let t=Temp::new();
        let rt=write_linux_runtime_objects(&t.0).unwrap();
        let object=t.0.join("program.o");let bin=t.0.join("program");
        let source=include_str!("../examples/startup.flint");
        write_artifact(&assembly(source,OptimizationLevel::O2,true),ArtifactKind::Object,&object).unwrap();
        let status=Command::new("ld").args(["-m","elf_x86_64","-static","--fatal-warnings","-e","_start","-o"]).arg(&bin).arg(rt.crt0).arg(rt.runtime).arg(object).status().unwrap();
        assert!(status.success());
        assert_static_elf(&bin);
        assert_eq!(Command::new(bin).arg("Flint").env_clear().status().unwrap().code(),Some(42));
    }
}
