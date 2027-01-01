# Experimental resumable Rust target

A second Figlet-only feasibility slice, building on commit 744c952. The same native plan graph now represents approval suspension nodes alongside branches, joins and nested declared plan calls.

```sh
cargo run --locked -p figlet-cli -- check-rust examples/resumable-plan.figlet --resumable
cargo run --locked -p figlet-cli -- rust examples/resumable-plan.figlet --resumable
cargo test --locked --workspace
cargo clippy --locked --all-targets -- -D warnings
```

Generated Rust provides typed start and advance functions per root plan. A checkpoint binds the run ID, root plan, original typed input, approval receipts, pending approval identity and cached typed completion. It encodes state with a bounded binary codec (not JSON). Approval identity includes the run, exact generated program version and nested call path. The graph rejects aliased durable step IDs; a second nested call site must have a different identity. A repeated identical answer is a no-op, incompatible or stale answers are refused. Advancing the completed checkpoint returns the saved result.

This is deterministic replay of **pure** prefixes, rather than a serialized Rust async stack or a single-step program counter. It runs the exact checked generated code until the first unresolved approval. The checkpoint version currently compares the exact emitted program and runtime text (no hash dependency). A production artifact store should retain and address immutable compiled artifacts by cryptographic digest and bind that digest to the run.

## Proof exercised

The integration test compiles a standalone runner with rustc and runs it in separate operating-system processes. The test host atomically replaces the persisted binary checkpoint, syncing the file and parent directory. It:
- Starts and suspends in a nested plan; repeated resume before approval stays at precisely the same request.
- Rejects a wrong run or prompt, accepts an identical duplicate answer, rejects a conflicting answer.
- Persists an answer, exits before advancing, restarts the original executable, exits again before saving the subsequent state, restarts from the prior bytes, and reaches a second distinct nested approval.
- Completes following rejection of the second approval; repeating the completed run returns the recorded output.
- Compiles changed plan code into a different executable; it refuses the original checkpoint.
- Rejects truncation and incompatible prompt types; graph rejects duplicated step IDs.

44 Rust tests pass (40 previous plus 4 new), including the actual CLI entry point. Clippy passes. This tests deterministic interruption and restart boundaries, **not** exactly-once external effects, arbitrary machine failure or malicious checkpoint mutation.

## Boundaries for review

- Only the constrained subset from the first experiment plus approval suspension is supported. The pure Rust target continues to reject approvals rather than silently erase their effects.
- Authentication of approval responses, a persistent transaction/lease around concurrent checkpoint reads/writes, receipt provenance and actual compiled artifact store are host-adapter obligations. The binary format has size limits and validation but is not a security signature. No untrusted state import.
- Replay correctness requires that all code outside the journaled steps is pure, and pinned immutable inputs cannot be changed. External operations and genuine retry/reconciliation must be implemented/tested in a subsequent slice; an effect declaration alone will not make them safe.
- Named record boundaries are currently nominal Rust structs. Explicit typed data-flow edges/ports, schema refinements, open-record semantics, cross-version checkpoint migration, and Cloudflare target parity remain separate design questions. The graph follow-up below preserves step identity on text round-trips.
- No Fingers, Policy Builder, live model calls or Cloudflare deployment involved.

The graph-identity follow-up places explicit `@step(id)` annotations in regenerated Figlet source so unchanged durable nodes retain their IDs across graph edits and reparsing. See the experimental compatibility and collision rules in [rust-target.md](rust-target.md#experimental-graph-identity-and-validation-follow-up). This does **not** make an edited program compatible with an existing checkpoint, widen the replay subset, or prove idempotency of effects.
