// SPDX-License-Identifier: MIT
import type { Json, JsonMap } from '../ast.ts';
import { duplicateKey, key, number, plainString } from './expr.ts';
import type { Scanner } from './scanner.ts';

type Entries = Map<string, Json>;

const atKey = (s: Scanner): boolean => s.lookahead(() => { key(s); });
// Creates own properties only, so a `__proto__` key is a key like any other
const toMap = (entries: Entries): JsonMap => Object.fromEntries(entries);

export function dataSection(s: Scanner): Json {
  const indent = s.line();
  if (indent === null) throw s.unexpected('a value');
  if (indent !== 0) throw s.badIndent();
  const value = atKey(s) ? dataBlock(s, 0) : dataValue(s);
  s.endOfLine();
  if (s.line() !== null && !s.isAtMode()) throw s.unexpected('the end of the data');
  return value;
}

export const dataValue = (s: Scanner): Json => s.nested((): Json => {
  if (s.peek() === '"') return plainString(s);
  if (s.next(/[-0-9]/)) return number(s);
  if (s.eat('[')) return s.until(']', () => dataValue(s));
  if (s.eat('{')) {
    const entries: Entries = new Map();
    s.until('}', () => { dataEntry(s, entries); });
    return toMap(entries);
  }
  if (s.eatWord('true')) return true;
  if (s.eatWord('false')) return false;
  if (s.eatWord('null')) return null;
  if (s.next(/[(A-Za-z_]/)) throw s.error('expression-in-data', 'data cannot contain expressions');
  throw s.unexpected('a value');
});

function dataEntry(s: Scanner, entries: Entries): void {
  const at = s.at();
  const start = s.pos;
  const name = key(s);
  if (entries.has(name)) throw duplicateKey(s, name, at);
  s.skipBlank();
  const isOnNextLine = s.at()[0] !== at[0];
  if (!isOnNextLine || !atKey(s)) {
    entries.set(name, dataValue(s));
    return;
  }
  // A map without braces, written as an indented block
  const end = s.pos;
  s.pos = start;
  const expected = s.indent() + 2;
  s.pos = end;
  if (s.indent() !== expected) throw s.badIndent();
  entries.set(name, dataBlock(s, expected));
}

/** Entries of a map without braces, one per line */
const dataBlock = (s: Scanner, indent: number): Json => s.nested(() => {
  const entries: Entries = new Map();
  for (;;) {
    dataEntry(s, entries);
    const end = s.pos;
    s.skipSpaces();
    s.eat(',');
    s.skipSpaces();
    if (!s.isAtEndOfLine()) {
      // Only the end of what the block is in can follow on the same line
      if (s.next(/[}\]]/)) return toMap(entries);
      throw s.unexpected('the end of the line');
    }
    s.skipBlank();
    if (s.peek() === '' || !atKey(s) || s.indent() < indent) {
      // The line break is left for the caller to check
      s.pos = end;
      return toMap(entries);
    }
    if (s.indent() > indent) throw s.badIndent();
  }
});
