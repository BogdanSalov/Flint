# Flint x86-64 backend, v0.8

The compiler now lowers verified, optionally optimized IR to GNU Intel-syntax
x86-64 assembly. The Rust implementation has no external crate dependencies.
Object generation invokes GNU `as --64`; Linux executables invoke `ld` (or
`cc` for hosted linking). It does not serialize ELF directly.

## Commands

```sh
cargo run -- layout examples/systems.flint
cargo run -- asm examples/native.flint -O2
cargo run -- asm examples/native.flint -o native.s
cargo run -- obj examples/systems.flint -o systems.o
cargo run -- build examples/native.flint -o native
./native
echo $?   # expected 42
cargo run -- build examples/native.flint -O0 -o native-unoptimized
```

Default `build` emits a statically linked freestanding Linux ELF64 executable.
It links separate startup objects from the [Flint standard-library runtime](runtime.md).
The compiler emits a main adapter, not the kernel entry or exit syscall.
Main may take zero arguments, (argc, argv), or (argc, argv, envp), returning
i32/u32/void. No libc or C runtime is required. Explicit `build --hosted`
uses the C linker driver and requires `fn main() -> i32`.
`obj` emits ELF64 ET_REL with relocations and no entry code by default.
`asm/obj --entry` adds the main adapter; `flint runtime <directory>` builds
separate crt0.o, runtime.o, libflint_sys.a, libflint_mem.a, libflint_alloc.a, libflint_str.a and libflint_io.a. Plain objects remain appropriate for custom OS
integration, including MyOS. Linux startup is not a MyOS runtime.

## Target layout and ABI

- Little endian, 64-bit pointers, natural scalar alignment; `bool` = one byte,
  `char` = Unicode scalar in four bytes, `i128/u128` = 16 bytes aligned to 16.
- Declaration-order structs/tuples with padding; unions share offset zero.
  Arrays have the natural element stride. Empty aggregates can have size zero.
- Enum tags select the smallest 1/2/4/8/16-byte representation that fits all
  discriminants (signed if any tag is negative); aligned payload storage follows.
- Strings are UTF-8 pointer/byte-length descriptors; slice values are
  pointer/element-count descriptors. A reference to a slice points to the
  descriptor (thin reference), not the first element. These are Flint layouts,
  not Rust layouts. C interop requires matching representations.
- Range values contain start, end, inclusive flag. `sizeof` and `alignof`
  resolve with this layout, including in static initializers.
- SysV AMD64 INTEGER/SSE eightbyte classification, six GP / eight SSE argument
  registers, stack overflow arguments with alignment, two eightbyte return
  registers or hidden result pointer for memory-class returns. Stack alignment
  is 16 bytes at calls. Naturally aligned aggregates up to 16 bytes are
  classified recursively; bigger ones pass through memory.
- Extern supports default, "C", "sysv64", and "flint" (qualified Flint native symbol naming). Public top-level ASCII identifiers link
  under their names; other public symbols use deterministic qualified-name
  mangling, private functions/globals use local labels. Tuple enum constructor
  function values have private native shims. C variadic calls set the SSE count
  and require explicit promotions for narrow/f32 variadic arguments.

## Code generation

A deterministic initial stack-home allocator reserves aligned storage for each
SSA temporary and local slot. Scalar arithmetic runs in GP registers or SSE,
with ABI registers used at calls. No callee-saved registers other than RBP are
used by generated instructions. Jump arguments are copied through separate
scratch slots for parallel SSA parameter assignment; calls use a properly
aligned outgoing stack area. This is a correct initial allocation strategy,
not optimized liveness-based register allocation.

Supported: integer arithmetic, comparisons, bitwise shifts, f32/f64 arithmetic
and comparisons, casts, function pointers, direct/indirect calls, addressable
locals/globals, pointer access, volatile memory, aggregates, enum payloads,
arrays/slices/ranges, strings, conditional/loop control flow and raw asm.
Global initializers are evaluated to bytes and symbol relocations. Pointer
arithmetic is unchecked; array/slice accesses are checked. Inline asm is
inserted verbatim in GNU Intel syntax. Unsafe authors must preserve RSP/RBP,
callee-saved registers and control state, keep DF clear, and not change section
or assembler syntax. No named asm operands or clobber declarations yet.

Initial execution policy: integer add/subtract/multiply/negate wrap at operand
width; integer shifts require a count less than width, signed right shift is
arithmetic; integer division/remainder trap on zero or signed MIN/-1. Explicit
integer narrowing truncates; integer widening sign- or zero-extends. Float
conversion uses SSE; float-to-integer truncates toward zero and traps if the
truncated result cannot be represented (including NaN). Invalid checked
operations and unreachable paths emit UD2. The IR optimizer remains conservative
around overflow and potential traps.

128-bit division and remainder use a native two-limb restoring division loop,
without requiring libgcc or compiler-rt. Limitations: runtime i128/float casts
report diagnostics. No vectors, packed records, x87 or long double;
no exception unwinding, debug info, PIC/PIE/shared-library or native direct ELF
writer; no advanced register allocation, compiler runtime or MyOS startup.
Backend caps individual static objects at 64 MiB and stack frames at 8 MiB to
avoid unbounded compilation resources. Raw pointer lifetime/address correctness
remains an unsafe language contract. Full ABI interoperability is limited to
matching Flint/C representations; backend testing includes real C harnesses.

## Testing

Tests exercise layout, ABI classes and diagnostic paths, assemble all example
programs, link and run real ELF executables at O0/O2, compare expected exits
for stack arguments, SSA loop edges, globals, arrays, enums, casts, string/float
operations, traps, and C interoperability including mixed and memory-class
aggregate returns, variadic SSE use and slice descriptors.
