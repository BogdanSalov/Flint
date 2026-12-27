use flint::{build_ir,check,optimize,OptimizationOptions,OptimizationLevel};
use flint::backend::{runtime::compile_mem,x86_64::{emit_assembly,X86Options}};
use flint::stdlib::{MEM_API,MEM_SOURCE};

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
fn complete_interface_and_volatile_effects(){
    let api=ir(MEM_API);let implementation=ir(MEM_SOURCE);
    for decl in &api.functions{
        let actual=implementation.functions.iter().find(|f|f.name==decl.name).unwrap();
        assert_eq!(actual.signature,decl.signature);
        assert!(actual.body.is_some()&&actual.foreign_abi.is_none());
    }
    assert_eq!(api.functions.len(),38);
    assert_eq!(implementation.functions.iter().filter(|f|f.visibility==flint::ast::Visibility::Public).count(),38);
    let optimized=optimize(&implementation,OptimizationOptions::default()).unwrap().module;
    let zero=optimized.functions.iter().find(|f|f.name=="std::mem::zero_volatile").unwrap();
    assert!(zero.body.as_ref().unwrap().blocks.iter().flat_map(|b|&b.instructions).any(|i|matches!(i.kind,flint::ir::Inst::Store{volatile:true,..})));
    for bits in [8,16,32,64]{
        let f=optimized.functions.iter().find(|f|f.name==format!("std::mem::read_volatile_u{bits}")).unwrap();
        assert!(f.body.as_ref().unwrap().blocks.iter().flat_map(|b|&b.instructions).any(|i|matches!(i.kind,flint::ir::Inst::Load{volatile:true,..})));
    }
    let asm=compile_mem().unwrap();
    assert!(!asm.contains("syscall"));
    assert!(!asm.contains(".extern "));
}

