type Child = Node | string | number | null | false | undefined;
type Properties = Record<string, string | number | boolean | null | undefined | ((event: Event) => void)>;

/** An element. Text only ever becomes text nodes, so names cannot hold markup. */
export function h<K extends keyof HTMLElementTagNameMap>(tag: K, properties: Properties = {}, ...children: Child[]): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(properties)) {
    if (value === null || value === undefined || value === false) continue;
    if (typeof value === 'function') element.addEventListener(name, value);
    else element.setAttribute(name, value === true ? '' : String(value));
  }
  element.append(...children.filter(child => child !== null && child !== undefined && child !== false).map(child => (typeof child === 'number' ? String(child) : (child as Node | string))));
  return element;
}

export const NONE = 'n/d';

/** `n/d`, with the reason. */
export const none = (why: string): HTMLElement => h('span', { class: 'none', title: why }, NONE);

/** Such as `−12.3%`; the color follows the sign from 5% on, like in the reports. */
export function percent(value: number): HTMLElement {
  const text = `${value < 0 ? '−' : value > 0 ? '+' : ''}${Math.abs(value * 100).toFixed(1)}%`;
  return h('span', { class: value >= 0.05 ? 'worse' : value <= -0.05 ? 'better' : 'neutral' }, text);
}

/** Two values of a case, or one when they are equal or there is only one. */
export function pair(before: string | null, after: string | null): string {
  if (before === null || after === null) return before ?? after ?? NONE;
  return before === after ? after : `${before} → ${after}`;
}

/** The minute of an RFC 3339 time in UTC. */
export const minute = (time: string): string => (/^\d{4}-\d\d-\d\dT\d\d:\d\d.*Z$/.test(time) ? time.slice(0, 16).replace('T', ' ') : time);
