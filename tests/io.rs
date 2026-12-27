use flint::{build_ir,check,optimize,OptimizationLevel,OptimizationOptions};
use flint::backend::{runtime::compile_io,x86_64::{emit_assembly,X86Options}};
use flint::stdlib::{IO_API,IO_SOURCE,LINUX_SYS_API,STR_API,LINUX_ALLOC_API,MEM_API};

fn ir(source:&str)->flint::IrModule{
    let r=build_ir(source);
    assert!(r.is_ok(),"lex={:?}\nparse={:?}\nsemantic={:?}\nIR={:?}",r.checked.syntax.lexical_diagnostics,r.checked.syntax.diagnostics,r.checked.semantic.diagnostics,r.diagnostics);
    r.module.unwrap()
}
fn code(source:&str,level:OptimizationLevel)->String{
    let m=optimize(&ir(source),OptimizationOptions{level,..Default::default()}).unwrap().module;
    emit_assembly(&m,X86Options{linux_start:true}).unwrap()
}
#[test]
fn interface_and_compilation(){
    let api=ir(IO_API);
    let implementation=ir(&format!("{IO_SOURCE}\n{LINUX_SYS_API}\n{STR_API}\n{LINUX_ALLOC_API}\n{MEM_API}"));
    assert_eq!(api.functions.len(),30);
    for decl in &api.functions{
        let actual=implementation.functions.iter().find(|f|f.name==decl.name&&f.body.is_some()).unwrap();
        assert_eq!(actual.signature.params.iter().map(ToString::to_string).collect::<Vec<_>>(),decl.signature.params.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert_eq!(actual.signature.result.to_string(),decl.signature.result.to_string());
        assert_eq!(actual.signature.is_unsafe,decl.signature.is_unsafe);
    }
    assert!(!compile_io().unwrap().contains("syscall\n"));
}
#[test]
fn imports_strict_types_and_ownership(){
    for s in [
        "import std::io; fn f()->isize{return io::println(\"Flint\");}",
        "import std::io as out; fn f()->isize{return out::print_i64(42i64);}",
        "import std as s; fn f()->isize{return s::io::print_bool(true);}",
        "import std::io::print; fn f()->isize{return print(\"a\");}",
        "fn f()->isize{return std::io::print(\"a\");}",
    ]{
        let r=check(s); assert!(r.is_ok(),"{s}: {:?} {:?}",r.syntax.diagnostics,r.semantic.diagnostics);
    }
    for s in [
        "import std::io; fn f()->isize{return io::print(42i64);}",
        "import std::io; fn f()->?*mut io::Reader{return io::reader_new(0);}",
        "import std::io; unsafe fn f(r:*mut io::Reader)->i32{return r.fd;}",
        "import std::io; unsafe fn f()->isize{return io::writer_flush(null);}",
    ]{assert!(!check(s).is_ok(),"{s}");}
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
mod linux {
    use super::*;
    use flint::backend::{write_artifact,write_linux_runtime_objects,ArtifactKind};
    use std::{fs,io::Write,path::PathBuf,process::{Command,Stdio},sync::atomic::{AtomicU64,Ordering}};
    static NEXT:AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp {
        fn new()->Self{loop{
            let p=std::env::temp_dir().join(format!("flint-io-test-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
            match fs::create_dir(&p){Ok(())=>return Self(p),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>{},Err(e)=>panic!("{e}")}
        }}
    }
    impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn both(source:&str,input:&[u8],stdout:&[u8],stderr:&[u8],status:i32){
        for level in [OptimizationLevel::O0,OptimizationLevel::O2]{
            let t=Temp::new();let bin=t.0.join("program");
            write_artifact(&code(source,level),ArtifactKind::LinuxExecutable,&bin).unwrap();
            let mut child=Command::new(&bin).current_dir(&t.0).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
            let mut stdin=child.stdin.take().unwrap();
            let input=input.to_vec();
            let thread=std::thread::spawn(move||{stdin.write_all(&input).unwrap();});
            let result=child.wait_with_output().unwrap();
            thread.join().unwrap();
            assert_eq!(result.status.code(),Some(status),"{level:?}: stderr={:?}",String::from_utf8_lossy(&result.stderr));
            assert_eq!(result.stdout,stdout);
            assert_eq!(result.stderr,stderr);
            let nm=Command::new("nm").arg("-u").arg(&bin).output().unwrap();
            assert!(nm.status.success()&&nm.stdout.is_empty());
            let elf=Command::new("readelf").arg("-l").arg(&bin).output().unwrap();
            assert!(elf.status.success()&&!String::from_utf8_lossy(&elf.stdout).contains("INTERP"));
        }
    }
    #[test]
    fn console_utf8_and_number_limits(){
        both(r#"
import std::io;
import std::sys;
fn main()->i32{
    if io::print("ї")!=2isize||io::println("😀")!=5isize{return 1;}
    if io::print_i64(-9223372036854775808i64)!=20isize{return 2;}
    io::print(" ");
    if io::print_u64(~0u64)!=20isize{return 3;}
    io::print(" ");
    if io::print_hex(~0u64)!=16isize{return 4;}
    io::print(" ");
    io::print_bool(false);
    io::print(" ");
    io::print_bool(true);
    io::println("");
    io::print_u64(0u64);
    io::println("");
    if io::eprintln("error")!=6isize{return 5;}
    if io::write(-1,"x")!=-(sys::EBADF as isize){return 6;}
    if io::write(-1,"")!=0isize{return 7;}
    return 42;
}"#,b"","ї😀\n-9223372036854775808 18446744073709551615 ffffffffffffffff false true\n0\n".as_bytes(),b"error\n",42);
    }
    #[test]
    fn raw_read_exact_eof_and_errors(){
        both(r#"
import std::io;
import std::sys;
fn main()->i32{
    let mut buf:[u8;5]=[0,0,0,0,0];
    unsafe {
        let p=&mut buf[0] as *mut u8;
        match io::read_exact(sys::STDIN,p,5usize){
            (status,n)=>{if status!=0isize||n!=3usize||p[0]!=65u8||p[1]!=0u8||p[2]!=66u8{return 1;}}
        }
        match io::write_all_bytes(sys::STDOUT,p,3usize){(status,n)=>{if status!=0isize||n!=3usize{return 2;}}}
        match io::read_exact(-1,p,1usize){(status,n)=>{if status!=-(sys::EBADF as isize)||n!=0usize{return 3;}}}
        match io::write_all_bytes(-1,p,1usize){(status,n)=>{if status!=-(sys::EBADF as isize)||n!=0usize{return 4;}}}
        if io::read_bytes(-1,p,0usize)!=0isize||io::write_bytes(-1,p,~0usize)!=-(sys::EINVAL as isize){return 5;}
    }
    return 42;
}"#,b"A\0B",b"A\0B",b"",42);
    }
    #[test]
    fn buffered_line_fragments_and_eof(){
        both(r#"
import std::io;
import std::sys;
import std::str;
import std::alloc;
fn main()->i32{
    unsafe {
        let r=io::reader_new(sys::STDIN);
        if r!=null{
            let p=alloc::alloc(5000usize);
            if p!=null{
                match io::read_line(r,p,5000usize){(status,n,complete)=>{
                    if status!=0isize||n!=4099usize||!complete||p[4095]!=0xd1u8||p[4096]!=0x97u8||p[4097]!=33u8||p[4098]!=10u8{return 1;}
                    match str::from_utf8(p,n){(ok,text)=>{if !ok||str::char_count(text)!=4098usize{return 2;}}}
                }}
                match io::read_line(r,p,2usize){(status,n,complete)=>{if status!=0isize||n!=2usize||complete||p[0]!=97u8||p[1]!=98u8{return 3;}}}
                match io::read_line(r,p,2usize){(status,n,complete)=>{if status!=0isize||n!=2usize||!complete||p[0]!=99u8||p[1]!=10u8{return 4;}}}
                match io::read_line(r,p,1usize){(status,n,complete)=>{if status!=0isize||n!=1usize||!complete||p[0]!=10u8{return 5;}}}
                match io::read_line(r,p,0usize){(status,n,complete)=>{if status!=-(sys::EINVAL as isize)||n!=0usize||complete{return 6;}}}
                if io::reader_read(r,p,1usize)!=1isize||p[0]!=120u8{return 7;}
                match io::read_line(r,p,4usize){(status,n,complete)=>{if status!=0isize||n!=1usize||!complete||p[0]!=121u8{return 8;}}}
                match io::read_line(r,p,4usize){(status,n,complete)=>{if status!=0isize||n!=0usize||!complete{return 9;}}}
                alloc::free(p);io::reader_destroy(r);
                alloc::trim();
                match alloc::stats(){(mapped,live,blocks,arenas)=>{if mapped!=0usize||live!=0usize||blocks!=0usize{return 10;}}}
                return 42;
            }
        }
    }
    return 11;
}"#,&[vec![b'a';4095],"ї!\nabc\n\nxy".as_bytes().to_vec()].concat(),b"",b"",42);
    }
    #[test]
    fn buffered_writer_flush_and_finish(){
        both(r#"
import std::io;
import std::sys;
import std::alloc;
import std::mem;
fn main()->i32{
    unsafe {
        let w=io::writer_new(sys::STDOUT);
        if w!=null{
            let p=alloc::alloc(9000usize);
            if p!=null{
                mem::fill(p,65u8,9000usize);
                if io::writer_write_bytes(w,p,9000usize)!=9000isize||io::writer_pending(w)!=808usize{return 1;}
                if io::writer_write(w,"ї")!=2isize||io::writer_pending(w)!=810usize{return 2;}
                if io::writer_flush(w)!=0isize||io::writer_pending(w)!=0usize{return 3;}
                if io::writer_write(w,"end")!=3isize||io::writer_finish(w)!=0isize{return 4;}
                alloc::free(p);
                alloc::trim();
                match alloc::stats(){(mapped,live,blocks,arenas)=>{if blocks!=0usize||mapped!=0usize||live!=0usize{return 5;}}}
                return 42;
            }
        }
    }
    return 6;
}"#,b"",&[vec![b'A';9000],"їend".as_bytes().to_vec()].concat(),b"",42);
    }
    #[test]
    fn failed_flush_preserves_pending_and_owner(){
        both(r#"
import std::io;
import std::sys;
import std::mem;
import std::alloc;
fn main()->i32{
    let path:[u8;10]=[47,100,101,118,47,102,117,108,108,0];
    unsafe{
        let fd=sys::openat(sys::AT_FDCWD,&path[0] as *const u8,sys::O_WRONLY,0u32);
        if fd<0isize{return 1;}
        let w=io::writer_new(fd as i32);
        let p=alloc::alloc(5000usize);
        if w!=null{
            if p!=null{
                mem::fill(p,88u8,5000usize);
                if io::writer_write_bytes(w,p,5000usize)!=4096isize||io::writer_pending(w)!=4096usize{return 2;}
                if io::writer_write(w,"x")!=-(sys::ENOSPC as isize){return 3;}
                if io::writer_finish(w)!=-(sys::ENOSPC as isize)||io::writer_pending(w)!=4096usize{return 4;}
                io::writer_destroy(w);
                if sys::close(fd as i32)!=0isize{return 5;}
                alloc::free(p);
                alloc::trim();
                match alloc::stats(){(mapped,live,blocks,arenas)=>{if blocks!=0usize||mapped!=0usize||live!=0usize{return 6;}}}
                return 42;
            }
        }
    }
    return 7;
}"#,b"",b"",b"",42);
    }
    #[test]
    fn reader_preserves_progress_on_nonblocking_error(){
        both(r#"
import std::io;
import std::sys;
fn main()->i32{
    let mut fds:[i32;2]=[0,0];
    let msg:[u8;2]=[65,66];
    let mut buf:[u8;4]=[0,0,0,0];
    unsafe{
        if sys::pipe2(&mut fds[0] as *mut i32,sys::O_NONBLOCK)!=0isize{return 1;}
        let r=io::reader_new(fds[0]);
        if r!=null{
            if io::write_bytes(fds[1],&msg[0] as *const u8,2usize)!=2isize{return 2;}
            match io::read_line(r,&mut buf[0] as *mut u8,4usize){(status,n,complete)=>{
                if status!=-(sys::EAGAIN as isize)||n!=2usize||complete||buf[0]!=65u8||buf[1]!=66u8{return 3;}
            }}
            sys::close(fds[1]);
            match io::read_line(r,&mut buf[0] as *mut u8,4usize){(status,n,complete)=>{if status!=0isize||n!=0usize||!complete{return 4;}}}
            io::reader_destroy(r);
            if sys::close(fds[0])!=0isize{return 5;}
            return 42;
        }
    }
    return 6;
}"#,b"",b"",b"",42);
    }
    #[test]
    fn independent_archive_and_examples(){
        let source=include_str!("../examples/io.flint");
        let expected="Привіт, Flint!\nNumber: -42\n".as_bytes();
        both(source,b"",expected,b"",0);
        both(include_str!("../examples/read_line.flint"),"Привіт, Flint!\n".as_bytes(),"Привіт, Flint!\n".as_bytes(),b"",0);
        let t=Temp::new();let rt=write_linux_runtime_objects(&t.0).unwrap();
        let obj=t.0.join("main.o");let bin=t.0.join("program");
        write_artifact(&code(source,OptimizationLevel::O2),ArtifactKind::Object,&obj).unwrap();
        let result=Command::new("ld").args(["-m","elf_x86_64","-static","--fatal-warnings","-e","_start","-o"]).arg(&bin).arg(rt.crt0).arg(rt.runtime).arg(obj).arg(rt.io).arg(rt.strings).arg(rt.alloc).arg(rt.sys).arg(rt.mem).output().unwrap();
        assert!(result.status.success(),"{}",String::from_utf8_lossy(&result.stderr));
        let output=Command::new(bin).output().unwrap();
        assert_eq!(output.status.code(),Some(0));assert_eq!(output.stdout,expected);
    }
}
