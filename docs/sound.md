# Sound

A proposal, not implemented yet. It has two parts: plans that the type checker can vouch for, and the syntax that the most common agent code needs.

"Sound" is meant as in type systems: once a plan passes the check, no value has the wrong type while it runs. Tools can still fail, and a division by zero is still an error.

## Status

| | |
|---|---|
| Type checker for schemas, plans and UI | Done in Rust, `figlet check` |
| Exhaustive `match` on literals and built-in types | Done |
| `= parallel`, `= await_approval`, durable steps | Done |
| Symbols for operators, `(> a b)` | Done |
| `@mode sound plan`, `@tool` | To do |
| Reading JSON Schema in figlite | To do, done in Rust |
| `paginate`, `concurrency=`, `on_err`, `retry` | To do |
| Results of a `parallel` as a list | To do |
| `filter`, `map`, `take` | To do |
| `pattern -> step`, `_`, destructuring in `match` | To do |

## Sound plans

```
@mode sound plan close_stale
@input { repo: str }
@tool github.list_issues { repo: str } -> [Issue]
```

Today's checker lets through what it cannot be sure of. In a sound plan, that is an error:

- **Tools are declared**, with the types they take and return. Results are validated when they arrive, and a wrong one stops the plan at that step.
- **`any` is not accepted everywhere.** A `match` has to give it a type before it is used.
- **`match` narrows.** In an arm, the value has the type of its pattern. Patterns can be any type: `Issue`, `[str]`, `int(min=0)`.
- **Constraints have to follow from what is known.** An `int` is not accepted as an `int(min=0)`, a `match` can check it.
- **Fields that a type does not mention can still be there**, with any value. A `{ a: str }` that comes from a tool is not accepted as a `{ a: str, b?: int }`.
- **The checker is only in Rust.** `figlet check` runs before the plan does, figlite only validates the input and the results of the tools.

To test the claim itself: generate random plans, keep the ones that pass, run them on random data of the right types, and require that no type error ever happens.

## Code Mode in TypeScript, and in Figlet

The patterns that models write most when they call tools with code. They are test cases for the grammar, and examples to teach it to a model.

The Figlet versions are what the syntax should become. The source of this list had lost the `as |name|` bindings and part of the expressions, they are filled in here with a best guess.

### 1. Pagination

Models often write endless loops, or forget to accumulate the pages. Here the number of pages has a limit.

```ts
let all = [], cursor = null;
do {
  const res = await github.list_prs({ repo: input.repo, after: cursor });
  all.push(...res.items);
  cursor = res.page_info.end_cursor;
} while (cursor);
```

```
= paginate (github.list_prs { repo: input.repo }) cursor_param="after" next="page_info.end_cursor" max_pages=10 as |all|
```

Open question: the source does not say which field has the items of a page, `items` here.

### 2. Parallel calls, then their results

Models often make the calls one after the other, or forget that one can fail.

```ts
const results = await Promise.allSettled(repos.map(r => github.get_stats({ repo: r })));
const ok = results.filter(r => r.status === 'fulfilled').map(r => r.value);
```

```
= parallel repos concurrency=5 as |r|
  = github.get_stats { repo: r }
  on_err -> null
```

The results are a typed list, without the null ones. Open question: how that list gets a name, since `as |r|` names the item.

### 3. Search, filter, transform, return a summary

The main reason for Code Mode: turn a response of 50 KB into 200 tokens before the model reads it.

```ts
const logs = await cf.logs.query({ zone: input.zone });
const errors = logs.filter(l => l.status >= 500).map(l => ({ path: l.path, status: l.status }));
return { total_5xx: errors.length, sample: errors.slice(0, 5) };
```

```
= let (cf.logs.query { zone: input.zone }) as |logs|
let errors = (filter logs |l| (>= l.status 500))
= return {
  total_5xx: (len errors)
  sample: (take 5 (map errors |l| { path: l.path, status: l.status }))
}
```

### 4. One branch for each state

```ts
const deploy = await cf.deployments.get({ id: input.id });
if (deploy.status === 'active') {
  return { ok: true, url: deploy.url };
} else if (deploy.status === 'failed') {
  await slack.send({ to: '#alerts', text: deploy.error });
  return { ok: false, reason: deploy.error };
} else {
  return { ok: false, reason: 'still_building' };
}
```

```
= let (cf.deployments.get { id: input.id }) as |deploy|

match deploy.status
  "active" -> = return { ok: true, url: deploy.url }
  "failed" ->
    = slack.send { to: "#alerts", text: deploy.error }
    = return { ok: false, reason: deploy.error }
  _ -> = return { ok: false, reason: "still_building" }
```

This works today without the arrows: the steps go in a block below the pattern, and `_` is written `else`.

### 5. Approval before a change in production

In TypeScript, stopping in the middle for a person means saving the state by hand.

```ts
const diff = await d1.preview_migration({ sql: input.sql });
const approved = await interrupt({ preview: diff }); // from an external framework
if (approved) {
  return await d1.exec({ sql: input.sql });
}
```

```
= let (d1.preview_migration { sql: input.sql }) as |diff|
= await_approval "Apply migration ({diff.rows_affected} rows)?" as |approved|

match approved
  true -> = d1.exec { sql: input.sql }
  false -> = return { aborted: true }
```

This works today too, without the arrows.

## Why `match` is in the core

- **It is exhaustive.** When `deploy.status` is `"active" | "building" | "failed"`, a `match` that forgets `"building"` and has no `_` does not pass the check. APIs return this kind of union all the time, and models forget cases.
- **It can take values apart**, by the shape of the JSON:

  ```
  match res
    { ok: true, data } -> = return data
    { ok: false, code: 429 } -> retry 3 backoff="exp"
    { ok: false, error } -> = return { failed: error }
  ```

- **Models already know `pattern -> expression`** from Rust, Elixir, Scala and Haskell, and it is shorter than `else if`.

## More cases to add

- Several APIs chained together
- UI returned from a `match`
- Another tool when the first one fails
