// SPDX-License-Identifier: MIT
// Runs a plan. Each tool call and each approval is written to a journal when it completes. Running
// the same plan again with the same journal reads those results back instead of calling the tools,
// then goes on from the first step that is not there.
import type { Json, JsonMap, Pattern, Plan, Pos, Stmt, TypeDecl, UiNode } from './ast.ts';
import { FigletError } from './error.ts';
import { bind, evaluate, evaluateList, scopeValues, type Scope } from './evaluate.ts';
import { isTruthy, toJson, toText } from './json.ts';
import { expectType, validate } from './types.ts';

type Awaitable<T> = T | Promise<T>;

export interface StepRecord {
  /** What the step did, to notice when the plan has changed since */
  readonly call: string;
  readonly result: Json;
}

/** Where the results of the steps are kept. Records are only ever added. */
export interface Journal {
  get(step: string): Awaitable<StepRecord | undefined>;
  set(step: string, record: StepRecord): Awaitable<void>;
}

export interface StepInfo {
  /**
   * Identifies the step in the run, such as `s2[0]/s3`. A tool can be called again for a step when
   * the process stopped after the call and before the journal was written, so this is what to use
   * as an idempotency key.
   */
  readonly step: string;
}

export type Tool = (args: Json, info: StepInfo) => Awaitable<unknown>;

export interface PlanOptions {
  readonly input?: Json;
  /** The only things the plan can call */
  readonly tools?: Readonly<Record<string, Tool>>;
  readonly types?: readonly TypeDecl[];
  readonly journal?: Journal;
  /** How many iterations of a `parallel` run at the same time, 8 by default */
  readonly concurrency?: number;
}

export interface Approval {
  readonly step: string;
  readonly prompt: string;
}

/** A piece of UI returned by a plan, with the values it reads. It is plain JSON. */
export interface UiFragment {
  readonly mode: 'fragment';
  readonly body: readonly UiNode[];
  readonly scope: JsonMap;
}

export type PlanResult =
  | { readonly status: 'done'; readonly output: Json }
  | { readonly status: 'ui'; readonly ui: UiFragment }
  /** Run the plan again once each approval has an answer, see `answer` */
  | { readonly status: 'waiting'; readonly approvals: readonly Approval[] };

/** What a block did: went through, ended the plan, or stopped for an approval */
type Outcome = { readonly status: 'next' } | PlanResult;
const NEXT: Outcome = { status: 'next' };

export function memoryJournal(records: Iterable<readonly [string, StepRecord]> = []): Journal & Iterable<readonly [string, StepRecord]> {
  const map = new Map(records);
  return {
    get: step => map.get(step),
    set: (step, record) => { map.set(step, record); },
    [Symbol.iterator]: () => map[Symbol.iterator](),
  };
}

const approvalCall = (prompt: string): string => `await_approval ${JSON.stringify(prompt)}`;

/** Records the answer to an approval that a plan is waiting for. */
export async function answer(journal: Journal, { step, prompt }: Approval, approved: boolean): Promise<void> {
  if (await journal.get(step)) throw new Error(`The approval ${step} already has an answer`);
  await journal.set(step, { call: approvalCall(prompt), result: approved });
}

/** Names of the tools that a plan can call */
export function requiredTools(plan: Plan): ReadonlySet<string> {
  return new Set(plan.body.flatMap(toolCalls).map(call => call.tool));
}

function toolCalls(stmt: Stmt): readonly { readonly tool: string; readonly at: Pos }[] {
  switch (stmt.kind) {
    case 'call': return [stmt];
    case 'each': return stmt.body.flatMap(toolCalls);
    case 'if': return [...stmt.then, ...stmt.else].flatMap(toolCalls);
    case 'match': return [...stmt.arms.flatMap(arm => arm.body), ...stmt.else ?? []].flatMap(toolCalls);
    case 'let': case 'approval': case 'return': return [];
  }
}

