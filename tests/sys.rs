use flint::{build_ir,check,optimize,OptimizationOptions,OptimizationLevel};
use flint::backend::{runtime::compile_linux_sys,x86_64::{emit_assembly,X86Options}};
use flint::stdlib::{LINUX_SYS_API,LINUX_SYS_SOURCE};

fn ir(source:&str)->flint::IrModule{
    let r=build_ir(source);
    assert!(r.is_ok(),"lex={:?}\nparse={:?}\nsemantic={:?}\nIR={:?}",r.checked.syntax.lexical_diagnostics,r.checked.syntax.diagnostics,r.checked.semantic.diagnostics,r.diagnostics);
    r.module.unwrap()
}
fn code(source:&str,level:OptimizationLevel,entry:bool)->String{
    let m=optimize(&ir(source),OptimizationOptions{level,..Default::default()}).unwrap().module;
    emit_assembly(&m,X86Options{linux_start:entry}).unwrap()
}

#[test]
fn interface_matches_self_hosted_implementation(){
    let api=ir(LINUX_SYS_API);
    let imp=ir(LINUX_SYS_SOURCE);
    for decl in &api.functions{
        let f=imp.functions.iter().find(|f|f.name==decl.name).unwrap();
        assert!(f.body.is_some());
        assert_eq!(f.signature.params.iter().map(ToString::to_string).collect::<Vec<_>>(),decl.signature.params.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert_eq!(f.signature.result.to_string(),decl.signature.result.to_string());
        assert_eq!(f.signature.is_unsafe,decl.signature.is_unsafe);
    }
    assert_eq!(api.functions.len(),imp.functions.len()-1);
    assert_eq!(api.globals.len(),imp.globals.len());
    for g in &api.globals{
        let actual=imp.globals.iter().find(|x|x.name==g.name).unwrap();
        assert_eq!(g.ty,actual.ty);
    }
    let code=compile_linux_sys().unwrap();
    assert!(code.contains("__flint_sys_invoke:"));
    assert!(code.contains("mov r10, r8"));
    assert!(code.contains("mov r9, QWORD PTR [rsp+8]"));
    assert!(code.contains("syscall"));
}

#[test]
fn import_and_unsafe_contract(){
    assert!(check("import std::sys; fn f()->isize{return sys::getpid();}").is_ok());
    assert!(check("import std::sys::getpid as pid; fn f()->isize{return pid();}").is_ok());
    assert!(check("import std as s; fn f()->isize{return s::sys::getpid();}").is_ok());
    assert!(check("fn f()->isize{return std::sys::getpid();}").is_ok());
    assert!(!check("import std::sys; fn f(p:*const u8)->isize{return sys::write(1,p,1usize);}").is_ok());
    assert!(!check("import std::sys; unsafe fn f()->isize{return sys::read(0,null,1usize);}").is_ok());
    assert!(check("import std::sys; unsafe fn f()->isize{return sys::mmap(null,4096usize,3u32,34u32,-1,0i64);}").is_ok());
    assert!(check("fn f()->void{let std:u32=0;}").is_ok());
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod linux{
    use super::*;
    use flint::backend::{write_artifact,write_linux_runtime_objects,ArtifactKind};
    use std::{fs,path::PathBuf,process::Command,sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp{
        fn new()->Self{loop{
            let p=std::env::temp_dir().join(format!("flint-sys-test-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
            match fs::create_dir(&p){Ok(())=>return Self(p),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>{},Err(e)=>panic!("{e}")}
        }}
    }
    impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn both(source:&str,expected:i32,stdout:&[u8]){
        for level in [OptimizationLevel::O0,OptimizationLevel::O2]{
            let t=Temp::new();let bin=t.0.join("program");
            write_artifact(&code(source,level,true),ArtifactKind::LinuxExecutable,&bin).unwrap();
            let output=Command::new(&bin).current_dir(&t.0).output().unwrap();
            assert_eq!(output.status.code(),Some(expected),"{level:?}: {source}");
            assert_eq!(output.stdout,stdout);
            let nm=Command::new("nm").arg("-u").arg(&bin).output().unwrap();
            assert!(nm.status.success());assert!(nm.stdout.is_empty());
            let elf=Command::new("readelf").args(["-l"]).arg(&bin).output().unwrap();
            assert!(elf.status.success());
            let headers=String::from_utf8_lossy(&elf.stdout);
            assert!(!headers.contains("INTERP")&&!headers.contains("DYNAMIC"));
        }
    }
    #[test]
    fn write_and_errno(){
        both(include_str!("../examples/sys.flint"),0,b"Flint\n");
        both(r#"
import std::sys;
fn main()->i32{
    let byte:u8=0;
    unsafe{
        let result=sys::write(-1,&byte as *const u8,1usize);
        if result != -9isize || sys::errno(result)!=sys::EBADF{return 1;}
        if sys::errno(-4095isize)!=4095 || sys::is_error(-4096isize) || sys::is_error(0isize){return 2;}
        let missing=sys::syscall0(999999usize);
        if sys::errno(missing)!=sys::ENOSYS{return 3;}
    }
    return 42;
}"#,42,b"");
    }
    #[test]
    fn file_io_and_nonzero_fourth_argument(){
        both(r#"
import std::sys;
fn main()->i32{
    let path:[u8; 5]=[116,101,115,116,0];
    let bytes:[u8; 4]=[65,66,67,68];
    let mut buffer:[u8; 2]=[0,0];
    unsafe{
        let fd=sys::openat(sys::AT_FDCWD,&path[0] as *const u8,sys::O_CREAT|sys::O_RDWR|sys::O_EXCL,384u32);
        if sys::is_error(fd){return 1;}
        if sys::write(fd as i32,&bytes[0] as *const u8,4usize)!=4isize{return 2;}
        if sys::pread(fd as i32,&mut buffer[0] as *mut u8,2usize,2i64)!=2isize{return 3;}
        if buffer[0]!=67u8 || buffer[1]!=68u8{return 4;}
        if sys::close(fd as i32)!=0isize{return 5;}
        if sys::unlinkat(sys::AT_FDCWD,&path[0] as *const u8,0u32)!=0isize{return 6;}
    }
    return 42;
}"#,42,b"");
    }
    #[test]
    fn mmap_six_arguments_and_memory_protection(){
        both(r#"
import std::sys;
fn main()->i32{
    unsafe{
        let raw=sys::mmap(null,4096usize,sys::PROT_READ|sys::PROT_WRITE,sys::MAP_PRIVATE|sys::MAP_ANONYMOUS,-1,0i64);
        if sys::is_error(raw){return 1;}
        let pointer=raw as ?*mut u8;
        if pointer!=null{
            pointer[0]=42u8;
            if pointer[0]!=42u8{return 2;}
            if sys::mprotect(pointer,4096usize,sys::PROT_READ)!=0isize{return 3;}
            if sys::munmap(pointer,4096usize)!=0isize{return 4;}
            return 42;
        }
    }
    return 5;
}"#,42,b"");
    }
    #[test]
    fn file_mapping_uses_nonzero_sixth_argument(){
        both(r#"
import std::sys;
fn main()->i32{
    let path:[u8; 4]=[109,97,112,0];
    let sent:u8=42;
    unsafe{
        let fd=sys::openat(sys::AT_FDCWD,&path[0] as *const u8,sys::O_CREAT|sys::O_RDWR|sys::O_EXCL,384u32);
        if sys::is_error(fd){return 1;}
        if sys::ftruncate(fd as i32,8192i64)!=0isize{return 2;}
        if sys::pwrite(fd as i32,&sent as *const u8,1usize,4096i64)!=1isize{return 3;}
        let raw=sys::mmap(null,4096usize,sys::PROT_READ,sys::MAP_PRIVATE,fd as i32,4096i64);
        if sys::is_error(raw){return 4;}
        let p=raw as ?*mut u8;
        if p!=null{
            if p[0]!=42u8{return 5;}
            if sys::munmap(p,4096usize)!=0isize{return 6;}
        }else{return 7;}
        sys::close(fd as i32);
        sys::unlinkat(sys::AT_FDCWD,&path[0] as *const u8,0u32);
    }
    return 42;
}"#,42,b"");
    }
    #[test]
    fn pipe_transfer_and_clock(){
        both(r#"
import std::sys;
fn main()->i32{
    let mut fds:[i32;2]=[-1,-1];
    let mut value:u8=0;
    let sent:u8=42;
    let mut ts:[i64;2]=[0,0];
    unsafe{
        if sys::pipe2(&mut fds[0] as *mut i32,sys::O_CLOEXEC)!=0isize{return 1;}
        if sys::write(fds[1],&sent as *const u8,1usize)!=1isize{return 2;}
        if sys::read(fds[0],&mut value as *mut u8,1usize)!=1isize{return 3;}
        sys::close(fds[0]);sys::close(fds[1]);
        if sys::clock_gettime(sys::CLOCK_MONOTONIC,&mut ts[0] as *mut sys::Timespec)!=0isize{return 4;}
        if ts[0]<0i64 || ts[1]<0i64 || ts[1]>=1000000000i64{return 5;}
    }
    if value!=42u8{return 6;}
    sys::exit_group(42);
    return 7;
}"#,42,b"");
    }
    #[test]
    fn archive_links_multiple_objects_without_duplicate_constants(){
        let t=Temp::new();
        let rt=write_linux_runtime_objects(&t.0).unwrap();
        let a=t.0.join("a.o");let b=t.0.join("b.o");let bin=t.0.join("program");
        write_artifact(&code("import std::sys; pub fn test()->i32 {return sys::STDOUT;}",OptimizationLevel::O2,false),ArtifactKind::Object,&a).unwrap();
        write_artifact(&code("import std::sys; extern \"flint\" fn test()->i32; fn main()->i32{if test()==sys::STDOUT && sys::getpid()>0isize{return 42;}return 1;}",OptimizationLevel::O2,true),ArtifactKind::Object,&b).unwrap();
        let output=Command::new("ld").args(["-m","elf_x86_64","-static","--fatal-warnings","-e","_start","-o"]).arg(&bin).arg(rt.crt0).arg(rt.runtime).arg(a).arg(b).arg(rt.sys).output().unwrap();
        assert!(output.status.success(),"{}",String::from_utf8_lossy(&output.stderr));
        assert_eq!(Command::new(bin).status().unwrap().code(),Some(42));
    }
}
