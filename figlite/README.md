# figlite

[Figlet](https://github.com/kketch/figlet) in TypeScript: parse documents, run plans, render UI. It gives the same syntax tree as the Rust parser, with a type for each part of it.

Its only dependency is [alien-signals](https://github.com/stackblitz/alien-signals).

## Install

figlite is not on npm yet. From a clone of the repository:

```sh
cd figlite && npm install && npm pack
npm install path/to/figlite-0.1.0.tgz    # in your project
```

## Parse

```ts
import { FigletError, parse } from 'figlite';

try {
  const { sections } = parse('@mode data\n{ repo: acme }');
} catch (error) {
  if (error instanceof FigletError) console.log(error.code, error.at); // 'expression-in-data', [2, 9]
}
```

Each section has a `mode`, which tells TypeScript the rest of its type.

## Run a plan

```ts
import { DatabaseSync } from 'node:sqlite';
import { answer, runPlan } from 'figlite';
import { sqliteJournal } from 'figlite/sqlite';

const options = {
  input: { repo: 'acme/api' },
  types,                                                    // the types of the document
  tools: { 'slack.send': (args, { step }) => slack.send(args, { idempotencyKey: step }) },
  journal: sqliteJournal(new DatabaseSync('runs.db'), 'run-42'),
};
const result = await runPlan(plan, options);
```

`result.status` is one of:

- `done`, with the `output`;
- `ui`, with a piece of `ui` to give to `render`. It is plain JSON, so it can go to a browser first;
- `waiting`, with the `approvals` that need an answer.

```ts
if (result.status === 'waiting') {
  for (const approval of result.approvals) await answer(options.journal, approval, await ask(approval.prompt));
  await runPlan(plan, options);                             // goes on from there
}
```

When a tool throws, `runPlan` throws the same error. Run the plan again with the same journal to retry: the steps that completed are not called again.

A tool is called again when the process stopped before its result was written. `step` stays the same, use it as an idempotency key.

A journal is an object with `get` and `set`. The default one is in memory. `sqliteJournal` needs Node 22.13 or later, for `node:sqlite`.

## Render UI

```ts
import { effect } from 'alien-signals';
import { render } from 'figlite';

const { nodes, dispose } = render(ui, document, {
  props: { repo: 'acme/api' },
  types,
  components: {
    Card(document, props, children) {
      const section = document.createElement('section');
      const title = document.createElement('h2');
      effect(() => { title.textContent = String(props['title']); });
      section.append(title, children);
      return section;
    },
  },
  onEmit: (event, payload) => console.log(event, payload),
  onRun: (plan, input) => fetch(`/plans/${plan}`, { method: 'POST', body: JSON.stringify(input) }),
});
document.body.append(nodes);
```

A component is a function that returns a DOM node. Reading a prop inside an `effect` follows its changes.

## Types

`validate(value, type, types)` lists the problems of a value, and `toJSONSchema(types, 'Issue')` compiles types to JSON Schema. Checking a whole document before it runs is only in the Rust version, with `figlet check`.

## How it is written

The types do the work: the syntax tree cannot hold an operator with the wrong number of arguments, a plan is either done, waiting or returning UI, and every `switch` handles every case. There is no `any`, no cast and no `!`, `npm run check` makes sure of it.
