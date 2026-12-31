import type { Plan, TypeDecl, Ui } from '../../src/index.ts';
import { parse } from '../../src/index.ts';

export function planOf(source: string): Plan {
  for (const section of parse(source).sections) if (section.mode === 'plan') return section;
  throw new Error('no plan in this document');
}

export function uiOf(source: string): Ui {
  for (const section of parse(source).sections) if (section.mode === 'ui') return section;
  throw new Error('no ui in this document');
}

export const typesOf = (source: string): readonly TypeDecl[] =>
  parse(source).sections.flatMap(section => section.mode === 'schema' ? section.types : []);
