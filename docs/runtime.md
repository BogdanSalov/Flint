# Minimal Flint standard-library startup (v0.8)

Target: static Linux x86-64 ELF, SysV AMD64. The compiler is written in Rust,
but the runtime embedded in the resulting executable has no Rust runtime,
C runtime, libc, dynamic loader or C compiler dependency. GNU binutils
(`as`, `ld` and `ar`) currently perform object assembly and ELF linking.

## Startup sequence

1. The Linux kernel maps the static ELF, including zero-filled static storage,
   and transfers control to `_start` in
   [crt0.s](../stdlib/rt/linux/x86_64/crt0.s).
2. The assembly entry clears the frame pointer and direction flag, obtains
   `argc`, `argv`, `envp` and `auxv` from the initial stack, and aligns
   the stack for a native call.
3. [start.flint](../stdlib/rt/linux/x86_64/start.flint) stores the process
   context in private static variables and invokes the compiler-emitted
   `__flint_rt_main` adapter. The compiler builds this unit as ordinary
   Flint source, without generating an entry adapter for the runtime itself.
4. The adapter calls/jumps to the application main. A void main maps to exit
   status zero; i32/u32 results supply the exit status directly.
5. `__flint_rt_exit` issues Linux x86-64 `exit_group` (231). Startup and exit
   guard against unexpected returns with `ud2`.

## Entry contracts

Any one of these signatures is valid:

```flint
fn main() -> i32 { return 42; }
fn main(argc: usize, argv: *const ?*const u8) -> u32 { return 42; }
fn main(argc: usize, argv: *const ?*const u8,
        envp: *const ?*const u8) -> void {}
```

Each parameter set supports i32, u32 or void returns. The outer pointer is
non-null; individual entries may be null (the kernel-provided terminators).
The argument/environment strings are raw NUL-terminated bytes, not necessarily
UTF-8 and not Flint `str` descriptors. Their memory is owned by the process's
initial stack, not by a Flint allocator. Linux reports the low eight bits of
the exit status to the parent process.

## Initial runtime ABI

The declarations in [api.flint](../stdlib/rt/linux/x86_64/api.flint) can be
included directly in an application source until a standard-library module
loader exists.

| Symbol | Result / purpose |
| --- | --- |
| `__flint_rt_argc()` | usize argument count |
| `__flint_rt_argv()` | ?*const ?*const u8, argument vector |
| `__flint_rt_envp()` | ?*const ?*const u8, environment vector |
| `__flint_rt_auxv()` | ?*const usize, auxiliary vector |
| `__flint_rt_exit(status: i32)` | Terminate process (declared void, never returns on success) |

Outer pointers are nullable before initialization; successful startup supplies
non-null vectors even if the environment is empty. Applications must check
nullable pointers before dereferencing, and observe kernel vector bounds.
Auxv consists of pairs of native-size integers (type, value) terminated by
type 0 (AT_NULL). Values are target-specific. These interfaces use the
SysV machine ABI (`extern "sysv64"`), not a C implementation.

## Build

```sh
cargo run -- build examples/startup.flint -o startup
./startup Flint
echo $?   # 42
```

Separate startup objects for custom link pipelines (the runtime command also
emits [std::sys](sys.md) and [std::mem](mem.md) archives `libflint_sys.a` and `libflint_mem.a`, plus the [std::alloc](alloc.md) archive `libflint_alloc.a` and [std::str](str.md) archive `libflint_str.a`, and [std::io](io.md) archive `libflint_io.a`):

```sh
cargo run -- runtime /tmp/flint-rt
cargo run -- obj examples/startup.flint --entry -o /tmp/flint-main.o
ld -m elf_x86_64 -static -e _start -o startup \
  /tmp/flint-rt/crt0.o /tmp/flint-rt/runtime.o /tmp/flint-main.o
./startup Flint
```

`asm/obj --entry` emits the application main adapter, not the CRT. Plain
`asm/obj` remains free of entry code for kernels, libraries and alternate
runtimes. For an object defining a custom entry, the Rust compiler API
offers `ArtifactKind::RawLinuxExecutable`. Explicit `build --hosted`
remains an optional C interoperability path, separate from Flint startup.

This is the initial low-level substrate, not a full standard library:
general module loading, thread-local storage, panic/unwind,
thread runtime, global constructors and exit handlers are not implemented.
MyOS will require a separate target-specific startup respecting its process ABI.
