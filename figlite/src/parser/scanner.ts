// SPDX-License-Identifier: MIT
// Reads characters, spaces, lines and indentation, which the four modes share.
import type { Pos } from '../ast.ts';
import { FigletError } from '../error.ts';

// Deep enough for any real document, shallow enough to never overflow the stack.
const MAX_DEPTH = 128;

export const IDENT_START = /[A-Za-z_]/;
export const IDENT = /[A-Za-z0-9_]/;
/** Map keys, attributes and tags can also contain dashes */
export const DASHED = /[A-Za-z0-9_-]/;

export class Scanner {
  readonly source: string;
  pos = 0;
  readonly #lines: readonly number[];
  #depth = 0;

  constructor(source: string) {
    this.source = source.replaceAll('\r\n', '\n');
    const lines = [0];
    for (let i = this.source.indexOf('\n'); i !== -1; i = this.source.indexOf('\n', i + 1)) lines.push(i + 1);
    this.#lines = lines;
  }

  // ── Positions and errors ────────────────────────────────────────────────────

  /** Index of the line that contains `pos`, and where it starts */
  #line(pos: number): readonly [index: number, start: number] {
    let low = 0, high = this.#lines.length;
    while (high - low > 1) {
      const middle = (low + high) >> 1;
      if ((this.#lines[middle] ?? 0) <= pos) low = middle;
      else high = middle;
    }
    return [low, this.#lines[low] ?? 0];
  }

  at(pos = this.pos): Pos {
    const [index, start] = this.#line(pos);
    return [index + 1, Array.from(this.source.slice(start, pos)).length + 1];
  }

  error(code: string, message: string, at = this.at()): FigletError {
    return new FigletError(code, message, at);
  }

  unexpected(expected: string): FigletError {
    const next = this.source.codePointAt(this.pos);
    const found = next === undefined ? 'the end of the file'
      : next === 10 ? 'the end of the line'
      : `\`${String.fromCodePoint(next)}\``;
    return this.error('unexpected-token', `expected ${expected}, found ${found}`);
  }

  /** Runs `read` one level deeper */
  nested<T>(read: () => T): T {
    this.#depth++;
    try {
      if (this.#depth > MAX_DEPTH) throw this.error('nesting-limit', 'too many nested levels');
      return read();
    } finally {
      this.#depth--;
    }
  }

  // ── Characters ──────────────────────────────────────────────────────────────

  /** The character at `offset` from here, or an empty string after the end */
  peek(offset = 0): string {
    return this.source.charAt(this.pos + offset);
  }

  next(pattern: RegExp): boolean {
    return pattern.test(this.peek());
  }

  eat(text: string): boolean {
    const found = this.source.startsWith(text, this.pos);
    if (found) this.pos += text.length;
    return found;
  }

  expect(text: string): void {
    if (!this.eat(text)) throw this.unexpected(`\`${text}\``);
  }

  /** Whether `word` is next, and not just the start of a longer word */
  atWord(word: string): boolean {
    return this.source.startsWith(word, this.pos) && !IDENT.test(this.peek(word.length));
  }

  eatWord(word: string): boolean {
    const found = this.atWord(word);
    if (found) this.pos += word.length;
    return found;
  }

  takeWhile(pattern: RegExp): string {
    const start = this.pos;
    while (this.next(pattern)) this.pos++;
    return this.source.slice(start, this.pos);
  }

  /** What `pattern` matches from here, or an empty string */
  match(pattern: RegExp): string {
    const sticky = new RegExp(pattern.source, 'y');
    sticky.lastIndex = this.pos;
    return sticky.exec(this.source)?.[0] ?? '';
  }

  ident(): string | null {
    return this.next(IDENT_START) ? this.takeWhile(IDENT) : null;
  }

  expectIdent(): string {
    const ident = this.ident();
    if (ident === null) throw this.unexpected('a name');
    return ident;
  }

  /** Whether `read` succeeds from here. The scanner does not move. */
  lookahead(read: () => void): boolean {
    const start = this.pos;
    try {
      read();
      return true;
    } catch (error) {
      if (error instanceof FigletError) return false;
      throw error;
    } finally {
      this.pos = start;
    }
  }

  // ── Spaces and lines ────────────────────────────────────────────────────────

  /** Skips spaces and a comment, stays on the line */
  skipSpaces(): void {
    this.takeWhile(/[ \t]/);
    if (this.source.startsWith('//', this.pos)) this.takeWhile(/[^\n]/);
  }

  /** Skips spaces, comments and line breaks, for what is inside brackets */
  skipBlank(): void {
    this.skipSpaces();
    while (this.next(/[\n\r]/)) {
      this.pos++;
      this.skipSpaces();
    }
  }

  isAtEndOfLine(): boolean {
    return this.peek() === '' || this.peek() === '\n';
  }

  endOfLine(): void {
    this.skipSpaces();
    if (!this.isAtEndOfLine()) throw this.unexpected('the end of the line');
  }

  /**
   * Moves to the next line that is not blank and returns its indentation, or null at the end of the
   * source. Does nothing when the scanner is already at the start of such a line.
   */
  line(): number | null {
    this.skipSpaces();
    while (this.eat('\n')) this.skipSpaces();
    return this.peek() === '' ? null : this.indent();
  }

  /** Indentation of the current line */
  indent(): number {
    const [, start] = this.#line(this.pos);
    let end = start;
    while (this.source.charAt(end) === ' ') end++;
    if (this.source.charAt(end) === '\t') throw this.error('tab-indentation', 'indent with 2 spaces, not tabs', this.at(end));
    return end - start;
  }

  badIndent(): FigletError {
    return this.error('bad-indentation', 'each block is indented by 2 spaces');
  }

  isAtMode(): boolean {
    return this.atWord('@mode');
  }

  /** Reads all the lines at `indent`. `item` reads one line, with the block below it if it has one. */
  block<T>(indent: number, item: (indent: number) => T): T[] {
    return this.nested(() => {
      const items: T[] = [];
      for (let found = this.line(); found !== null && found >= indent; found = this.line()) {
        if (found === 0 && this.isAtMode()) break;
        if (found > indent) throw this.badIndent();
        items.push(item(indent));
      }
      return items;
    });
  }

  /** Same as `block`, for the lines under one that needs a body */
  body<T>(indent: number, item: (indent: number) => T): T[] {
    this.endOfLine();
    const end = this.at();
    const items = this.block(indent + 2, item);
    if (!items.length) throw this.error('missing-block', 'expected an indented block below this line', end);
    return items;
  }

  /** `as |name|` */
  binding(): string {
    this.skipSpaces();
    if (!this.eatWord('as')) throw this.unexpected('`as |name|`');
    this.skipSpaces();
    this.expect('|');
    const name = this.expectIdent();
    this.expect('|');
    return name;
  }

  /** Reads items up to `close`, commas between them are optional */
  until<T>(close: string, item: () => T): T[] {
    const items: T[] = [];
    this.skipBlank();
    while (!this.eat(close)) {
      if (this.peek() === '') throw this.unexpected(`\`${close}\``);
      items.push(item());
      this.skipBlank();
      this.eat(',');
      this.skipBlank();
    }
    return items;
  }
}
