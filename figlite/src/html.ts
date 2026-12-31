// SPDX-License-Identifier: MIT
// What a document can put in a page. Documents can come from a model or a user, so they cannot run
// code, load another page or restyle the one they are in.

const TAGS = new Set((
  'a abbr address article aside audio b bdi bdo blockquote br button caption cite code col colgroup ' +
  'data datalist dd del details dfn dialog div dl dt em fieldset figcaption figure footer form h1 h2 ' +
  'h3 h4 h5 h6 header hgroup hr i img input ins kbd label legend li main mark menu meter nav ol ' +
  'optgroup option output p picture pre progress q rp rt ruby s samp search section select small ' +
  'source span strong sub summary sup table tbody td textarea tfoot th thead time tr track u ul var ' +
  'video wbr'
).split(' '));

const VOID_TAGS = new Set('br col hr img input source track wbr'.split(' '));
const URL_ATTRIBUTES = new Set(['href', 'src', 'action', 'formaction', 'poster', 'cite', 'ping', 'background']);
const URL_SCHEMES = new Set(['http:', 'https:', 'mailto:', 'tel:']);

/** Names with a dash are custom elements */
export const isAllowedTag = (tag: string): boolean => tag.includes('-') || TAGS.has(tag);
export const isVoidTag = (tag: string): boolean => VOID_TAGS.has(tag);
export const isForbiddenAttribute = (name: string): boolean => /^(on.*|style|srcdoc)$/i.test(name);
export const isUrlAttribute = (name: string): boolean => URL_ATTRIBUTES.has(name.toLowerCase());

/** Relative URLs are fine, others need a scheme that cannot run code */
export function isSafeUrl(url: string): boolean {
  // Browsers ignore these characters, even in the middle of the scheme
  const scheme = /^[^/?#]*?:/.exec(url.replace(/[\u0000-\u0020\u007f-\u009f]/g, ''));
  return !scheme || URL_SCHEMES.has(scheme[0].toLowerCase());
}
