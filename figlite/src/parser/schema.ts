// SPDX-License-Identifier: MIT
import type { Field, Prim, Type, TypeDecl } from '../ast.ts';
import type { FigletError } from '../error.ts';
import { number, plainString } from './expr.ts';
import { DASHED, IDENT_START, type Scanner } from './scanner.ts';

export function schemaSection(s: Scanner): readonly TypeDecl[] {
  const names = new Set<string>();
  return s.block(0, () => {
    const at = s.at();
    if (!s.eatWord('type')) throw s.unexpected('`type Name = ...`');
    s.skipSpaces();
    const nameAt = s.at();
    const name = typeName(s);
    if (names.has(name)) throw s.error('duplicate-type', `\`${name}\` is already declared`, nameAt);
    names.add(name);
    s.skipSpaces();
    s.expect('=');
    s.skipBlank();
    const type = typeExpr(s);
    s.endOfLine();
    return { name, type, at };
  });
}

/** Declared types start with an uppercase letter, which keeps them apart from built-in ones */
function typeName(s: Scanner): string {
  if (!s.next(/[A-Z]/)) throw s.unexpected('a type name that starts with an uppercase letter');
  return s.expectIdent();
}

export const typeExpr = (s: Scanner): Type => s.nested(() => {
  const first = singleType(s);
  const others: Type[] = [];
  for (;;) {
    const end = s.pos;
    s.skipBlank();
    if (!s.eat('|')) {
      s.pos = end;
      return others.length ? { kind: 'union', members: [first, ...others] } : first;
    }
    s.skipBlank();
    others.push(singleType(s));
  }
});

function singleType(s: Scanner): Type {
  const at = s.at();
  if (s.peek() === '"') return { kind: 'literal', value: plainString(s) };
  if (s.next(/[-0-9]/)) return { kind: 'literal', value: number(s) };
  if (s.eat('[')) {
    s.skipBlank();
    const item = typeExpr(s);
    s.skipBlank();
    s.expect(']');
    return { kind: 'array', item };
  }
  if (s.eat('{')) return { kind: 'object', fields: fields(s) };
  if (s.next(/[A-Z]/)) return { kind: 'ref', name: typeName(s), at };
  const name = s.ident();
  switch (name) {
    case null: throw s.unexpected('a type');
    case 'true': return { kind: 'literal', value: true };
    case 'false': return { kind: 'literal', value: false };
    case 'str': case 'int': case 'num': case 'bool': case 'any': case 'null': return prim(s, name);
    default: throw s.error('unknown-type', `\`${name}\` is not a built-in type`, at);
  }
}

function fields(s: Scanner): readonly Field[] {
  const names = new Set<string>();
  const duplicates: FigletError[] = [];
  const list = s.until('}', () => {
    const at = s.at();
    if (s.peek() !== '"' && !s.next(IDENT_START)) throw s.unexpected('a field name');
    const name = s.peek() === '"' ? plainString(s) : s.takeWhile(DASHED);
    if (names.has(name)) duplicates.push(s.error('duplicate-field', `\`${name}\` is already declared`, at));
    names.add(name);
    const optional = s.eat('?');
    s.skipSpaces();
    s.expect(':');
    s.skipBlank();
    return { name, optional, type: typeExpr(s) };
  });
  const [duplicate] = duplicates;
  if (duplicate) throw duplicate;
  return list;
}

/** A built-in type, with `(min=0, max=100)` right after its name */
function prim(s: Scanner, name: Prim['name']): Prim {
  const found = s.eat('(') ? s.until(')', () => {
    const at = s.at();
    const key = s.expectIdent();
    s.skipSpaces();
    s.expect('=');
    s.skipSpaces();
    return { at, key, value: s.peek() === '"' ? plainString(s) : number(s) };
  }) : [];

  const constraints: { min?: number; max?: number; pattern?: string } = {};
  for (const { at, key, value } of found) {
    const isRange = (key === 'min' || key === 'max') && (name === 'str' || name === 'int' || name === 'num');
    const isPattern = key === 'pattern' && name === 'str';
    if (!isRange && !isPattern) throw s.error('unknown-constraint', `\`${name}\` has no \`${key}\` constraint`, at);
    const isLength = name !== 'str' || (Number.isInteger(value) && Number(value) >= 0);
    if (isRange && typeof value === 'number' && isLength && constraints[key] === undefined) constraints[key] = value;
    else if (isPattern && typeof value === 'string' && constraints.pattern === undefined) constraints.pattern = value;
    else throw s.error('invalid-constraint', `\`${key}\` is set twice or has the wrong type`, at);
  }
  switch (name) {
    case 'str': return { kind: 'prim', name, constraints };
    case 'int': case 'num': {
      const { min, max } = constraints;
      return { kind: 'prim', name, constraints: { ...(min !== undefined && { min }), ...(max !== undefined && { max }) } };
    }
    case 'bool': case 'any': case 'null': return { kind: 'prim', name, constraints: {} };
  }
}
