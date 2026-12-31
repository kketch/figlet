# Figlet

[![CI](https://github.com/kketch/figlet/actions/workflows/ci.yml/badge.svg)](https://github.com/kketch/figlet/actions/workflows/ci.yml)

One small language for data, schemas, durable workflows and reactive UI. It is made to be short to write, for people and for language models, and to be checked before it runs.

```figlet
@mode schema

type Issue = { id: int, title: str, comments: int, owner: str }

@mode plan notify_owners
@input { repo: str }
@output { notified: int }

= let (github.list_issues { repo: input.repo }) as |issues|

= each issues as |issue|
  if (> issue.comments 5)
    = slack.send { to: issue.owner, text: "Hot issue: {issue.title}" }

= return { notified: (len issues) }

@mode ui
@props { repo: str }

signal expanded = false

Card title="Issues of {props.repo}"
  button @click=(run notify_owners { repo: props.repo }) Notify owners
  button @click=(set expanded (not expanded))
    if expanded "Hide details" else "Show details"
```

A document has one or more modes, which share the same values, expressions and indentation:

| | | compiles to |
|---|---|---|
| `@mode data` | JSON with less to write | JSON |
| `@mode schema` | Types | JSON Schema, and back |
| `@mode plan` | Steps that call tools, and resume where they stopped | JavaScript |
| `@mode ui` | Elements and components that follow signals | JavaScript |

[The language](docs/language.md) describes all of it, and [SoundMode](docs/sound-mode.md) what comes next.

Not to be confused with FIGlet, the program that draws large letters.

## What is in here

- [`crates/figlet-core`](crates/figlet-core): the parser, the type checker and the compiler, in Rust. No dependencies other than serde.
- [`crates/figlet-cli`](crates/figlet-cli): the `figlet` command.
- [`figlite`](figlite): the same parser in TypeScript, with what runs plans and renders the UI.
- [`editors`](editors): syntax highlighting for VS Code, JetBrains, Vim, Neovim, Sublime Text and Emacs.
- [`tests`](tests): documents that both parsers read, with the tree or the error that they should give.

## Command line

```sh
cargo install --git https://github.com/kketch/figlet figlet-cli
```

```sh
figlet check report.figlet --tools tools.json   # report syntax and type errors
figlet json config.figlet                       # compile @mode data to JSON
figlet schema report.figlet --type Issue        # compile @mode schema to JSON Schema
figlet import schema.json                       # turn a JSON Schema into @mode schema
figlet js report.figlet                         # compile plans and UI to a JavaScript module
figlet ast report.figlet                        # print the syntax tree
```

`tools.json` is the list of tools that a plan can call, in the format of MCP. With it, `check` knows what each tool takes and returns:

```
report.figlet:13:56: Issue has no field `body` [unknown-field]
```

## Running plans and UI

```js
import { parse, render, runPlan } from 'figlite';

const { sections } = parse(source);
const plan = sections.find(section => section.mode === 'plan');

const result = await runPlan(plan, {
  input: { repo: 'acme/api' },
  tools: {
    'github.list_issues': ({ repo }) => github.issues(repo),
    'slack.send': message => slack.send(message),
  },
});
```

A plan can only call the tools that you give it. [figlite](figlite) shows how to keep its journal, answer approvals and render the UI.

## Development

```sh
cargo test                                      # Rust
cd figlite && npm install && npm test           # TypeScript
cd editors/test && npm install && npm test      # editors
```

A change to the syntax goes in both parsers. Add a document to `tests/cases` or `tests/errors`, and run `UPDATE=1 cargo test` to write the trees again.

## License

MIT
