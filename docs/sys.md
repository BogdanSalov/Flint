# Flint std::sys (v0.9)

The initial OS interface targets Linux x86-64. It is implemented in Flint
with a single native gateway, not libc. The compiler loads the bundled public
interface when an application references `std::sys` (including imports).
There is no general filesystem/module/package loader yet. The bundled
implementation lives under `stdlib/sys/linux/x86_64/`.

```flint
import std::sys;
fn main() -> i32 {
    let data: [u8; 3] = [72, 105, 10];
    unsafe {
        let n = sys::write(sys::STDOUT, &data[0] as *const u8, 3usize);
        if sys::is_error(n) { return 1; }
    }
    return 0;
}
```

## ABI and linking

- `syscall0` through `syscall6` accept a syscall number and zero to six
  machine words (`usize`), and return the raw signed machine word (`isize`).
- The native gateway receives seven SysV integer arguments, including one
  on the stack; moves the syscall number to RAX and the six arguments to
  RDI, RSI, RDX, R10, R8, R9; executes `syscall` and returns RAX. RCX and R11
  are caller-clobbered; no preserved registers or stack pointer are changed.
- The public interface uses `extern "flint"` (native SysV machine convention
  with Flint qualified-name mangling, not C symbol naming). Public numeric
  sys constants are compiled as per-unit read-only values, not shared addresses.
- Default `build` assembles the Flint implementation and native gateway
  into `libflint_sys.a`. The linker extracts the archive when a program
  references library functions; a program not using them needs no sys code.
  Explicit hosted builds may also call this library. No C compiler is needed
  for default static builds.
- Plain `obj` produces a relocatable object with unresolved imported
  functions; `obj --entry` also supplies the main adapter.

```sh
cargo run -- check examples/sys.flint
cargo run -- build examples/sys.flint -o sys-demo
./sys-demo
cargo run -- runtime /tmp/flint-rt
cargo run -- obj examples/sys.flint --entry -o /tmp/flint-main.o
ld -m elf_x86_64 -static -e _start -o sys-demo \
  /tmp/flint-rt/crt0.o /tmp/flint-rt/runtime.o /tmp/flint-main.o \
  /tmp/flint-rt/libflint_sys.a
```

## Raw result contract

Linux kernel errors are signed values -4095 through -1 (inclusive).
`is_error(result)` recognizes exactly that interval; `errno(result)`
returns the positive error code, or zero otherwise. No implicit retry,
global errno variable, allocator or string conversion is provided.
Short reads/writes and interruptions remain visible to callers.
`mmap` returns an address as a raw machine word or encoded error; check
`is_error` before converting to a nullable pointer and checking for null.
`brk` is a notable exception: the Linux raw brk syscall returns the resulting
break address (the old break on failure), so compare with the requested
address instead of relying on errno. `exit_group` terminates the entire
process; its current Flint type is void, with a trap guarding unexpected
return.

## Available calls

| Area | Functions |
| --- | --- |
| Raw | syscall0..syscall6, is_error, errno |
| Descriptor I/O | read, write, pread, pwrite, close, lseek, dup, dup3, pipe2, fsync, fdatasync, ftruncate |
| Paths | openat, mkdirat, unlinkat, renameat, readlinkat, getcwd, getdents64 |
| Memory | mmap, munmap, mprotect, brk |
| Identity/process | getpid, gettid, getuid, geteuid, getgid, getegid, exit_group, sched_yield |
| Time/random/sync | clock_gettime, nanosleep, getrandom, futex |
| Sockets | socket, connect, bind, listen, accept4, sendto, recvfrom, shutdown |

Constants cover standard descriptors, open/seek/map/protection flags,
common errno codes, clock IDs, address families and socket flags.
`Timespec` contains two i64 fields (`sec`, `nsec`) matching the target ABI.

Raw calls and wrappers accepting arbitrary pointers or manipulating OS
resources are marked unsafe. A non-null pointer type rules out null but
does not prove valid memory, length, alignment, aliasing, ownership or
lifetime. The caller must uphold all syscall preconditions. Read/write
require non-null buffers even for zero length; optional mmap hint,
nanosleep remainder, and optional socket address parameters explicitly
accept null. Path arguments are NUL-terminated bytes, not Flint strings.
For pipe2, pass writable storage for two i32 values; for sockaddrs and
getdents64 the caller supplies ABI-compatible buffers. Futex arg4 is a
raw word whose interpretation depends on the operation. Socket address
structures and structured directory parsing belong to a later layer.
The API currently exposes Linux syscall semantics rather than promising
portable behavior across OSes; MyOS needs its own backend and sys ABI.


## Writing a Flint str

The current x86-64 str representation consists of a data pointer and a
byte length. Until a string API exists, see
[examples/write_str.flint](../examples/write_str.flint) for an unsafe
descriptor adapter. Do not pass the address of the descriptor itself to
write or use sizeof(str) as the text length. Raw write may be partial.
