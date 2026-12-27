# Flint IR optimizer (v0.6)

The optimizer consumes verified typed IR and returns a separately owned, verified
module and optimization statistics. It is not a machine-code backend.

## Command line

```sh
cargo run -- ir examples/optimizer.flint       # original IR
cargo run -- opt examples/optimizer.flint -O0  # unchanged IR
cargo run -- opt examples/optimizer.flint -O1  # basic SSA simplifications
cargo run -- opt examples/optimizer.flint -O2  # default: full pipeline
cargo run -- opt-stats examples/optimizer.flint
```

`opt` prints IR to stdout and metrics to stderr; `opt-stats` only prints metrics.
`ir` always remains the original, unoptimized form.

Rust API:

```rust
use flint::{build_ir, optimize, OptimizationOptions, OptimizationLevel};

let input = build_ir("fn f()->u32{let x=2u32+3u32;return x;}");
let raw = input.module.unwrap();
let result = optimize(&raw, OptimizationOptions {
    level: OptimizationLevel::O2,
    ..Default::default()
}).unwrap();
println!("{}", result.module);
println!("{}", result.stats);
```

## Passes

| Pass | O0 | O1 | O2 |
|---|---|---|---|
| Input/output IR verification | yes | yes | yes |
| CFG simplification | — | yes | yes |
| Pruned Mem2Reg | — | — | yes |
| Constant propagation / folding | — | yes | yes |
| Algebraic and aggregate simplification | — | yes | yes |
| Common subexpression elimination | — | — | yes |
| Dead code elimination | — | yes | yes |

Passes run in a deterministic order up to the configurable `max_rounds`
(default 12), stopping once no pass changes the IR. `converged` reports whether
the fixed point was reached. Every changed pass is checked by the IR verifier
before subsequent optimization. Failure returns diagnostics rather than invalid
IR; callers retain the original module. No external dependencies.

### Mem2Reg

Promote whole, non-volatile local slots whose address is never taken and whose
reads are definitely initialized on every incoming path. Backward liveness
selects live-in joins; reaching stores supply SSA block parameters at joins and
loop headers. Conditional edges are split when passing block arguments. Slots
with projected field/index accesses, address escape or volatile access remain in
memory. Functions containing opaque inline assembly retain all local slots
because assembly has no explicit operands/clobbers yet. Function parameters
remain SSA function arguments.

### Constant propagation

A monotone three-state lattice (unknown, one known scalar constant, many possible
values) propagates through CFG block arguments. It recognizes typed integer,
boolean, char, finite floating comparisons, null constants, safe casts, array
lengths and evaluable immutable global constants. It considers all current
reachable incoming edges; constant branches are then simplified and the pipeline
iterates. It does not aggressively speculate execution along unproven branches.

Integer evaluation uses the original signedness, exact width (including
target-dependent usize/isize) and two's complement representation. Only
representable, unambiguous results are folded. Overflow, divide-by-zero,
out-of-range shifts, out-of-range integer conversions and unknown target layout
are left in the IR. Floating-point arithmetic is intentionally not folded or
reassociated (rounding/FP environment policy not yet specified). Explicit
integer-to-pointer casts and AssumeNonNull are not manufactured by optimization.

### Algebraic and aggregate simplification

Safe integer/boolean identities (e.g. x+0, x*1), identity casts, tuple extraction,
known enum tags/payloads and provably in-bounds aggregate extraction eliminate
redundant expressions. Operand evaluation is preserved by the DCE effect model.

### CSE

Hash typed expressions and reuse only a dominating definition; canonicalize
commutative integer/boolean operands. No load/store CSE or floating arithmetic
CSE is performed. Opaque assembly clears local availability; across-block CSE is
disabled in functions with assembly. Calls are not deduplicated.

### CFG and DCE

Prune unreachable blocks, fold constant branches, thread empty parameter-free
jumps, merge linear blocks and simplify redundant block parameters. SSA DCE marks
live dependencies from returns, branch conditions and side effects, propagating
liveness from block parameters to incoming jump operands. Remove dead instructions,
dead block arguments and unused slots with deterministic ID remapping.

All calls, assembly, remaining memory loads/stores (including volatile accesses),
and potentially trapping computations are preserved on reachable paths. In
particular, an unused arithmetic computation that may overflow or fault is not
discarded until its safety can be established. Global definitions are not removed.

## Scope and limitations

This pass suite does not yet perform alias analysis, memory SSA, instruction
scheduling, function inlining, loop unrolling/vectorization, whole-program
elimination, register allocation, target-specific optimization or code generation.
There is no benchmark of machine-code execution time yet; the reported counts
are IR size and memory traffic metrics, not a CPU speedup claim.

Tests verify each optimization level, preservation of assembly/volatile/calls,
signed/unsigned bounds and target widths, invalid IR rejection, SSA dominance,
and differential execution of a small integer/boolean CFG subset before and
after optimization across multiple inputs.
