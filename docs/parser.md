# Flint syntax and AST (v0.3)

The parser consumes the existing lexer output using recursive descent for
declarations, statements and types, and a Pratt parser for expressions.
The grammar is provisional: a syntactically valid program may still be
semantically invalid. The separate initial nullability pass is documented in [nullability.md](nullability.md).
General name resolution, type inference/checking, control-flow checking,
constant evaluation, memory-safety checking and code generation are still deferred.

## API

```rust
use flint::parse;
let output = parse("fn f(x: u32) -> u32 { return x + 1u32; }");
assert!(output.is_ok());
println!("{:#?}", output.program);
```

`ParseOutput` owns a `Program` even when diagnostics occur. The two diagnostic
vectors separate lexer failures from parser failures. Each diagnostic has a
half-open source span, actual token kind and structured error kind. Syntax
errors abandon the malformed statement/item and try to synchronize at a
semicolon, closing brace or likely next declaration; successfully parsed
siblings remain in the partial AST. Recovery is best-effort.

All AST nodes, fields, parameters, bindings and match arms retain their source
span. Names and raw literal spellings are owned strings; numeric values and
string escapes remain undecoded. Inline assembly retains its verbatim body and
body span. ASTs are independent of the token vector, but the original source
is needed to display spans as source excerpts.

## Grammar outline

The notation uses brackets to denote optional syntax and braces for repetition;
quoted punctuation represents literal Flint symbols.

```ebnf
program       = { item } EOF
item          = ["pub"] (function | global | struct | union | enum |
                         alias | module | import | trait)
              | impl
function      = { "unsafe" | "extern" [STRING] } "fn" IDENT
                "(" [param {"," param} [","] | variadic-params] ")"
                "->" type (block | ";")
param         = ["mut"] IDENT ":" type
global        = ("const" | "static") ["mut"] IDENT ":" type "=" expr ";"
struct        = "struct" IDENT "{" [field {"," field} [","]] "}"
union         = "union" IDENT "{" [field {"," field} [","]] "}"
field         = ["pub"] IDENT ":" type
enum          = "enum" IDENT "{" [variant {"," variant} [","]] "}"
variant       = IDENT [ "(" type-list ")" | "{" field-list "}" | "=" expr ]
alias         = "type" IDENT "=" type ";"
module        = "module" path (";" | "{" {item} "}")
import        = "import" path ["as" IDENT] ";"
trait         = "trait" IDENT "{" {item} "}"
impl          = "impl" type ["for" type] "{" {item} "}"
path          = IDENT {"::" IDENT}
type          = PRIMITIVE | path
              | ["?"] "*" ("mut" | "const") type
              | "&" ["mut"] type
              | "[" type [";" expr] "]"
              | "(" [type {"," type} [","]] ")"
              | "fn" "(" type-list ")" "->" type
block         = "{" {statement} "}"
statement     = binding | expr ";" | block | ";"
              | "return" [expr] ";"
              | "if" expr block ["else" (block | if-statement)]
              | "while" expr block | "for" IDENT "in" expr block | "loop" block
              | "break" ";" | "continue" ";"
              | "match" expr "{" {match-arm} "}"
              | "unsafe" block | "defer" (block | asm-statement | expr ";")
              | asm-statement
binding       = "let" ["mut"] IDENT [":" type] ["=" expr] ";"
              | global
match-arm     = pattern ["if" expr] "=>" (block [","] | expr [","])
asm-statement = "asm" ASM_BLOCK [";"]
```

### Declaration rules

- Function parameters and return type always have explicit type syntax.
  Use `-> void` for a function without a return value.
- Ordinary functions require a body; `extern` functions require a terminating
  semicolon and may specify an ABI string and a final variadic `...`.
  Trait methods may also be prototypes without a body.
- Local `let` declarations need a type annotation, an initializer or both.
  Missing annotations represent future static type inference; they do not
  make Flint dynamically typed.
- `const` and `static` require both explicit type and initializer; only
  `static` can be `mut`. Type/initializer compatibility is not yet checked.
- Structs/unions are comma-separated field declarations; enum variants may
  be unit, tuple or record variants. Explicit discriminants are unit-only.
- `module path;` is a module declaration; `module path { ... }` is inline.
  Trait and impl bodies parse nested declarations; their legal member kinds
  are left to future semantic analysis.
- Pointer qualifiers are explicit (`*const T` or `*mut T`); these are non-null.
  Prefix a raw pointer with `?` to allow null (`?*mut T`, `?*const T`).
  References use `&T` or `&mut T` and cannot be nullable.
  A one-element tuple requires a trailing comma.

### Expressions

From highest to lowest binding power:

| Precedence | Operators | Associativity |
|---|---|---|
| 15 | calls `()`, indexing `[]`, member access `.` | left |
| 14 | unary `+ - ! ~ * & &mut volatile` | right |
| 13 | `as type` | left |
| 12 | `* / %` | left |
| 11 | `+ -` | left |
| 10 | `<< >>` | left |
| 9 | `< <= > >=` | left |
| 8 | `== !=` | left |
| 7 | bitwise AND | left |
| 6 | bitwise XOR | left |
| 5 | bitwise OR | left |
| 4 | logical AND | left |
| 3 | logical OR | left |
| 2 | `.. ..=` (both endpoints required) | left |
| 1 | assignment and compound assignment | right |

Additional primaries: paths, literals (including null), grouping, tuple and
array literals, `sizeof(type)`, `alignof(type)`. Assignment is represented
separately from binary expressions. Assignment targets, operand compatibility,
numeric overflow and chained comparisons/ranges are future semantic concerns.

`match` is a statement. Patterns support wildcard `_`, names/paths, literals,
negative numeric literals, tuples, tuple variants and alternatives separated by
a single vertical bar. An optional `if` guard precedes the arm arrow. Expression
arms require commas except the last; block arms may omit a comma. Name-versus-binding
resolution and exhaustiveness are not checked.

`asm { ... }` is a statement; its body remains opaque to the parser. It may
appear in an `unsafe` block or function, but unsafe-context enforcement and
assembly operand/target validation are future passes.

## AST organization

`src/ast.rs` defines `Node<T>`, `Program`, `ItemKind`, `TypeKind`,
`StmtKind`, `ExprKind`, `PatternKind` and supporting metadata. Recursive
links use `Box` and `Vec`.

`src/parser/mod.rs` contains token navigation, spans, diagnostics, recovery
and the public parser API. The files `item.rs`, `types.rs`, `stmt.rs`, and
`expr.rs` implement the individual grammars.

For predictable behavior on malformed inputs, recursive parsing has an internal
64-level nesting limit and each Pratt expression invocation has a 128-operation
chain limit. Exceeding either is a diagnostic, rather than deliberately
recursing without a guard.

## Not implemented

Generic parameters/arguments, attribute syntax, record construction expressions,
array repetition literals, open-ended ranges, named arguments, closures,
block-valued expressions, match-valued expressions, record destructuring,
trait bounds and associated-type declarations without definitions are deferred.
The lexer's reserved `@ #` symbols have no grammar yet; `?` is a nullable-pointer type prefix; `...` currently
only denotes extern variadics. Neither `unsafe` nor `volatile` has semantic
enforcement yet.
