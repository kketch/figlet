# Experimental Rust plan target (first feasibility slice)

This experiment is intentionally independent of Fingers, Policies, schedulers, external tools and cloud infrastructure. It tests whether an existing Figlet document can be converted to an editable, native Rust execution graph and compiled into strongly typed Rust without serializing an intermediate JSON representation.

## Try it

```sh
cargo test --locked --workspace
cargo clippy --locked --all-targets -- -D warnings
cargo run --locked -p figlet-cli -- check-rust examples/rust-plan.figlet
cargo run --locked -p figlet-cli -- rust examples/rust-plan.figlet
cargo run --locked -p figlet-cli -- plan examples/rust-plan.figlet
python3 scripts/bench-rust-target.py
```

The existing Figlet parser is used. `PlanGraph::from_document` lowers plans to a set of native Rust nodes with explicit successor edges, branches and joins. `PlanGraph::to_figlet` reconstructs structured Figlet from those edges, not a stored source string. Editing a branch edge in the tests changes both the regenerated Figlet and its actual execution. The same graph drives the Rust emitter, and `check-rust` invokes rustc on the generated source. No additional type assignability checker is implemented for this target.

Example graph (for explanation, not an interchange format):

```mermaid
flowchart TD
  A[choose: Request] --> B[call evaluate]
  B --> C{decision.accepted}
  C -->|yes| D[let observed]
  C -->|no| E[return Decision]
  D --> E
  subgraph evaluate
    F{input.available} -->|yes| G[return accepted=true]
    F -->|no| H[return accepted=false]
  end
```

## Validated scope and deliberate exclusions

- Named records with required fields and unconstrained bool, int and str; explicit inputs and outputs; pure expressions, branches, joins and nested declared plan calls. The experimental `plan.name` call uses existing call grammar and is resolved only by this target. It is not yet a shared JS/TS language feature.
- No arbitrary tool calls, approvals, retries, loops, matches, unions, optional fields, numerical refinements or interpolation. Unsupported constructs are rejected rather than silently lowered to weaker types. Integer runtime range, open-record interoperability and structural equivalence of different declared record names require separate design.
- The graph is structured control flow with typed plan boundaries and expression references. Explicit typed data ports and data-flow edges are future work. Source-derived implicit step IDs are not stable under edits; the experimental explicit annotations described below preserve IDs during graph round-trips but are not an execution-version identity.
- Rust compilation rejects wrong arguments, return fields, branch conditions and paths lacking a return. No claim that all arbitrary Figlet documents compile or that this proves external service effects.
- Current output is synchronous pure Rust functions, not a resumable state machine. Durability, external operation contracts, fault-injection conformance, Cloudflare Workflow generation and RustScript packaging remain separate milestones. Do not execute untrusted arbitrary Rust; only this constrained emitter is in scope.

## Initial measurements

1 January 2027, Mac mini, Rust/Cargo 1.89.0, rust-script 0.36.0 (debug), CLI already built. Five distinct semantic changes to the same tiny typed branch/nested-plan fixture, subprocess wall time, all outputs checked; no cold-cache or full-application performance claim.

| Measurement | Median | Range (ms) |
|---|---:|---:|
| Figlet parse/graph/emit (CLI) | 6.2 ms | 3.6–6.5 |
| Figlet check-rust, including rustc metadata compile | 77.9 ms | 72.8–82.4 |
| Direct rustc build executable | 118.7 ms | 116.8–135.4 |
| Native first launch of changed binary | 166.1 ms | 155.3–242.1 |
| Native same binary subsequent run | 6.1 ms | 3.2–7.5 |
| Warm Cargo build executable | 163.3 ms | 154.6–191.0 |
| Cargo built binary first launch | 180.5 ms | 159.2–211.0 |
| Cargo built binary subsequent run | 4.3 ms | 3.1–6.1 |
| rust-script changed script build + run | 330.5 ms | 320.0–500.3 |
| rust-script unchanged cached run | 13.3 ms | 11.4–15.4 |

The first sample for check-rust was 528.8 ms and was excluded from the warm medians. Direct rustc and Cargo build figures exclude first binary launch; rust-script changed-script figure includes execution. The benchmark is reproducible with `python3 scripts/bench-rust-target.py --rust-script /path/to/rust-script`.

## Experimental graph identity and validation follow-up

The existing unannotated syntax still assigns positional `s1`, `s2`, … IDs in source order. The editable graph already owns durable IDs, so `figlet plan` now writes them back explicitly:

```figlet
@mode plan p
@input bool
@output bool
if input
  = @step(s2) return false
else
  = @step(s1) return true
```

The optional `@step(identifier)` immediately after `=` is an experimental, backward-compatible parser annotation. It is not a new effect or idempotency guarantee: it selects an existing AST step ID. Identifiers use the existing ASCII name grammar; every durable step (including nested branches and loops in ordinary source) must be unique within its plan. In mixed source, unannotated steps continue to receive their original ordinal ID counting *all* steps; colliding explicit or implicit IDs are refused, never silently renumbered. Canonical graph output explicitly annotates every durable step. This makes branch edits survive graph → Figlet → graph without moving effect identities to different nodes. Consumers with older parsers will need the updated parser for this annotated output; ordinary unannotated source still parses the same. A stable step ID is not a promise of compatibility across plan edits: the resumable runtime still fences the exact generated program version; no existing checkpoint may be resumed with a changed program.

Graph validation now checks actual executable edges (`next`, `yes`, `no`) separately from structural `join` metadata. It rejects missing targets, cycles, dead nodes, overlapping structured blocks, and joins without a real continuation; nested branches may return early while a sibling reaches an outer continuation. Decompilation checks immutable same-block bindings, literal-reserved names and invalid identifiers, map key duplication and expression shape before either printer or Rust emitter proceeds; strings escape literal braces as well as ordinary JSON-style escapes. Edited schemas with invalid names and duplicate type fields and edited integers beyond Figlet's exact integer range fail closed. Empty/open map schemas are not silently compiled into closed Rust structs. All these restrictions apply to the experimental graph target; they do not narrow the existing general Figlet language checker. The graph remains structured control flow, not an arbitrary DAG or a second type checker. One-arm branch swaps that would produce an empty `if` body are explicitly refused. Named-record `let` inference, structural/open record compilation, fuller logical-operator compatibility, nested declaration/call namespace semantics, typed data ports and general CFG lowering remain future work.
