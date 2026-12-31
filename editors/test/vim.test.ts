// Opens the sample in Vim, and asks it for the group of each word
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expected, indexOf, type Kind } from './expected.ts';

const path = (relative: string) => fileURLToPath(new URL(relative, import.meta.url));
const vim = (args: readonly string[]) => spawnSync('vim', ['-Nu', 'NONE', '-i', 'NONE', '-n', '-es', ...args], { encoding: 'utf8', timeout: 30_000 });
const hasVim = !vim(['-c', 'qa!']).error;

const KINDS: Readonly<Record<string, Kind>> = {
  Comment: 'comment', Directive: 'keyword', Mode: 'type', Constant: 'constant', LiteralType: 'constant',
  Number: 'number', Key: 'property', Escape: 'escape', PlainString: 'string', String: 'string',
  QuotedText: 'string', TypeName: 'type', Prim: 'type', Pattern: 'type', TypeDecl: 'keyword',
  Operator: 'function', Keyword: 'keyword', Binding: 'keyword', Effect: 'keyword', Step: 'keyword',
  Statement: 'keyword', Else: 'keyword', Action: 'keyword', Function: 'function', Tool: 'function',
  FirstTool: 'function', Variable: 'variable', Tag: 'tag', Class: 'class', Attribute: 'attribute', Event: 'attribute',
};

/** Opens a file with the plugin and runs `script`, which writes its result to `output` */
function edit(file: string, script: (output: string) => string): string {
  const folder = mkdtempSync(join(tmpdir(), 'figlet-'));
  try {
    const output = join(folder, 'output'), source = join(folder, 'script.vim');
    writeFileSync(source, script(output));
    const { stdout, stderr } = vim([
      '--cmd', `set runtimepath^=${path('../vim')}`, '-c', 'filetype plugin indent on', '-c', 'syntax on',
      '-c', `edit ${file}`, '-c', `source ${source}`, '-c', 'qa!',
    ]);
    try { return readFileSync(output, 'utf8'); }
    catch { throw new Error(`Vim wrote nothing: ${stdout}${stderr}`); }
  } finally {
    rmSync(folder, { recursive: true });
  }
}

test('Vim gives each word its kind', { skip: !hasVim && 'needs Vim' }, () => {
  const lines = readFileSync(path('sample.figlet'), 'utf8').split('\n');
  const places = expected.map(item => {
    const text = lines[item.line - 1] ?? '';
    return [item.line, Buffer.byteLength(text.slice(0, indexOf(text, item))) + 1];
  });
  const groups = edit(path('sample.figlet'), output =>
    `call writefile(map(${JSON.stringify(places)}, {_, p -> synIDattr(synID(p[0], p[1], 1), 'name')}), '${output}')`).split('\n');
  const wrong = expected.flatMap((item, i) => {
    const group = groups[i] ?? '';
    const kind = KINDS[group.replace('figlet', '')] ?? 'text';
    return kind === item.kind ? [] : [`${item.line}: ${item.word} should be ${item.kind}, is ${kind} (${group})`];
  });
  assert.deepEqual(wrong, []);
});

test('Vim keeps the indentation of a document', { skip: !hasVim && 'needs Vim' }, () => {
  // Only what one line above can tell: going back to the left is up to the person typing
  const source = '@mode plan\n= each input as |i|\n  if i\n    = log {\n      a: 1\n    }\n';
  const folder = mkdtempSync(join(tmpdir(), 'figlet-'));
  const file = join(folder, 'a.figlet');
  writeFileSync(file, source.replaceAll(/^ +/gm, ''));
  try {
    assert.equal(edit(file, output => `normal! gg=G\ncall writefile(getline(1, '$'), '${output}')`), source);
  } finally {
    rmSync(folder, { recursive: true });
  }
});
