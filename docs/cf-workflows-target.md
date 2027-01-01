# Experimental Cloudflare Dynamic Workflows target

This prototype lowers the existing [`PlanGraph`](../crates/figlet-core/src/plan_graph.rs) into a deterministic intermediate representation (`WorkflowModule`) and renders TypeScript `WorkflowEntrypoint` classes compatible with both standalone Cloudflare Workflows and `@cloudflare/dynamic-workflows` Dynamic Workers.

It intentionally does not modify `PlanGraph`, the native Rust target, or `figlite`. No deployment, Wrangler invocation, or Cloudflare API calls are performed.

## Try it

```sh
cargo test --locked --workspace
cargo clippy --locked --all-targets -- -D warnings
cargo run --locked -p figlet-cli -- cf-workflow examples/rust-plan.figlet
```

## Generated shape

`cf_workflows_target::to_workflow_ir` converts a validated `PlanGraph` into a `WorkflowModule` containing typed record interfaces (`T_<Name>`), one workflow definition per `GraphPlan`, and a `StepConfig` matching Cloudflare's documented defaults (`retries: { limit: 5, delay: "10 seconds", backoff: "exponential" }`, `timeout: "10 minutes"`).

`cf_workflows_target::render_typescript` (and `to_cf_workflow`) renders:

- `import { WorkflowEntrypoint, type WorkflowEvent, type WorkflowStep, type WorkflowStepConfig } from "cloudflare:workers";`
- `export type Env = Record<string, never>;` (the current `PlanGraph` subset has no external bindings)
- `DEFAULT_STEP_CONFIG` plus only the runtime helpers actually used (`figletTruthy`, `figletEq`) so generated code avoids unused-local warnings
- one `async function run_<plan>(v_input, step, stepPrefix)` helper per plan
- one `export class Wf_<plan> extends WorkflowEntrypoint<Env, Input>` entrypoint per plan calling `run_<plan>(event.payload, step, "<plan>/")`

### Loading as a Dynamic Worker

With `@cloudflare/dynamic-workflows`, a deployed Worker Loader serves the generated TypeScript module on demand and resolves the desired entrypoint class (for example `stub.getEntrypoint("Wf_choose")`). Do not place secrets in the metadata passed to `wrapWorkflowBinding`, because Cloudflare persists that metadata in the event payload and exposes it via `instance.status()`.

### Determinism and step naming

- All collections in the lowering and validation passes use `BTreeMap`/`BTreeSet`; no timestamps, randomness, or mutable module-level state are emitted.
- Step names follow `<root>/<call_step>/<callee>/.../<step>` (for example `choose/s1/evaluate/s1` and `choose/s2`).
- Nested plan calls invoke the callee's async helper directly with a prefixed `stepPrefix` instead of wrapping it inside an outer `step.do()`, following Cloudflare's rule against nested steps and preventing step-name collisions when the same plan is called multiple times.
- Validation enforces Cloudflare's documented bounds: step names <= 256 characters, step timeout in `1ms..=30 minutes`, retries <= 10,000, `waitForEvent` types matching `[A-Za-z0-9_-]{1,100}` (no `.`), wait/sleep durations <= 5 years (`waitForEvent` >= 1 second), and unique step IDs per workflow.
- Local bindings are prefixed with `v_`, helpers with `run_`, types with `T_`, and exported classes with `Wf_`. JSON record field names are preserved verbatim (quoted when containing `-`).

## Construct mapping

