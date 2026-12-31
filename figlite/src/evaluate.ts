// SPDX-License-Identifier: MIT
// Expressions are pure: they read the scope and return a value, and never call anything else.
import type { BinaryOp, Call, Expr, Json, JsonMap, Part, Pos } from './ast.ts';
import { FigletError } from './error.ts';
import { equal, get, isInt, isList, isTruthy, textLength, toText } from './json.ts';

/** The names an expression can read, from the innermost to the outermost. */
export type Scope = { readonly name: string; readonly read: () => Json; readonly outer: Scope } | null;

export const bind = (outer: Scope, name: string, value: Json): Scope => ({ name, read: () => value, outer });

/** Every binding with its current value, the inner ones win */
export function scopeValues(scope: Scope): JsonMap {
  return scope ? { ...scopeValues(scope.outer), [scope.name]: scope.read() } : {};
}

export function evaluate(expr: Expr, scope: Scope): Json {
  switch (expr.kind) {
    case 'literal': return expr.value;
    case 'string': return evaluateText(expr.parts, scope);
    case 'list': return expr.items.map(item => evaluate(item, scope));
    case 'map': return Object.fromEntries(expr.entries.map(({ key, value }) => [key, evaluate(value, scope)]));
    case 'name': return lookup(scope, expr.name, expr.at);
    case 'field': return field(evaluate(expr.object, scope), expr.name, expr.at);
    case 'index': return index(evaluate(expr.object, scope), evaluate(expr.index, scope), expr.at);
    case 'call': return call(expr, scope);
  }
}

export const evaluateText = (parts: readonly Part[], scope: Scope): string =>
  parts.map(part => typeof part === 'string' ? part : toText(evaluate(part, scope))).join('');

/** The items of `each` and `parallel` */
export function evaluateList(expr: Expr, scope: Scope): readonly Json[] {
  const items = evaluate(expr, scope);
  if (!isList(items)) throw mismatch('a list', expr.at);
  return items;
}

const mismatch = (expected: string, at: Pos) => new FigletError('type-mismatch', `expected ${expected}`, at);

function lookup(scope: Scope, name: string, at: Pos): Json {
  for (let binding = scope; binding; binding = binding.outer) if (binding.name === name) return binding.read();
  throw new FigletError('unknown-name', `\`${name}\` is not defined`, at);
}

/** A field that a map does not have is null, but only maps have fields */
function field(object: Json, name: string, at: Pos): Json {
  if (object === null) throw new FigletError('possibly-null', `cannot read \`${name}\` of null`, at);
  if (typeof object !== 'object' || isList(object)) throw mismatch('a map', at);
  return get(object, name);
}

function index(object: Json, key: Json, at: Pos): Json {
  if (object === null) throw new FigletError('possibly-null', 'cannot read an item of null', at);
  if (typeof object !== 'object') throw mismatch('a list or a map', at);
  if (isList(object)) {
    if (typeof key !== 'number' || !isInt(key)) throw mismatch('an integer index', at);
    return object[key] ?? null;
  }
  if (typeof key !== 'string') throw mismatch('a string index', at);
  return get(object, key);
}

function call(expr: Call, scope: Scope): Json {
  const number = (arg: Expr): number => {
    const value = evaluate(arg, scope);
    if (typeof value !== 'number') throw mismatch('a number', arg.at);
    return value;
  };
  switch (expr.op) {
    case 'not': return !isTruthy(evaluate(expr.args[0], scope));
    case 'len': return length(evaluate(expr.args[0], scope), expr.args[0].at);
    case 'or': case 'and': {
      // Returns the value that decides the result, and does not evaluate the ones after it
      const [first, ...rest] = expr.args;
      let value = evaluate(first, scope);
      for (const arg of rest) {
        if (isTruthy(value) === (expr.op === 'or')) return value;
        value = evaluate(arg, scope);
      }
      return value;
    }
    case 'add': return finite(expr.args.reduce((sum, arg) => sum + number(arg), 0), expr.at);
    case 'eq': return equal(evaluate(expr.args[0], scope), evaluate(expr.args[1], scope));
    case 'ne': return !equal(evaluate(expr.args[0], scope), evaluate(expr.args[1], scope));
    default: return binary(expr.op, number(expr.args[0]), number(expr.args[1]), expr.at);
  }
}

function binary(op: Exclude<BinaryOp, 'eq' | 'ne'>, a: number, b: number, at: Pos): Json {
  switch (op) {
    case 'gt': return a > b;
    case 'gte': return a >= b;
    case 'lt': return a < b;
    case 'lte': return a <= b;
    case 'sub': return finite(a - b, at);
    case 'mul': return finite(a * b, at);
    case 'div': return finite(a / b, at);
  }
}

function finite(value: number, at: Pos): number {
  if (!Number.isFinite(value)) throw new FigletError('number-out-of-range', 'the result is not a finite number', at);
  return value;
}

function length(value: Json, at: Pos): number {
  if (typeof value === 'string') return textLength(value);
  if (value === null || typeof value !== 'object') throw mismatch('a string, a list or a map', at);
  return isList(value) ? value.length : Object.keys(value).length;
}
