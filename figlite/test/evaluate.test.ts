import { test } from 'node:test';
import assert from 'node:assert/strict';
import type { Json } from '../src/index.ts';
import { parse, runPlan } from '../src/index.ts';
import { planOf } from './helpers/documents.ts';

/** The value of an expression, in a plan that only returns it */
async function value(expr: string, input: Json = {}): Promise<Json> {
  const result = await runPlan(planOf(`@mode plan\n= return ${expr}`), { input });
  assert.ok(result.status === 'done');
  return result.output;
}

const cases: readonly (readonly [string, Json])[] = [
  ['(eq { a: [1 2], b: null } { b: null, a: [1 2] })', true],
  ['(eq [1 2] [2 1])', false],
  ['(ne 1 "1")', true],
  ['(add 1 2 3)', 6],
  ['(sub (mul 2 5) (div 1 4))', 9.75],
  ['(and (gt 2 1) (gte 2 2) (lt 1 2) (lte 2 2))', true],
  ['(or null false 0)', 0],
  ['(or null "" "default")', ''],
  ['(and (> 2 1) (>= 2 2) (< 1 2) (<= 2 2) (== 1 1) (!= 1 2))', true],
  ['(- (* 2 5) (/ 1 4) )', 9.75],
  ['(+ 1 -2 3)', 2],
  ['(and 1 null 2)', null],
  ['(not null)', true],
  ['(not 0)', false],
  ['(len "é😀")', 2],
  ['(len { a: 1, b: 2 })', 2],
  ['"n: {(add 1 1)}, list: {[1 "a"]}, null: {null}"', 'n: 2, list: [1,"a"], null: '],
  ['"a \\{b\\} \\u00e9"', 'a {b} é'],
  ['@data { on: true, text: "{raw}" }', { on: true, text: '{raw}' }],
  ['input.list[1].name', 'b'],
  ['input.list[9]', null],
  ['input.missing', null],
  ['input["list"][0]["name"]', 'a'],
];
for (const [expr, expected] of cases) {
  test(`${expr} is ${JSON.stringify(expected)}`, async () => {
    assert.deepEqual(await value(expr, { list: [{ name: 'a' }, { name: 'b' }] }), expected);
  });
}

const errors: readonly (readonly [string, string])[] = [
  ['missing', 'unknown-name'],
  ['input.a.b', 'possibly-null'],
  ['(gt "2" 1)', 'type-mismatch'],
  ['(add 1 null)', 'type-mismatch'],
  ['(div 1 0)', 'number-out-of-range'],
  ['(len 5)', 'type-mismatch'],
  ['input[0]', 'type-mismatch'],
];
for (const [expr, code] of errors) {
  test(`${expr} fails with ${code}`, async () => {
    await assert.rejects(value(expr), { name: 'FigletError', code });
  });
}

test('what comes from prototypes cannot be read', async () => {
  for (const name of ['constructor', '__proto__', 'toString']) {
    assert.equal(await value(`input.${name}`), null);
    assert.equal(await value(`input["${name}"]`), null);
  }
  await assert.rejects(value('"text".length'), { code: 'unexpected-token' });
  assert.throws(() => parse('@mode plan\nlet a = (constructor 1)'), { code: 'unknown-operator' });
});
