// SPDX-License-Identifier: MIT
import type { FigletDocument, Section } from '../ast.ts';
import { dataSection } from './data.ts';
import { planSection } from './plan.ts';
import { Scanner } from './scanner.ts';
import { schemaSection } from './schema.ts';
import { uiSection } from './ui.ts';

/** Parses a document, or throws a FigletError with the position of the first problem. */
export function parse(source: string): FigletDocument {
  const s = new Scanner(source);
  const sections: Section[] = [];
  while (s.line() !== null) sections.push(section(s));
  if (!sections.length) throw missingMode(s);
  return { figlet: '0.1', sections };
}

const missingMode = (s: Scanner) => s.error('missing-mode', 'expected `@mode data|schema|plan|ui`');

function section(s: Scanner): Section {
  const at = s.at();
  if (!s.eatWord('@mode')) throw missingMode(s);
  s.skipSpaces();
  const modeAt = s.at();
  const mode = s.ident();
  s.skipSpaces();
  const name = mode === 'plan' ? s.ident() : null;
  switch (mode) {
    case 'data': {
      s.endOfLine();
      return { mode, value: dataSection(s) };
    }
    case 'schema': {
      s.endOfLine();
      return { mode, types: schemaSection(s) };
    }
    case 'plan': {
      s.endOfLine();
      return planSection(s, name, at);
    }
    case 'ui': {
      s.endOfLine();
      return uiSection(s, at);
    }
    default: throw s.error('unknown-mode', 'the modes are data, schema, plan and ui', modeAt);
  }
}
