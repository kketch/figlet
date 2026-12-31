// SPDX-License-Identifier: MIT
// Turns UI into DOM nodes. Each piece of text, attribute, condition and list is an effect of its own
// on the signals it reads: a change updates that piece and nothing else.
import { computed, effect, effectScope, signal } from 'alien-signals';
import type { Action, Expr, Json, JsonMap, TypeDecl, Ui, UiComponent, UiElement, UiNode } from './ast.ts';
import { FigletError } from './error.ts';
import { bind, evaluate, evaluateList, evaluateText, type Scope } from './evaluate.ts';
import { isAllowedTag, isForbiddenAttribute, isSafeUrl, isUrlAttribute } from './html.ts';
import { isTruthy, toJson, toText } from './json.ts';
import type { UiFragment } from './plan.ts';
import { expectType } from './types.ts';

/**
 * Builds a component with the DOM API. Read `props` inside an effect to follow their changes.
 * `children` are the nodes written below the component, to put anywhere in it.
 */
export type Component = (document: Document, props: JsonMap, children: DocumentFragment) => Node;

export interface RenderOptions {
  readonly props?: Json;
  readonly types?: readonly TypeDecl[];
  readonly components?: Readonly<Record<string, Component>>;
  /** For the `emit` actions */
  readonly onEmit?: (event: string, payload: Json) => void;
  /** For the `run` actions */
  readonly onRun?: (plan: string, input: Json) => void;
}

export interface Rendered {
  /** The nodes to add to the page */
  readonly nodes: DocumentFragment;
  /** Stops following the signals, does not remove the nodes */
  readonly dispose: () => void;
}

/** Renders a `@mode ui` section, or the UI that a plan returned. */
export function render(ui: Ui | UiFragment, document: Document, options: RenderOptions = {}): Rendered {
  const types = options.types ?? [];
  const components = new Map(Object.entries(options.components ?? {}));
  const setters = new Map<string, (value: Json) => void>();
  const nodes = document.createDocumentFragment();
  const dispose = effectScope(() => { append(nodes, ui.body, rootScope()); });
  return { nodes, dispose };

  function rootScope(): Scope {
    if (ui.mode === 'fragment') {
      return Object.entries(ui.scope).reduce<Scope>((scope, [name, value]) => bind(scope, name, value), null);
    }
    const props = toJson(options.props ?? {});
    if (ui.props) expectType(props, ui.props, types, 'invalid-props', ui.at);
    let scope = bind(null, 'props', props);
    for (const { name, value } of ui.signals) {
      const state = signal(evaluate(value, scope));
      setters.set(name, next => { state(next); });
      scope = { name, read: () => state(), outer: scope };
    }
    return scope;
  }

  function append(parent: Node, children: readonly UiNode[], scope: Scope): void {
    for (const child of children) parent.appendChild(node(child, scope));
  }

  function node(ui: UiNode, scope: Scope): Node {
    switch (ui.kind) {
      case 'element': return element(ui, scope);
      case 'component': return component(ui, scope);
      case 'text': {
        const text = document.createTextNode('');
        effect(() => { text.data = evaluateText(ui.parts, scope); });
        return text;
      }
      case 'if': {
        const test = computed(() => isTruthy(evaluate(ui.test, scope)));
        return region(into => { append(into, test() ? ui.then : ui.else, scope); });
      }
      case 'each': return region(into => {
        for (const item of evaluateList(ui.items, scope)) append(into, ui.body, bind(scope, ui.bind, item));
      });
    }
  }

  /** Nodes that are built again when what `build` reads changes. Two empty comments mark their place. */
  function region(build: (into: Node) => void): Node {
    const start = document.createComment(''), end = document.createComment('');
    const place = document.createDocumentFragment();
    place.append(start, end);
    effect(() => {
      const content = document.createDocumentFragment();
      build(content);
      while (start.nextSibling && start.nextSibling !== end) start.nextSibling.remove();
      end.before(content);
    });
    return place;
  }

  function element(ui: UiElement, scope: Scope): Node {
    if (!isAllowedTag(ui.tag)) throw new FigletError('unknown-element', `\`${ui.tag}\` is not a supported element`, ui.at);
    const element = document.createElement(ui.tag);
    if (ui.classes.length) element.className = ui.classes.join(' ');
    // Before the attributes, a select can only have a value that is one of its options
    append(element, ui.children, scope);
    for (const { name, value } of ui.attrs) {
      if (isForbiddenAttribute(name)) throw new FigletError('forbidden-attribute', `\`${name}\` is not allowed`, value.at);
      effect(() => {
        const next = evaluate(value, scope);
        setAttribute(element, name, name === 'class' ? [...ui.classes, toText(next)].join(' ') : next);
      });
    }
    for (const { name, action } of ui.events) {
      element.addEventListener(name, event => {
        // A form would load another page
        if (name === 'submit') event.preventDefault();
        run(action, bind(scope, 'event', eventValue(element)));
      });
    }
    return element;
  }

  function component(ui: UiComponent, scope: Scope): Node {
    const create = components.get(ui.name);
    if (!create) throw new FigletError('unknown-component', `there is no component named \`${ui.name}\``, ui.at);
    const props = reactiveProps(ui, scope);
    const type = types.find(decl => decl.name === `${ui.name}Props`)?.type;
    if (type) effect(() => { expectType(toJson(props), type, types, 'invalid-props', ui.at); });
    const children = document.createDocumentFragment();
    append(children, ui.children, scope);
    return create(document, props, children);
  }

  function run(action: Action, scope: Scope): void {
    const value = (expr: Expr | null): Json => expr ? evaluate(expr, scope) : {};
    switch (action.kind) {
      case 'set': {
        const set = setters.get(action.signal);
        if (!set) throw new FigletError('unknown-signal', `\`${action.signal}\` is not a signal`, action.at);
        set(value(action.value));
        break;
      }
      case 'emit': options.onEmit?.(action.event, value(action.payload)); break;
      case 'run': options.onRun?.(action.plan, value(action.input)); break;
    }
  }
}

/** Each prop is computed when it is read, so that an effect that reads it follows its signals */
function reactiveProps(ui: UiComponent, scope: Scope): JsonMap {
  const props: Record<string, Json> = {};
  for (const { name, value } of ui.attrs) {
    Object.defineProperty(props, name, { enumerable: true, get: () => evaluate(value, scope) });
  }
  return props;
}

/** What `event` is in an action, for inputs */
const eventValue = (element: Element): JsonMap => ({
  value: 'value' in element && typeof element.value === 'string' ? element.value : '',
  checked: 'checked' in element && element.checked === true,
});

function setAttribute(element: Element, name: string, value: Json): void {
  const isText = /^(aria|data)-/.test(name);
  const isUnsafe = isUrlAttribute(name) && !isSafeUrl(toText(value));
  if (value === null || (value === false && !isText) || isUnsafe) element.removeAttribute(name);
  else element.setAttribute(name, value === true && !isText ? '' : toText(value));
  // These attributes only set the first value of an input, the property has the current one
  if (name === 'value' && 'value' in element) Reflect.set(element, name, toText(value));
  if (name === 'checked' && 'checked' in element) Reflect.set(element, name, value !== null && value !== false);
}
