// Runs the grammar with the engine of VS Code
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import oniguruma from 'vscode-oniguruma';
import textmate from 'vscode-textmate';
import { expected, indexOf, type Kind } from './expected.ts';

const read = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8');
const syntax = '../vscode/syntaxes/figlet.tmLanguage.json';

/** Start of the scope of each kind, the first one that fits is taken */
const SCOPES: readonly (readonly [string, Kind])[] = [
  ['comment', 'comment'],
  ['constant.character.escape', 'escape'],
  ['constant.numeric', 'number'],
  ['constant.language', 'constant'],
  ['storage.type.mode', 'type'],
  ['storage.type', 'keyword'],
  ['support.type', 'type'],
  ['entity.name.type', 'type'],
  ['keyword.operator.word', 'function'],
  ['keyword', 'keyword'],
  ['entity.name.function', 'function'],
  ['entity.name.tag', 'tag'],
  ['entity.other.attribute-name.class', 'class'],
  ['entity.other.attribute-name', 'attribute'],
  ['variable.other.property', 'property'],
  ['variable', 'variable'],
  ['string', 'string'],
];

function kindOf(scopes: readonly string[]): Kind {
  const scope = scopes.findLast(scope => !scope.startsWith('punctuation')) ?? '';
  return SCOPES.find(([prefix]) => scope.startsWith(prefix))?.[1] ?? 'text';
}

const wasm = readFileSync(createRequire(import.meta.url).resolve('vscode-oniguruma/release/onig.wasm'));
await oniguruma.loadWASM(new Uint8Array(wasm).buffer);
const registry = new textmate.Registry({
  onigLib: Promise.resolve({
    createOnigScanner: patterns => new oniguruma.OnigScanner(patterns),
    createOnigString: text => new oniguruma.OnigString(text),
  }),
  loadGrammar: async () => textmate.parseRawGrammar(read(syntax), syntax),
});

test('the grammar gives each word its kind', async () => {
  const grammar = await registry.loadGrammar('source.figlet');
  assert.ok(grammar);
  const lines = read('sample.figlet').split('\n');
  let state = textmate.INITIAL;
  const tokens = lines.map(line => {
    const result = grammar.tokenizeLine(line, state);
    state = result.ruleStack;
    return result.tokens;
  });
  const wrong = expected.flatMap(item => {
    const index = indexOf(lines[item.line - 1] ?? '', item);
    const token = tokens[item.line - 1]?.find(token => token.startIndex <= index && index < token.endIndex);
    const kind = kindOf(token?.scopes ?? []);
    return kind === item.kind ? [] : [`${item.line}: ${item.word} should be ${item.kind}, is ${kind} (${token?.scopes.at(-1) ?? ''})`];
  });
  assert.deepEqual(wrong, []);
});
