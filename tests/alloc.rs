use flint::{build_ir,check,optimize,OptimizationLevel,OptimizationOptions};
use flint::backend::{runtime::compile_linux_alloc,x86_64::{emit_assembly,X86Options}};
use flint::stdlib::{LINUX_ALLOC_API,LINUX_ALLOC_SOURCE,LINUX_SYS_API,MEM_API};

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
fn allocator_interface_and_dependencies(){
    let api=ir(LINUX_ALLOC_API);
    let implementation=ir(&format!("{LINUX_ALLOC_SOURCE}\n{LINUX_SYS_API}\n{MEM_API}"));
    assert_eq!(api.functions.len(),11);
    for decl in &api.functions{
        let actual=implementation.functions.iter().find(|f|f.name==decl.name).unwrap();
        assert_eq!(actual.signature,decl.signature);
        assert!(actual.body.is_some()&&actual.foreign_abi.is_none());
    }
    let asm=compile_linux_alloc().unwrap();
    assert!(!asm.contains("syscall\n"));
    assert!(asm.contains(".extern __flint_fn_"));
}
#[test]
fn compiler_checks_allocator_contract(){
    assert!(check("import std::alloc; unsafe fn f()->?*mut u8{return alloc::alloc(8usize);}").is_ok());
    assert!(check("import std as s; unsafe fn f()->?*mut u8{return s::alloc::alloc(8usize);}").is_ok());
    assert!(!check("import std::alloc; fn f()->?*mut u8{return alloc::alloc(8usize);}").is_ok());
    assert!(!check("import std::alloc; unsafe fn f()->*mut u8{return alloc::alloc(8usize);}").is_ok());
    assert!(check("import std::alloc; unsafe fn f()->bool{return alloc::free(null);}").is_ok());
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
            let p=std::env::temp_dir().join(format!("flint-alloc-test-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
            match fs::create_dir(&p){Ok(())=>return Self(p),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>{},Err(e)=>panic!("{e}")}
        }}
    }
    impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn both(source:&str,expected:i32,stdout:&[u8]){
        for level in [OptimizationLevel::O0,OptimizationLevel::O2]{
            let t=Temp::new();let bin=t.0.join("program");
            write_artifact(&code(source,level,true),ArtifactKind::LinuxExecutable,&bin).unwrap();
            let result=Command::new(&bin).current_dir(&t.0).output().unwrap();
            assert_eq!(result.status.code(),Some(expected),"{level:?}: {source}");
            assert_eq!(result.stdout,stdout);
            let nm=Command::new("nm").arg("-u").arg(&bin).output().unwrap();
            assert!(nm.status.success()&&nm.stdout.is_empty());
        }
    }
    #[test]
    fn str_write_descriptor(){
        both(include_str!("../examples/write_str.flint"),0,"Привіт, Flint!\n".as_bytes());
    }
    #[test]
    fn alignment_zero_overflow_and_array(){
        both(r#"
import std::alloc;
import std::mem;
fn main()->i32{
    unsafe{
        if alloc::alloc(0usize)!=null || alloc::alloc_aligned(3usize,0usize)!=null || alloc::alloc_aligned(3usize,3usize)!=null{return 1;}
        if alloc::alloc(~0usize)!=null||alloc::alloc_aligned(8usize,1usize<<63usize)!=null||alloc::alloc_array(~0usize,4usize,4usize)!=null{return 2;}
        if !alloc::free(null)||alloc::requested_size(null)!=0usize{return 3;}
        let p=alloc::alloc_array_zeroed(5usize,13usize,64usize);
        if p!=null{
            if !mem::is_aligned(p as usize,64usize)||alloc::requested_size(p)!=320usize{return 4;}
            let mut i:usize=0;
            while i<320usize{if p[i]!=0u8{return 5;}p[i]=99u8;i+=1usize;}
            if !alloc::free(p){return 6;}
        }else{return 7;}
        let p2=alloc::alloc_zeroed_aligned(65537usize,8192usize);
        if p2!=null{
            if !mem::is_aligned(p2 as usize,8192usize)||p2[65536]!=0u8{return 8;}
            if !alloc::free(p2){return 9;}
        }else{return 10;}
        alloc::trim();
        match alloc::stats(){(mapped,live,blocks,arenas)=>{if mapped!=0usize||live!=0usize||blocks!=0usize||arenas!=0usize{return 11;}}}
    }
    return 42;
}"#,42,b"");
    }
    #[test]
    fn reuse_split_coalesce_and_invalid_free(){
        both(r#"
import std::alloc;
fn main()->i32{
    unsafe{
        let a=alloc::alloc(128usize);
        let b=alloc::alloc(128usize);
        let c=alloc::alloc(128usize);
        if a!=null {if b!=null{if c!=null{
            a[0]=1u8;b[0]=2u8;c[0]=3u8;
            if alloc::free(&mut a[1] as *mut u8){return 1;}
            if !alloc::free(a)||alloc::free(a){return 2;}
            if !alloc::free(b){return 3;}
            let joined=alloc::alloc(256usize);
            if joined!=null{
                if (joined as usize)!=(a as usize)||c[0]!=3u8{return 4;}
                if !alloc::free(joined)||!alloc::free(c){return 5;}
                match alloc::stats(){(mapped,live,blocks,arenas)=>{
                    if mapped!=65536usize||live!=0usize||blocks!=0usize||arenas!=1usize{return 6;}
                }}
                if alloc::trim()!=65536usize{return 7;}
                return 42;
            }
        }}}
    }
    return 8;
}"#,42,b"");
    }
    #[test]
    fn realloc_preserves_data_alignment_and_failure_atomicity(){
        both(include_str!("../examples/alloc.flint"),42,b"");
        both(r#"
import std::alloc;
import std::mem;
fn main()->i32{
    unsafe{
        let first=alloc::alloc_aligned(32usize,128usize);
        let blocker=alloc::alloc(32usize);
        if first!=null {if blocker!=null{
            first[0]=17u8;first[31]=42u8;blocker[0]=91u8;
            if alloc::realloc(first,~0usize)!=null||first[31]!=42u8{return 1;}
            let bigger=alloc::realloc(first,80000usize);
            if bigger!=null{
                if !mem::is_aligned(bigger as usize,128usize)||bigger[0]!=17u8||bigger[31]!=42u8||blocker[0]!=91u8{return 2;}
                if alloc::requested_size(bigger)!=80000usize{return 3;}
                let smaller=alloc::realloc(bigger,16usize);
                if smaller!=null{
                    if smaller!=bigger||smaller[0]!=17u8||alloc::requested_size(smaller)!=16usize{return 4;}
                    if alloc::realloc(smaller,0usize)!=null||!alloc::free(blocker){return 5;}
                    let fresh=alloc::realloc(null,8usize);
                    if fresh!=null{if !alloc::free(fresh){return 6;}}else{return 7;}
                    alloc::trim();
                    match alloc::stats(){(mapped,live,blocks,arenas)=>{if mapped!=0usize||live!=0usize||blocks!=0usize||arenas!=0usize{return 8;}}}
                    return 42;
                }
            }
        }}
    }
    return 9;
}"#,42,b"");
    }
    #[test]
    fn grows_in_place_and_returns_large_arenas(){
        both(r#"
import std::alloc;
fn main()->i32{
    unsafe{
        let a=alloc::alloc(32usize);
        let b=alloc::alloc(4096usize);
        if a!=null{if b!=null{
            a[31]=42u8;
            if !alloc::free(b){return 1;}
            let grown=alloc::realloc(a,3000usize);
            if grown!=null{
                if grown!=a||grown[31]!=42u8{return 2;}
                let large=alloc::alloc(200000usize);
                if large!=null {
                    large[199999]=7u8;
                    match alloc::stats(){(mapped,live,blocks,arenas)=>{if mapped<=200000usize||live!=203000usize||blocks!=2usize||arenas!=2usize{return 3;}}}
                    if !alloc::free(large){return 4;}
                    match alloc::stats(){(mapped,live,blocks,arenas)=>{if mapped!=65536usize||live!=3000usize||blocks!=1usize||arenas!=1usize{return 5;}}}
                    if !alloc::free(grown){return 6;}
                    if alloc::trim()!=65536usize{return 7;}
                    return 42;
                }
            }
        }}
    }
    return 8;
}"#,42,b"");
    }
    #[test]
    fn many_live_blocks_patterns_and_arena_cache_bound(){
        both(r#"
import std::alloc;
fn main()->i32{
    let mut slots:[?*mut u8;96]=[null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null,null];
    unsafe{
        let mut i:usize=0;
        while i<96usize{
            let p=alloc::alloc_zeroed(1024usize+i);
            if p!=null{
                if p[1023usize+i]!=0u8{return 1;}
                p[0]=i as u8;p[1023usize+i]= (i as u8)^0xaau8;
                slots[i]=p;
            }else{return 2;}
            i+=1usize;
        }
        i=0usize;
        while i<96usize{
            let p=slots[i];
            if p!=null{if p[0]!=(i as u8)||p[1023usize+i]!=((i as u8)^0xaau8){return 3;}}else{return 4;}
            i+=1usize;
        }
        i=0usize;
        while i<96usize{
            if !alloc::free(slots[i]){return 5;}
            i+=2usize;
        }
        i=1usize;
        while i<96usize{
            if !alloc::free(slots[i]){return 6;}
            i+=2usize;
        }
        match alloc::stats(){(mapped,live,blocks,arenas)=>{if mapped!=65536usize||live!=0usize||blocks!=0usize||arenas!=1usize{return 7;}}}
        alloc::trim();
    }
    return 42;
}"#,42,b"");
    }
    #[test]
    fn manual_archive_link(){
        let t=Temp::new();let rt=write_linux_runtime_objects(&t.0).unwrap();
        let obj=t.0.join("main.o");let bin=t.0.join("program");
        write_artifact(&code(include_str!("../examples/alloc.flint"),OptimizationLevel::O2,true),ArtifactKind::Object,&obj).unwrap();
        let result=Command::new("ld").args(["-m","elf_x86_64","-static","--fatal-warnings","-e","_start","-o"]).arg(&bin).arg(rt.crt0).arg(rt.runtime).arg(obj).arg(rt.alloc).arg(rt.sys).arg(rt.mem).output().unwrap();
        assert!(result.status.success(),"{}",String::from_utf8_lossy(&result.stderr));
        assert_eq!(Command::new(bin).status().unwrap().code(),Some(42));
    }
}
