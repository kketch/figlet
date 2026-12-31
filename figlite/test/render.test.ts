import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { effect } from 'alien-signals';
import { parseHTML } from 'linkedom';
import type { Component, Json, RenderOptions, Ui, UiFragment } from '../src/index.ts';
import { render, runPlan } from '../src/index.ts';
import { planOf, typesOf, uiOf } from './helpers/documents.ts';

/** Renders in a page, and gives what is needed to use it */
function page(ui: string | Ui | UiFragment, options: RenderOptions = {}) {
  const { document, Event } = parseHTML('<!doctype html><html><body></body></html>');
  const { nodes, dispose } = render(typeof ui === 'string' ? uiOf(`@mode ui\n${ui}`) : ui, document, options);
  document.body.append(nodes);
  const find = (selector: string): Element => {
    const element = document.querySelector(selector);
    assert.ok(element, `nothing matches ${selector}`);
    return element;
  };
  return {
    dispose, find,
    // The comments only mark where conditions and lists are
    html: () => document.body.innerHTML.replaceAll('<!---->', ''),
    fire: (selector: string, name: string) => find(selector).dispatchEvent(new Event(name, { bubbles: true, cancelable: true })),
  };
}

/** Reads a prop that is a string */
const text = (value: Json | undefined): string => typeof value === 'string' ? value : JSON.stringify(value);

const Card: Component = (document, props, children) => {
  const section = document.createElement('section');
  const title = document.createElement('h2');
  effect(() => { title.textContent = text(props['title']); });
  section.append(title, children);
  return section;
};
const StatusChip: Component = (document, props) => {
  const chip = document.createElement('span');
  effect(() => { chip.textContent = `${text(props['label'])} (${text(props['outcome'])})`; });
  return chip;
};

const report = readFileSync(new URL('../../tests/cases/report.figlet', import.meta.url), 'utf8');

test('the UI of the specification renders and reacts', () => {
  const runs: Json[] = [];
  const { html, fire, find } = page(uiOf(report), {
    props: { percent: 40, repo: 'acme/api', can_edit: true },
    types: typesOf(report),
    components: { Card, StatusChip },
    onRun: (plan, input) => { runs.push(plan, input); },
  });
  assert.equal(html(),
    '<section><h2>A small report</h2><p class="ws-small">Built: 40%</p><span>View only (success)</span>' +
    '<button class="btn-primary">Notify Owners</button><button class="btn-ghost">Show Details</button></section>');

  const button = find('.btn-ghost');
  fire('.btn-ghost', 'click');
  assert.equal(button.textContent, 'Hide Details');
  fire('.btn-ghost', 'click');
  assert.equal(button.textContent, 'Show Details');
  assert.equal(find('.btn-ghost'), button);

  fire('.btn-primary', 'click');
  assert.deepEqual(runs, ['notify_owners', { repo: 'acme/api' }]);
});

test('a change only touches what reads the signal', () => {
  const { find, fire } = page('signal n = 0\np id="a" class="x" title={n} {n}\np id="b" same\nbutton @click=(set n (add n 1)) +');
  const a = find('#a'), node = a.firstChild, b = find('#b').firstChild;
  fire('button', 'click');
  assert.equal(a.textContent, '1');
  assert.equal(a.getAttribute('title'), '1');
  assert.equal(a.firstChild, node);
  assert.equal(find('#b').firstChild, b);
});

test('conditions keep their nodes while their result is the same', () => {
  const { find, fire, html } = page('signal n = 1\nif (gt n 2)\n  p.many {n}\nelse if (gt n 0)\n  p.few {n}\nbutton @click=(set n (add n 1)) +');
  const few = find('.few');
  fire('button', 'click');
  assert.equal(find('.few'), few);
  assert.equal(few.textContent, '2');
  fire('button', 'click');
  assert.equal(html(), '<p class="many">3</p><button>+</button>');
});

test('lists follow their signal and can be nested', () => {
  const { fire, html } = page('signal rows = [[1 2] [3]]\neach rows as |row|\n  p\n    each row as |cell|\n      b {cell}\nbutton @click=(set rows [[4]]) Go');
  assert.equal(html(), '<p><b>1</b><b>2</b></p><p><b>3</b></p><button>Go</button>');
  fire('button', 'click');
  assert.equal(html(), '<p><b>4</b></p><button>Go</button>');
});

