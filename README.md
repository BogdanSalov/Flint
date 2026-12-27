# Flint

Flint is an experimental systems programming language designed for static,
strict typing and low-level programming, including inline assembly.

The first compiler component is a handwritten Rust lexer. It has no external
dependencies. It produces structurally typed tokens, half-open UTF-8 source
spans and recoverable lexical diagnostics.

## Try it

Requires Rust 1.70 or newer and Cargo.

```sh
cargo test --locked
cargo run -- lex examples/hello.flint
```

Example of the proposed source syntax (currently lexed only):

```flint
fn add(a: u64, b: u64) -> u64 {
    return a + b;
}

fn entry() -> void {
    let mask: u32 = 0xffu32;
    unsafe {
        asm {
            nop
        }
    }
}
```

Library API:

```rust
use flint::{lex, TokenKind};

let source = "let x: u32 = 42u32;";
let output = lex(source);
assert!(output.is_ok());
assert_eq!(output.tokens.last().unwrap().kind, TokenKind::Eof);
```

- [Lexical specification](docs/lexer.md)
- [Example source](examples/hello.flint)
- License: Apache-2.0

**Status:** lexer only. A parser, AST, name resolution, strict type checking,
inline assembly validation, IR and machine-code generation are not implemented yet.
