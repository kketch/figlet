import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import type { Json } from '../src/index.ts';
import { printType, toJSONSchema, validate } from '../src/index.ts';
import { typesOf } from './helpers/documents.ts';

/** The paths of the problems that `value` has as the type `T` */
function problems(type: string, value: Json, others = ''): readonly string[] {
  const types = typesOf(`@mode schema\ntype T = ${type}\n${others}`);
  return validate(value, { kind: 'ref', name: 'T', at: [1, 1] }, types).map(problem => problem.path);
}

test('values are checked against built-in types and constraints', () => {
  assert.deepEqual(problems('int', 1), []);
  assert.deepEqual(problems('int', 1.5), ['']);
  assert.deepEqual(problems('num(min=0, max=1)', 0.5), []);
  assert.deepEqual(problems('num(min=0, max=1)', 2), ['']);
  assert.deepEqual(problems('str(min=1, max=2)', '😀😀'), []);
  assert.deepEqual(problems('str(pattern="^[a-z]+$")', 'abc1'), ['']);
  assert.deepEqual(problems('null', null), []);
  assert.deepEqual(problems('bool', null), ['']);
  assert.deepEqual(problems('any', { a: 1 }), []);
});

test('problems have the path of the value', () => {
  const type = '{ id: int, tags?: [str], "a/b": 1 | 2 }';
  assert.deepEqual(problems(type, { id: 1, 'a/b': 2 }), []);
  assert.deepEqual(problems(type, { id: 1, 'a/b': 2, other: true }), []);
  assert.deepEqual(problems(type, { id: 'x', tags: ['a', 1], 'a/b': 3 }), ['/id', '/tags/1', '/a~1b']);
  assert.deepEqual(problems(type, {}), ['/id', '/a~1b']);
  assert.deepEqual(problems(type, []), ['']);
});

test('types can contain themselves but not be themselves', () => {
  assert.deepEqual(problems('{ next: T | null }', { next: { next: null } }), []);
  assert.deepEqual(problems('{ next: T | null }', { next: { next: 1 } }), ['/next']);
  assert.throws(() => problems('int | U', 'a', 'type U = T'), { code: 'circular-type' });
  assert.throws(() => problems('Missing', 1), { code: 'unknown-type' });
});

test('types are printed as they are written', () => {
  const source = '{ id: int(min=0), "display name"?: "a" | 1 | null, list: [[Other]], empty: {} }';
  const [type] = typesOf(`@mode schema\ntype T = ${source}`);
  assert.ok(type);
  assert.equal(printType(type.type), source);
});

const binary = fileURLToPath(new URL('../../target/debug/figlet', import.meta.url));
test('JSON Schema is the same as in Rust', { skip: !existsSync(binary) && 'needs `cargo build`' }, () => {
  for (const name of ['report', 'types', 'plan']) {
    const path = fileURLToPath(new URL(`../../tests/cases/${name}.figlet`, import.meta.url));
    const expected: unknown = JSON.parse(execFileSync(binary, ['schema', path], { encoding: 'utf8' }));
    assert.deepEqual(toJSONSchema(typesOf(readFileSync(path, 'utf8'))), expected);
  }
});
