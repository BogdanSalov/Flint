# Flint std::mem (v0.10)

Target-independent, allocation-free memory primitives written entirely in
Flint. No syscalls, libc, assembly or OS global state. The current native
backend builds an independent static archive for x86-64. The source is
reusable by future targets, including MyOS.

```flint
import std::mem;
fn main() -> i32 {
    let mut data: [u8; 4] = [0, 0, 0, 0];
    unsafe {
        mem::fill(&mut data[0] as *mut u8, 42u8, 4usize);
    }
    return data[0] as i32;
}
```

## Interfaces

| Group | Functions |
| --- | --- |
| Copy/set | copy_nonoverlapping, move_bytes, fill, zero, zero_volatile, swap_nonoverlapping |
| Examine | compare, equal, find_byte, count_byte |
| Checked arithmetic/layout | checked_add, checked_mul, align_up, align_down, is_power_of_two, is_aligned, array_size, ranges_overlap |
| Unaligned endian access | read_u16_le/be, read_u32_le/be, read_u64_le/be, write_u16_le/be, write_u32_le/be, write_u64_le/be |
| Volatile (native endian) | read_volatile_u8/u16/u32/u64, write_volatile_u8/u16/u32/u64 |

- All raw-pointer operations require an unsafe context. The caller must
  provide valid readable/writable memory for the full count, appropriate
  alignment where required, initialized bytes for reads, and correct aliasing
  and lifetimes. Counts are bytes except for layout calculations.
- Non-null arguments remain non-null even when count is zero; zero count
  performs no memory access. `find_byte` returns a nullable pointer to the
  first matching byte, or null when absent.
- `copy_nonoverlapping` and `swap_nonoverlapping` require disjoint ranges;
  `move_bytes` supports overlap in either direction. Equal pointers in
  move_bytes are treated as a no-op. Copy/fill use complete aligned u64
  words when possible, with byte tails; the backward move is bytewise.
- `compare` returns -1, 0 or 1 using unsigned-byte lexicographic order.
  `equal` is an early-exit comparison, not a constant-time crypto primitive.
- Checked operations return `(bool, usize)`, with `(false, 0usize)` on
  invalid alignment or arithmetic overflow. A valid alignment is a nonzero
  power of two. `array_size` multiplies a padded element stride by count
  with overflow checks. `ranges_overlap` tests non-wrapping ranges without
  adding potentially overflowing endpoints.
- Endian operations read/write exactly the selected width, bytewise, and do
  not require native word alignment. Volatile functions require natural
  alignment for their types; they are not atomic operations, barriers or
  device ordering guarantees. `zero_volatile` preserves each byte store
  through optimization, but does not promise to clear compiler temporaries,
  registers or other copies.
- The compiler already provides `sizeof(T)` and `alignof(T)`. This library
  is independent of heap allocation, object lifetime management and generic
  typed memory operations; those are future work.

## Build and link

```sh
cargo run -- build examples/mem.flint -o mem-demo
./mem-demo
echo $? # 42
cargo run -- runtime /tmp/flint-rt
cargo run -- obj examples/mem.flint --entry -o /tmp/flint-mem-main.o
ld -m elf_x86_64 -static -e _start -o mem-demo \
  /tmp/flint-rt/crt0.o /tmp/flint-rt/runtime.o /tmp/flint-mem-main.o \
  /tmp/flint-rt/libflint_mem.a
```

`libflint_mem.a` has no dependency on `libflint_sys.a` or startup objects.
Use a custom entry and linker script for freestanding kernels. Applications
can import `std::mem` and `std::sys` simultaneously; qualified declarations
share the synthetic std namespace. The default static build links the
archives on demand. Programs using neither library pull in neither archive.
