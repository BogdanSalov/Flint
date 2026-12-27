use flint::{build_ir,check,optimize,OptimizationLevel,OptimizationOptions};
use flint::backend::{runtime::compile_str,x86_64::{emit_assembly,X86Options}};
use flint::stdlib::{STR_API,STR_SOURCE,LINUX_ALLOC_API,MEM_API};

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
fn public_interface_matches_implementation(){
    let api=ir(STR_API);
    let implementation=ir(&format!("{STR_SOURCE}\n{LINUX_ALLOC_API}\n{MEM_API}"));
    assert_eq!(api.functions.len(),41);
    for decl in &api.functions{
        let actual=implementation.functions.iter().find(|f|f.name==decl.name).unwrap();
        assert_eq!(actual.signature.params.iter().map(ToString::to_string).collect::<Vec<_>>(),decl.signature.params.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert_eq!(actual.signature.result.to_string(),decl.signature.result.to_string());
        assert_eq!(actual.signature.is_unsafe,decl.signature.is_unsafe);
        assert!(actual.body.is_some());
    }
    assert!(!compile_str().unwrap().contains("syscall\n"));
}
#[test]
fn contextual_str_and_opaque_owner(){
    for s in [
        "import std::str; fn f(s:str)->usize{return str::len(s);}",
        "import std::str as strings; fn f(s:str)->usize{return strings::len(s);}",
        "import std as s; fn f(t:str)->usize{return s::str::len(t);}",
        "import std::str::len; fn f(s:str)->usize{return len(s);}",
        "import std::str; unsafe fn f()->?*mut str::String{return str::new();}",
        "fn f(s:str)->usize{return std::str::len(s);}",
    ]{
        let result=check(s);assert!(result.is_ok(),"{s}: {:?} {:?}",result.syntax.diagnostics,result.semantic.diagnostics);
    }
    assert!(!check("import std::str; fn f()->?*mut str::String{return str::new();}").is_ok());
    assert!(!check("import std::str; unsafe fn f(s:*mut str::String)->usize{return s.length;}").is_ok());
    assert!(!check("fn f(str:u32)->u32{return str;}").is_ok());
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
            let p=std::env::temp_dir().join(format!("flint-str-test-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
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
    fn lengths_scalars_and_checked_slices(){
        both(r#"
import std::str;
fn main()->i32{
    let t:str="Aї€😀";
    if str::len(t)!=10usize||str::char_count(t)!=4usize||str::is_ascii(t)||!str::is_empty(""){return 1;}
    if str::is_char_boundary(t,2usize)||!str::is_char_boundary(t,3usize)||!str::is_char_boundary(t,10usize)||str::is_char_boundary(t,11usize){return 2;}
    match str::char_at(t,1usize){(ok,v)=>{if !ok||v!=0x457u32{return 3;}}}
    match str::char_at(t,3usize){(ok,v)=>{if !ok||v!=0x1f600u32{return 4;}}}
    match str::char_at(t,4usize){(ok,v)=>{if ok{return 5;}}}
    match str::slice(t,1usize,6usize){(ok,v)=>{if !ok||v!="ї€"{return 6;}}}
    match str::slice(t,2usize,6usize){(ok,v)=>{if ok||v!=""{return 7;}}}
    match str::slice(t,10usize,10usize){(ok,v)=>{if !ok||v!=""{return 8;}}}
    return 42;
}"#,42,b"");
    }
    #[test]
    fn validates_utf8_without_overread(){
        both(r#"
import std::str;
fn main()->i32{
    let valid:[u8;4]=[0xf0,0x9f,0x98,0x80];
    let overlong:[u8;3]=[0xe0,0x80,0x80];
    let surrogate:[u8;3]=[0xed,0xa0,0x80];
    let too_high:[u8;4]=[0xf4,0x90,0x80,0x80];
    let invalid:[u8;2]=[0xc2,0x41];
    let zero:[u8;3]=[65,0,66];
    unsafe{
        if !str::validate_utf8(&valid[0] as *const u8,4usize){return 1;}
        if str::validate_utf8(&valid[0] as *const u8,3usize)||str::validate_utf8(&overlong[0] as *const u8,3usize)||str::validate_utf8(&surrogate[0] as *const u8,3usize)||str::validate_utf8(&too_high[0] as *const u8,4usize)||str::validate_utf8(&invalid[0] as *const u8,2usize){return 2;}
        match str::from_utf8(&valid[0] as *const u8,4usize){(ok,v)=>{if !ok||v!="😀"{return 3;}}}
        match str::from_utf8(&invalid[0] as *const u8,2usize){(ok,v)=>{if ok||v!=""{return 4;}}}
        match str::from_utf8(&zero[0] as *const u8,3usize){(ok,v)=>{
            if !ok||str::len(v)!=3usize||str::char_count(v)!=3usize{return 5;}
            match str::byte_at(v,1usize){(yes,b)=>{if !yes||b!=0u8{return 6;}}}
        }}
    }
    return 42;
}"#,42,b"");
    }
    #[test]
    fn search_compare_and_trim(){
        both(r#"
import std::str;
fn main()->i32{
    let s:str="їabcї";
    if !str::starts_with(s,"ї")||!str::ends_with(s,"ї")||!str::contains(s,"abc")||str::contains(s,"z"){return 1;}
    if str::compare("ab","abc")!=-1||str::compare("b","a")!=1||!str::equal("ї","ї"){return 2;}
    match str::find(s,"ї"){(ok,i)=>{if !ok||i!=0usize{return 3;}}}
    match str::rfind(s,"ї"){(ok,i)=>{if !ok||i!=5usize{return 4;}}}
    match str::find("",""){(ok,i)=>{if !ok||i!=0usize{return 5;}}}
    match str::rfind(s,""){(ok,i)=>{if !ok||i!=7usize{return 6;}}}
    if str::trim_ascii(" \tї\n ")!="ї"||str::trim_ascii("  ")!=""{return 7;}
    return 42;
}"#,42,b"");
    }
    #[test]
    fn owner_growth_self_append_utf8_and_destroy(){
        both(r#"
import std::str;
import std::alloc;
fn main()->i32{
    unsafe{
        let s=str::from_str("abcdefghijklmnop");
        if s!=null{
            let before=str::as_str(s);
            if !str::push_str(s,before){return 1;}
            if str::as_str(s)!="abcdefghijklmnopabcdefghijklmnop"||str::capacity(s)<32usize{return 2;}
            if !str::push_codepoint(s,0x1f600u32)||!str::push_char(s,'ї')||str::push_codepoint(s,0xd800u32){return 3;}
            if str::string_len(s)!=38usize||str::char_count(str::as_str(s))!=34usize{return 4;}
            if str::truncate(s,33usize)||!str::truncate(s,32usize){return 5;}
            if str::reserve(s,~0usize)||str::string_len(s)!=32usize{return 6;}
            str::make_ascii_uppercase(s);
            if str::as_str(s)!="ABCDEFGHIJKLMNOPABCDEFGHIJKLMNOP"{return 7;}
            let copy=str::clone(s);
            if copy!=null{
                str::clear(s);
                if !str::is_empty(str::as_str(s))||str::string_len(copy)!=32usize{return 8;}
                str::make_ascii_lowercase(copy);
                if str::as_str(copy)!="abcdefghijklmnopabcdefghijklmnop"{return 9;}
                str::destroy(copy);
            }else{return 10;}
            str::destroy(s);
            alloc::trim();
            match alloc::stats(){(mapped,live,blocks,arenas)=>{if blocks!=0usize||live!=0usize||mapped!=0usize{return 11;}}}
            return 42;
        }
    }
    return 12;
}"#,42,b"");
    }
    #[test]
    fn decimal_limits_and_round_trip(){
        both(r#"
import std::str;
fn main()->i32{
    match str::parse_u64("18446744073709551615"){(ok,v)=>{if !ok||v!=~0u64{return 1;}}}
    match str::parse_u64("18446744073709551616"){(ok,v)=>{if ok{return 2;}}}
    match str::parse_i64("-9223372036854775808"){(ok,v)=>{if !ok||v!=-9223372036854775808i64{return 3;}}}
    match str::parse_i64("+9223372036854775807"){(ok,v)=>{if !ok||v!=9223372036854775807i64{return 4;}}}
    match str::parse_i64("9223372036854775808"){(ok,v)=>{if ok{return 5;}}}
    match str::parse_i64("-"){(ok,v)=>{if ok{return 6;}}}
    match str::parse_u64("1a"){(ok,v)=>{if ok{return 7;}}}
    unsafe{
        let u=str::format_u64(~0u64);
        if u!=null{if str::as_str(u)!="18446744073709551615"{return 8;}str::destroy(u);}else{return 9;}
        let s=str::format_i64(-9223372036854775808i64);
        if s!=null{if str::as_str(s)!="-9223372036854775808"{return 10;}str::destroy(s);}else{return 11;}
        let z=str::format_u64(0u64);
        if z!=null{if str::as_str(z)!="0"{return 12;}str::destroy(z);}else{return 13;}
    }
    return 42;
}"#,42,b"");
    }
    #[test]
    fn console_and_archive_link(){
        both(include_str!("../examples/write_str.flint"),0,"Привіт, Flint!\n".as_bytes());
        both(include_str!("../examples/string.flint"),0,"Привіт, Flint!\n".as_bytes());
        let t=Temp::new();let rt=write_linux_runtime_objects(&t.0).unwrap();
        let obj=t.0.join("main.o");let bin=t.0.join("program");
        write_artifact(&code(include_str!("../examples/string.flint"),OptimizationLevel::O2,true),ArtifactKind::Object,&obj).unwrap();
        let result=Command::new("ld").args(["-m","elf_x86_64","-static","--fatal-warnings","-e","_start","-o"]).arg(&bin).arg(rt.crt0).arg(rt.runtime).arg(obj).arg(rt.strings).arg(rt.alloc).arg(rt.sys).arg(rt.mem).output().unwrap();
        assert!(result.status.success(),"{}",String::from_utf8_lossy(&result.stderr));
        let output=Command::new(bin).output().unwrap();
        assert_eq!(output.status.code(),Some(0));
        assert_eq!(output.stdout,"Привіт, Flint!\n".as_bytes());
    }
}
