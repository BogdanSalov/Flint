# Flint std::alloc (v0.11)

Initial single-threaded Linux x86-64 heap allocator written on Flint, using
only `std::sys` and `std::mem`. No C code, libc, brk, or native allocator.
It is statically linked as `libflint_alloc.a`.

```flint
import std::alloc;
fn main() -> i32 {
    unsafe {
        let p = alloc::alloc_zeroed(64usize);
        if p != null {
            p[0] = 42u8;
            let result = p[0] as i32;
            alloc::free(p);
            alloc::trim();
            return result;
        }
    }
    return 1;
}
```

## Design

- Anonymous private RW mappings, normally 64 KiB, with 4 KiB page rounding
  (Linux x86-64 base page). Oversized requests acquire a larger mapping.
- Each arena has a 16-byte header and a chain of physically contiguous blocks
  with 32-byte headers. The headers store span, requested size, payload
  offset and effective alignment. Freed blocks have requested size zero.
- First-fit search reuses free blocks, splitting a remainder of at least 48
  bytes. Free coalesces adjacent free blocks in the arena.
- Empty oversized arenas are unmapped; at most one empty default arena is
  cached after successful unmaps. `trim` releases all fully empty arenas.
- Realloc can shrink and split a tail or grow into the adjacent free block.
  Otherwise it allocates a new block, copies the old requested bytes and
  releases the old block. Failed allocation leaves the original intact.
- Allocation arithmetic is overflow checked and alignment must be a nonzero
  power of two. The effective alignment is at least 16 bytes. Requested
  zero-sized allocations deliberately return null; allocation failure also
  returns null. No implicit panic or process termination.
- Free and size lookup walk mapped metadata and require an exact live payload
  address, not a header supplied by the caller. Null free succeeds as a no-op;
  an unrecognized or currently unallocated address returns false. This does
  not make use-after-free safe: an address reused for another object cannot
  be distinguished from a stale pointer to it.

## Public API

| Function | Contract |
| --- | --- |
| alloc(size) | Allocate uninitialized bytes, minimum alignment 16 |
| alloc_aligned(size, alignment) | Allocate with specified power-of-two alignment |
| alloc_zeroed(size) | Allocate and explicitly zero requested bytes |
| alloc_zeroed_aligned(size, alignment) | Aligned, zeroed allocation |
| alloc_array(count, element_size, alignment) | Allocate checked count times padded stride |
| alloc_array_zeroed(count, element_size, alignment) | Same with zero initialization |
| free(pointer) | Release a live pointer, returns bool; null is a no-op |
| requested_size(pointer) | Requested live bytes, or zero for unrecognized/null |
| realloc(pointer, new_size) | Preserve min(old,new) requested bytes and alignment; null allocates, zero size frees |
| trim() | Unmap empty arenas, returns bytes actually released |
| stats() | Tuple (mapped bytes, live requested bytes, live allocations, arena count) |

All stateful operations are unsafe: calls must be externally serialized; do
not call concurrently or from signal handlers. The caller owns allocations,
must not read uninitialized memory, must respect requested bounds, and must
not use freed or moved pointers (including aliases). Realloc's new bytes
are uninitialized. The library is not hardened against metadata corruption,
provides no general-purpose thread synchronization, size-class bins, slab
caches, quarantine, or heap compaction, and performs linear searches rather
than claiming production allocator performance.

## Linking

```sh
cargo run -- build examples/alloc.flint -o alloc-demo
./alloc-demo
echo $? # 42
cargo run -- runtime /tmp/flint-rt
cargo run -- obj examples/alloc.flint --entry -o /tmp/flint-main.o
ld -m elf_x86_64 -static -e _start -o alloc-demo \
  /tmp/flint-rt/crt0.o /tmp/flint-rt/runtime.o /tmp/flint-main.o \
  /tmp/flint-rt/libflint_alloc.a /tmp/flint-rt/libflint_sys.a /tmp/flint-rt/libflint_mem.a
```

Order the allocator archive before its sys/mem dependency archives.
Default builds link these automatically. The initial implementation relies
on Linux virtual-memory syscalls and serialized calls; MyOS needs a
target-specific mapping interface.
