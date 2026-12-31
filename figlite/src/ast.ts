// SPDX-License-Identifier: MIT
// The syntax tree. It has the same shape as the one of the Rust parser, written as JSON, so a tree
// can come from either.
//
// Each type only allows what the parser can produce: an operator always has the right number of
// arguments, `min` only exists on types that can have it, and so on.

export type Json = null | boolean | number | string | readonly Json[] | JsonMap;
export interface JsonMap { readonly [key: string]: Json }

/** Line and column, both starting at 1. Columns count characters. */
export type Pos = readonly [line: number, column: number];

export interface FigletDocument {
  /** Version of the language */
  readonly figlet: string;
  readonly sections: readonly Section[];
}

export type Section = DataSection | SchemaSection | Plan | Ui;

export interface DataSection {
  readonly mode: 'data';
  readonly value: Json;
}

export interface SchemaSection {
  readonly mode: 'schema';
  readonly types: readonly TypeDecl[];
}

// ── Types ─────────────────────────────────────────────────────────────────────

export interface TypeDecl {
  readonly name: string;
  readonly type: Type;
  readonly at: Pos;
}

export interface Range {
  readonly min?: number;
  readonly max?: number;
}

export type Prim =
  | { readonly kind: 'prim'; readonly name: 'str'; readonly constraints: Range & { readonly pattern?: string } }
  | { readonly kind: 'prim'; readonly name: 'int' | 'num'; readonly constraints: Range }
  | { readonly kind: 'prim'; readonly name: 'bool' | 'any' | 'null'; readonly constraints: Readonly<Record<string, never>> };

export interface LiteralType {
  readonly kind: 'literal';
  readonly value: string | number | boolean;
}

export type Type =
  | Prim
  | LiteralType
  | { readonly kind: 'ref'; readonly name: string; readonly at: Pos }
  | { readonly kind: 'array'; readonly item: Type }
  | { readonly kind: 'object'; readonly fields: readonly Field[] }
  | { readonly kind: 'union'; readonly members: readonly Type[] };

export interface Field {
  readonly name: string;
  readonly optional: boolean;
  readonly type: Type;
}

// ── Expressions ───────────────────────────────────────────────────────────────

export type UnaryOp = 'not' | 'len';
export type BinaryOp = 'eq' | 'ne' | 'gt' | 'gte' | 'lt' | 'lte' | 'sub' | 'mul' | 'div';
export type VariadicOp = 'and' | 'or' | 'add';

export type Call =
  | { readonly kind: 'call'; readonly op: UnaryOp; readonly args: readonly [Expr]; readonly at: Pos }
  | { readonly kind: 'call'; readonly op: BinaryOp; readonly args: readonly [Expr, Expr]; readonly at: Pos }
  | { readonly kind: 'call'; readonly op: VariadicOp; readonly args: readonly [Expr, Expr, ...Expr[]]; readonly at: Pos };

export type Expr =
  | { readonly kind: 'literal'; readonly value: Json; readonly at: Pos }
  | { readonly kind: 'string'; readonly parts: readonly Part[]; readonly at: Pos }
  | { readonly kind: 'list'; readonly items: readonly Expr[]; readonly at: Pos }
  | { readonly kind: 'map'; readonly entries: readonly Entry[]; readonly at: Pos }
  | { readonly kind: 'name'; readonly name: string; readonly at: Pos }
  | { readonly kind: 'field'; readonly object: Expr; readonly name: string; readonly at: Pos }
  | { readonly kind: 'index'; readonly object: Expr; readonly index: Expr; readonly at: Pos }
  | Call;

/** A piece of text, or an expression that was between braces */
export type Part = string | Expr;

export interface Entry {
  readonly key: string;
  readonly value: Expr;
}

// ── Plans ─────────────────────────────────────────────────────────────────────

export interface Plan {
  readonly mode: 'plan';
  readonly name: string | null;
  readonly input: Type | null;
  readonly output: Type | null;
  readonly body: readonly Stmt[];
  readonly at: Pos;
}

/** The statements with an `id` are the durable steps, the lines that start with `=` */
export type Stmt =
  | { readonly kind: 'let'; readonly name: string; readonly value: Expr; readonly at: Pos }
  | { readonly kind: 'call'; readonly id: string; readonly tool: string; readonly args: Expr | null; readonly bind: string | null; readonly at: Pos }
  | { readonly kind: 'each'; readonly id: string; readonly parallel: boolean; readonly items: Expr; readonly bind: string; readonly body: readonly Stmt[]; readonly at: Pos }
  | { readonly kind: 'if'; readonly test: Expr; readonly then: readonly Stmt[]; readonly else: readonly Stmt[]; readonly at: Pos }
  | { readonly kind: 'match'; readonly value: Expr; readonly arms: readonly Arm[]; readonly else: readonly Stmt[] | null; readonly at: Pos }
  | { readonly kind: 'approval'; readonly id: string; readonly prompt: Expr; readonly bind: string; readonly at: Pos }
  | { readonly kind: 'return'; readonly id: string; readonly value: Output; readonly at: Pos };

export type Pattern = LiteralType | Prim;

export interface Arm {
  readonly patterns: readonly Pattern[];
  readonly body: readonly Stmt[];
}

export type Output = { readonly expr: Expr } | { readonly ui: readonly UiNode[] };

// ── UI ────────────────────────────────────────────────────────────────────────

export interface Ui {
  readonly mode: 'ui';
  readonly props: Type | null;
  readonly signals: readonly SignalDecl[];
  readonly body: readonly UiNode[];
  readonly at: Pos;
}

export interface SignalDecl {
  readonly name: string;
  readonly value: Expr;
  readonly at: Pos;
}

export type UiNode =
  | UiElement
  | UiComponent
  | { readonly kind: 'text'; readonly parts: readonly Part[]; readonly at: Pos }
  | { readonly kind: 'if'; readonly test: Expr; readonly then: readonly UiNode[]; readonly else: readonly UiNode[]; readonly at: Pos }
  | { readonly kind: 'each'; readonly items: Expr; readonly bind: string; readonly body: readonly UiNode[]; readonly at: Pos };

export interface UiElement {
  readonly kind: 'element';
  readonly tag: string;
  readonly classes: readonly string[];
  readonly attrs: readonly Attr[];
  readonly events: readonly UiEvent[];
  readonly children: readonly UiNode[];
  readonly at: Pos;
}

export interface UiComponent {
  readonly kind: 'component';
  readonly name: string;
  readonly attrs: readonly Attr[];
  readonly children: readonly UiNode[];
  readonly at: Pos;
}

export interface Attr {
  readonly name: string;
  readonly value: Expr;
}

export type EventName = 'click' | 'submit' | 'change';

export interface UiEvent {
  readonly name: EventName;
  readonly action: Action;
}

export type Action =
  | { readonly kind: 'set'; readonly signal: string; readonly value: Expr; readonly at: Pos }
  | { readonly kind: 'emit'; readonly event: string; readonly payload: Expr | null; readonly at: Pos }
  | { readonly kind: 'run'; readonly plan: string; readonly input: Expr | null; readonly at: Pos };
