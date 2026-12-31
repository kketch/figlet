// SPDX-License-Identifier: MIT
import type { Action, Attr, EventName, Expr, Part, Pos, SignalDecl, Type, Ui, UiEvent, UiNode } from '../ast.ts';
import { isAllowedTag, isForbiddenAttribute, isVoidTag } from '../html.ts';
import { expr, inlineText, plainString, string } from './expr.ts';
import { DASHED, IDENT_START, type Scanner } from './scanner.ts';
import { typeExpr } from './schema.ts';

const isEventName = (name: string): name is EventName => /^(click|submit|change)$/.test(name);

export function uiSection(s: Scanner, at: Pos): Ui {
  let props: Type | null = null;
  const signals: SignalDecl[] = [];
  while (s.line() === 0 && !s.isAtMode()) {
    const lineAt = s.at();
    if (s.eatWord('@props')) {
      if (props) throw s.error('duplicate-header', 'this is already declared', lineAt);
      s.skipSpaces();
      props = typeExpr(s);
    } else if (s.eatWord('signal')) {
      s.skipSpaces();
      const name = s.expectIdent();
      if (signals.some(other => other.name === name)) throw s.error('duplicate-signal', `\`${name}\` is already declared`, lineAt);
      s.skipSpaces();
      s.expect('=');
      s.skipSpaces();
      signals.push({ name, value: expr(s), at: lineAt });
    } else {
      break;
    }
    s.endOfLine();
  }
  return { mode: 'ui', props, signals, body: s.block(0, indent => node(s, indent)), at };
}

/** What follows `= return @ui`, either one node on the same line or a block of them */
export function embeddedUi(s: Scanner, indent: number): readonly UiNode[] {
  s.skipSpaces();
  return s.isAtEndOfLine() ? nodes(s, indent) : [node(s, indent)];
}

const nodes = (s: Scanner, indent: number): readonly UiNode[] => s.body(indent, inner => node(s, inner));

function node(s: Scanner, indent: number): UiNode {
  const at = s.at();
  if (s.peek() === '"') {
    const parts = string(s);
    s.endOfLine();
    return { kind: 'text', parts, at };
  }
  if (s.eatWord('if')) return ifNode(s, indent, at);
  if (s.eatWord('each')) {
    s.skipSpaces();
    const items = expr(s);
    const bind = s.binding();
    return { kind: 'each', items, bind, body: nodes(s, indent), at };
  }
  if (s.atWord('else')) throw s.error('unexpected-else', 'this `else` has no `if`');
  if (s.atWord('signal')) throw s.error('misplaced-signal', 'signals are declared before the first element');
  if (s.next(/[A-Z]/)) return component(s, indent, at);
  if (s.next(/[a-z]/)) return element(s, indent, at);
  throw s.unexpected('an element, a component or a string');
}

const ifNode = (s: Scanner, indent: number, at: Pos): UiNode => s.nested(() => {
  s.skipSpaces();
  const test = expr(s);
  s.skipSpaces();
  if (!s.isAtEndOfLine()) {
    // On one line: if expanded "Hide" else "Show"
    const then = [stringNode(s)];
    s.skipSpaces();
    const hasElse = s.eatWord('else');
    s.skipSpaces();
    const otherwise = hasElse ? [stringNode(s)] : [];
    s.endOfLine();
    return { kind: 'if', test, then, else: otherwise, at };
  }
  const then = nodes(s, indent);
  if (s.line() !== indent || !s.eatWord('else')) return { kind: 'if', test, then, else: [], at };
  s.skipSpaces();
  const elseAt = s.at();
  const otherwise = s.eatWord('if') ? [ifNode(s, indent, elseAt)] : nodes(s, indent);
  return { kind: 'if', test, then, else: otherwise, at };
});

function stringNode(s: Scanner): UiNode {
  const at = s.at();
  return { kind: 'text', parts: string(s), at };
}

