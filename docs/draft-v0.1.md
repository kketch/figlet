# Figlet v0.1, the draft

The text that the language started from, kept as it was. [The language](language.md) describes what is implemented.



## 1. Shared Lexical & Syntactic Core

All four modes share the exact same tokenizer, indentation rules, and value primitives:
- Indentation: 2 spaces per block level (no closing braces } or end keywords needed for blocks).
- Comments: // single line
- Primitives: null, bool (true/false), int, float, str ("..." with {expr} interpolation), list ([...]), map ({ k: v } with optional commas and unquoted keys).
- Expressions (Prefix S-Exprs & Dot Paths):
  - Field access: user.profile.name, items[0]
  - Pure operators: (eq a b), (gt a b), (and x y), (or x y), (not x), (add a b), (len list)
- Bindings: as |name| introduces a lexically scoped, immutable binding.
- Mode Header / Switching: Files or blocks declare their mode via @mode <data|schema|plan|ui> (or switch inline when embedding UI inside a plan or data inside UI).

## 2. Mode 1: @mode data (JSON-Compatible Data)

A token-minimal superset of JSON that compiles 1:1 to strict RFC 8259 JSON.
- Rules: No trailing commas required, unquoted identifier keys allowed, multiline strings supported, and indentation-based object blocks optional for deeply nested configs.
- Guarantee: Pure data—expressions, side effects (=), and signals are forbidden at parse time.
```figlet
@mode data
{
  repo: "acme/api"
  threshold: 5
  tags: ["urgent" "backend"]
  meta:
    owner: "alice"
    active: true
}
```

## 3. Mode 2: @mode schema (Compact JSON Schema)

A human- and LLM-readable structural type language that compiles bi-directionally to/from standard JSON Schema (Draft 2020-12).
- Built-in Primitives: str, int, num, bool, any, null
- Modifiers:
  - Optional field: field?: type
  - Union / Enum: "open" | "closed" or int | str
  - Array: [type]
  - Constraints (inline refinement): int(min=0, max=100), str(pattern="^[a-z]+$")
- Named Types: type Name = ...
```figlet
@mode schema

type Issue = {
  id: int
  title: str
  state: "open" | "closed"
  comments: int(min=0)
  owner: str
  labels?: [str]
}

type ReportParams = {
  repo: str
  min_comments?: int
}
```

## 4. Mode 3: @mode plan (Durable Execution Plan)

A total (non-Turing-complete), capability-checked workflow DSL where every effectful step is explicitly marked with = for automatic durable checkpointing.
- Effectful Step (=): Every line starting with = represents a durable side-effect (step(id, ...)). If the runtime crashes or pauses, completed = lines replay from SQLite/state log without re-executing.
- Control Flow:
  - = let (<tool> <arg_map>) as |binding| — Invoke an external tool/RPC and bind its typed result.
  - = each <iterable> as |item| — Sequential durable iteration (each iteration receives a deterministic step ID loop_idx).
  - = parallel <iterable> as |item| — Bounded concurrent durable fan-out.
  - if <bool_expr> / else — Pure branching (not checkpointed unless containing = steps).
  - match <expr> — Exhaustive pattern matching on unions/enums.
  - = await_approval <prompt_str> as |approved| — Suspends durable execution until human-in-the-loop signal arrives.
  - = return <expr> — Terminates the plan and returns a schema-validated JSON value (or a @mode ui component).
```figlet
@mode plan
@input ReportParams
@output { notified: int }

= let (github.list_issues { repo: input.repo, state: "open" }) as |issues|
let count = 0

= each issues as |i|
  if (gt i.comments (or input.min_comments 5))
    = slack.send { to: i.owner, text: "Hot issue: {i.title}" }
    // Pure local state update or durable return

= return { notified: (len issues) }
```

## 5. Mode 4: @mode ui (Reactive Component Tree with Signals & Actions)

Your existing component syntax, unified with Figlet's expression evaluator, signals, and action dispatchers.
- Elements & Components:
  - Lowercase tag (div, p, button) → HTML element; .class-name attaches CSS classes directly (p.ws-small).
  - Uppercase tag (Card, StatusChip) → Typed UI component (props validated against @mode schema).
- Props & Text:
  - key="literal" or key={expr} for reactive bindings.
  - Inline text with {expr} interpolation.
- Signals (Reactive State):
  - signal <name> = <initial_value> — Declares fine-grained reactive state scoped to the component tree.
  - Updates automatically re-render dependent text {count} or props without diffing the whole tree.
- Actions (Event Handlers & Plan Triggers):
  - @click=<action_expr> (or @submit, @change).
  - Actions can mutate signals (set count (add count 1)), emit host events (emit "approve" { id: data.id }), or trigger a durable @mode plan (run notify_owners { repo: data.repo }).
```figlet
@mode ui
@props { percent: num, repo: str, can_edit: bool }

signal expanded = false
signal status = "View only"

Card title="A small report"
  p.ws-small Built: {props.percent}%
  StatusChip label={status} outcome="success"

  if props.can_edit
    button.btn-primary @click=(run escalate_issues { repo: props.repo })
      "Notify Owners"

  button.btn-ghost @click=(set expanded (not expanded))
    if expanded "Hide Details" else "Show Details"
```

## 6. How the Four Modes Compose Together (The "Superpower")

Because all four modes live in the same Rust parser crate, a single Figlet document can seamlessly cross boundaries with full end-to-end static typechecking:
1. @mode schema defines ReportData.
2. @mode plan fetches API data, validates it against ReportData, and ends with = return @ui Card ...—meaning your durable agent can return live, interactive UI components directly as the output of an execution plan (similar to Generative UI / MCP Apps), with every button click wired back to a typed durable action.
3. Single Rust Crate (figlet-core) compiles to WASM/native and outputs:
  - JSON (from data)
  - JSON Schema (from schema)
  - Durable JS / AST (from plan)
  - DOM / HTML + Signals runtime (from ui)
