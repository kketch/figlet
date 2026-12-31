// SPDX-License-Identifier: MIT
import type { BinaryOp, Entry, Expr, Part, Pos, UnaryOp, VariadicOp } from '../ast.ts';
import type { FigletError } from '../error.ts';
import { dataValue } from './data.ts';
import { DASHED, IDENT_START, type Scanner } from './scanner.ts';

const isUnary = (op: string): op is UnaryOp => /^(not|len)$/.test(op);
const isBinary = (op: string): op is BinaryOp => /^(eq|ne|gte?|lte?|sub|mul|div)$/.test(op);
const isVariadic = (op: string): op is VariadicOp => /^(and|or|add)$/.test(op);

/** The operators that can also be written as a symbol. The tree only has their names. */
const SYMBOLS: ReadonlyMap<string, BinaryOp | VariadicOp> = new Map<string, BinaryOp | VariadicOp>([
  ['==', 'eq'], ['!=', 'ne'], ['>', 'gt'], ['>=', 'gte'], ['<', 'lt'], ['<=', 'lte'],
  ['+', 'add'], ['-', 'sub'], ['*', 'mul'], ['/', 'div'],
]);

export const expr = (s: Scanner): Expr => s.nested(() => {
  const at = s.at();
  const value = primary(s, at);
  // Lists and maps are not followed by a path, so that `[["a"] ["b"]]` is never ambiguous
  return value.kind === 'name' || value.kind === 'call' ? path(s, value, at) : value;
});

/** `.name` and `[index]`, without spaces */
function path(s: Scanner, start: Expr, at: Pos): Expr {
  let object = start;
  for (;;) {
    if (s.peek() === '.' && IDENT_START.test(s.peek(1))) {
      s.pos++;
      object = { kind: 'field', object, name: s.expectIdent(), at };
    } else if (s.eat('[')) {
      s.skipBlank();
      const index = expr(s);
      s.skipBlank();
      s.expect(']');
      object = { kind: 'index', object, index, at };
    } else {
      return object;
    }
  }
}

function primary(s: Scanner, at: Pos): Expr {
  if (s.peek() === '"') {
    const parts = string(s);
    const [text = '', ...rest] = parts;
    return typeof text === 'string' && !rest.length ? { kind: 'literal', value: text, at } : { kind: 'string', parts, at };
  }
  if (s.eat('[')) return { kind: 'list', items: s.until(']', () => expr(s)), at };
  if (s.eat('{')) return { kind: 'map', entries: entries(s), at };
  if (s.eat('(')) return call(s, at);
  if (s.next(/[-0-9]/)) return { kind: 'literal', value: number(s), at };
  if (s.eatWord('@data')) {
    s.skipSpaces();
    return { kind: 'literal', value: dataValue(s), at };
  }
  const name = s.ident();
  switch (name) {
    case null: throw s.unexpected('a value');
    case 'true': return { kind: 'literal', value: true, at };
    case 'false': return { kind: 'literal', value: false, at };
    case 'null': return { kind: 'literal', value: null, at };
    default: return { kind: 'name', name, at };
  }
}

function entries(s: Scanner): readonly Entry[] {
  const keys = new Map<string, Pos>();
  // Like the Rust parser, reports a duplicate only once the whole map could be read
  const duplicates: FigletError[] = [];
  const list = s.until('}', () => {
    const at = s.at();
    const name = key(s);
    if (keys.has(name)) duplicates.push(duplicateKey(s, name, at));
    keys.set(name, at);
    s.skipBlank();
    return { key: name, value: expr(s) };
  });
  const [duplicate] = duplicates;
  if (duplicate) throw duplicate;
  return list;
}

export const duplicateKey = (s: Scanner, name: string, at: Pos): FigletError =>
  s.error('duplicate-key', `\`${name}\` is already set`, at);

/** A map key and its colon */
export function key(s: Scanner): string {
  if (s.peek() !== '"' && !s.next(IDENT_START)) throw s.unexpected('a key');
  const name = s.peek() === '"' ? plainString(s) : s.takeWhile(DASHED);
  s.skipBlank();
  s.expect(':');
  return name;
}

function call(s: Scanner, at: Pos): Expr {
  s.skipBlank();
  const opAt = s.at();
  const op = operator(s);
  if (!isUnary(op) && !isBinary(op) && !isVariadic(op)) throw s.error('unknown-operator', `\`${op}\` is not an operator`, opAt);

  const args = s.until(')', () => expr(s));
  const [first, second, ...rest] = args;
  if (isUnary(op) && first && !second) return { kind: 'call', op, args: [first], at };
  if (isBinary(op) && first && second && !rest.length) return { kind: 'call', op, args: [first, second], at };
  if (isVariadic(op) && first && second) return { kind: 'call', op, args: [first, second, ...rest], at };

  const expected = isUnary(op) ? '1' : isBinary(op) ? '2' : 'at least 2';
  throw s.error('wrong-arity', `\`${op}\` takes ${expected} arguments, found ${args.length}`, opAt);
}

