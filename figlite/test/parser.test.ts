// The documents in tests/ at the root of the repository, which the Rust parser runs too.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { FigletError, parse } from '../src/index.ts';

const root = new URL('../../tests/', import.meta.url);
const read = (path: string) => readFileSync(new URL(path, root), 'utf8');
const documents = (folder: string) => readdirSync(new URL(folder, root))
  .filter(name => name.endsWith('.figlet')).map(name => `${folder}/${name.slice(0, -'.figlet'.length)}`);

for (const path of documents('cases')) {
  test(`${path} parses to the same tree as in Rust`, () => {
    assert.deepEqual(parse(read(`${path}.figlet`)), JSON.parse(read(`${path}.json`)));
  });
}

for (const path of documents('errors')) {
  test(`${path} fails at the same place as in Rust`, () => {
    assert.throws(() => parse(read(`${path}.figlet`)), error => {
      assert.ok(error instanceof FigletError, String(error));
      assert.equal(`${error.code} ${error.at.join(':')}`, read(`${path}.error`).trim());
      return true;
    });
  });
}

test('line breaks can be written as on Windows', () => {
  const source = read('cases/report.figlet');
  assert.deepEqual(parse(source.replaceAll('\n', '\r\n')), parse(source));
});

test('a key named __proto__ is a key like any other', () => {
  const [section] = parse('@mode data\n{ "__proto__": { admin: true } }').sections;
  assert.ok(section?.mode === 'data');
  assert.equal(JSON.stringify(section.value), '{"__proto__":{"admin":true}}');
});
