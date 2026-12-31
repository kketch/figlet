// SPDX-License-Identifier: MIT
// What types are for once a document is parsed: checking values and producing JSON Schema.
import type { Json, JsonMap, Type, TypeDecl } from './ast.ts';
import { FigletError } from './error.ts';
import { equal, isInt, isList, textLength } from './json.ts';

export interface Problem {
  /** JSON pointer to the value, empty for the whole one */
  readonly path: string;
  readonly message: string;
}

const pointer = (path: string, key: string | number): string =>
  `${path}/${String(key).replaceAll('~', '~0').replaceAll('/', '~1')}`;

/** Prints a type the way it is written in Figlet */
export function printType(type: Type): string {
  switch (type.kind) {
    case 'prim': {
      const list = Object.entries(type.constraints).map(([key, value]) => `${key}=${JSON.stringify(value)}`);
      return list.length ? `${type.name}(${list.join(', ')})` : type.name;
    }
    case 'literal': return JSON.stringify(type.value);
    case 'ref': return type.name;
    case 'array': return `[${printType(type.item)}]`;
    case 'object': {
      const list = type.fields.map(({ name, optional, type: field }) => {
        const key = /^[A-Za-z_][A-Za-z0-9_-]*$/.test(name) ? name : JSON.stringify(name);
        return `${key}${optional ? '?' : ''}: ${printType(field)}`;
      });
      return list.length ? `{ ${list.join(', ')} }` : '{}';
    }
    case 'union': return type.members.map(printType).join(' | ');
  }
}

/** Returns every problem that `value` has as a `type`, none when it is valid. */
export function validate(value: Json, type: Type, types: readonly TypeDecl[] = []): readonly Problem[] {
  return check(value, type, '', []);

  // `refs` holds the types already being checked against this same value
  function check(value: Json, type: Type, path: string, refs: readonly string[]): readonly Problem[] {
    const fail = (message: string): readonly Problem[] => [{ path, message }];
    const mismatch = (): readonly Problem[] => fail(`expected ${printType(type)}`);
    switch (type.kind) {
      case 'literal': return equal(value, type.value) ? [] : mismatch();
      case 'ref': {
        const decl = types.find(decl => decl.name === type.name);
        if (!decl) throw new FigletError('unknown-type', `\`${type.name}\` is not declared`, type.at);
        if (refs.includes(type.name)) throw new FigletError('circular-type', `\`${type.name}\` is defined as itself`, type.at);
        return check(value, decl.type, path, [...refs, type.name]);
      }
      case 'array': return isList(value)
        ? value.flatMap((item, i) => check(item, type.item, pointer(path, i), []))
        : mismatch();
      case 'object': {
        if (value === null || typeof value !== 'object' || isList(value)) return mismatch();
        return type.fields.flatMap(field => {
          const item = Object.hasOwn(value, field.name) ? value[field.name] : undefined;
          const itemPath = pointer(path, field.name);
          if (item !== undefined) return check(item, field.type, itemPath, []);
          return field.optional ? [] : [{ path: itemPath, message: 'is missing' }];
        });
      }
      case 'union': return type.members.some(member => !check(value, member, path, refs).length) ? [] : mismatch();
      case 'prim': switch (type.name) {
        case 'any': return [];
        case 'null': return value === null ? [] : mismatch();
        case 'bool': return typeof value === 'boolean' ? [] : mismatch();
        case 'int': case 'num': {
          const isValid = typeof value === 'number' && (type.name === 'num' || isInt(value));
          return isValid && inRange(value, type.constraints) ? [] : mismatch();
        }
        case 'str': {
          const { pattern } = type.constraints;
          const isValid = typeof value === 'string' && inRange(textLength(value), type.constraints) &&
            (pattern === undefined || new RegExp(pattern, 'u').test(value));
          return isValid ? [] : mismatch();
        }
      }
    }
  }
}

const inRange = (size: number, { min = -Infinity, max = Infinity }: { readonly min?: number; readonly max?: number }): boolean =>
  size >= min && size <= max;

/** Throws a FigletError when `value` is not valid, for the values that go in and out of a document. */
export function expectType(value: Json, type: Type, types: readonly TypeDecl[], code: string, at: FigletError['at']): void {
  const [problem] = validate(value, type, types);
  if (problem) throw new FigletError(code, `${problem.path || 'the value'} ${problem.message}`, at);
}

// ── JSON Schema ───────────────────────────────────────────────────────────────

const DEFS = '#/$defs/';

/**
 * Compiles types to a JSON Schema (draft 2020-12) with one entry in `$defs` for each. With a `root`,
 * the schema validates that type.
 */
export const toJSONSchema = (types: readonly TypeDecl[], root?: string): JsonMap => ({
  $schema: 'https://json-schema.org/draft/2020-12/schema',
  ...(root !== undefined && { $ref: DEFS + root }),
  $defs: Object.fromEntries(types.map(({ name, type }) => [name, typeSchema(type)])),
});

function typeSchema(type: Type): JsonMap {
  switch (type.kind) {
    case 'literal': return { const: type.value };
    case 'ref': return { $ref: DEFS + type.name };
    case 'array': return { type: 'array', items: typeSchema(type.item) };
    case 'object': {
      const required = type.fields.filter(field => !field.optional).map(field => field.name);
      return {
        type: 'object',
        properties: Object.fromEntries(type.fields.map(field => [field.name, typeSchema(field.type)])),
        ...(required.length && { required }),
      };
    }
    case 'union': {
      const values = type.members.flatMap(member => member.kind === 'literal' ? [member.value] : []);
      return values.length === type.members.length ? { enum: values } : { anyOf: type.members.map(typeSchema) };
    }
    case 'prim': switch (type.name) {
      case 'any': return {};
      case 'null': return { type: 'null' };
      case 'bool': return { type: 'boolean' };
      case 'int': case 'num': {
        const { min, max } = type.constraints;
        return {
          type: type.name === 'int' ? 'integer' : 'number',
          ...(min !== undefined && { minimum: min }),
          ...(max !== undefined && { maximum: max }),
        };
      }
      case 'str': {
        const { min, max, pattern } = type.constraints;
        return {
          type: 'string',
          ...(min !== undefined && { minLength: min }),
          ...(max !== undefined && { maxLength: max }),
          ...(pattern !== undefined && { pattern }),
        };
      }
    }
  }
}