test('props of components follow signals', () => {
  const { fire, find } = page('signal name = "a"\nCard title="Hello {name}"\n  button @click=(set name "b") Go', { components: { Card } });
  fire('button', 'click');
  assert.equal(find('h2').textContent, 'Hello b');
});

test('inputs give their value to actions', () => {
  const emitted: Json[] = [];
  const { find, fire } = page(
    'signal name = ""\nform @submit=(emit "save" { name: name })\n  input value={name} @change=(set name event.value)\n  p {name}',
    { onEmit: (event, payload) => { emitted.push(event, payload); } },
  );
  Reflect.set(find('input'), 'value', 'Ada');
  fire('input', 'change');
  assert.equal(find('p').textContent, 'Ada');
  assert.equal(fire('form', 'submit'), false);
  assert.deepEqual(emitted, ['save', { name: 'Ada' }]);
});

test('attributes are written as HTML expects', () => {
  const { find } = page('button.a class="b {1}" disabled={true} hidden={false} title={null} aria-pressed={false} data-n={2} x');
  const button = find('button');
  const names = ['class', 'disabled', 'hidden', 'title', 'aria-pressed', 'data-n'];
  assert.deepEqual(names.map(name => button.getAttribute(name)), ['a b 1', '', null, null, 'false', '2']);
});

test('values cannot add HTML or run code', () => {
  const { html } = page('p {props.text}\na href={props.url} x', { props: { text: '<img src=x>', url: 'javascript:alert(1)' } });
  assert.equal(html(), '<p>&lt;img src=x&gt;</p><a>x</a>');

  const isKept = (url: string) => page('a href={props} x', { props: url }).html() !== '<a>x</a>';
  for (const url of ['https://a.b/c:d', '/a:b', '#a', 'a?b:c', 'mailto:a@b.c', '']) assert.ok(isKept(url), url);
  for (const url of [' javascript:a', 'java\nscript:a', 'JAVASCRIPT:a', '\u0001javascript:a', 'data:text/html,a', 'vbscript:a']) assert.ok(!isKept(url), url);
});

test('a tree that did not come from the parser has the same limits', () => {
  const ui = uiOf('@mode ui\np id="a" x');
  const [node] = ui.body;
  assert.ok(node?.kind === 'element');
  assert.throws(() => page({ ...ui, body: [{ ...node, tag: 'script' }] }), { code: 'unknown-element' });
  const [attr] = node.attrs;
  assert.ok(attr);
  assert.throws(() => page({ ...ui, body: [{ ...node, attrs: [{ ...attr, name: 'onclick' }] }] }), { code: 'forbidden-attribute' });
});

test('props are checked', () => {
  const source = '@mode schema\ntype CardProps = { title: str }\n@mode ui\n@props { n: int }\nCard title={props.n}';
  const options = { types: typesOf(source), components: { Card } };
  assert.throws(() => page(uiOf(source), { ...options, props: { n: 'x' } }), { code: 'invalid-props', message: /\/n expected int/ });
  assert.throws(() => page(uiOf(source), { ...options, props: { n: 1 } }), { code: 'invalid-props', message: /\/title expected str/ });
  assert.throws(() => page('Missing'), { code: 'unknown-component' });
});

test('nothing changes after dispose', () => {
  const { dispose, find, fire } = page('signal n = 0\np {n}\nbutton @click=(set n (add n 1)) +');
  dispose();
  fire('button', 'click');
  assert.equal(find('p').textContent, '0');
});

test('a plan can return UI, which is plain JSON', async () => {
  const plan = planOf('@mode plan\nlet total = (len input.rows)\n= return @ui\n  p Total: {total}\n  each input.rows as |row|\n    button @click=(run open { id: row }) {row}');
  const result = await runPlan(plan, { input: { rows: ['a', 'b'] } });
  assert.ok(result.status === 'ui');
  const runs: Json[] = [];
  // Through JSON and back, as if it was sent to a browser
  const { html, fire } = page(structuredClone(result.ui), { onRun: (name, input) => { runs.push(name, input); } });
  assert.equal(html(), '<p>Total: 2</p><button>a</button><button>b</button>');
  fire('button', 'click');
  assert.deepEqual(runs, ['open', { id: 'a' }]);
});
