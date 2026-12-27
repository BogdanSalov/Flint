//! Assemble/link using local toolchain executables, never a shell command.
use super::{BackendDiagnostic,BackendErrorKind,Result};
use std::{fs,path::{Path,PathBuf},process::Command,sync::atomic::{AtomicU64,Ordering}};
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum ArtifactKind{Assembly,Object,LinuxExecutable,HostedExecutable}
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
/// Convert emitted GNU assembly to an artifact with the local GNU binutils
/// (and optionally the system C linker driver). Output is copied only after
/// successful assembly/linking; temporary files are removed automatically.
pub fn write_artifact(assembly:&str,kind:ArtifactKind,path:&Path)->Result<()>{
    if kind==ArtifactKind::Assembly{return fs::write(path,assembly).map_err(io);}
    let temp=Temp::new()?;let source=temp.0.join("unit.s");let object=temp.0.join("unit.o");let bin=temp.0.join("program");
    fs::write(&source,assembly).map_err(io)?;
    tool(Command::new("as").arg("--64").arg("-o").arg(&object).arg(&source))?;
    let output=match kind{
        ArtifactKind::Object=>&object,
        ArtifactKind::LinuxExecutable=>{
            tool(Command::new("ld").args(["-m","elf_x86_64","-static","--fatal-warnings","-e","_start","-o"]).arg(&bin).arg(&object))?;&bin
        }
        ArtifactKind::HostedExecutable=>{
            tool(Command::new("cc").args(["-m64","-no-pie","-o"]).arg(&bin).arg(&object))?;&bin
        }
        ArtifactKind::Assembly=>unreachable!(),
    };
    fs::copy(output,path).map_err(io)?;Ok(())
}
