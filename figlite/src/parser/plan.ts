// SPDX-License-Identifier: MIT
import type { Arm, Expr, Pattern, Plan, Pos, Stmt, Type } from '../ast.ts';
import { expr } from './expr.ts';
import type { Scanner } from './scanner.ts';
import { typeExpr } from './schema.ts';
import { embeddedUi } from './ui.ts';

interface Context {
  /** Numbers the durable steps in the order of the source */
  readonly nextId: () => string;
  readonly inParallel: boolean;
}

export function planSection(s: Scanner, name: string | null, at: Pos): Plan {
  let input: Type | null = null;
  let output: Type | null = null;
  while (s.line() !== null && s.peek() === '@' && !s.isAtMode()) {
    const headerAt = s.at();
    const isInput = s.eatWord('@input');
    if (!isInput && !s.eatWord('@output')) throw s.unexpected('`@input` or `@output`');
    if (isInput ? input : output) throw s.error('duplicate-header', 'this is already declared', headerAt);
    s.skipSpaces();
    const type = typeExpr(s);
    if (isInput) input = type;
    else output = type;
    s.endOfLine();
  }
  let steps = 0;
  const context: Context = { nextId: () => `s${++steps}`, inParallel: false };
  const body = uniqueBindings(s, s.block(0, indent => stmt(s, context, indent)));
  return { mode: 'plan', name, input, output, body, at };
}

const stmts = (s: Scanner, context: Context, indent: number): readonly Stmt[] =>
  uniqueBindings(s, s.body(indent, inner => stmt(s, context, inner)));

/** Bindings are immutable, the same block cannot bind a name twice */
function uniqueBindings(s: Scanner, block: readonly Stmt[]): readonly Stmt[] {
  const names = new Set<string>();
  for (const stmt of block) {
    const name = stmt.kind === 'let' ? stmt.name : stmt.kind === 'call' || stmt.kind === 'approval' ? stmt.bind : null;
    if (name === null) continue;
    if (names.has(name)) throw s.error('duplicate-binding', `\`${name}\` is already bound in this block`, stmt.at);
    names.add(name);
  }
  return block;
}

function stmt(s: Scanner, context: Context, indent: number): Stmt {
  const at = s.at();
  if (s.eat('=')) {
    s.skipSpaces();
    return step(s, context, indent, at);
  }
  if (s.eatWord('let')) {
    s.skipSpaces();
    const name = s.expectIdent();
    s.skipSpaces();
    s.expect('=');
    s.skipSpaces();
    const value = expr(s);
    s.endOfLine();
    return { kind: 'let', name, value, at };
  }
  if (s.eatWord('if')) return ifStmt(s, context, indent, at);
  if (s.eatWord('match')) return matchStmt(s, context, indent, at);
  if (s.atWord('else')) throw s.error('unexpected-else', 'this `else` has no `if` or `match`');
  throw s.unexpected('`=`, `let`, `if` or `match`');
}

/** What follows the `=` of a durable step */
function step(s: Scanner, context: Context, indent: number, at: Pos): Stmt {
  const id = context.nextId();

  if (s.eatWord('let')) {
    s.skipSpaces();
    s.expect('(');
    s.skipBlank();
    const call = toolCall(s, ')');
    s.skipBlank();
    s.expect(')');
    const bind = s.binding();
    s.endOfLine();
    return { kind: 'call', id, ...call, bind, at };
  }
  const parallel = s.atWord('parallel');
  if (s.eatWord('each') || s.eatWord('parallel')) {
    s.skipSpaces();
    const items = expr(s);
    const bind = s.binding();
    const body = stmts(s, { ...context, inParallel: context.inParallel || parallel }, indent);
    return { kind: 'each', id, parallel, items, bind, body, at };
  }
  if (s.eatWord('await_approval')) {
    s.skipSpaces();
    const prompt = expr(s);
    const bind = s.binding();
    s.endOfLine();
    return { kind: 'approval', id, prompt, bind, at };
  }
  if (s.atWord('return')) {
    // Which iteration ends first would decide the result
    if (context.inParallel) throw s.error('return-in-parallel', 'a parallel block cannot end the plan');
    s.eatWord('return');
    s.skipSpaces();
    if (s.eatWord('@ui')) return { kind: 'return', id, value: { ui: embeddedUi(s, indent) }, at };
    const value = expr(s);
    s.endOfLine();
    return { kind: 'return', id, value: { expr: value }, at };
  }

  const call = toolCall(s, '\n');
  s.endOfLine();
  return { kind: 'call', id, ...call, bind: null, at };
}

/** `github.list_issues { repo: input.repo }`, the arguments are optional */
function toolCall(s: Scanner, end: string): { readonly tool: string; readonly args: Expr | null } {
  let tool = s.expectIdent();
  while (s.eat('.')) tool += `.${s.expectIdent()}`;
  s.skipSpaces();
  const hasArgs = s.peek() !== '' && s.peek() !== end;
  return { tool, args: hasArgs ? expr(s) : null };
}

const ifStmt = (s: Scanner, context: Context, indent: number, at: Pos): Stmt => s.nested(() => {
  s.skipSpaces();
  const test = expr(s);
  const then = stmts(s, context, indent);
  if (s.line() !== indent || !s.eatWord('else')) return { kind: 'if', test, then, else: [], at };
  s.skipSpaces();
  const elseAt = s.at();
  const otherwise = s.eatWord('if') ? [ifStmt(s, context, indent, elseAt)] : stmts(s, context, indent);
  return { kind: 'if', test, then, else: otherwise, at };
});

function matchStmt(s: Scanner, context: Context, indent: number, at: Pos): Stmt {
  s.skipSpaces();
  const value = expr(s);
  const list = s.body(indent, inner => {
    const armAt = s.at();
    const patterns = s.eatWord('else') ? null : readPatterns(s);
    return { at: armAt, patterns, body: stmts(s, context, inner) };
  });
  const arms: Arm[] = [];
  let otherwise: readonly Stmt[] | null = null;
  for (const { at: armAt, patterns, body } of list) {
    if (otherwise) throw s.error('unreachable-arm', '`else` has to be the last arm', armAt);
    if (patterns) arms.push({ patterns, body });
    else otherwise = body;
  }
  return { kind: 'match', value, arms, else: otherwise, at };
}

const isPattern = (type: Type): type is Pattern => type.kind === 'literal' ||
  (type.kind === 'prim' && type.name !== 'any' && !Object.keys(type.constraints).length);

/** `"open" | "closed"` or `int | null`, a pattern is a literal or the name of a built-in type */
function readPatterns(s: Scanner): readonly Pattern[] {
  const at = s.at();
  const type = typeExpr(s);
  return (type.kind === 'union' ? type.members : [type]).map(member => {
    if (!isPattern(member)) throw s.error('invalid-pattern', 'a pattern is a literal or a built-in type', at);
    return member;
  });
}
