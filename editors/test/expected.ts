// What each word of sample.figlet is, for every editor. The editors have their own names for
// these, each test translates them.
export type Kind =
  | 'comment' | 'keyword' | 'string' | 'escape' | 'number' | 'constant' | 'type' | 'property'
  | 'function' | 'variable' | 'tag' | 'class' | 'attribute' | 'text';

export interface Expected {
  readonly line: number;
  readonly word: string;
  readonly kind: Kind;
}

const line = (line: number, words: Readonly<Record<string, Kind>>): readonly Expected[] =>
  Object.entries(words).map(([word, kind]) => ({ line, word, kind }));

export const expected: readonly Expected[] = [
  ...line(1, { '// Every': 'comment' }),
  ...line(2, { '@mode': 'keyword', 'data': 'type' }),
  ...line(4, { 'repo': 'property', 'acme': 'string', '\\"api': 'escape', 'raw': 'string', '// where': 'comment' }),
  ...line(5, { '-1.5e3': 'number', 'true': 'constant' }),
  ...line(6, { 'meta': 'property' }),
  ...line(7, { 'owner': 'property', 'null': 'constant' }),
  ...line(10, { '@mode': 'keyword', 'schema': 'type' }),
  ...line(11, { 'type': 'keyword', 'Issue': 'type' }),
  ...line(12, { 'id': 'property', 'int': 'type', '99': 'number' }),
  ...line(13, { 'state': 'property', 'open': 'string', 'closed': 'string' }),
  ...line(14, { 'labels': 'property', 'Label': 'type' }),
  ...line(17, { '@mode': 'keyword', 'plan': 'type', 'notify': 'function' }),
  ...line(18, { '@input': 'keyword', 'issue': 'property', 'Issue': 'type', 'int: ': 'property', 'int }': 'type' }),
  ...line(20, { '=': 'keyword', 'let': 'keyword', 'github.list_issues': 'function', 'repo': 'property', 'as': 'keyword', 'issues|': 'variable' }),
  ...line(21, { 'let': 'keyword', 'count': 'variable', 'add': 'function', 'len': 'function', '1)': 'number' }),
  ...line(22, { '=': 'keyword', 'parallel': 'keyword', 'as': 'keyword' }),
  ...line(23, { 'match': 'keyword' }),
  ...line(24, { 'open': 'string', 'null': 'type' }),
  ...line(25, { '=': 'keyword', 'slack.send': 'function', 'text': 'property', 'Hot': 'string', 'issue.title': 'variable', '!': 'string' }),
  ...line(26, { 'else': 'keyword' }),
  ...line(27, { 'log': 'function' }),
  ...line(28, { 'if': 'keyword', 'gt': 'function', '3': 'number' }),
  ...line(29, { 'await_approval': 'keyword', 'Go?': 'string', 'approved': 'variable' }),
  ...line(30, { '=': 'keyword', 'return': 'keyword', '@ui': 'keyword', 'Card': 'type', 'title': 'attribute', 'Done': 'string' }),
  ...line(31, { 'p': 'tag', '.big': 'class', 'Total': 'text', 'count': 'variable' }),
  ...line(32, { '=': 'keyword', 'return': 'keyword', 'n:': 'property', 'count': 'variable' }),
  ...line(34, { '@mode': 'keyword', 'ui': 'type' }),
  ...line(35, { '@props': 'keyword', 'can_edit': 'property', 'bool': 'type', '// props': 'comment' }),
  ...line(36, { 'signal': 'keyword', 'open': 'variable', 'false': 'constant' }),
  ...line(37, { 'Card': 'type', 'title': 'attribute', 'A report': 'string' }),
  ...line(38, { 'p': 'tag', '.ws-small': 'class', 'id=': 'attribute', 'props.id': 'variable', 'Built': 'text', 'props.percent': 'variable', '%': 'text', 'if': 'text', '// note': 'comment' }),
  ...line(39, { 'a ': 'tag', 'href': 'attribute', 'https': 'string', 'See': 'text', '//example.com$': 'text' }),
  ...line(40, { 'button': 'tag', '@click': 'attribute', 'set': 'keyword', 'open': 'variable', 'not': 'function', 'Toggle': 'string' }),
  ...line(41, { 'if': 'keyword', 'open': 'variable', 'Hide': 'string', 'else': 'keyword', 'Show': 'string' }),
  ...line(42, { 'each': 'keyword', 'props.rows': 'variable', 'as': 'keyword', 'row|': 'variable' }),
  ...line(43, { 'my-row': 'tag', 'data-id': 'attribute', 'row.id': 'variable' }),
  ...line(44, { 'Plain': 'string', 'open': 'variable' }),
  ...line(45, { 'button': 'tag', '@click': 'attribute', 'set': 'keyword', 'open': 'variable' }),
  ...line(46, { 'not': 'function', 'open': 'variable', 'Flip': 'text', '// two': 'comment' }),
  ...line(47, { 'p': 'tag', 'last': 'text' }),
  ...line(48, { '>=': 'function', '/': 'function', '4': 'number', 'count': 'variable', '> 1': 'text' }),
  ...line(49, { 'if': 'keyword', '!=': 'function', 'count': 'variable', 'a': 'string', 'else': 'keyword' }),
];

/** Index of the word in its line. A `$` at the end stands for the last place it is in. */
export function indexOf(text: string, { word }: Expected): number {
  const index = word.endsWith('$') ? text.lastIndexOf(word.slice(0, -1)) : text.indexOf(word);
  if (index === -1) throw new Error(`${word} is not in: ${text}`);
  return index;
}
