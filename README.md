# Flint

Flint is an experimental systems programming language designed for static,
strict typing and low-level programming, including inline assembly.

The compiler front end includes a handwritten lexer, recursive-descent parser,
Pratt expression parser, owned AST, a multi-pass semantic analyzer, typed, target-independent IR, a verified IR optimizer, an x86-64 backend, and a minimal self-hosted (Flint + assembly) standard-library startup for static Linux ELF. It has no external dependencies.
Both lexer and parser retain half-open UTF-8 source spans and recoverable diagnostics.

## Try it

Requires Rust 1.70 or newer and Cargo.

```sh
cargo test --locked
cargo run -- lex examples/hello.flint
cargo run -- parse examples/hello.flint
cargo run -- ast examples/systems.flint
cargo run -- check examples/nullability.flint
cargo run -- check examples/systems.flint
cargo run -- types examples/hello.flint
cargo run -- ir examples/systems.flint
cargo run -- opt examples/optimizer.flint -O2
cargo run -- opt-stats examples/optimizer.flint
cargo run -- asm examples/native.flint
cargo run -- build examples/native.flint -o native
./native # exit status 42
cargo run -- runtime /tmp/flint-rt
cargo run -- build examples/startup.flint -o startup
./startup Flint # exit status 42
cargo run -- build examples/sys.flint -o sys-demo
./sys-demo # Flint
cargo run -- build examples/mem.flint -o mem-demo
./mem-demo # exit status 42
cargo run -- build examples/alloc.flint -o alloc-demo
./alloc-demo # exit status 42
cargo run -- build examples/write_str.flint -o write-str
./write-str # Привіт, Flint!
cargo run -- build examples/string.flint -o string-demo
./string-demo # Привіт, Flint!
cargo run -- build examples/io.flint -o io-demo
./io-demo
cargo run -- build examples/read_line.flint -o read-line
printf "Flint\n" | ./read-line
```

Example of Flint source syntax:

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
use flint::{lex, parse, TokenKind};

let source = "let x: u32 = 42u32;";
let output = lex(source);
assert!(output.is_ok());
assert_eq!(output.tokens.last().unwrap().kind, TokenKind::Eof);

let output = parse("fn f(x: u32) -> u32 { return x + 1u32; }");
assert!(output.is_ok());
assert_eq!(output.program.items.len(), 1);
```

- [Lexical specification](docs/lexer.md)
- [Parser and AST specification](docs/parser.md)
- [Pointer nullability specification](docs/nullability.md)
- [Semantic analysis specification](docs/semantic.md)
- [Intermediate representation specification](docs/ir.md)
- [IR optimizer specification](docs/optimizer.md)
- [x86-64 backend specification](docs/backend-x86_64.md)
- [Minimal standard-library startup](docs/runtime.md) (no libc or C runtime)
- [Standard library: std::sys](docs/sys.md) (Linux x86-64 direct syscalls)
- [Standard library: std::mem](docs/mem.md) (OS-independent memory primitives)
- [Standard library: std::alloc](docs/alloc.md) (Linux arena heap allocator)
- [Standard library: std::str](docs/str.md) (UTF-8 views and owned strings)
- [Standard library: std::io](docs/io.md) (typed console and buffered descriptor I/O)
- [Example source](examples/hello.flint)
- License: Apache-2.0

**Status:** lexer + parser + AST + semantic analyzer (symbol resolution, strict type checking, pointer nullability and initial flow validation) + verified control-flow IR + target-independent IR optimization + x86-64 assembly and ELF build pipeline. Lifetime/borrow checking, additional target ABIs, advanced register allocation, target-specific optimizations, a full standard library and MyOS runtime integration remain future work.
