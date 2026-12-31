import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { DatabaseSync } from 'node:sqlite';
import type { Json, Tool } from '../src/index.ts';
import { answer, memoryJournal, requiredTools, runPlan } from '../src/index.ts';
import { sqliteJournal } from '../src/sqlite.ts';
import { planOf, typesOf } from './helpers/documents.ts';

const report = readFileSync(new URL('../../tests/cases/report.figlet', import.meta.url), 'utf8');
const issue = (id: number, comments: number): Json =>
  ({ id, title: `Issue ${id}`, state: 'open', comments, owner: `user${id}` });

/** Tools that record how they are called */
function recorder(results: Readonly<Record<string, (args: Json) => unknown>>) {
  const calls: string[] = [];
  const tools: Record<string, Tool> = {};
  for (const [name, run] of Object.entries(results)) {
    tools[name] = (args, { step }) => {
      calls.push(`${step} ${name} ${JSON.stringify(args)}`);
      return run(args);
    };
  }
  return { calls, tools };
}

test('the plan of the specification runs', async () => {
  const { calls, tools } = recorder({
    'github.list_issues': () => [issue(1, 9), issue(2, 3), issue(3, 6)],
    'slack.send': () => undefined,
  });
  const result = await runPlan(planOf(report), { input: { repo: 'acme/api' }, types: typesOf(report), tools });
  assert.deepEqual(result, { status: 'done', output: { notified: 3 } });
  assert.deepEqual(calls, [
    's1 github.list_issues {"repo":"acme/api","state":"open"}',
    's2[0]/s3 slack.send {"to":"user1","text":"Hot issue: Issue 1"}',
    's2[2]/s3 slack.send {"to":"user3","text":"Hot issue: Issue 3"}',
  ]);
});

test('after a crash, the steps that completed are not run again', async () => {
  const journal = sqliteJournal(new DatabaseSync(':memory:'), 'run-1');
  let isDown = true;
  const { calls, tools } = recorder({
    'github.list_issues': () => [issue(1, 9), issue(2, 9)],
    'slack.send': args => {
      if (isDown && JSON.stringify(args).includes('user2')) throw new Error('Slack is down');
    },
  });
  const options = { input: { repo: 'acme/api' }, types: typesOf(report), tools, journal };
  await assert.rejects(runPlan(planOf(report), options), /Slack is down/);
  assert.equal(calls.length, 3);

  isDown = false;
  calls.length = 0;
  assert.deepEqual(await runPlan(planOf(report), options), { status: 'done', output: { notified: 2 } });
  assert.deepEqual(calls, ['s2[1]/s3 slack.send {"to":"user2","text":"Hot issue: Issue 2"}']);
});

test('runs in the same database do not share their steps', async () => {
  const database = new DatabaseSync(':memory:');
  const { calls, tools } = recorder({ now: () => calls.length });
  const plan = planOf('@mode plan\n= let (now) as |time|\n= return time');
  const run = (name: string) => runPlan(plan, { tools, journal: sqliteJournal(database, name) });
  assert.deepEqual(await run('a'), { status: 'done', output: 1 });
  assert.deepEqual(await run('b'), { status: 'done', output: 2 });
  assert.deepEqual(await run('a'), { status: 'done', output: 1 });
});

test('a plan waits for an approval, then goes on with the answer', async () => {
  const plan = planOf('@mode plan\n= prepare\n= await_approval "Deploy {input.app}?" as |approved|\nif approved\n  = deploy\n= return approved');
  for (const approved of [true, false]) {
    const journal = memoryJournal();
    const { calls, tools } = recorder({ prepare: () => null, deploy: () => null });
    const options = { input: { app: 'api' }, tools, journal };
    const waiting = await runPlan(plan, options);
    assert.deepEqual(waiting, { status: 'waiting', approvals: [{ step: 's2', prompt: 'Deploy api?' }] });
    assert.deepEqual(await runPlan(plan, options), waiting);

    for (const approval of waiting.approvals) await answer(journal, approval, approved);
    assert.deepEqual(await runPlan(plan, options), { status: 'done', output: approved });
    assert.deepEqual(calls, ['s1 prepare {}', ...approved ? ['s3 deploy {}'] : []]);
    for (const approval of waiting.approvals) await assert.rejects(answer(journal, approval, true), /already has an answer/);
  }
});