/** Runs a plan until it ends or needs an approval. Throws what a tool throws. */
export async function runPlan(plan: Plan, options: PlanOptions = {}): Promise<PlanResult> {
  const { input = {}, types = [], journal = memoryJournal() } = options;
  const tools = new Map(Object.entries(options.tools ?? {}));
  const concurrency = Math.max(1, Math.floor(options.concurrency ?? 8));

  // Checked before the first step, so that a plan never stops halfway because of these
  for (const { tool, at } of plan.body.flatMap(toolCalls)) if (!tools.has(tool)) throw unknownTool(tool, at);
  const checkedInput = toJson(input);
  if (plan.input) expectType(checkedInput, plan.input, types, 'invalid-input', plan.at);

  const outcome = await block(plan.body, bind(null, 'input', checkedInput), '');
  return outcome.status === 'next' ? finish(null, plan.at) : outcome;

  function finish(output: Json, at: Pos): PlanResult {
    if (plan.output) expectType(output, plan.output, types, 'invalid-output', at);
    return { status: 'done', output };
  }

  /** Runs a step, or reads its result back. `prefix` holds the iterations that the step is in. */
  async function durable(step: string, call: string, at: Pos, run: () => Awaitable<unknown>): Promise<Json> {
    const record = await recorded(step, call, at);
    if (record) return record.result;
    const result = toJson(await run());
    await journal.set(step, { call, result });
    return result;
  }

  async function recorded(step: string, call: string, at: Pos): Promise<StepRecord | undefined> {
    const record = await journal.get(step);
    if (record && record.call !== call) {
      throw new FigletError('journal-mismatch', `step ${step} was \`${record.call}\` and is now \`${call}\``, at);
    }
    return record;
  }

  async function block(stmts: readonly Stmt[], outer: Scope, prefix: string): Promise<Outcome> {
    let scope = outer;
    for (const stmt of stmts) {
      switch (stmt.kind) {
        case 'let': {
          scope = bind(scope, stmt.name, evaluate(stmt.value, scope));
          break;
        }
        case 'call': {
          const tool = tools.get(stmt.tool);
          if (!tool) throw unknownTool(stmt.tool, stmt.at);
          const step = prefix + stmt.id;
          const args = stmt.args ? evaluate(stmt.args, scope) : {};
          const result = await durable(step, `${stmt.tool} ${JSON.stringify(args)}`, stmt.at, () => tool(args, { step }));
          if (stmt.bind !== null) scope = bind(scope, stmt.bind, result);
          break;
        }
        case 'approval': {
          const step = prefix + stmt.id;
          const prompt = toText(evaluate(stmt.prompt, scope));
          const record = await recorded(step, approvalCall(prompt), stmt.at);
          if (!record) return { status: 'waiting', approvals: [{ step, prompt }] };
          scope = bind(scope, stmt.bind, record.result);
          break;
        }
        case 'each': {
          const current = scope;
          const iterations = evaluateList(stmt.items, scope).map((item, i) => () =>
            block(stmt.body, bind(current, stmt.bind, item), `${prefix}${stmt.id}[${i}]/`));
          const outcome = await (stmt.parallel ? inParallel(iterations) : inOrder(iterations));
          if (outcome.status !== 'next') return outcome;
          break;
        }
        case 'if': {
          const outcome = await block(isTruthy(evaluate(stmt.test, scope)) ? stmt.then : stmt.else, scope, prefix);
          if (outcome.status !== 'next') return outcome;
          break;
        }
        case 'match': {
          const value = evaluate(stmt.value, scope);
          const arm = stmt.arms.find(({ patterns }) => patterns.some(pattern => matches(value, pattern)));
          const body = arm?.body ?? stmt.else;
          if (!body) throw new FigletError('non-exhaustive-match', `no arm for ${JSON.stringify(value)}`, stmt.at);
          const outcome = await block(body, scope, prefix);
          if (outcome.status !== 'next') return outcome;
          break;
        }
        case 'return': {
          if ('ui' in stmt.value) return { status: 'ui', ui: { mode: 'fragment', body: stmt.value.ui, scope: scopeValues(scope) } };
          return finish(evaluate(stmt.value.expr, scope), stmt.at);
        }
      }
    }
    return NEXT;
  }

  /** Starts nothing new after an error, but waits for what has started so that its result is kept. */
  async function inParallel(iterations: readonly (() => Promise<Outcome>)[]): Promise<Outcome> {
    const queue = iterations.values();
    const outcomes: Outcome[] = [];
    const errors: unknown[] = [];
    const worker = async (): Promise<void> => {
      // The workers share the iterator, each iteration goes to the first one that is free
      for (const iteration of queue) {
        try { outcomes.push(await iteration()); }
        catch (error) { errors.push(error); }
        if (errors.length) return;
      }
    };
    await Promise.all(Array.from({ length: Math.min(concurrency, iterations.length) }, worker));
    if (errors.length) throw errors[0];
    const approvals = outcomes.flatMap(outcome => outcome.status === 'waiting' ? outcome.approvals : []);
    if (approvals.length) return { status: 'waiting', approvals };
    return outcomes.find(outcome => outcome.status !== 'next') ?? NEXT;
  }
}

async function inOrder(iterations: readonly (() => Promise<Outcome>)[]): Promise<Outcome> {
  for (const iteration of iterations) {
    const outcome = await iteration();
    if (outcome.status !== 'next') return outcome;
  }
  return NEXT;
}

const unknownTool = (tool: string, at: Pos) =>
  new FigletError('unknown-tool', `the plan is not allowed to call \`${tool}\``, at);

const matches = (value: Json, pattern: Pattern): boolean => !validate(value, pattern).length;