function element(s: Scanner, indent: number, at: Pos): UiNode {
  const tag = s.takeWhile(DASHED);
  if (!isAllowedTag(tag)) throw s.error('unknown-element', `\`${tag}\` is not a supported element, text needs quotes here`, at);
  const classes: string[] = [];
  while (s.eat('.')) {
    if (!s.next(DASHED)) throw s.unexpected('a class name');
    classes.push(s.takeWhile(DASHED));
  }
  const { attrs, events } = attributes(s);
  const children = childNodes(s, indent);
  if (isVoidTag(tag) && children.length) throw s.error('content-in-void-element', `\`${tag}\` cannot have content`, at);
  return { kind: 'element', tag, classes, attrs, events, children, at };
}

function component(s: Scanner, indent: number, at: Pos): UiNode {
  const name = s.expectIdent();
  const { attrs, events } = attributes(s);
  if (events.length) throw s.error('event-on-component', 'events go on elements, not on components', at);
  return { kind: 'component', name, attrs, children: childNodes(s, indent), at };
}

/** Text on the same line, then the block below */
function childNodes(s: Scanner, indent: number): readonly UiNode[] {
  s.skipSpaces();
  const at = s.at();
  const parts = lineText(s);
  s.endOfLine();
  const below = s.block(indent + 2, inner => node(s, inner));
  return parts.length ? [{ kind: 'text', parts, at }, ...below] : below;
}

/** The text can be in quotes, as long as they are around all of it */
function lineText(s: Scanner): readonly Part[] {
  const isQuoted = s.peek() === '"' && s.lookahead(() => {
    string(s);
    s.endOfLine();
  });
  return isQuoted ? string(s) : inlineText(s);
}

function attributes(s: Scanner): { readonly attrs: readonly Attr[]; readonly events: readonly UiEvent[] } {
  const attrs: Attr[] = [];
  const events: UiEvent[] = [];
  for (;;) {
    const end = s.pos;
    s.skipSpaces();
    const at = s.at();
    const isEvent = s.eat('@');
    const isName = s.next(IDENT_START);
    const name = s.takeWhile(DASHED);
    if (!isName || !s.eat('=')) {
      s.pos = end;
      return { attrs, events };
    }
    const list: readonly { readonly name: string }[] = isEvent ? events : attrs;
    if (list.some(other => other.name === name)) throw s.error('duplicate-attribute', `\`${name}\` is already set`, at);
    if (isEvent) {
      if (!isEventName(name)) throw s.error('unknown-event', 'the events are click, submit, change', at);
      events.push({ name, action: action(s) });
    } else {
      if (isForbiddenAttribute(name)) throw s.error('forbidden-attribute', `\`${name}\` is not allowed`, at);
      attrs.push({ name, value: attributeValue(s) });
    }
    if (!s.isAtEndOfLine() && !s.next(/[ \t]/)) throw s.unexpected('a space');
  }
}

function attributeValue(s: Scanner): Expr {
  if (s.peek() === '"') return expr(s);
  if (!s.eat('{')) throw s.unexpected('`"` or `{`');
  s.skipBlank();
  const value = expr(s);
  s.skipBlank();
  s.expect('}');
  return value;
}

function action(s: Scanner): Action {
  const at = s.at();
  s.expect('(');
  s.skipBlank();
  const value = actionBody(s, at);
  s.skipBlank();
  s.expect(')');
  return value;
}

function actionBody(s: Scanner, at: Pos): Action {
  const nameAt = s.at();
  const name = s.expectIdent();
  switch (name) {
    case 'set': {
      s.skipBlank();
      const signal = s.expectIdent();
      s.skipBlank();
      return { kind: 'set', signal, value: expr(s), at };
    }
    case 'emit': {
      s.skipBlank();
      const event = plainString(s);
      return { kind: 'emit', event, payload: actionInput(s), at };
    }
    case 'run': {
      s.skipBlank();
      const plan = s.expectIdent();
      return { kind: 'run', plan, input: actionInput(s), at };
    }
    default: throw s.error('unknown-action', 'the actions are set, emit and run', nameAt);
  }
}

function actionInput(s: Scanner): Expr | null {
  s.skipBlank();
  return s.peek() === ')' ? null : expr(s);
}