function operator(s: Scanner): string {
  const text = s.takeWhile(/[=!<>+*/-]/);
  if (!text) return s.expectIdent();
  // `(-1 2)` would look like a negative number
  if (s.peek() !== '' && !s.next(/[ \t\n\r]/)) throw s.unexpected('a space after the operator');
  return SYMBOLS.get(text) ?? text;
}

export function number(s: Scanner): number {
  const at = s.at();
  const text = s.match(/-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?/);
  s.pos += text.length;
  if (!text || s.next(/[A-Za-z0-9_.]/)) throw s.error('invalid-number', 'not a valid JSON number', at);

  // Adding 0 turns -0 into 0
  const value = Number(text) + 0;
  const isInt = !/[.eE]/.test(text);
  if (isInt && !Number.isSafeInteger(value)) throw s.error('number-out-of-range', 'integers are limited to 53 bits, use a string', at);
  if (!Number.isFinite(value)) throw s.error('number-out-of-range', 'this number is too large', at);
  return value;
}

// ── Strings and text ──────────────────────────────────────────────────────────

/** Collects text and expressions, and joins the characters in between */
function collect(): { text(text: string): void; expr(expr: Expr): void; readonly parts: readonly Part[] } {
  const parts: Part[] = [];
  return {
    text(text) {
      const last = parts.at(-1);
      if (typeof last === 'string') parts[parts.length - 1] = last + text;
      else if (text) parts.push(text);
    },
    expr(expr) { parts.push(expr); },
    parts,
  };
}

/** A string with `{expr}` in it */
export function string(s: Scanner): readonly Part[] {
  const parts = collect();
  quoted(s, text => { parts.text(text); }, () => { parts.expr(interpolation(s)); });
  return parts.parts;
}

/** A string where `{` has no special meaning, for keys, types and data */
export function plainString(s: Scanner): string {
  let value = '';
  quoted(s, text => { value += text; });
  return value;
}

function quoted(s: Scanner, text: (text: string) => void, onBrace?: () => void): void {
  const at = s.at();
  s.expect('"');
  while (!s.eat('"')) {
    if (s.peek() === '') throw s.error('unclosed-string', 'missing closing `"`', at);
    if (s.peek() === '\\') text(escape(s));
    else if (s.peek() === '{' && onBrace) onBrace();
    else text(s.peek() === '{' ? s.source.charAt(s.pos++) : s.takeWhile(/[^"\\{]/));
  }
}

/** The rest of the line as text, with `{expr}` in it */
export function inlineText(s: Scanner): readonly Part[] {
  const parts = collect();
  while (!s.isAtEndOfLine()) {
    if (s.next(/[ \t]/)) {
      // Spaces before a comment or the end of the line are not part of the text
      const start = s.pos;
      s.skipSpaces();
      if (!s.isAtEndOfLine()) parts.text(s.source.slice(start, s.pos));
    } else if (s.peek() === '\\') {
      parts.text(escape(s));
    } else if (s.peek() === '{') {
      parts.expr(interpolation(s));
    } else {
      parts.text(s.takeWhile(/[^ \t\n\\{]/));
    }
  }
  return parts.parts;
}

function interpolation(s: Scanner): Expr {
  s.expect('{');
  s.skipBlank();
  const value = expr(s);
  s.skipBlank();
  s.expect('}');
  return value;
}

const ESCAPES: ReadonlyMap<string, string> = new Map([
  ['"', '"'], ['\\', '\\'], ['/', '/'], ['{', '{'], ['}', '}'],
  ['b', '\b'], ['f', '\f'], ['n', '\n'], ['r', '\r'], ['t', '\t'],
]);

function escape(s: Scanner): string {
  const simple = ESCAPES.get(s.peek(1));
  if (simple !== undefined) {
    s.pos += 2;
    return simple;
  }
  // Characters above U+FFFF are written as two escapes, as in JSON
  const units = s.match(/(\\u[0-9a-fA-F]{4}){1,2}/).split('\\u').slice(1).map(hex => Number.parseInt(hex, 16));
  const [first, second] = units;
  if (first !== undefined && (first < 0xd800 || first > 0xdfff)) {
    s.pos += 6;
    return String.fromCharCode(first);
  }
  if (first !== undefined && first < 0xdc00 && second !== undefined && second >= 0xdc00 && second <= 0xdfff) {
    s.pos += 12;
    return String.fromCharCode(first, second);
  }
  throw s.error('invalid-escape', 'not a valid escape sequence');
}
