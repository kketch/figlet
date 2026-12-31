// Opens the sample in Emacs, and asks it for the face of each word
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { expected, indexOf, type Kind } from './expected.ts';

const path = (relative: string) => fileURLToPath(new URL(relative, import.meta.url));
const emacs = (args: readonly string[]) => spawnSync('emacs', ['-Q', '--batch', ...args], { encoding: 'utf8', timeout: 60_000 });
const skip = Boolean(emacs(['--version']).error) && 'needs Emacs';

const FACES: Readonly<Record<Kind, string>> = {
  comment: 'comment-delimiter', keyword: 'keyword', string: 'string', escape: 'escape', number: 'number',
  constant: 'constant', type: 'type', property: 'property-name', function: 'function-name',
  variable: 'variable-name', tag: 'builtin', class: 'constant', attribute: 'property-name', text: 'nil',
};

test('Emacs gives each word its kind', { skip }, () => {
  const lines = readFileSync(path('sample.figlet'), 'utf8').split('\n');
  const places = expected.map(item => `(${item.line} . ${indexOf(lines[item.line - 1] ?? '', item)})`);
  const { stdout, stderr } = emacs([
    '-l', path('../emacs/figlet-lang-mode.el'), path('sample.figlet'), '--eval',
    `(progn (font-lock-ensure)
       (dolist (place '(${places.join(' ')}))
         (goto-char (point-min))
         (forward-line (1- (car place)))
         (forward-char (cdr place))
         (princ (format "%s\n" (get-text-property (point) 'face)))))`,
  ]);
  const faces = stdout.split('\n');
  assert.ok(faces.length > expected.length, stderr);
  const wrong = expected.flatMap((item, i) => {
    const face = (faces[i] ?? '').replace(/^font-lock-(.*)-face$/, '$1');
    return face === FACES[item.kind] ? [] : [`${item.line}: ${item.word} should be ${FACES[item.kind]}, is ${face}`];
  });
  assert.deepEqual(wrong, []);
});

test('the Emacs mode compiles without warnings', { skip }, () => {
  const { status, stderr } = emacs(['--eval',
    `(progn (require 'bytecomp) (let ((byte-compile-error-on-warn t) (byte-compile-dest-file-function (lambda (_) (make-temp-file "figlet"))))
       (kill-emacs (if (byte-compile-file "${path('../emacs/figlet-lang-mode.el')}") 0 1))))`]);
  assert.equal(status, 0, stderr);
});
