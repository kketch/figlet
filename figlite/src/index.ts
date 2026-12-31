// SPDX-License-Identifier: MIT
// figlite — Figlet in TypeScript.
//
//   parse          reads a document, the same way as the Rust parser;
//   runPlan        runs a `@mode plan`, and resumes it from its journal;
//   render         turns a `@mode ui` into DOM nodes that follow its signals;
//   validate       checks a value against a type;
//   toJSONSchema   compiles types to JSON Schema.
//
// Checking the types of a whole document before it runs is only in the Rust version.

export type * from './ast.ts';
export { FigletError } from './error.ts';
export { parse } from './parser/index.ts';
export { answer, memoryJournal, requiredTools, runPlan } from './plan.ts';
export type { Approval, Journal, PlanOptions, PlanResult, StepInfo, StepRecord, Tool, UiFragment } from './plan.ts';
export { render } from './render.ts';
export type { Component, Rendered, RenderOptions } from './render.ts';
export { printType, toJSONSchema, validate } from './types.ts';
export type { Problem } from './types.ts';
