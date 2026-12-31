// SPDX-License-Identifier: MIT
// figlite — Figlet in TypeScript.
//
//   parse          reads a document, the same way as the Rust parser.
//
// Checking the types of a whole document before it runs is only in the Rust version.

export type * from './ast.ts';
export { FigletError } from './error.ts';
export { parse } from './parser/index.ts';
