# The Figlet language

Version 0.1. The documents in [`tests/`](../tests) are the reference for what parses and what does not: both implementations run all of them.

## What the modes share

A document is a list of sections. Each one starts with `@mode data`, `@mode schema`, `@mode plan` or `@mode ui`, at the start of a line.

- **Indentation** is 2 spaces per level. A block is what is indented below a line, there is no closing brace or keyword. Tabs are not allowed. Inside brackets, line breaks and indentation are free.
- **Comments** go from `//` to the end of the line. In the text of an element, `//` needs a space before it, so URLs are fine.
- **Commas** between the items of a list, a map or a type are optional.

### Values

| | |
|---|---|
| `null` `true` `false` | |
| `12` `-0.5` `1e3` | As in JSON. Integers are limited to 53 bits, because other JSON parsers would change larger ones. |
| `"Hello {user.name}"` | `{expr}` inserts a value. Escapes are the ones of JSON, plus `\{` and `\}`. |
| `[1 2 3]` | |
| `{ id: 1, "other key": 2 }` | Keys only need quotes when they are not made of letters, digits, `_` and `-`. |

### Expressions

`user.name` reads a field and `items[0]` an item. A field or an item that does not exist is `null`, and reading a field of `null` is an error.

Operators come first, between parentheses:

| | |
|---|---|
| `(== a b)` `(!= a b)` | Compares any two values, including lists and maps |
| `(> a b)` `(>= a b)` `(< a b)` `(<= a b)` | Numbers |
| `(+ a b c)` `(- a b)` `(* a b)` `(/ a b)` | Numbers |
| `(and a b c)` `(or a b c)` | Returns the value that decides the result, so `(or limit 10)` gives a default |
| `(not a)` | |
| `(len a)` | Items of a list, entries of a map or characters of a string |

The symbols also have names: `eq` `ne` `gt` `gte` `lt` `lte` `add` `sub` `mul` `div`. `(gt a b)` is the same as `(> a b)`, down to the syntax tree. A symbol needs a space after it.

Only `null` and `false` are false. `0` and `""` are values like any other: `(or 0 10)` is `0`.

Expressions are pure. They cannot call a tool or change anything.

`as |name|` binds a name for the lines that follow it, or for the block below it. A binding never changes, and the same block cannot bind a name twice.

`@data` before a list or a map makes it plain data, where `{` in strings has no special meaning.

## `@mode data`

JSON with less to write. Every JSON document is valid, except the ones that have the same key twice in a map or an integer over 53 bits. The braces of a map can be left out, with one entry per line:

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

Expressions are an error, and strings are taken as they are.

## `@mode schema`

```figlet
@mode schema

type Issue = {
  id: int
  title: str(min=1)
  state: "open" | "closed"
  comments: int(min=0)
  labels?: [str]
}
```

| | |
|---|---|
| `str` `int` `num` `bool` `null` `any` | Built-in types |
| `int(min=0, max=10)` `num(min=0)` | |
| `str(min=1, max=20, pattern="^[a-z]+$")` | `min` and `max` are lengths |
| `"open"` `1` `true` | A value is a type |
| `A \| B` | Either one |
| `[T]` | List |
| `{ a: T, b?: T }` | Map, `?` is for fields that can be missing. `{}` is any map. |

Declared types start with an uppercase letter.

Types compile to JSON Schema, draft 2020-12, and can be read back from it. A map accepts fields that its type does not have, as in JSON Schema. Reading a schema fails when it uses something that Figlet types do not have, such as `format` or `additionalProperties: false`, because dropping it would accept more than the schema does.

## `@mode plan`

A plan calls tools. It always ends: there are no loops other than over a list, and no recursion.

```figlet
@mode plan notify_owners
@input { repo: str, min_comments?: int }
@output { notified: int }

= let (github.list_issues { repo: input.repo, state: "open" }) as |issues|

= each issues as |issue|
  if (> issue.comments (or input.min_comments 5))
    = slack.send { to: issue.owner, text: "Hot issue: {issue.title}" }

= return { notified: (len issues) }
```