test('a parallel block has a limit and collects the approvals', async () => {
  let running = 0, most = 0;
  const work: Tool = async () => {
    most = Math.max(most, ++running);
    await new Promise(resolve => { setTimeout(resolve, 2); });
    running--;
  };
  const plan = planOf('@mode plan\n= parallel input as |i|\n  = work { i: i }\n  if (gt i 4)\n    = await_approval "{i}" as |ok|\n= return "end"');
  const journal = memoryJournal();
  const options = { input: [1, 2, 3, 4, 5, 6], tools: { work }, journal, concurrency: 3 };
  const result = await runPlan(plan, options);
  assert.equal(most, 3);
  assert.ok(result.status === 'waiting');
  assert.deepEqual(result.approvals.map(approval => approval.step).sort(), ['s1[4]/s3', 's1[5]/s3']);
  for (const approval of result.approvals) await answer(journal, approval, true);
  assert.deepEqual(await runPlan(plan, options), { status: 'done', output: 'end' });
});

test('an error in a parallel block keeps the results of what had started', async () => {
  const { calls, tools } = recorder({ work: async args => {
    await Promise.resolve();
    if (args === 0) throw new Error('no');
  } });
  const plan = planOf('@mode plan\n= parallel input as |i|\n  = work i');
  const journal = memoryJournal();
  await assert.rejects(runPlan(plan, { input: [0, 1, 2, 3], tools, journal, concurrency: 2 }), /no/);
  assert.equal(calls.length, 2);
  assert.deepEqual(Array.from(journal, ([step]) => step), ['s1[1]/s2']);
});

test('nothing runs when a tool is missing or the input is not valid', async () => {
  const { calls, tools } = recorder({ 'github.list_issues': () => [] });
  const plan = planOf(report), types = typesOf(report);
  assert.deepEqual([...requiredTools(plan)], ['github.list_issues', 'slack.send']);
  await assert.rejects(runPlan(plan, { input: { repo: 'a' }, types, tools }), { code: 'unknown-tool' });
  const all = { ...tools, 'slack.send': () => null };
  await assert.rejects(runPlan(plan, { input: { repo: 1 }, types, tools: all }), { code: 'invalid-input', message: /\/repo expected str/ });
  assert.deepEqual(calls, []);
  await assert.rejects(runPlan(planOf('@mode plan\n= toString')), { code: 'unknown-tool' });
});

test('the output is checked', async () => {
  const plan = planOf('@mode plan\n@output { n: int }\n= return { n: input.n }');
  assert.deepEqual(await runPlan(plan, { input: { n: 1 } }), { status: 'done', output: { n: 1 } });
  await assert.rejects(runPlan(plan, { input: { n: 'x' } }), { code: 'invalid-output' });
});

test('a journal from another version of the plan is refused', async () => {
  const journal = memoryJournal();
  const tools = { a: () => 1, b: () => 2 };
  await runPlan(planOf('@mode plan\n= a'), { tools, journal });
  await assert.rejects(runPlan(planOf('@mode plan\n= b\n= a'), { tools, journal }), { code: 'journal-mismatch' });
});

test('match takes the first arm that fits', async () => {
  const plan = planOf('@mode plan\nmatch input\n  "a" | 1\n    = return "literal"\n  str | null\n    = return "type"\n  else\n    = return "else"');
  const run = async (input: Json) => {
    const result = await runPlan(plan, { input });
    return result.status === 'done' && result.output;
  };
  assert.deepEqual([await run('a'), await run(1), await run('b'), await run(null), await run(2)], ['literal', 'literal', 'type', 'type', 'else']);
});

test('the results of tools are copied as JSON', async () => {
  const plan = planOf('@mode plan\n= let (get) as |x|\n= return x');
  const run = (result: unknown) => runPlan(plan, { tools: { get: () => result } });
  assert.deepEqual(await run({ a: undefined, b: [undefined] }), { status: 'done', output: { b: [null] } });
  await assert.rejects(run(new Map()), TypeError);
  await assert.rejects(run(Number.NaN), TypeError);
});
