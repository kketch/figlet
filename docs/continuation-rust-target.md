# Experimental explicit typed Rust continuation target

This small native experiment builds on the graph-validation follow-up and does not replace the earlier [replay target](resumable-rust-target.md). The same existing plan source, `@step` identities, and validated structured graph are used for both. No idempotency language feature was added.

```sh
cargo run --locked -p figlet-cli -- check-rust examples/continuation-plan.figlet --continuation
cargo run --locked -p figlet-cli -- rust examples/continuation-plan.figlet --continuation
cargo run --locked -p figlet-cli -- check-rust examples/continuation-plan.figlet --resumable
cargo test --locked --workspace
```

## What is compiled

The generator traverses executable nodes and structured branch joins to compute the lexical bindings available at each node. It emits a private Rust enum with a distinct typed `AtN { ... }` variant per graph node, a `WaitN { ..., pending_prompt: String }` variant per approval, and `Done(Output)`. Each transition is emitted as a constructor of its actual successor variant, so Rust compilation checks the captured value types and the receiving state. A small capture-shape analysis determines storage types for a primitive literal, named binding, field of a declared required record, or supported boolean expression. It deliberately does **not** implement assignability, structural subtyping, open records, or a replacement Figlet checker. Rust still checks the generated expression, branch boolean, prompt `String`, return value, and each typed successor's fields.

Pure `let` and branch nodes execute only when their `AtN` state is current. A wait evaluates the prompt once and saves it with current typed fields; its receipt maps directly into the successor state with the accepted boolean. The next `advance` starts at that successor, never at the plan entry. A branch can drop local captures on a join, but this first generator does not perform fine-grained liveness pruning within a lexical scope. The state is explicit, not a generator/async stack or a serialized interpreter cursor. State tags are tied to the exact emitted artifact (not an independent stable node schema); graph step IDs instead identify approval receipts.

`Checkpoint::to_bytes/from_bytes` use a bounded binary `FIGC1` codec shared with the replay implementation. The exact generated artifact string including runtime is the current version fence, just as in the replay experiment. A wrong artifact, run, root, step or prompt is refused. Identical receipt redelivery does not advance or mutate state; conflicting receipt is refused. On `advance` and receipt acceptance, mutate a copy and validate its encoding before committing. An `executed_nodes()` counter is persisted as an instrumentation receipt so tests observe which transitions really ran. The existing replay Rust on the unchanged example is byte-for-byte identical after extraction of the shared binary codec.

## Evidence exercised

Tests compile and execute standalone Rust binaries on macOS. The example's first suspension visits 3 nodes (two lets plus approval); repeated polling remains 3. Persisting the receipt moves to the continuation. A new OS process then executes only the chosen branch, its local binding and second approval, taking the count to 6, never 9. Completion advances the last return to 7. A simulated exit after advancement and before persistence leaves the earlier saved continuation intact; restarting revisits only the uncommitted suffix, not the acknowledged prefix. Tests also compare all eight combinations of the input gate and both approval answers against the replay target, check identical approval paths/prompts and final typed values, exercise a join that discards branch-local fields, and check rejected wrong types through `rustc`. The CLI uses a temporary source file for `rustc` instead of blocking on piped input/output for large generated source. No provider, cloud, or external effect is invoked.

## Limits / host obligations

- One named root plan; pure `let`, `if/else`, approval and terminal value `return`. Nested plan calls (typed caller-stack frames), iteration/parallelism, arbitrary DAGs, external tools and branch shadowing are explicitly refused. No general dataflow/liveness optimizer; captures are all in-scope values, not only live variables.
- Same constrained primitive/named-record and operator subset as the existing Rust backend. Named structural record inference in `let`, open/optional/union or refined schemas, and general Figlet logical semantics beyond booleans are not implemented. Unsupported inputs fail explicitly or by Rust compilation.
- `FIGC1` does not interoperate with replay `FIGR1` checkpoints and does not migrate across code versions. The version fence is exact emitted text, not a production content-addressed repository. An authenticated host must persist and bind the trusted artifact and receipt provenance, implement atomic compare-and-swap/lease around state, and prevent untrusted state modification. The binary serialization is neither an authentication signature nor proof against malicious bytes with valid shapes.
- The only durable event is a test-host approval receipt, not a real external side effect. At-least-once I/O, effect idempotency, provider reconciliation after ambiguous failures, Cloudflare execution equivalence, typed error channels, call-stack and parallel continuations remain separate future work. A crash before checkpoint persistence can re-execute pure computation after the last durable boundary, which is safe in this subset. No claim of exactly-once external behavior.
