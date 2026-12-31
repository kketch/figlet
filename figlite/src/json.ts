// SPDX-License-Identifier: MIT
// Values are plain JSON everywhere: what goes in is copied by toJson, so nothing outside can change
// it or run code when it is read.
import type { Json, JsonMap } from './ast.ts';

export const isList = (value: Json): value is readonly Json[] => Array.isArray(value);
export const isInt = (value: Json): boolean => typeof value === 'number' && Number.isInteger(value);
/** Only null and false are falsy: 0 and empty strings are values like any other */
export const isTruthy = (value: Json): boolean => value !== null && value !== false;
/** Counts characters, not UTF-16 units */
export const textLength = (text: string): number => Array.from(text).length;
export const get = (map: JsonMap, key: string): Json => Object.hasOwn(map, key) ? map[key] ?? null : null;

/** The text of a value in a string or in the page */
export const toText = (value: Json): string =>
  value === null ? '' : typeof value === 'object' ? JSON.stringify(value) : String(value);

export function equal(a: Json, b: Json): boolean {
  if (a === b) return true;
  if (a === null || b === null || typeof a !== 'object' || typeof b !== 'object') return false;
  if (isList(a)) return isList(b) && a.length === b.length && a.every((item, i) => equal(item, b[i] ?? null));
  if (isList(b)) return false;
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length &&
    keys.every(key => Object.hasOwn(b, key) && equal(get(a, key), get(b, key)));
}

/** Copies a value as JSON. `undefined` becomes null, or is left out of maps. Throws on the rest. */
export function toJson(value: unknown): Json {
  if (value === undefined || value === null) return null;
  if (typeof value === 'string' || typeof value === 'boolean') return value;
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  if (Array.isArray(value)) return Array.from<unknown, Json>(value, toJson);
  if (typeof value === 'object') {
    const prototype: unknown = Object.getPrototypeOf(value);
    if (prototype === null || prototype === Object.prototype) {
      const entries: readonly (readonly [string, unknown])[] = Object.entries(value);
      return Object.fromEntries(entries.filter(([, item]) => item !== undefined).map(([key, item]) => [key, toJson(item)]));
    }
  }
  throw new TypeError(`${typeof value === 'number' ? value : `a value of type ${typeof value}`} is not JSON`);
}