`@input` and `@output` are optional. The name after `@mode plan` is too, it is what `run` uses in the UI.

A line that starts with `=` is a durable step:

| | |
|---|---|
| `= tool.name { ... }` | Calls a tool |
| `= let (tool.name { ... }) as \|result\|` | Calls a tool and binds its result |
| `= each list as \|item\|` | Runs the block for each item, in order |
| `= parallel list as \|item\|` | Same, several at a time |
| `= await_approval "Deploy?" as \|approved\|` | Stops until someone answers, `approved` is true or false |
| `= return value` | Ends the plan |
| `= return @ui Card ...` | Ends the plan with a piece of UI, on the same line or in the block below |

The other lines are pure:

| | |
|---|---|
| `let name = value` | |
| `if` / `else if` / `else` | |
| `match value` | Runs the block of the first pattern that fits |

```figlet
match issue.state
  "open" | "reopened"
    = tracker.assign { id: issue.id }
  "closed"
    = tracker.archive { id: issue.id }
```

A pattern is a value or a built-in type, and `|` separates several of them. `else` is for the rest. Without it, the checker makes sure that every case is there.

`= return` is not allowed in a `parallel` block, the result would depend on which iteration ends first.

### Durable steps

Each step has an identifier that only depends on the source, `s3` or `s2[0]/s3` for one in a loop. The runtime writes the result of each call and each approval to a journal, under that identifier. When the plan runs again with the same journal, it reads those results and goes on from the first missing one.

If a process stops after a tool was called and before the journal was written, the tool is called again. Tools get the identifier of the step to recognize that.

A journal belongs to one version of a plan. When a step does not do what the journal says it did, the run stops.

## `@mode ui`

```figlet
@mode ui
@props { percent: num, repo: str, can_edit: bool }

signal expanded = false

Card title="A small report"
  p.ws-small Built: {props.percent}%

  if props.can_edit
    button.btn-primary @click=(run notify_owners { repo: props.repo })
      "Notify Owners"

  button.btn-ghost @click=(set expanded (not expanded))
    if expanded "Hide Details" else "Show Details"
```

The first word of a line says what it is:

| | |
|---|---|
| `p` `button.primary.large` | An HTML element, with its classes |
| `Card` | A component of the host. When the document has a type named `CardProps`, its props are checked. |
| `"text {expr}"` | Text on its own |
| `if` / `else if` / `else` | The one-line form takes strings |
| `each list as \|item\|` | |

Attributes come next, `name="text {expr}"` or `name={expr}`. `null` and `false` remove the attribute. The rest of the line is text, with `{expr}` in it. It can be in quotes, which are needed when it starts like an attribute.

`signal name = value` declares a value that can change, before the first element. What reads it is updated when it does, and nothing else is.

`@click`, `@submit` and `@change` run an action:

| | |
|---|---|
| `(set name value)` | Changes a signal |
| `(emit "name" value)` | Tells the host, the value is optional |
| `(run plan value)` | Asks the host to run a plan, the value is its input |

In an action, `event.value` and `event.checked` are the ones of the input it comes from.

Documents can be written by a model or by a user, so they cannot run code or load a page: `script`, `style`, `iframe` and similar elements do not exist, attributes cannot be `style` or start with `on`, and URLs that are not relative, `http`, `https`, `mailto` or `tel` are left out.

## Checks across modes

Only the Rust version has these, with `figlet check`:

- types exist, and plans and the UI only read what is there;
- a value that can be `null` gets a default before it is used;
- tools are called with their input type, and their results have their output type. The types come from a list of tools in the format of MCP, where schemas can refer to the types of the document as `#/$defs/Name`;
- `match` covers every case;
- a plan returns its `@output` whichever way it goes;
- `run` gives a plan its `@input`.

When a plan or the UI runs, figlite checks the values themselves, with the constraints.
