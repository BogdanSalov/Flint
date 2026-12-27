//! Assemble/link using local toolchain executables, never a shell command.
use super::{BackendDiagnostic,BackendErrorKind,Result,runtime::{compile_linux_runtime,compile_linux_sys,compile_mem,compile_linux_alloc,compile_str,compile_io}};
use std::{fs,path::{Path,PathBuf},process::Command,sync::{OnceLock,atomic::{AtomicU64,Ordering}}};

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum ArtifactKind{
    Assembly,Object,
    /// Link with Flint's bundled standard-library startup.
    LinuxExecutable,
    /// Link an object providing its own _start.
    RawLinuxExecutable,
    HostedExecutable,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct RuntimeObjects{pub crt0:PathBuf,pub runtime:PathBuf,pub sys:PathBuf,pub mem:PathBuf,pub alloc:PathBuf,pub strings:PathBuf,pub io:PathBuf}

static NEXT:AtomicU64=AtomicU64::new(0);
struct Temp(PathBuf);
impl Temp{
    fn new()->Result<Self>{
        for _ in 0..128{
            let p=std::env::temp_dir().join(format!("flint-build-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
            match fs::create_dir(&p){Ok(())=>return Ok(Self(p)),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,Err(e)=>return Err(io(e))}
        }Err(BackendDiagnostic::new(BackendErrorKind::Io,"unable to create unique temporary build directory"))
    }
}
impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
fn io(e:std::io::Error)->BackendDiagnostic{BackendDiagnostic::new(BackendErrorKind::Io,e.to_string())}
fn tool(command:&mut Command)->Result<()>{
    let name=command.get_program().to_string_lossy().into_owned();
    let output=command.output().map_err(|e|BackendDiagnostic::new(BackendErrorKind::Tool,format!("could not run {name}: {e}")))?;
    if !output.status.success(){return Err(BackendDiagnostic::new(BackendErrorKind::Tool,format!("{name} {}:\n{}",output.status,String::from_utf8_lossy(&output.stderr))));}
    Ok(())
}
fn assemble(temp:&Temp,name:&str,assembly:&str)->Result<PathBuf>{
    let source=temp.0.join(format!("{name}.s"));
    let object=temp.0.join(format!("{name}.o"));
    fs::write(&source,assembly).map_err(io)?;
    tool(Command::new("as").arg("--64").arg("-o").arg(&object).arg(&source))?;
    Ok(object)
}
fn archive_in(temp:&Temp,name:&str,code:&str)->Result<PathBuf>{
    let object=assemble(temp,name,code)?;
    let archive=temp.0.join(format!("libflint_{name}.a"));
    tool(Command::new("ar").args(["crs"]).arg(&archive).arg(&object))?;
    Ok(archive)
}
fn sys_archive_in(temp:&Temp)->Result<PathBuf>{
    static CODE:OnceLock<Result<String>>=OnceLock::new();
    let code=CODE.get_or_init(compile_linux_sys).as_ref().map_err(Clone::clone)?;
    archive_in(temp,"sys",code)
}
fn mem_archive_in(temp:&Temp)->Result<PathBuf>{
    static CODE:OnceLock<Result<String>>=OnceLock::new();
    let code=CODE.get_or_init(compile_mem).as_ref().map_err(Clone::clone)?;
    archive_in(temp,"mem",code)
}
fn alloc_archive_in(temp:&Temp)->Result<PathBuf>{
    static CODE:OnceLock<Result<String>>=OnceLock::new();
    let code=CODE.get_or_init(compile_linux_alloc).as_ref().map_err(Clone::clone)?;
    archive_in(temp,"alloc",code)
}
fn str_archive_in(temp:&Temp)->Result<PathBuf>{
    static CODE:OnceLock<Result<String>>=OnceLock::new();
    let code=CODE.get_or_init(compile_str).as_ref().map_err(Clone::clone)?;
    archive_in(temp,"str",code)
}
fn io_archive_in(temp:&Temp)->Result<PathBuf>{
    static CODE:OnceLock<Result<String>>=OnceLock::new();
    let code=CODE.get_or_init(compile_io).as_ref().map_err(Clone::clone)?;
    archive_in(temp,"io",code)
}
fn runtime_objects_in(temp:&Temp)->Result<RuntimeObjects>{
    let assembly=compile_linux_runtime()?;
    Ok(RuntimeObjects{crt0:assemble(temp,"crt0",assembly.crt0)?,runtime:assemble(temp,"runtime",&assembly.runtime)?,sys:sys_archive_in(temp)?,mem:mem_archive_in(temp)?,alloc:alloc_archive_in(temp)?,strings:str_archive_in(temp)?,io:io_archive_in(temp)?})
}
/// Build independently linkable startup objects with no C compiler or libc.
pub fn write_linux_runtime_objects(directory:&Path)->Result<RuntimeObjects>{
    let temp=Temp::new()?;
    let objects=runtime_objects_in(&temp)?;
    fs::create_dir_all(directory).map_err(io)?;
    let output=RuntimeObjects{crt0:directory.join("crt0.o"),runtime:directory.join("runtime.o"),sys:directory.join("libflint_sys.a"),mem:directory.join("libflint_mem.a"),alloc:directory.join("libflint_alloc.a"),strings:directory.join("libflint_str.a"),io:directory.join("libflint_io.a")};
    fs::copy(objects.crt0,&output.crt0).map_err(io)?;
    fs::copy(objects.runtime,&output.runtime).map_err(io)?;
    fs::copy(objects.sys,&output.sys).map_err(io)?;
    fs::copy(objects.mem,&output.mem).map_err(io)?;
    fs::copy(objects.alloc,&output.alloc).map_err(io)?;
    fs::copy(objects.strings,&output.strings).map_err(io)?;
    fs::copy(objects.io,&output.io).map_err(io)?;
    Ok(output)
}
/// Convert emitted GNU assembly to an artifact with local GNU binutils
/// (and optionally the system C linker driver for explicit hosted builds).
pub fn write_artifact(assembly:&str,kind:ArtifactKind,path:&Path)->Result<()>{
    if kind==ArtifactKind::Assembly{return fs::write(path,assembly).map_err(io);}
    let temp=Temp::new()?;
    let object=assemble(&temp,"unit",assembly)?;
    let bin=temp.0.join("program");
    let output=match kind{
        ArtifactKind::Object=>&object,
        ArtifactKind::LinuxExecutable|ArtifactKind::RawLinuxExecutable=>{
            let mut ld=Command::new("ld");
            ld.args(["-m","elf_x86_64","-static","--fatal-warnings","-e","_start","-o"]).arg(&bin);
            if kind==ArtifactKind::LinuxExecutable{
                let runtime=runtime_objects_in(&temp)?;
                ld.arg(runtime.crt0).arg(runtime.runtime).arg(&object).arg(runtime.io).arg(runtime.strings).arg(runtime.alloc).arg(runtime.sys).arg(runtime.mem);
            }else{ld.arg(&object);}
            tool(&mut ld)?;
            &bin
        }
        ArtifactKind::HostedExecutable=>{
            tool(Command::new("cc").args(["-m64","-no-pie","-o"]).arg(&bin).arg(&object).arg(io_archive_in(&temp)?).arg(str_archive_in(&temp)?).arg(alloc_archive_in(&temp)?).arg(sys_archive_in(&temp)?).arg(mem_archive_in(&temp)?))?;&bin
        }
        ArtifactKind::Assembly=>unreachable!(),
    };
    fs::copy(output,path).map_err(io)?;Ok(())
}
