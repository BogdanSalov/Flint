# std::io — descriptor I/O (v0.13)

This module is written in Flint and built into `libflint_io.a` by the
compiler. It uses `std::sys`, `std::str`, `std::alloc` and `std::mem`,
not libc. The current target is Linux x86-64. The buffer capacity is
`io::BUFFER_SIZE` (4096 bytes).

```flint
import std::io;

fn main() -> i32 {
    io::println("Привіт, Flint!");
    io::print("Answer: ");
    io::print_i64(42i64);
    io::println("");
    return 0;
}
```

## Unbuffered output

| Function | Operation |
| --- | --- |
| `write(fd, text)` | Write a UTF-8 str to an arbitrary descriptor |
| `write_line(fd, text)` | Write str followed by LF |
| `print(text)`, `println(text)` | stdout (with optional LF) |
| `eprint(text)`, `eprintln(text)` | stderr (with optional LF) |
| `write_i64(fd, value)`, `print_i64(value)` | Signed decimal |
| `write_u64(fd, value)`, `print_u64(value)` | Unsigned decimal |
| `write_hex(fd, value)`, `print_hex(value)` | Lowercase hexadecimal, no prefix |
| `write_bool(fd, value)`, `print_bool(value)` | true or false |

These functions allocate no heap storage and need no unsafe block. The
result is the number of bytes written (including LF for line helpers) or
negative Linux errno. On error, some bytes may already have been sent;
do not blindly retry the entire text. Output is not transactionally
atomic, and `write_line` uses separate text and newline writes. No
automatic signal handling is installed (Linux SIGPIPE behavior applies).
Formatting uses explicit typed functions; float formatting, interpolation,
format-string parsing and variadic formatting are not implemented.

## Raw byte I/O

All pointer-based functions are unsafe. Buffers must be live, readable or
writable as appropriate, and at least the specified length.

| Function | Result |
| --- | --- |
| `read_bytes(fd, data, count)` | isize, one successful read (0 is EOF for nonempty request), retry EINTR |
| `write_bytes(fd, data, count)` | isize, one successful write, retry EINTR |
| `read_exact(fd, data, count)` | (isize,usize), status and transferred bytes, stop on EOF |
| `write_all_bytes(fd, data, count)` | (isize,usize), status and transferred bytes, stop on error |

Status 0 is success; negative values are Linux errno. Transfers that
already completed are counted even on error. A short successful
`read_exact` means EOF. Zero count succeeds without touching memory or
the descriptor; sizes over isize::MAX return -EINVAL. A zero-progress
write in `write_all_bytes` returns -EIO rather than spinning. EAGAIN is
returned, not retried indefinitely.

## Buffered I/O

`Reader` and `Writer` are opaque heap handles. Creation returns a
nullable pointer on allocation failure. Owners borrow their descriptor:
they never close it. Retain the same Reader while consuming a stream;
destroying it discards unread prefetched bytes. Do not mix it with direct
reads from the same descriptor, or mix unflushed Writer output with other
writes if ordering matters. All owner functions are unsafe and require
live, exclusive handles and serialized access to the single-threaded heap.
Input/output buffers must not alias the stream's private storage.

| Reader function | Operation |
| --- | --- |
| `reader_new(fd)` | Allocate Reader and 4096-byte buffer |
| `reader_buffered(r)` | Bytes already prefetched |
| `reader_read(r, dest, count)` | Read at most count bytes; short reads allowed |
| `read_line(r, dest, capacity)` | (isize,usize,bool): status, bytes copied, complete |
| `reader_destroy(r)` | Free memory (null is accepted) |

`read_line` includes LF, if present, and does not add a NUL terminator.
It accepts binary input, preserves unread bytes, and returns fragments
when the destination is full. Complete is true when LF is copied or EOF
is observed, including EOF without a final LF. Empty EOF is (0,0,true);
an empty line includes one LF byte. If a line exactly fills the
destination without LF, complete is false until the next call observes
EOF or LF. Zero capacity is -EINVAL. Partial progress is returned even
on errors; the caller can resume rather than discard the bytes already
copied. UTF-8 scalars may straddle fragments: assemble a complete line
before validating with `str::from_utf8`. The view borrows the caller's
buffer and must not outlive it.

See [examples/read_line.flint](../examples/read_line.flint) for reading
one bounded line and validating it as UTF-8.

| Writer function | Operation |
| --- | --- |
| `writer_new(fd)` | Allocate Writer and 4096-byte buffer |
| `writer_pending(w)` | Count of pending output bytes |
| `writer_write(w, text)` | Accept a str into the buffer, flushing as necessary |
| `writer_write_bytes(w, data, count)` | Accept raw bytes into the buffer |
| `writer_flush(w)` | Send pending bytes; retains unsent suffix on failure |
| `writer_finish(w)` | Flush and free on success only, retain handle on error |
| `writer_destroy(w)` | Free, explicitly discarding pending bytes (null accepted) |

Writer write calls return accepted byte count (possibly less than the
input size), not necessarily bytes already sent to the kernel. On a
flush failure, they return the accepted prefix length if nonzero or
negative errno otherwise. Retry only the remaining input. Use the raw
byte API if a partial count splits a UTF-8 scalar. There is no flushing
on LF or process exit. Check `writer_flush` or `writer_finish` explicitly;
both return 0 or negative errno. On successful finish the pointer is
invalid. `writer_destroy` is an explicit discard operation, not a flush.

## Linking

```sh
cargo run -- build examples/io.flint -o io-demo
./io-demo
cargo run -- runtime /tmp/flint-rt
cargo run -- obj examples/io.flint --entry -o /tmp/flint-main.o
ld -m elf_x86_64 -static -e _start -o io-demo \
  /tmp/flint-rt/crt0.o /tmp/flint-rt/runtime.o /tmp/flint-main.o \
  /tmp/flint-rt/libflint_io.a /tmp/flint-rt/libflint_str.a \
  /tmp/flint-rt/libflint_alloc.a /tmp/flint-rt/libflint_sys.a \
  /tmp/flint-rt/libflint_mem.a
```

Libraries must follow the objects/archives that reference them. No
C compiler or C runtime is needed for the default static executable.
File ownership, paths, terminal configuration, asynchronous I/O,
thread-safe stream locking and the MyOS adapter are future layers.
