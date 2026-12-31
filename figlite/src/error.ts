// SPDX-License-Identifier: MIT
import type { Pos } from './ast.ts';

/**
 * A problem in a document, found while parsing or while running it. `code` is stable, and the same
 * as the Rust parser for syntax errors.
 */
export class FigletError extends Error {
  readonly code: string;
  readonly at: Pos;

  constructor(code: string, message: string, at: Pos) {
    super(`${at[0]}:${at[1]}: ${message} [${code}]`);
    this.name = 'FigletError';
    this.code = code;
    this.at = at;
  }
}