#[test]
fn imports_and_pointer_contracts(){
    for s in [
        "import std::mem; fn f()->bool{return mem::is_aligned(8usize,4usize);}",
        "import std::mem::is_power_of_two as power; fn f()->bool{return power(8usize);}",
        "import std as s; fn f()->bool{return s::mem::is_aligned(8usize,4usize)&&s::sys::getpid()>0isize;}",
        "import std::mem; import std::sys; fn f()->bool{return mem::is_aligned(8usize,4usize)&&sys::getpid()>0isize;}",
        "fn f()->bool{return std::mem::is_power_of_two(8usize);}",
    ]{let r=check(s);assert!(r.is_ok(),"{s}: {:?}",r.semantic.diagnostics);}
    assert!(flint::check_with_options("import std::mem; fn f()->bool{return mem::is_aligned(4usize,4usize);}",flint::SemanticOptions{pointer_bits:32}).is_ok());
    assert!(!check("import std::mem; fn f(p:*mut u8)->void{mem::zero(p,1usize);}").is_ok());
    assert!(!check("import std::mem; unsafe fn f()->void{mem::zero(null,0usize);}").is_ok());
    assert!(!check("import std::mem; unsafe fn f(p:*const u8)->u8{let x=mem::find_byte(p,1u8,1usize);return *x;}").is_ok());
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
            let p=std::env::temp_dir().join(format!("flint-mem-test-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
            match fs::create_dir(&p){Ok(())=>return Self(p),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>{},Err(e)=>panic!("{e}")}
        }}
    }
    impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn both(source:&str,expected:i32){
        for level in [OptimizationLevel::O0,OptimizationLevel::O2]{
            let t=Temp::new();let bin=t.0.join("program");
            write_artifact(&code(source,level,true),ArtifactKind::LinuxExecutable,&bin).unwrap();
            let status=Command::new(&bin).current_dir(&t.0).status().unwrap();
            assert_eq!(status.code(),Some(expected),"{level:?}: {source}");
            let nm=Command::new("nm").arg("-u").arg(&bin).output().unwrap();
            assert!(nm.status.success()&&nm.stdout.is_empty());
        }
    }
    #[test]
    fn arithmetic_alignment_and_limits(){
        both(r#"
import std::mem;
fn main()->i32{
    let max=~0usize;
    if mem::is_power_of_two(0usize)||mem::is_power_of_two(3usize)||!mem::is_power_of_two(1usize)||!mem::is_power_of_two(1usize<<63usize){return 1;}
    if mem::is_aligned(0usize,0usize)||mem::is_aligned(8usize,3usize)||!mem::is_aligned(16usize,8usize){return 2;}
    match mem::checked_add(max,1usize){(ok,v)=>{if ok||v!=0usize{return 3;}}}
    match mem::checked_add(max,0usize){(ok,v)=>{if !ok||v!=max{return 4;}}}
    match mem::checked_mul(max,2usize){(ok,v)=>{if ok||v!=0usize{return 5;}}}
    match mem::checked_mul(max,0usize){(ok,v)=>{if !ok||v!=0usize{return 6;}}}
    match mem::align_up(65usize,64usize){(ok,v)=>{if !ok||v!=128usize{return 7;}}}
    match mem::align_down(65usize,64usize){(ok,v)=>{if !ok||v!=64usize{return 8;}}}
    match mem::align_up(max,8usize){(ok,v)=>{if ok||v!=0usize{return 9;}}}
    match mem::align_up(max,1usize){(ok,v)=>{if !ok||v!=max{return 10;}}}
    match mem::align_down(17usize,3usize){(ok,v)=>{if ok||v!=0usize{return 11;}}}
    match mem::array_size(3usize,9usize,8usize){(ok,v)=>{if !ok||v!=48usize{return 12;}}}
    match mem::array_size(max,8usize,8usize){(ok,v)=>{if ok||v!=0usize{return 13;}}}
    if mem::ranges_overlap(0usize,8usize,8usize,1usize)||!mem::ranges_overlap(8usize,2usize,7usize,2usize)||mem::ranges_overlap(max,0usize,max,1usize){return 14;}
    return 42;
}"#,42);
    }
    #[test]
    fn aligned_words_and_unaligned_tails(){
        both(include_str!("../examples/mem.flint"),42);
        both(r#"
import std::mem;
fn main()->i32{
    let source:[u64;3]=[0x0102030405060708u64,0x1112131415161718u64,0x2122232425262728u64];
    let mut target:[u64;3]=[~0u64,~0u64,~0u64];
    unsafe{
        let dst=&mut target[0] as *mut u8;
        let src=&source[0] as *const u8;
        mem::copy_nonoverlapping(dst,src,17usize);
        if target[0]!=source[0]||target[1]!=source[1]||target[2]!=0xffffffffffffff28u64{return 1;}
        mem::fill(dst,0xABu8,17usize);
        if target[0]!=0xababababababababu64||target[1]!=0xababababababababu64||target[2]!=0xffffffffffffffabu64{return 2;}
        mem::zero(&mut dst[1] as *mut u8,15usize);
        if target[0]!=0xabu64||target[1]!=0u64{return 3;}
        mem::zero_volatile(dst,24usize);
        if target[0]!=0u64||target[1]!=0u64||target[2]!=0u64{return 4;}
        mem::fill(dst,99u8,0usize);
        if target[0]!=0u64{return 5;}
    }
    return 42;
}"#,42);
    }
    #[test]
    fn overlapping_moves_exhaustive_small_ranges(){
        both(r#"
import std::mem;
fn main()->i32{
    let mut src:usize=0;
    while src<8usize{
        let mut dst:usize=0;
        while dst<8usize{
            let mut n:usize=0;
            while n<=8usize{
                let original:[u8;16]=[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15];
                let mut actual:[u8;16]=original;
                unsafe { mem::move_bytes(&mut actual[dst] as *mut u8,&actual[src] as *const u8,n); }
                let mut i:usize=0;
                while i<16usize{
                    if i>=dst && i-dst<n{
                        if actual[i]!=original[src+i-dst]{return 1;}
                    }else{if actual[i]!=original[i]{return 2;}}
                    i+=1usize;
                }
                n+=1usize;
            }
            dst+=1usize;
        }
        src+=1usize;
    }
    return 42;
}"#,42);
    }
    #[test]
    fn compare_find_count_and_swap(){
        both(r#"
import std::mem;
fn main()->i32{
    let mut a:[u8;4]=[7,255,7,9];
    let mut b:[u8;4]=[7,2,7,9];
    unsafe{
        let pa=&mut a[0] as *mut u8;
        let pb=&mut b[0] as *mut u8;
        if mem::compare(pa,pb,4usize)!=1||mem::compare(pb,pa,4usize)!=-1||!mem::equal(pa,pb,1usize){return 1;}
        if mem::count_byte(pa,7u8,4usize)!=2usize{return 2;}
        let found=mem::find_byte(pa,255u8,4usize);
        if found!=null{if *found!=255u8||(found as usize)!=(pa as usize)+1usize{return 3;}}else{return 4;}
        if mem::find_byte(pa,0u8,4usize)!=null||mem::find_byte(pa,7u8,0usize)!=null{return 5;}
        mem::swap_nonoverlapping(pa,pb,4usize);
        if a[1]!=2u8||b[1]!=255u8{return 6;}
        if !mem::equal(pa,pb,0usize){return 7;}
    }
    return 42;
}"#,42);
    }
    #[test]
    fn unaligned_endian_and_volatile(){
        both(r#"
import std::mem;
fn main()->i32{
    let mut bytes:[u8;10]=[99,0,0,0,0,0,0,0,0,99];
    let mut x:u8=0;let mut y:u16=0;let mut z:u32=0;let mut w:u64=0;
    unsafe{
        let p=&mut bytes[1] as *mut u8;
        mem::write_u64_le(p,0x1122334455667788u64);
        if mem::read_u64_le(p)!=0x1122334455667788u64||mem::read_u64_be(p)!=0x8877665544332211u64{return 1;}
        mem::write_u64_be(p,0x1122334455667788u64);
        if mem::read_u64_be(p)!=0x1122334455667788u64||bytes[1]!=0x11u8||bytes[8]!=0x88u8{return 2;}
        mem::write_u32_le(p,0xabcdef12u32);
        if mem::read_u32_le(p)!=0xabcdef12u32||mem::read_u32_be(p)!=0x12efcdabu32{return 3;}
        mem::write_u32_be(p,0xabcdef12u32);
        if mem::read_u32_be(p)!=0xabcdef12u32{return 4;}
        mem::write_u16_le(p,0xab12u16);
        if mem::read_u16_le(p)!=0xab12u16||mem::read_u16_be(p)!=0x12abu16{return 5;}
        mem::write_u16_be(p,0xab12u16);
        if mem::read_u16_be(p)!=0xab12u16||bytes[0]!=99u8||bytes[9]!=99u8{return 6;}
        mem::write_volatile_u8(&mut x as *mut u8,42u8);
        mem::write_volatile_u16(&mut y as *mut u16,0xab12u16);
        mem::write_volatile_u32(&mut z as *mut u32,0xabcdef12u32);
        mem::write_volatile_u64(&mut w as *mut u64,0x1122334455667788u64);
        if mem::read_volatile_u8(&x as *const u8)!=42u8||mem::read_volatile_u16(&y as *const u16)!=0xab12u16||mem::read_volatile_u32(&z as *const u32)!=0xabcdef12u32||mem::read_volatile_u64(&w as *const u64)!=0x1122334455667788u64{return 7;}
    }
    return 42;
}"#,42);
    }
    #[test]
    fn no_access_beyond_guarded_boundary(){
        both(r#"
import std::sys;
import std::mem;
fn main()->i32{
    unsafe{
        let raw=sys::mmap(null,8192usize,sys::PROT_READ|sys::PROT_WRITE,sys::MAP_PRIVATE|sys::MAP_ANONYMOUS,-1,0i64);
        if sys::is_error(raw){return 1;}
        let p=raw as ?*mut u8;
        if p!=null{
            if sys::mprotect(&mut p[4096] as *mut u8,4096usize,sys::PROT_NONE)!=0isize{return 2;}
            let edge=&mut p[4079] as *mut u8;
            let mut buffer:[u8;17]=[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0];
            mem::fill(edge,42u8,17usize);
            mem::copy_nonoverlapping(&mut buffer[0] as *mut u8,edge,17usize);
            if buffer[16]!=42u8{return 3;}
            mem::zero(edge,17usize);
            mem::copy_nonoverlapping(edge,&buffer[0] as *const u8,17usize);
            if edge[16]!=42u8{return 4;}
            if sys::munmap(p,8192usize)!=0isize{return 5;}
            return 42;
        }
    }
    return 6;
}"#,42);
    }
    #[test]
    fn archive_links_without_sys(){
        let t=Temp::new();let rt=write_linux_runtime_objects(&t.0).unwrap();
        let obj=t.0.join("mem.o");let bin=t.0.join("program");
        write_artifact(&code(include_str!("../examples/mem.flint"),OptimizationLevel::O2,true),ArtifactKind::Object,&obj).unwrap();
        let link=Command::new("ld").args(["-m","elf_x86_64","-static","--fatal-warnings","-e","_start","-o"]).arg(&bin).arg(rt.crt0).arg(rt.runtime).arg(obj).arg(rt.mem).output().unwrap();
        assert!(link.status.success(),"{}",String::from_utf8_lossy(&link.stderr));
        assert_eq!(Command::new(bin).status().unwrap().code(),Some(42));
    }
}