| `PlanGraph` / Figlet construct | Status | Cloudflare Workflows construct |
|---|---|---|
| Named record type (`type Name = { ... }`) | Supported | `export interface T_Name { ... }` (JSON field names preserved) |
| Primitives `bool`, `int`, `str` (unconstrained) | Supported | `boolean`, `number` (validated to 53-bit JS safe range), `string` |
| `@mode plan <name>` with `@input` / `@output` | Supported | `async function run_<name>` + `export class Wf_<name> extends WorkflowEntrypoint<Env, Input>` |
| `GraphNode::Let` | Supported | Pure `const v_<name> = ...;` (`void v_<name>;` only if unused) |
| `GraphNode::Branch` (`if` / `else` + join) | Supported | `if (figletTruthy(test)) { ... } else { ... }` with structured join |
| `GraphNode::Call` (`plan.<name>`) | Supported | Direct `await run_<name>(args, step, "${stepPrefix}${step}/<name>/")` (non-recursive DAG) |
| `GraphNode::Return` (`= return expr`) | Supported | `return await step.do<Output>("${stepPrefix}${step}", config, async () => expr)` |
| Operators `not`, `and`, `or`, `eq`, `ne` | Supported | `figletTruthy` (only `false`/`null` are falsy), value-returning short-circuit IIFEs for `and`/`or`, structural `figletEq` |
| IR `WorkflowStmt::StepDo` | IR + fake runtime + emitter | `await step.do(name, config, async () => expr)` (not yet produced by `PlanGraph`) |
| IR `WorkflowStmt::Sleep` | IR + fake runtime + emitter | `await step.sleep(name, duration)` (not yet produced by `PlanGraph`) |
| IR `WorkflowStmt::WaitForEvent` | IR + fake runtime + emitter | `await step.waitForEvent(name, { type, timeout })` reading `.payload` (not yet produced by `PlanGraph`) |
| `each` / `parallel` | Unsupported in `PlanGraph` | Would map to sequential `for` / `Promise.all` with indexed step prefixes `${step}[${i}]/` |
| `await_approval` | Unsupported in `PlanGraph` | Would map to `step.waitForEvent` with `[A-Za-z0-9_-]` event type |
| External tool calls (`= tool.name`) | Unsupported in `PlanGraph` | Would map to `step.do` against declared Worker/tool bindings |
| `match`, arithmetic/comparison ops, lists, indexing, string interpolation | Unsupported in `PlanGraph` | Rejected by `PlanGraph::from_document` |
| Refined primitives (`int(min=0)`), optional fields, unions, `@data`, `@ui`, unnamed plans | Unsupported | Rejected rather than silently weakened or dropped |

## Existing repository fixtures

- `examples/rust-plan.figlet` compiles through `PlanGraph` and `cf_workflows_target`, has a checked-in golden TypeScript snapshot, and is cross-checked for equivalence against both a direct `PlanGraph` edge-walking reference interpreter and `rustc`-compiled `rust_target` output.
- `tests/cases/plan.figlet`, `tests/cases/report.figlet`, and `tests/cases/operators.figlet` are currently rejected by `PlanGraph::from_document` because they use constructs outside the pure graph subset (`parallel`, `each`, `match`, `await_approval`, external tools, arithmetic/ordering operators, optional fields, unions, `@data`, `@ui`, or unnamed plans). Tests explicitly assert that rejection.

## Limitations

- Verification uses an in-process Rust fake step runtime (`crates/figlet-core/tests/cf_workflows_target.rs`) that models `step.do`, `step.sleep`, `step.waitForEvent`, retry/backoff (`constant`, `linear`, `exponential`), `NonRetryableError`, virtual clock, buffered events, event timeouts, 1 MiB non-stream step result limit, step count limit (excluding `step.sleep`), and crash/replay memoization. It does **not** run inside `workerd`, Wrangler, or Cloudflare's production Workflows engine.
- `PlanGraph` does not yet emit `StepDo` (for external tools), `Sleep`, `WaitForEvent`, loops, or `Promise.all` parallelism; those primitives exist in `WorkflowStmt` solely so the IR, emitter, and fake runtime cover Cloudflare's core step API.
- Rollback handlers (`rollback` / `rollbackConfig`), `step.sleepUntil`, dynamic retry delay functions, and `ReadableStream<Uint8Array>` step outputs are not emitted.
- Because `step.do` wraps every `= return`, pure workflows always execute at least one durable step (satisfying Cloudflare's requirement that `run()` contains at least one step call), but also persist final return values (subject to the 1 MiB non-stream limit).
- JavaScript `number` limits integers to `-(2^53 - 1)..=(2^53 - 1)`; values outside this range are rejected.
- `PlanGraph` step IDs (`s1`, `s2`, ...) are parser-assigned per plan rather than durable versioned edit identities. Direct graph edge edits preserve each node's step ID, while reparsing `PlanGraph::to_figlet()` reassigns them sequentially; renaming or reordering steps breaks replay compatibility with an existing instance's persisted state.
- `figletTruthy` treats `false`, `null`, and `undefined` as falsy; generated TypeScript does not emit runtime schema validation for incoming `event.payload` (TypeScript type parameters are compile-time only).

## Cloudflare documentation URLs relied on

- https://developers.cloudflare.com/dynamic-workers/usage/dynamic-workflows/
- https://developers.cloudflare.com/workflows/build/workers-api/
- https://developers.cloudflare.com/workflows/build/rules-of-workflows/
- https://developers.cloudflare.com/workflows/build/sleeping-and-retrying/
- https://developers.cloudflare.com/workflows/build/events-and-parameters/
- https://developers.cloudflare.com/workflows/reference/limits/
