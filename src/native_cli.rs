use flint::{backend::{x86_64::{emit_assembly,X86Options,DataLayout},write_artifact,write_linux_runtime_objects,ArtifactKind},build_ir,optimize,OptimizationOptions,OptimizationLevel};
use std::{ffi::OsString,fs,path::PathBuf,process::ExitCode};
fn usage()->ExitCode{
    eprintln!("Usage: flint asm <source.flint> [-O0|-O1|-O2] [-o file.s] [--entry]\n       flint obj <source.flint> [-O0|-O1|-O2] [-o file.o] [--entry]\n       flint build <source.flint> [-O0|-O1|-O2] [-o program] [--hosted]\n       flint layout <source.flint>\n       flint runtime <directory>");
    ExitCode::from(2)
}
pub fn run(command:&str,source:Option<OsString>,mut args:impl Iterator<Item=OsString>)->ExitCode{
    let Some(source)=source.map(PathBuf::from) else{return usage()};
    if command=="runtime"{
        if args.next().is_some(){return usage();}
        return match write_linux_runtime_objects(&source){
            Ok(objects)=>{eprintln!("wrote {}\nwrote {}\nwrote {}\nwrote {}\nwrote {}\nwrote {}\nwrote {}",objects.crt0.display(),objects.runtime.display(),objects.sys.display(),objects.mem.display(),objects.alloc.display(),objects.strings.display(),objects.io.display());ExitCode::SUCCESS}
            Err(e)=>{eprintln!("{e}");ExitCode::FAILURE}
        };
    }
    let mut level=OptimizationLevel::O2;let mut output=None;let mut hosted=false;let mut entry=false;
    while let Some(arg)=args.next(){match arg.to_str(){
        Some("-O0") if command!="layout"=>level=OptimizationLevel::O0,
        Some("-O1") if command!="layout"=>level=OptimizationLevel::O1,
        Some("-O2") if command!="layout"=>level=OptimizationLevel::O2,
        Some("-o") if command!="layout"&&output.is_none()=>{output=args.next().map(PathBuf::from);if output.is_none(){return usage();}}
        Some("--entry") if matches!(command,"asm"|"obj")&&!entry=>entry=true,
        Some("--hosted") if command=="build"&&!hosted=>hosted=true,
        _=>return usage()
    }}
    let text=match fs::read_to_string(&source){Ok(t)=>t,Err(e)=>{eprintln!("{}: {e}",source.display());return ExitCode::from(2)}};
    let result=build_ir(&text);
    for e in &result.checked.syntax.lexical_diagnostics{eprintln!("{}:{e}",source.display());}
    for e in &result.checked.syntax.diagnostics{eprintln!("{}:{e}",source.display());}
    for e in &result.checked.semantic.diagnostics{eprintln!("{}:{e}",source.display());}
    for e in &result.diagnostics{eprintln!("{}:{e}",source.display());}
    let Some(module)=result.module else{return ExitCode::FAILURE};
    if command=="layout"{
        let mut dl=match DataLayout::new(&module){Ok(d)=>d,Err(e)=>{eprintln!("{e}");return ExitCode::FAILURE;}};
        for n in &module.nominals{
            match dl.nominal(n.symbol){
                Ok(l)=>{
                    println!("{}: size={} align={}",n.name,l.layout.size,l.layout.align);
                    let mut fields:Vec<_>=l.fields.iter().collect();fields.sort_by_key(|(id,_)|id.0);
                    for (id,offset) in fields{let name=result.checked.semantic.symbol(*id).map(|s|s.name.as_str()).unwrap_or("?");println!("  {name}: offset={offset}");}
                    if let Some(e)=l.enumeration{println!("  tag: size={} payload_offset={}",e.tag.size,e.payload_offset);for v in e.variants{println!("  variant #{} tag={} offsets={:?}",v.symbol.0,v.discriminant,v.payload.offsets);}}
                }
                Err(e)=>{eprintln!("{e}");return ExitCode::FAILURE;}
            }
        }return ExitCode::SUCCESS;
    }
    let optimized=match optimize(&module,OptimizationOptions{level,..Default::default()}){
        Ok(r)=>r,Err(es)=>{for e in es{eprintln!("{e}");}return ExitCode::FAILURE;}
    };
    if hosted{
        use flint::{SemanticType as T,PrimitiveType as P};
        let main=optimized.module.functions.iter().find(|f|f.name=="main"&&f.body.is_some());
        if !main.is_some_and(|f|f.signature.params.is_empty()&&*f.signature.result==T::Primitive(P::I32)&&!f.signature.variadic){
            eprintln!("Hosted linking requires fn main() -> i32");return ExitCode::FAILURE;
        }
    }
    let assembly=match emit_assembly(&optimized.module,X86Options{linux_start:entry||(command=="build"&&!hosted)}){
        Ok(a)=>a,Err(es)=>{for e in es{eprintln!("{}:{e}",source.display());}return ExitCode::FAILURE;}
    };
    if command=="asm"&&output.is_none(){print!("{assembly}");return ExitCode::SUCCESS;}
    let (kind,path)=match command{
        "asm"=>(ArtifactKind::Assembly,output.unwrap()),
        "obj"=>(ArtifactKind::Object,output.unwrap_or_else(||source.with_extension("o"))),
        "build"=>(if hosted{ArtifactKind::HostedExecutable}else{ArtifactKind::LinuxExecutable},output.unwrap_or_else(||source.with_extension("elf"))),
        _=>return usage(),
    };
    if path==source||fs::canonicalize(&path).ok().is_some_and(|p|Some(p)==fs::canonicalize(&source).ok()){
        eprintln!("refusing to overwrite source file");return ExitCode::from(2);
    }
    match write_artifact(&assembly,kind,&path){
        Ok(())=>{eprintln!("wrote {}",path.display());ExitCode::SUCCESS}
        Err(e)=>{eprintln!("{e}");ExitCode::FAILURE}
    }
}
