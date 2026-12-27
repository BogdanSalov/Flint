# Flint lexical specification (v0.1)

This is the initial proposed vocabulary, not a finalized grammar. The language
is intended to have static, strict types and explicit casts. The parser
recognizes type syntax; compatibility is enforced by the future type checker, not the lexer.
See [parser specification](parser.md) for the current grammar.

## Source model

- Input: valid UTF-8, optional initial BOM, case-sensitive.
- Identifiers: `[A-Za-z_][A-Za-z0-9_]*`. Unicode is supported in literals and
  comments, but not identifiers in this initial version.
- Unicode whitespace is skipped. Newlines may be LF, CRLF or CR. Tabs count
  as one scalar column, not an expanded visual width.
- `//` line comments and nested `/* ... */` block comments are skipped.
- Span: half-open byte range `[start,end)`, plus 1-based line and scalar column
  for both boundaries. Tokens do not own a copy of the source.
- Every token sequence ends with `Eof`; invalid input produces a diagnostic
  and normally an `Error` token. A missing opening assembly brace produces
  a point diagnostic without swallowing the next token.

## Tokens

| Class | Spellings / examples |
|---|---|
| Identifier | `main`, `_value`, `buffer2` |
| Declarations | `let mut const static fn` |
| Control flow | `return if else match while for in loop break continue defer` |
| User-defined types | `struct enum union type impl trait` |
| Modules and linkage | `pub module import extern` |
| Systems operations | `as unsafe asm volatile sizeof alignof` |
| Null | `null` (reserved; semantics to be defined) |
| Signed integers | `i8 i16 i32 i64 i128 isize` |
| Unsigned integers | `u8 u16 u32 u64 u128 usize` |
| Floating point | `f32 f64` |
| Other primitive types | `bool char str void` |
| Booleans | `true false` |
| Integer | `42 1_000 0xFF 0b1010 0o755 42u32` |
| Float | `3.14 1e-3 1.25f64 3f32` |
| String / character | `"Flint"`, `'A'`, `'ї'` |
| Symbols | see below |
| Inline assembly | `asm { nop }` |
| End/error | `Eof`, `Error` |

Symbol spellings (longest match first):

- Delimiters: `( ) { } [ ]`
- Punctuation: `; , : :: . @ # ?`
- Ranges/ellipsis: `.. ..= ...`
- Arrows: `-> =>`
- Arithmetic: `+ - * / %`
- Assignment: `= += -= *= /= %= &= |= ^= <<= >>=`
- Comparison: `== != < <= > >=`
- Logic: `! && ||`
- Bitwise: `& | ^ ~ << >>`

Pointer/reference syntax uses `*` and `&`. The parser recognizes the `?` prefix for nullable raw pointers, e.g. `?*mut u8`. Reserved keywords do not yet imply implemented
language features.

## Numeric literals

- Decimal by default; prefixes `0x/0X`, `0o/0O`, `0b/0B`.
- Underscores only singly between valid digits. A prefix must be followed by
  a digit. Invalid digits, separators and suffixes produce `InvalidNumber`.
- Integer suffixes: `i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize`,
  attached directly without an underscore.
- Floats are decimal only; a fractional dot requires a digit on both sides;
  an optional exponent `e/E[+-]digits` and suffix `f32/f64` are supported.
  An integral decimal spelling can carry a float suffix (e.g. `1f32`).
- A hexadecimal digit resembling part of a suffix is a digit (e.g. `0x1f32`).
- Signs are operators, not part of literal tokens (except exponent signs).
- `1..2` is three tokens; `1.` is integer + dot; `.5` is dot + integer.
- Values are not converted into Rust machine numbers. Semantic analysis
  will check overflow and infer or enforce the expected literal type.

## Strings and characters

Both are single-line quoted literals. Strings use double quotes; characters
use single quotes and represent exactly one Unicode scalar value (including
an escaped scalar). Supported escapes: `\\n`, `\\r`, `\\t`, `\\0`, `\\\\`,
`\\'`, `\\"`, `\\xNN` (two hex digits, U+0000..U+00FF), and
`\\u{H...}` (1–6 hex digits forming a valid Unicode scalar).
Lexemes remain in their original form; decoding is left to the parser.
Raw strings, multiline strings and byte-string syntax are not part of v0.1.

## Inline assembly

```flint
unsafe {
    asm {
        mov eax, [rbx + 8]
        nop
    }
}
```

The keyword `asm` switches the lexer to assembly-block mode; whitespace and
Flint comments may appear before the mandatory opening brace.

The lexer emits:

1. `Keyword(Asm)`, covering the keyword itself.
2. `AsmBlock { body: Span }`, covering the entire pair of braces and retaining
   a separate span for the exact body (including all original whitespace).

Nested braces are balanced. Braces inside single/double-quoted assembler
strings, `;...` and `//...` line comments, and nested `/*...*/` comments
do not affect balance. `#` is preserved as ordinary text, since ARM uses it
for immediates. A semicolon starts a line comment under this provisional
assembly delimiter convention; close the block on a new line following it.
The lexer does not validate registers, opcodes, target architectures or
operand constraints, and performs no assembly or execution. Dialect-specific
handling and integration must be implemented in later stages.

## Diagnostics

`UnexpectedCharacter`, `UnterminatedComment`, `InvalidNumber`,
`InvalidEscape`, `UnterminatedString`, `UnterminatedCharacter`,
`InvalidCharacterLength`, `ExpectedAsmBlock`, `UnterminatedAsmBlock`.

## Architecture

`src/token.rs` — token vocabulary and source spans; `src/lexer.rs` — scanner,
diagnostics and assembly mode; `src/lib.rs` — public API; `src/main.rs` —
token inspection CLI; `tests/lexer.rs` — integration tests.

Time complexity is linear in input bytes; the output stores fixed-size token
metadata plus diagnostics and references the original source by byte range.
