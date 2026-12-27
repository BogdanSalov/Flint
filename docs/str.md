# Flint std::str (v0.12)

The string library implements UTF-8 operations in Flint and uses the
existing memory primitives and arena allocator. There is no C or libc
dependency. The current compiler target is Linux x86-64.

```flint
import std::str;
import std::sys;

fn main() -> i32 {
    let text: str = "Привіт, Flint!\n";
    let data = str::as_ptr(text);
    if data != null {
        unsafe { sys::write(sys::STDOUT, data, str::len(text)); }
    }
    return 0;
}
```

The lexer still recognizes `str` as a primitive type. The parser additionally
accepts it in qualified paths (e.g. `std::str`, `str::String`), not as an
ordinary local variable identifier.

## Borrowed strings

`str` is a two-word view: byte pointer and byte length. The library
encapsulates the current compiler representation. `len` counts UTF-8 bytes;
`char_count` counts Unicode scalar values (not grapheme clusters). `char_at`
returns a scalar as u32, or false for an invalid index. `byte_at`, `find`,
`rfind`, `is_char_boundary` and `slice` use byte offsets. Slicing requires
UTF-8 scalar boundaries. A failed checked operation returns a false flag and
a neutral result. Searches return (found, byte offset); empty needles match
at zero for find and at the end for rfind.

`validate_utf8` rejects overlong sequences, surrogate code points, truncated
sequences and invalid continuation bytes, including values above U+10FFFF.
`from_utf8` creates a borrowed view of validated bytes without allocation.
Its raw pointer contract requires valid immutable memory for the entire
lifetime of the view. A non-null pointer is required even for zero length.
`as_ptr` exposes a nullable byte pointer for explicit Flint null checks.
Neither embedded NUL nor an empty string is inherently invalid.

| Group | Functions |
| --- | --- |
| Length/access | len, as_ptr, is_empty, char_count, char_at, byte_at, is_char_boundary, slice |
| Validation | validate_utf8, from_utf8, is_ascii |
| Comparison/search | equal, compare, starts_with, ends_with, find, rfind, contains, trim_ascii |
| Decimal parsing | parse_u64, parse_i64 |

## Owned String

`String` is an opaque heap-allocated header (private fields for buffer,
byte length and capacity). `new`, `from_str`, `clone`, `concat`, case
conversions and format functions return `?*mut String`; null means allocation
failure. The current language has no automatic destruction or enforced
borrow lifetime, so a single owner must explicitly call `destroy` once.
Do not copy ownership, access freed owners, use stale borrowed views, or
call operations on invalid pointers. Stateful operations are unsafe and
inherit the allocator's requirement for external serialization.

```flint
import std::str;
fn main() -> i32 {
    unsafe {
        let s = str::from_str("Flint");
        if s != null {
            let ok = str::push_str(s, " language");
            // A borrowed view; do not retain across mutation/destruction.
            let text = str::as_str(s);
            let n = str::len(text);
            str::destroy(s);
            if ok && n == 14usize { return 0; }
        }
    }
    return 1;
}
```

| Group | Functions |
| --- | --- |
| Ownership | new, from_str, clone, concat, destroy |
| Access | string_len, capacity, as_str |
| Mutation | reserve, push_str, push_char, push_codepoint, clear, truncate |
| ASCII case | make_ascii_uppercase, make_ascii_lowercase, to_ascii_uppercase, to_ascii_lowercase |
| Decimal formatting | format_u64, format_i64 |

The buffer grows geometrically with checked arithmetic. If nonempty, it has
a trailing zero outside its logical length, but embedded zeros remain valid
and this is not automatically a C string. Failed growth preserves the owner.
Self-append from a valid view of the current live bytes is handled by
recomputing the source offset after growth. Truncate must end at a UTF-8
boundary. Mutations and destruction invalidate previous borrowed views.
ASCII case conversion and trimming leave non-ASCII bytes unchanged; full
Unicode case mapping, normalization, grapheme segmentation and floating
point formatting/parsing are not implemented. Decimal parsing is strict
(no surrounding whitespace or separators); signed parsing accepts +/-
and checks both positive and negative limits.

## Build

```sh
cargo run -- build examples/string.flint -o string-demo
./string-demo
cargo run -- runtime /tmp/flint-rt
cargo run -- obj examples/string.flint --entry -o /tmp/flint-main.o
ld -m elf_x86_64 -static -e _start -o string-demo \
  /tmp/flint-rt/crt0.o /tmp/flint-rt/runtime.o /tmp/flint-main.o \
  /tmp/flint-rt/libflint_str.a /tmp/flint-rt/libflint_alloc.a \
  /tmp/flint-rt/libflint_sys.a /tmp/flint-rt/libflint_mem.a
```

The archive order follows dependencies. The compiler's default build links
these automatically. The first implementation is a single archive member,
so using borrowed functions can also pull in owned-string dependencies.
